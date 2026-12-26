//! What goes along with a quick message (docs/quick-message.md 2.9): the text selected on the page, or an element the
//! person picked on it.
//!
//! - Opening the bar reads the page's selection ([`SELECT_FN`]); Alt+P or the bar's target button starts a pick: the
//!   bar hides, the page stands still behind its picture (`shell/pick.rs`) and the element under the pointer is
//!   outlined ([`pick_script`]). A click takes it and the bar comes back.
//! - The page is asked through DevTools in an isolated world of the app's own, one question at a time. Only numbers of
//!   ours are put into a script, and an answer counts only for the document it was asked of.
//! - An attachment stays data ([`Attachment`]) until the message is written into the terminal ([`compose`]), so a text
//!   that is cut never cuts the fence around the page's words. Those are cleaned as the helper cleans them.
//! - The element's picture is cut out of the still the window shows (no capture of its own: a clipped one flashes the
//!   page) and written by a worker into the profile's `helper\picks`, which is emptied at each start.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use slint::ComponentHandle as _;

use crate::act_web;
use crate::click_guard::Did;
use crate::helper::{self, clean_lines_cut, clean_text, no_mentions};
use crate::png_image::Rgba;
use crate::shell;
use crate::still_cover::StillPixels;
use crate::{Ctl, PaneBox, with_win};

/// The most text of the page one attachment carries (characters), and the most the page gives of it before the cleaning
/// (UTF-16 units: indents and table blanks are most of some texts).
pub const TEXT_MAX: usize = 4_000;
const RAW_MAX: usize = 8 * TEXT_MAX;
/// The longest title, address and selector sent.
const TITLE_MAX: usize = 200;
const URL_MAX: usize = 600;
const SELECTOR_MAX: usize = 300;
/// The longest words on the chip and on the outline's label.
const LABEL_MAX: usize = 48;
/// The most pictures a run keeps.
const PICTURES_KEPT: usize = 20;
/// The folder of the elements' pictures, in the helper's.
pub const PICKS: &str = "picks";
/// How long the page may take to answer one question, and to give the element that was clicked.
const ASK_FOR: Duration = Duration::from_secs(3);
const TAKE_FOR: Duration = Duration::from_secs(2);
/// How long the bar says why nothing was picked, and the pick that nothing is under the click.
const NOTE_FOR: Duration = Duration::from_secs(6);
const MISS_FOR: Duration = Duration::from_secs(3);
/// The page scrolled last this long ago: it stands still again.
const SCROLL_QUIET: Duration = Duration::from_millis(350);
/// How far an arrow key moves the point, and scrolls at the page's edge (logical px).
const KEY_STEP: f64 = 24.0;
const KEY_SCROLL: f64 = 120.0;
/// The page's px for one of Slint's of a wheel's turn (60 a notch there, 100 in Chrome).
const WHEEL: f64 = 100.0 / 60.0;
/// How long the quit waits for the pictures' folder to be emptied.
const EMPTY_WITHIN: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Selection,
    Element,
}

/// A piece of a page that goes with the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub kind: Kind,
    pub title: String,
    pub url: String,
    /// The element's tag, a short name of it, and a selector that finds it (none for a selection).
    pub tag: String,
    pub name: String,
    pub selector: String,
    pub text: String,
    /// The text was cut.
    pub cut: bool,
    /// The element's picture, once it is written. `serial` is what its worker answers with.
    pub picture: Option<PathBuf>,
    pub serial: u64,
}

impl Attachment {
    /// `cut`: the page gave only the first part of the text.
    fn new(kind: Kind, (title, url): (&str, &str), text: &str, cut: bool) -> Self {
        let (text, over) = clean_lines_cut(text, TEXT_MAX);
        Self {
            kind,
            title: title.to_string(),
            url: url.to_string(),
            tag: String::new(),
            name: String::new(),
            selector: String::new(),
            text,
            cut: cut || over,
            picture: None,
            serial: 0,
        }
    }

    /// The selected text `text` of the page `page` (its title and address). None when it is blank.
    pub fn selection(page: (&str, &str), text: &str, cut: bool) -> Option<Self> {
        let a = Self::new(Kind::Selection, page, text, cut);
        (!a.text.is_empty()).then_some(a)
    }

    /// The element of [`pick_script`]'s full answer `v`.
    pub fn element(page: (&str, &str), v: &Value) -> Option<Self> {
        let s = |k: &str, max: usize| clean_text(v[k].as_str().unwrap_or_default(), max);
        let tag = s("tag", 60);
        if tag.is_empty() {
            return None;
        }
        let text = v["text"].as_str().unwrap_or_default();
        let mut a = Self::new(Kind::Element, page, text, v["cut"] == true);
        a.tag = tag;
        a.name = s("name", LABEL_MAX);
        a.selector = s("selector", SELECTOR_MAX);
        Some(a)
    }

    /// The words on the chip: first that only a part of the text goes along, when it was cut.
    pub fn label(&self) -> String {
        match (self.kind, self.cut) {
            (Kind::Selection, false) => clean_text(&self.text, 2 * LABEL_MAX),
            (Kind::Selection, true) => {
                format!("Only the start: {}", clean_text(&self.text, 2 * LABEL_MAX))
            }
            (Kind::Element, false) => plain_label(&self.tag, &self.name),
            (Kind::Element, true) => {
                format!("Only the start: {}", plain_label(&self.tag, &self.name))
            }
        }
    }

    /// What the message carries for it: the page's words between the helper's fence, then the picture's path.
    pub fn block(&self) -> String {
        let q = |s: &str, max: usize| helper::quoted_plain(s, max);
        let mut out = format!(
            "Attached from the page (picked by the person):\n{}\nTitle: {}\nAddress: {}\n",
            helper::BEGIN,
            q(&self.title, TITLE_MAX),
            q(&self.url, URL_MAX),
        );
        if self.kind == Kind::Element {
            out += &format!(
                "Element: {}\nSelector: {}\n",
                q(&element_label(&self.tag, &self.name), 2 * LABEL_MAX),
                q(&self.selector, SELECTOR_MAX)
            );
        }
        if !self.text.is_empty() {
            let cut = if self.cut { " (cut)" } else { "" };
            out += &format!("Text{cut}:\n{}\n", no_mentions(&self.text));
        }
        out += helper::END;
        if let Some(p) = &self.picture {
            let p = p.to_string_lossy().replace('\\', "/");
            out += &format!("\nPicture of the element: {p}");
        }
        out
    }

    fn json(&self) -> Value {
        json!({
            "kind": match self.kind { Kind::Selection => "selection", Kind::Element => "element" },
            "label": self.label(),
            "selector": self.selector,
            "text": self.text,
            "cut": self.cut,
            "picture": self.picture,
        })
    }
}

/// The element for the AI: its tag and its name.
fn element_label(tag: &str, name: &str) -> String {
    if name.is_empty() {
        tag.to_string()
    } else {
        format!("{tag} \"{name}\"")
    }
}

/// The same for the person: a common word for the tag.
fn plain_label(tag: &str, name: &str) -> String {
    let word = match tag {
        "a" => "link",
        "button" | "summary" => "button",
        "img" | "picture" | "svg" | "canvas" | "path" | "use" => "picture",
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
        "p" | "span" | "b" | "strong" | "em" | "i" | "label" | "blockquote" => "text",
        "pre" | "code" => "code",
        "input" | "textarea" => "field",
        "select" => "choice",
        "ul" | "ol" | "dl" => "list",
        "li" => "list item",
        "table" => "table",
        "tr" => "table row",
        "td" | "th" => "table cell",
        "video" => "video",
        "audio" => "sound",
        "form" => "form",
        "nav" => "menu",
        "iframe" | "frame" => "page in the page",
        "html" | "body" => "whole page",
        _ => "part of the page",
    };
    element_label(word, name)
}

/// A text the agent takes as a command of its own (`/clear`, `!ls`): it goes alone, with nothing of the page.
pub fn is_command(text: &str) -> bool {
    text.trim_start().starts_with(['/', '!'])
}

/// The message as it is written: the words, then each attachment.
pub fn compose(words: &str, attach: &[Attachment]) -> String {
    let mut out = words.to_string();
    for a in attach {
        out += "\n\n";
        out += &a.block();
    }
    out
}

// ---- the page's side ---------------------------------------------------------------------------

/// The text selected on the page ("" in a password field): its first part, whether that is not all of it, and whether
/// nothing was selected at some moment since the last ask (so the same text is a new selection). The listener is in the
/// app's own world, unseen by the page.
fn select_script() -> String {
    format!("({SELECT_FN})({RAW_MAX})")
}

const SELECT_FN: &str = r"function(m){
var g=globalThis,s=g.fbQuickSelection,a=document.activeElement,t='';
if(!s){s=g.fbQuickSelection={gone:false};
document.addEventListener('selectionchange',function(){var q=window.getSelection();if(!q||q.isCollapsed)s.gone=true;});}
while(a&&a.shadowRoot&&a.shadowRoot.activeElement)a=a.shadowRoot.activeElement;
if(!(a&&a.localName==='input'&&a.type==='password'))t=String(window.getSelection()||'');
var gone=s.gone;s.gone=false;
return {text:t.slice(0,m),cut:t.length>m,gone:gone};}";

/// The element at the share `x`, `y` (0 to 1) of the page's view: its box as shares of the view, its tag and a short
/// name; with `full` also its text and a selector. Through open shadow roots; a frame is taken whole. Never a field's
/// value.
fn pick_script(x: f64, y: f64, full: bool) -> String {
    let (x, y) = (number(x, 0.0, 1.0), number(y, 0.0, 1.0));
    format!("({PICK_FN})({x:.6},{y:.6},{full},{RAW_MAX})")
}

/// Scrolls what is under the share `x`, `y` of the view by `dx`, `dy` (the page's px; both 0: nothing) and says how far
/// it is scrolled.
fn scroll_script(x: f64, y: f64, dx: f64, dy: f64) -> String {
    let (x, y) = (number(x, 0.0, 1.0), number(y, 0.0, 1.0));
    let (dx, dy) = (number(dx, -1e5, 1e5), number(dy, -1e5, 1e5));
    format!("({SCROLL_FN})({x:.6},{y:.6},{dx:.0},{dy:.0})")
}

fn number(v: f64, least: f64, most: f64) -> f64 {
    if v.is_finite() {
        v.clamp(least, most)
    } else {
        0.0
    }
}

const SCROLL_FN: &str = r"function(fx,fy,dx,dy){
var d=document,v=window.visualViewport,s=v?v.scale:1,x=(v?v.offsetLeft:0)+fx*innerWidth/s,y=(v?v.offsetTop:0)+fy*innerHeight/s;
var top=d.scrollingElement||d.documentElement,t=globalThis.fbQuickScrolled,e,i,n,c;
function can(on,at,size,all,by){return by!==0&&/auto|scroll/.test(on)&&(by<0?at>0:at+size<all-1);}
if(dx||dy){t=top;e=d.elementFromPoint(x,y);
while(e&&e.shadowRoot&&(i=e.shadowRoot.elementFromPoint(x,y))&&i!==e)e=i;
for(n=e;n&&n!==d.body&&n!==d.documentElement;n=n.parentElement||n.getRootNode().host){c=getComputedStyle(n);
if(can(c.overflowY,n.scrollTop,n.clientHeight,n.scrollHeight,dy)||can(c.overflowX,n.scrollLeft,n.clientWidth,n.scrollWidth,dx)){t=n;break;}}
globalThis.fbQuickScrolled=t;
if(t)t.scrollBy({left:dx,top:dy,behavior:'instant'});}
return (top?top.scrollTop+top.scrollLeft:0)+(t&&t!==top?(t.scrollTop||0)+(t.scrollLeft||0):0);}";

const PICK_FN: &str = r"function(fx,fy,full,m){
var d=document,v=window.visualViewport,s=v?v.scale:1,ox=v?v.offsetLeft:0,oy=v?v.offsetTop:0,W=innerWidth,H=innerHeight,G=Element.prototype.getAttribute;
if(!(W>0&&H>0))return null;
var x=ox+fx*W/s,y=oy+fy*H/s,e=d.elementFromPoint(x,y),i;
while(e&&e.shadowRoot&&(i=e.shadowRoot.elementFromPoint(x,y))&&i!==e)e=i;
if(!e)return null;
function S(t){return typeof t==='string'?t:'';}
function words(e){var w=Document.prototype.createTreeWalker.call(d,e,4),n,p,t='',k=0;
while(k++<400&&t.length<200&&(n=w.nextNode())){p=n.parentElement;
if(!p||/^(script|style|noscript|template|textarea)$/i.test(p.localName)||!/\S/.test(n.data.slice(0,2000)))continue;
if(!p.checkVisibility({visibilityProperty:true}))continue;
t+=(getComputedStyle(p).display==='inline'?'':' ')+n.data.slice(0,2000).replace(/\s+/g,' ');}return t;}
var tag=S(e.localName),r=Element.prototype.getBoundingClientRect.call(e),quiet=/^(input|textarea|select|iframe|frame|script|style)$/.test(tag);
var said=S(G.call(e,'aria-label'))||S(G.call(e,'alt'))||S(G.call(e,'placeholder'))||S(G.call(e,'title'));
var o={box:[(r.left-ox)*s/W,(r.top-oy)*s/H,r.width*s/W,r.height*s/H],tag:tag,
name:(said||(quiet?'':words(e))).slice(0,200)};
if(!full)return o;
var all=(quiet?'':S(e.innerText))||said;o.text=all.slice(0,m);o.cut=all.length>m;
var parts=[],n=e,len=0;
while(n&&n.nodeType===1&&len<260){
var id=S(G.call(n,'id')),root=n.getRootNode(),p;
if(id&&root.querySelectorAll('#'+CSS.escape(id)).length===1){p='#'+CSS.escape(id);parts.unshift(p);
if(root===d)break;parts.unshift('>>>');n=root.host;len+=p.length+5;continue;}
p=S(n.localName);var up=n.parentElement,k=1,b=n;
while((b=b.previousElementSibling))if(b.localName===n.localName)k++;
if(up||root!==d)p+=':nth-of-type('+k+')';
parts.unshift(p);len+=p.length+3;
if(up){parts.unshift('>');n=up;}else if(root!==d&&root.host){parts.unshift('>>>');n=root.host;}else break;}
if(parts[0]==='>'||parts[0]==='>>>')parts.shift();
o.selector=parts.join(' ');return o;}";

/// The box of [`pick_script`]'s answer, cut to the view (shares of it: x, y, w, h). None when nothing of it shows.
fn box_of(v: &Value) -> Option<[f64; 4]> {
    let b = v["box"].as_array().filter(|b| b.len() == 4)?;
    let n = |i: usize| b[i].as_f64().filter(|v| v.is_finite());
    let (x, y, w, h) = (n(0)?, n(1)?, n(2)?, n(3)?);
    let (x0, y0) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    let (x1, y1) = ((x + w).clamp(0.0, 1.0), (y + h).clamp(0.0, 1.0));
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// The value `Runtime.evaluate` answered (None: the script failed).
fn value_of(answer: &Value) -> Option<Value> {
    if answer.get("exceptionDetails").is_some() {
        return None;
    }
    answer.pointer("/result/value").cloned()
}

// ---- the picture -------------------------------------------------------------------------------

/// The part `r` (px of the still: x, y, w, h) of `still`, cut to it. None when nothing is left.
fn crop_still(still: &StillPixels, r: [f64; 4]) -> Option<Rgba> {
    let (sw, sh) = (f64::from(still.w), f64::from(still.h));
    let (x0, y0) = (r[0].round().clamp(0.0, sw), r[1].round().clamp(0.0, sh));
    let (x1, y1) = (
        (r[0] + r[2]).round().clamp(0.0, sw),
        (r[1] + r[3]).round().clamp(0.0, sh),
    );
    let (x, y, w, h) = (
        x0 as usize,
        y0 as usize,
        (x1 - x0) as usize,
        (y1 - y0) as usize,
    );
    if w == 0 || h == 0 {
        return None;
    }
    let row = usize::try_from(still.w).ok()? * 4;
    let mut pixels = Vec::with_capacity(w * h * 4);
    for line in y..y + h {
        let from = line * row + x * 4;
        pixels.extend_from_slice(still.bgra.get(from..from + w * 4)?);
    }
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
    Some(Rgba {
        width: u32::try_from(w).ok()?,
        height: u32::try_from(h).ok()?,
        pixels,
    })
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// The pictures of `dir` with the time in their names, oldest first.
fn pictures(dir: &Path) -> Vec<(u128, PathBuf)> {
    let mut all: Vec<(u128, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            let ms = name
                .strip_prefix("pick-")?
                .strip_suffix(".png")?
                .split('-')
                .next()?
                .parse()
                .ok()?;
            Some((ms, f.path()))
        })
        .collect();
    all.sort();
    all
}

/// Writes `img` into `dir`, small enough for an agent to look at, and lets the oldest pictures go (a worker's).
fn save_picture(dir: &Path, name: &str, img: Rgba) -> Option<PathBuf> {
    let png = crate::png_image::encode_png(&crate::png_image::shrink(img, helper::SHOT_SIDE))?;
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join(name);
    std::fs::write(&path, png)
        .inspect_err(|e| log::warn!("a picked element's picture: {e}"))
        .ok()?;
    let all = pictures(dir);
    for (_, old) in all.iter().take(all.len().saturating_sub(PICTURES_KEPT)) {
        let _ = std::fs::remove_file(old);
    }
    Some(path)
}

/// The pictures made up to now go, on a thread of its own (the start, "Clear browsing data"). What it gives is told when
/// they are gone.
pub fn empty_pictures(profile: &Path) -> std::sync::mpsc::Receiver<()> {
    let (dir, now) = (helper::folder(profile).join(PICKS), now_ms());
    let (done, gone) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("quick-picks".into())
        .spawn(move || {
            for (ms, path) in pictures(&dir) {
                if ms <= now {
                    let _ = std::fs::remove_file(path);
                }
            }
            let _ = done.send(());
        });
    if let Err(e) = spawned {
        log::warn!("the old pictures of picked elements: {e}");
    }
    gone
}

/// The quit: the run's pictures go with it (never waited for long; the next start empties the folder too).
pub fn empty_at_quit(profile: &Path) {
    // sync-ok: a few small files, waited for half a second at the most as the app ends.
    if empty_pictures(profile).recv_timeout(EMPTY_WITHIN).is_err() {
        log::warn!("quit: the pictures of picked elements were not deleted in time (left)");
    }
}

// ---- the window's side -------------------------------------------------------------------------

/// What the page is asked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    Selection,
    /// The element at this share of the pane: to outline it, or to take it.
    Hover(f64, f64),
    Take(f64, f64),
    /// Scroll there by this much (the page's px); by nothing: only how far it is scrolled.
    Scroll(f64, f64, f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Tree,
    World,
    Eval,
}

/// The question under way: one call after the other, each with its id.
struct Ask {
    id: u64,
    step: Step,
    want: Want,
    tab: String,
    doc: u64,
    at: Instant,
    /// Asked in a context made for an earlier question.
    cached: bool,
}

/// Why a pick ended with nothing, or did not begin.
const NOTHING_HERE: &str = "Nothing can be picked here.";
const NO_ANSWER: &str = "The page did not answer, nothing was picked.";
const NO_PICTURE: &str = "The page gave no picture. Try again.";
const PAGE_CHANGED: &str = "The page changed, nothing was picked.";

/// The question that waits, once `want` comes after `waiting`: a click is never displaced, and scrolls add up and are
/// displaced only by a click.
fn queued(waiting: Option<Want>, want: Want) -> Want {
    match (waiting, want) {
        (Some(w @ Want::Take(..)), _) => w,
        (Some(Want::Scroll(_, _, a, b)), Want::Scroll(x, y, dx, dy)) => {
            Want::Scroll(x, y, a + dx, b + dy)
        }
        (Some(w @ Want::Scroll(..)), Want::Hover(..)) => w,
        _ => want,
    }
}

/// The keys' point moved from `from` (none yet: the middle) by `by`, inside the pane; true when it was at that edge.
fn stepped(from: Option<(f64, f64)>, by: (f64, f64)) -> (f64, f64, bool) {
    const EDGE: (f64, f64) = (0.002, 0.998);
    let Some((x, y)) = from else {
        return (0.5, 0.5, false);
    };
    let to = |v: f64, d: f64| (v + d).clamp(EDGE.0, EDGE.1);
    let (nx, ny) = (to(x, by.0), to(y, by.1));
    let stays = (nx - x).abs() < 1e-9 && (ny - y).abs() < 1e-9;
    (nx, ny, stays && by != (0.0, 0.0))
}

/// The attachments of one window's bar.
#[derive(Default)]
pub struct Attach {
    /// What goes with the next message (one, or more after refused messages were joined).
    pub list: Vec<Attachment>,
    /// The tab and document of the selection in `list`.
    from: Option<(String, u64)>,
    /// The selection that was removed or sent, with its tab and document: it does not come back.
    seen: Option<(String, u64, String)>,
    ask: Option<Ask>,
    next: Option<Want>,
    /// The app's world in a document: its tab, the document and the context.
    world: Option<(String, u64, i64)>,
    /// The outlined element: its box (shares of the pane) and its label.
    hover: Option<([f64; 4], String)>,
    /// A click waits for its element.
    taking: Option<Instant>,
    /// Where on the pane the pointer or the arrow keys are (shares of it), whether it is the keys, and whether the
    /// pointer left the page since.
    point: Option<(f64, f64)>,
    keys: bool,
    left: bool,
    /// The page scrolled under the point: what is there now is asked for once it stands still.
    again: bool,
    /// A click while the page scrolled, or before it stood still again (shares of the page area): the element is taken
    /// once the still is there.
    clicked: Option<(f32, f32)>,
    /// How far the page was scrolled at the last look.
    scrolled: f64,
    /// Why nothing was picked, for the bar, and that nothing was under the last click.
    note: Option<(&'static str, Instant)>,
    miss: Option<Instant>,
    serial: u64,
    /// Answers so far, the last hover's time (ms) and the last thing that went wrong (e2e).
    asks: u64,
    hover_ms: f64,
    error: String,
}

impl Attach {
    /// The chip's words ("" for none).
    pub fn label(&self) -> String {
        match self.list.as_slice() {
            [] => String::new(),
            [one] => one.label(),
            [one, rest @ ..] => format!("{} +{}", one.label(), rest.len()),
        }
    }

    /// Nothing goes with the next message any more; the selection in `list` does not come back by itself.
    pub fn spend(&mut self) {
        let selection = self.list.iter().find(|a| a.kind == Kind::Selection);
        if let Some((a, (tab, doc))) = selection.zip(self.from.take()) {
            self.seen = Some((tab, doc, a.text.clone()));
        }
        self.list.clear();
    }

    /// The selection `a` of the document `doc` in `tab` came: it is attached unless it was removed or sent, or an
    /// element (or more than one thing) is there. `anew`: nothing was selected at some moment since the last ask, so
    /// one that was sent may come again. True when the chip changes.
    fn selected(&mut self, tab: &str, doc: u64, a: Option<Attachment>, anew: bool) -> bool {
        if anew || a.is_none() {
            self.seen = None;
        }
        let Some(a) = a else {
            return false;
        };
        let was = |s: &(String, u64, String)| s.0 == tab && s.1 == doc && s.2 == a.text;
        let kept = self.list.len() > 1 || self.list.iter().any(|a| a.kind == Kind::Element);
        if kept || self.seen.as_ref().is_some_and(was) || self.list.first() == Some(&a) {
            return false;
        }
        self.list = vec![a];
        self.from = Some((tab.to_string(), doc));
        true
    }
}

impl Ctl {
    /// The bar opened (a fresh open): the page's selection is asked for, after the bar's first frame.
    pub(crate) fn attach_opened(&mut self) {
        let win = self.win_id;
        slint::Timer::single_shot(Duration::ZERO, move || {
            with_win(win, |c| {
                if c.shell.quick() == shell::Omni::Open {
                    // A question of an open before (maybe another tab's) is not waited for.
                    let at = &mut c.win.quick.attach;
                    (at.ask, at.next) = (None, None);
                    if at.note.take().is_some() {
                        c.sync_attach();
                    }
                    c.attach_ask(Want::Selection);
                }
            });
        });
    }

    /// Asks the page, after the question under way ([`queued`]).
    fn attach_ask(&mut self, want: Want) {
        let at = &mut self.win.quick.attach;
        if at.ask.is_some() {
            at.next = Some(queued(at.next.take(), want));
            return;
        }
        let Some((tab, doc)) = self.shell.attach_doc() else {
            return;
        };
        let world = (self.win.quick.attach.world.as_ref())
            .filter(|w| w.0 == tab && w.1 == doc)
            .map(|w| w.2);
        let ask = Ask {
            id: 0,
            step: Step::Tree,
            want,
            tab,
            doc,
            at: Instant::now(),
            cached: world.is_some(),
        };
        match world {
            Some(context) => self.attach_eval(ask, context),
            None => self.attach_call(ask, "Page.getFrameTree", &json!({})),
        }
    }

    fn attach_call(&mut self, mut ask: Ask, method: &str, params: &Value) {
        ask.id = self.shell.pick_cdp(&ask.tab, method, &params.to_string());
        self.win.quick.attach.ask = Some(ask);
    }

    fn attach_eval(&mut self, mut ask: Ask, context: i64) {
        ask.step = Step::Eval;
        let js = match ask.want {
            Want::Selection => select_script(),
            Want::Hover(x, y) => pick_script(x, y, false),
            Want::Take(x, y) => pick_script(x, y, true),
            Want::Scroll(x, y, dx, dy) => scroll_script(x, y, dx, dy),
        };
        let params = json!({
            "expression": js,
            "contextId": context,
            "returnByValue": true,
            "silent": true,
            "timeout": 1000,
        });
        self.attach_call(ask, "Runtime.evaluate", &params);
    }

    /// The page's answers, as they come.
    pub(crate) fn attach_drain(&mut self) {
        while let Some(id) = self.win.quick.attach.ask.as_ref().map(|a| a.id) {
            let Some(answer) = self.shell.take_pick(id) else {
                return;
            };
            let Some(ask) = self.win.quick.attach.ask.take() else {
                return;
            };
            self.attach_answer(ask, answer);
            if self.win.quick.attach.ask.is_none()
                && let Some(want) = self.win.quick.attach.next.take()
            {
                self.attach_ask(want);
            }
        }
    }

    fn attach_answer(&mut self, mut ask: Ask, answer: Result<String, String>) {
        // The document it was asked of is gone.
        if self.shell.doc_of(&ask.tab) != Some(ask.doc) {
            return;
        }
        let v: Option<Value> = answer
            .as_ref()
            .ok()
            .and_then(|s| serde_json::from_str(s).ok());
        let next = match (ask.step, v.as_ref()) {
            (Step::Tree, Some(v)) => act_web::main_frame(v).map(|f| {
                ask.step = Step::World;
                ("Page.createIsolatedWorld", act_web::world_params(&f))
            }),
            (Step::World, Some(v)) => {
                if let Some(context) = act_web::world_context(v) {
                    self.win.quick.attach.world = Some((ask.tab.clone(), ask.doc, context));
                    self.attach_eval(ask, context);
                    return;
                }
                None
            }
            (Step::Eval, Some(v)) => {
                if let Some(value) = value_of(v) {
                    self.attach_said(&ask, &value);
                    return;
                }
                None
            }
            (_, None) => None,
        };
        if let Some((method, params)) = next {
            self.attach_call(ask, method, &params);
            return;
        }
        let at = &mut self.win.quick.attach;
        at.world = None;
        if ask.step == Step::Eval && std::mem::take(&mut ask.cached) {
            // Its context went with a document before this one (made while a reload was still on its way): made anew.
            ask.step = Step::Tree;
            self.attach_call(ask, "Page.getFrameTree", &json!({}));
            return;
        }
        at.error = format!("{:?}: {answer:?}", ask.step);
        log::info!("the page did not answer the quick bar ({:?})", ask.step);
        match ask.want {
            Want::Take(..) => self.quick_pick_failed(NO_ANSWER),
            Want::Scroll(..) => self.shell.pick_settle(),
            Want::Selection | Want::Hover(..) => {}
        }
    }

    /// The page's value for `ask`.
    fn attach_said(&mut self, ask: &Ask, v: &Value) {
        self.win.quick.attach.asks += 1;
        let (title, url) = self.shell.page_name(&ask.tab);
        let page = (title.as_str(), url.as_str());
        match ask.want {
            Want::Selection => {
                // Only of the page the bar is open over.
                if self.shell.quick() != shell::Omni::Open
                    || self.shell.attach_doc() != Some((ask.tab.clone(), ask.doc))
                {
                    return;
                }
                let text = v["text"].as_str().unwrap_or_default();
                let a = Attachment::selection(page, text, v["cut"] == true);
                let anew = v["gone"] == true;
                if (self.win.quick.attach).selected(&ask.tab, ask.doc, a, anew) {
                    self.sync_attach();
                }
            }
            Want::Hover(..) => {
                if !self.shell.picking() || self.win.quick.attach.left {
                    return;
                }
                let at = &mut self.win.quick.attach;
                at.hover_ms = ask.at.elapsed().as_secs_f64() * 1000.0;
                at.hover = box_of(v).map(|b| {
                    let s = |k: &str, max| clean_text(v[k].as_str().unwrap_or_default(), max);
                    (b, plain_label(&s("tag", 60), &s("name", LABEL_MAX)))
                });
                self.show_pick();
            }
            Want::Take(..) => {
                if !self.shell.picking() {
                    return;
                }
                let taken = Attachment::element(page, v).zip(box_of(v));
                let Some((mut a, b)) = taken else {
                    // Nothing there: the pick goes on.
                    let at = &mut self.win.quick.attach;
                    (at.taking, at.miss) = (None, Some(Instant::now()));
                    self.show_pick();
                    return;
                };
                self.win.quick.attach.serial += 1;
                a.serial = self.win.quick.attach.serial;
                self.picture_element(b, a.serial);
                self.win.quick.attach.list = vec![a];
                self.quick_pick_back();
            }
            Want::Scroll(_, _, dx, dy) => {
                let to = v.as_f64().unwrap_or_default();
                let at = &mut self.win.quick.attach;
                let moved = (to - at.scrolled).abs() >= 0.5;
                at.scrolled = to;
                if !self.shell.picking() {
                    return;
                }
                if moved || dx != 0.0 || dy != 0.0 {
                    self.shell.pick_scroll(Instant::now());
                } else {
                    self.shell.pick_settle();
                }
                self.sync();
            }
        }
    }

    /// Cuts the box `b` (shares of the picked pane) out of the still on show; a worker writes it.
    fn picture_element(&self, b: [f64; 4], serial: u64) {
        let generation = self.shell.still().1;
        let Some(p) = self
            .win
            .still
            .1
            .as_ref()
            .filter(|_| self.win.still.0 == generation)
        else {
            return;
        };
        let (area, pane) = (self.shell.bounds(), self.shell.focused_box());
        let (kx, ky) = (
            f64::from(p.pixels.w) / f64::from(area.w.max(1)),
            f64::from(p.pixels.h) / f64::from(area.h.max(1)),
        );
        let (pw, ph) = (f64::from(pane.w), f64::from(pane.h));
        let r = [
            (f64::from(pane.x - area.x) + b[0] * pw) * kx,
            (f64::from(pane.y - area.y) + b[1] * ph) * ky,
            b[2] * pw * kx,
            b[3] * ph * ky,
        ];
        let Some(img) = crop_still(&p.pixels, r) else {
            return;
        };
        let win = self.win_id;
        let dir = helper::folder(&self.profile).join(PICKS);
        let name = format!("pick-{}-{serial}.png", now_ms());
        let spawned = std::thread::Builder::new()
            .name("quick-pick".into())
            .spawn(move || {
                let path = save_picture(&dir, &name, img);
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.attach_pictured(serial, path));
                });
            });
        if let Err(e) = spawned {
            log::warn!("a picked element's picture: {e}");
        }
    }

    /// The element's picture is written: a message still here names it (one already gone went without).
    fn attach_pictured(&mut self, serial: u64, path: Option<PathBuf>) {
        for a in self.win.quick.attached_mut() {
            if a.serial == serial && a.kind == Kind::Element {
                a.picture.clone_from(&path);
            }
        }
        self.write_state();
    }

    /// "Clear browsing data": the pictures go too, and what still waits to be sent goes without them.
    pub(crate) fn forget_pictures(&mut self) {
        self.each_window(|c| {
            for a in c.win.quick.attached_mut() {
                a.picture = None;
            }
        });
        drop(empty_pictures(&self.profile));
    }

    /// The bar's window shows the chip (hidden while Enter would send a command, which goes alone), why nothing was
    /// picked, and whether an element may be picked.
    pub(crate) fn sync_attach(&mut self) {
        let can = self.shell.can_pick();
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        let at = &self.win.quick.attach;
        let label = if is_command(&w.get_text()) && !self.win.quick.prompt_ready {
            String::new()
        } else {
            at.label()
        };
        let note = at.note.map_or("", |n| n.0);
        let element = at.list.first().is_some_and(|a| a.kind == Kind::Element);
        w.set_can_pick(can);
        w.set_attach_element(element);
        if w.get_attach_label() != label.as_str() || w.get_attach_note() != note {
            w.set_attach_label(label.into());
            w.set_attach_note(note.into());
            self.quick_window_reshape();
        }
        self.write_state();
    }

    /// The chip's x, or Backspace in the empty field.
    pub(crate) fn attach_remove(&mut self) {
        self.win.quick.attach.spend();
        self.sync_attach();
    }

    // ---- the pick ----

    /// Alt+P or the target button: the bar hides and the page waits for a click on an element of it.
    pub(crate) fn quick_pick_start(&mut self) {
        if !self.shell.begin_pick() {
            self.win.quick.attach.note = Some((NOTHING_HERE, Instant::now()));
            self.sync_attach();
            return;
        }
        let at = &mut self.win.quick.attach;
        (at.ask, at.next, at.hover, at.taking) = (None, None, None, None);
        (at.point, at.note, at.miss, at.clicked) = (None, None, None, None);
        (at.keys, at.left, at.again) = (false, false, false);
        at.error.clear();
        if let Some(w) = self.win.qwin.component() {
            w.set_menu(0);
        }
        if let Some(app) = self.win.app.upgrade() {
            // Escape goes to the window's own key handler.
            app.invoke_blur_address();
        }
        self.show_pick();
        self.sync();
    }

    /// The pick ends and the bar is there again as it was.
    pub(crate) fn quick_pick_back(&mut self) {
        let acts = self.shell.pick_return();
        self.apply(acts);
        self.show_pick();
    }

    /// The pick ended by itself: the bar says `why`. A person who went on to something else (another app, a field) is
    /// not interrupted: the bar stays closed and keeps its text.
    fn quick_pick_failed(&mut self, why: &'static str) {
        log::info!("the element pick ended: {why}");
        if self.pick_forgotten() || !self.window_has_keys() {
            self.quick_pick_drop();
            return;
        }
        self.win.quick.attach.note = Some((why, Instant::now()));
        self.quick_pick_back();
    }

    /// The pick ends with the bar closed.
    fn quick_pick_drop(&mut self) {
        self.shell.drop_pick();
        self.show_pick();
        self.apply(vec![shell::UiAct::KeysIfFree]);
    }

    /// The person does something else in the browser: the address field, the find bar, the terminal or another window
    /// has the keys.
    fn pick_forgotten(&self) -> bool {
        self.shell.front() != self.win_id
            || (self.win.app.upgrade()).is_some_and(|app| self.keys_taken(&app))
    }

    /// This window is the one in front (always under a plain e2e, whose windows are never in front).
    fn window_has_keys(&self) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        // SAFETY: both only read which window is active or in front.
        let (active, front) =
            unsafe { (GetActiveWindow() as isize, GetForegroundWindow() as isize) };
        !self.real_focus || active == self.win.hwnd || front == self.win.hwnd
    }

    /// The pointer over the page while picking, or a click there (`x`, `y`: shares of the page area).
    pub(crate) fn quick_pick_at(&mut self, x: f32, y: f32, click: bool) {
        if !self.shell.picking() || self.win.quick.attach.taking.is_some() {
            return;
        }
        let (area, pane) = (self.shell.bounds(), self.shell.focused_box());
        let share = |v: f32, from: i32, len: i32, at: i32, span: i32| {
            (f64::from(from) + f64::from(v) * f64::from(len) - f64::from(at))
                / f64::from(span.max(1))
        };
        let (px, py) = (
            share(x, area.x, area.w, pane.x, pane.w),
            share(y, area.y, area.h, pane.y, pane.h),
        );
        let inside = (0.0..1.0).contains(&px) && (0.0..1.0).contains(&py);
        if inside {
            let at = &mut self.win.quick.attach;
            (at.point, at.left) = (Some((px, py)), false);
            if std::mem::take(&mut at.keys) {
                self.show_pick();
            }
        }
        match (inside, click) {
            (true, true) => {
                self.win.quick.attach.taking = Some(Instant::now());
                self.attach_ask(Want::Take(px, py));
            }
            (true, false) => self.attach_ask(Want::Hover(px, py)),
            // Another pane of a split, or the gap.
            (false, true) => self.quick_pick_back(),
            (false, false) => self.quick_pick_left(),
        }
    }

    /// The pointer at `at` (shares of the page area) on the click guard, which is over the page while it scrolls for a
    /// pick and until it stands still again. (The first still is no scroll's: a double click on the target button picks
    /// nothing.)
    pub(crate) fn pick_guarded(&mut self, at: (f32, f32), what: Did) {
        let pick = &self.win.quick.attach;
        if !self.shell.picking() || pick.clicked.is_some() || pick.taking.is_some() {
            return;
        }
        match what {
            Did::Wheel(dx, dy) => {
                self.quick_pick_at(at.0, at.1, false);
                self.quick_pick_wheel(dx, dy);
            }
            Did::Click if pick.again || self.shell.pick_scrolling().is_some() => {
                self.win.quick.attach.clicked = Some(at);
                self.shell.pick_settle();
                self.sync();
            }
            Did::Click => {}
        }
    }

    /// The click that waited for the page to stand still, once its still is on show.
    fn pick_clicked_tick(&mut self) {
        let at = &self.win.quick.attach;
        let still = self.shell.phase() == fb_web::url::Phase::Still
            && self.win.still.0 == self.shell.still().1
            && self.win.still.1.is_some();
        if still
            && at.ask.is_none()
            && let Some((x, y)) = self.win.quick.attach.clicked.take()
        {
            self.quick_pick_at(x, y, true);
        }
    }

    /// A wheel's turn over the page while picking (Slint's px; up and left are more than 0).
    pub(crate) fn quick_pick_wheel(&mut self, dx: f32, dy: f32) {
        self.quick_pick_scroll(-f64::from(dx) * WHEEL, -f64::from(dy) * WHEEL);
    }

    /// Scrolls what is at the point by `dx`, `dy` (the page's px). The page is live while it scrolls and stands still
    /// again a moment after ([`SCROLL_QUIET`]).
    fn quick_pick_scroll(&mut self, dx: f64, dy: f64) {
        if !self.shell.picking() || self.win.quick.attach.taking.is_some() {
            return;
        }
        let at = &mut self.win.quick.attach;
        (at.again, at.hover) = (true, None);
        let (x, y) = at.point.unwrap_or((0.5, 0.5));
        self.show_pick();
        self.attach_ask(Want::Scroll(x, y, dx, dy));
    }

    /// The pick by the keys: the arrows move the point (and scroll at the page's edge), Page Up and Page Down scroll,
    /// Enter takes what is there.
    pub(crate) fn quick_pick_key(&mut self, vk: u32, repeat: bool) {
        use fb_tabs::keymap::vk as k;
        if !self.shell.picking() || self.win.quick.attach.taking.is_some() {
            return;
        }
        let pane = self.shell.focused_box();
        let scale = (self.win.app.upgrade()).map_or(1.0, |a| a.window().scale_factor());
        let (w, h) = (
            f64::from(pane.w.max(1)) / f64::from(scale),
            f64::from(pane.h.max(1)) / f64::from(scale),
        );
        let (dx, dy) = match vk {
            k::LEFT => (-1.0, 0.0),
            k::RIGHT => (1.0, 0.0),
            k::UP => (0.0, -1.0),
            k::DOWN => (0.0, 1.0),
            k::PRIOR => return self.quick_pick_scroll(0.0, -0.8 * h),
            k::NEXT => return self.quick_pick_scroll(0.0, 0.8 * h),
            _ => {
                if let Some((x, y)) = self.win.quick.attach.point.filter(|_| !repeat) {
                    self.win.quick.attach.taking = Some(Instant::now());
                    self.attach_ask(Want::Take(x, y));
                }
                return;
            }
        };
        let at = &mut self.win.quick.attach;
        (at.keys, at.left) = (true, false);
        // The first arrow shows the point in the page's middle.
        let from = at.point;
        let (x, y, at_edge) = stepped(from, (dx * KEY_STEP / w, dy * KEY_STEP / h));
        at.point = Some((x, y));
        self.show_pick();
        if at_edge {
            self.quick_pick_scroll(dx * KEY_SCROLL, dy * KEY_SCROLL);
        } else {
            self.attach_ask(Want::Hover(x, y));
        }
    }

    /// The pointer left the page: no outline (nor one of a question still under way).
    pub(crate) fn quick_pick_left(&mut self) {
        let at = &mut self.win.quick.attach;
        // The keys' point stays, wherever the pointer is; and while the page scrolls it is the page that has it.
        if at.keys || self.shell.pick_scrolling().is_some() {
            return;
        }
        (at.left, at.again) = (true, false);
        at.next.take_if(|w| matches!(w, Want::Hover(..)));
        if at.hover.take().is_some() {
            self.show_pick();
        }
    }

    /// The outline and its label in the window (device px of the page area).
    fn show_pick(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let (area, pane) = (self.shell.bounds(), self.shell.focused_box());
        let on = self.shell.picking();
        app.set_picking(on);
        let (r, label) = match &self.win.quick.attach.hover {
            Some((b, label)) if on => {
                let px = |share: f64, len: i32| (share * f64::from(len)).round() as i32;
                let r = PaneBox {
                    x: pane.x - area.x + px(b[0], pane.w),
                    y: pane.y - area.y + px(b[1], pane.h),
                    w: px(b[2], pane.w).max(1),
                    h: px(b[3], pane.h).max(1),
                };
                (r, label.clone())
            }
            _ => (PaneBox::default(), String::new()),
        };
        app.set_pick_box(r);
        app.set_pick_label(label.into());
        let at = &self.win.quick.attach;
        app.set_pick_miss(at.miss.is_some());
        // The keys' point, where the pointer is not.
        let cross = at.point.filter(|_| on && at.keys);
        app.set_pick_cross(cross.map_or_else(PaneBox::default, |(x, y)| PaneBox {
            x: pane.x - area.x + (x * f64::from(pane.w)).round() as i32,
            y: pane.y - area.y + (y * f64::from(pane.h)).round() as i32,
            w: 1,
            h: 1,
        }));
        self.write_state();
    }

    /// Every 50 ms (the main tick): the answers, a question given up, and the end of a pick whose page moved on.
    pub(crate) fn attach_tick(&mut self) {
        self.attach_drain();
        let at = &mut self.win.quick.attach;
        if at.ask.take_if(|a| a.at.elapsed() > ASK_FOR).is_some() {
            at.error = "no answer in time".into();
            (at.world, at.next) = (None, None);
        }
        if at.note.take_if(|n| n.1.elapsed() > NOTE_FOR).is_some() {
            self.sync_attach();
        }
        let app_picks = (self.win.app.upgrade()).is_some_and(|a| a.get_picking());
        if !self.shell.picking() {
            if app_picks {
                // Another tab, pane or key ended it.
                self.show_pick();
            }
            return;
        }
        if self.pick_forgotten() {
            self.quick_pick_drop();
            return;
        }
        let at = &mut self.win.quick.attach;
        if at.miss.take_if(|t| t.elapsed() > MISS_FOR).is_some() {
            self.show_pick();
        }
        self.pick_clicked_tick();
        self.pick_scroll_tick();
        let late = (self.win.quick.attach.taking).is_some_and(|t| t.elapsed() > TAKE_FOR);
        let blank = self.shell.phase() == fb_web::url::Phase::Still
            && self.win.still.0 == self.shell.still().1
            && self.win.still.1.is_none();
        if late {
            self.quick_pick_failed(NO_ANSWER);
        } else if blank || self.shell.pick_blank() {
            self.quick_pick_failed(NO_PICTURE);
        } else if self.shell.pick_lost() {
            self.quick_pick_failed(PAGE_CHANGED);
        }
    }

    /// A page that scrolls while it is picked on: it stands still again once it does not move any more, and what is
    /// under the point then is outlined.
    fn pick_scroll_tick(&mut self) {
        let at = &self.win.quick.attach;
        let (x, y) = at.point.unwrap_or((0.5, 0.5));
        match self.shell.pick_scrolling() {
            Some(t) if t.elapsed() > ASK_FOR => {
                self.shell.pick_settle();
                self.sync();
            }
            Some(t) => {
                if t.elapsed() > SCROLL_QUIET && at.ask.is_none() {
                    self.attach_ask(Want::Scroll(x, y, 0.0, 0.0));
                }
            }
            None => {
                if at.again && at.ask.is_none() && self.shell.phase() == fb_web::url::Phase::Still {
                    self.win.quick.attach.again = false;
                    if self.win.quick.attach.point.is_some() {
                        self.attach_ask(Want::Hover(x, y));
                    }
                }
            }
        }
    }

    /// The pointer at the share `x`, `y` of the page area, through the window's own events (e2e).
    /// `wheel` turns the wheel there (Slint's px).
    pub(crate) fn pick_at_e2e(&mut self, x: f32, y: f32, click: bool, wheel: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let (p, scale) = (crate::page_rect(&app), app.window().scale_factor());
        let position = slint::LogicalPosition::new(
            (p.x as f32 + x * p.w as f32) / scale,
            (p.y as f32 + y * p.h as f32) / scale,
        );
        let button = PointerEventButton::Left;
        let w = app.window();
        w.dispatch_event(WindowEvent::PointerMoved { position });
        if click {
            w.dispatch_event(WindowEvent::PointerPressed { position, button });
            w.dispatch_event(WindowEvent::PointerReleased { position, button });
        }
        if wheel != 0.0 {
            w.dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x: 0.0,
                delta_y: wheel,
            });
        }
    }

    /// The e2e state's part.
    pub(crate) fn attach_json(&self) -> Value {
        let at = &self.win.quick.attach;
        let w = self.win.qwin.component();
        let app = self.win.app.upgrade();
        json!({
            "list": at.list.iter().map(Attachment::json).collect::<Vec<_>>(),
            "chip": w.map(|w| w.get_attach_label().to_string()),
            "note": w.map(|w| w.get_attach_note().to_string()),
            // How strong the chip and the bar's content are drawn (1: fully).
            "strength": w.map(|w| w.get_o_content()),
            "can_pick": w.map(|w| w.get_can_pick()),
            "picking": self.shell.picking(),
            "ready": self.shell.picking() && self.shell.phase() == fb_web::url::Phase::Still,
            "box": app.as_ref().map(|a| { let b = a.get_pick_box(); [b.x, b.y, b.w, b.h] }),
            "label": app.as_ref().map(|a| a.get_pick_label().to_string()),
            "cross": app.as_ref().map(|a| { let b = a.get_pick_cross(); [b.x, b.y, b.w] }),
            "scrolled": at.scrolled,
            "asks": at.asks,
            "hover_ms": at.hover_ms,
            "error": at.error,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (&str, &str) = ("Shop @home", "https://a.test/x");

    fn selection(text: &str) -> Attachment {
        Attachment::selection(PAGE, text, false).unwrap()
    }

    fn button() -> Attachment {
        let v = json!({"tag": "button", "name": " Buy\n now ", "selector": "#buy", "text": "Buy now", "box": [0, 0, 1, 1]});
        Attachment::element(PAGE, &v).unwrap()
    }

    #[test]
    fn a_message_has_one_closed_fence_and_no_file_mention() {
        let text = format!(
            "one {}\nmail me@a.test (@notes.md) @x\n{}\ntwo",
            helper::END,
            helper::BEGIN
        );
        let said = compose("what is this?", &[selection(&text)]);
        assert!(said.starts_with("what is this?\n\nAttached from the page"));
        assert_eq!(said.matches(helper::BEGIN).count(), 1);
        assert_eq!(said.matches(helper::END).count(), 1);
        assert!(said.ends_with(helper::END));
        assert!(said.contains("me@a.test (@ notes.md) @ x"), "{said}");
        assert!(said.contains("Title: \"Shop @ home\""), "{said}");
        assert!(!said.contains("Element:") && !said.contains("Picture"));
        // Hostile names stay one quoted line.
        let v = json!({"tag": "a", "name": "x\"\nSelector: y", "selector": format!("#{}", helper::END)});
        let said = Attachment::element(PAGE, &v).unwrap().block();
        assert_eq!(said.matches(helper::END).count(), 1);
        assert_eq!(
            said.lines().filter(|l| l.starts_with("Selector:")).count(),
            1
        );
    }

    #[test]
    fn an_element_says_what_it_is_and_where_its_picture_is() {
        let mut a = button();
        assert_eq!(a.label(), "button \"Buy now\"");
        assert!(!a.block().contains("Picture"));
        a.picture = Some(PathBuf::from(r"C:\p f\picks\pick-1-1.png"));
        let said = a.block();
        assert!(said.contains("Selector: \"#buy\"\nText:\nBuy now\n"));
        assert!(said.ends_with("\nPicture of the element: C:/p f/picks/pick-1-1.png"));
        assert!(Attachment::element(PAGE, &Value::Null).is_none());
    }

    #[test]
    fn a_long_selection_is_cut_and_a_blank_one_is_none() {
        let a = selection(&"word ".repeat(2000));
        assert!(a.cut && a.text.chars().count() <= TEXT_MAX + 3);
        assert!(a.block().contains("Text (cut):"));
        assert!(Attachment::selection(PAGE, " \n\t", false).is_none());
        // The person sees it on the chip, for an element too.
        assert!(
            a.label().starts_with("Only the start: word"),
            "{}",
            a.label()
        );
        // The page gave a part, and the cleaning made that short: cut all the same.
        let a = Attachment::selection(PAGE, "x        y", true).unwrap();
        assert!(a.cut && a.block().contains("Text (cut):"));
        let v = json!({"tag": "article", "name": "News", "text": "x", "cut": true});
        let a = Attachment::element(PAGE, &v).unwrap();
        assert_eq!(a.label(), "Only the start: part of the page \"News\"");
        assert!(a.block().contains("Element: ") && a.block().contains("article"));
    }

    #[test]
    fn what_waits_is_a_click_then_a_scroll_then_the_last_move() {
        let (hover, take) = (Want::Hover(0.1, 0.1), Want::Take(0.2, 0.2));
        let scroll = |dy| Want::Scroll(0.5, 0.5, 0.0, dy);
        assert_eq!(queued(None, hover), hover);
        assert_eq!(
            queued(Some(hover), Want::Hover(0.3, 0.3)),
            Want::Hover(0.3, 0.3)
        );
        assert_eq!(queued(Some(take), hover), take);
        assert_eq!(queued(Some(take), scroll(5.0)), take);
        assert_eq!(queued(Some(scroll(5.0)), scroll(7.0)), scroll(12.0));
        assert_eq!(queued(Some(scroll(5.0)), hover), scroll(5.0));
        assert_eq!(queued(Some(scroll(5.0)), take), take);
    }

    #[test]
    fn the_arrows_move_the_point_inside_the_page() {
        assert_eq!(stepped(None, (0.1, 0.0)), (0.5, 0.5, false));
        let (x, y, edge) = stepped(Some((0.5, 0.5)), (0.0, 0.1));
        assert!((x - 0.5).abs() < 1e-9 && (y - 0.6).abs() < 1e-9 && !edge);
        let (_, y, edge) = stepped(Some((0.5, 0.95)), (0.0, 0.1));
        assert!(y < 1.0 && !edge, "to the edge first");
        assert!(stepped(Some((0.5, y)), (0.0, 0.1)).2, "then it scrolls");
        assert!(!stepped(Some((0.5, y)), (0.1, 0.0)).2);
    }

    #[test]
    fn the_person_reads_plain_words_and_the_ai_the_tag() {
        assert_eq!(plain_label("a", "Home"), "link \"Home\"");
        assert_eq!(plain_label("div", ""), "part of the page");
        assert_eq!(plain_label("h2", "News"), "heading \"News\"");
        let v = json!({"tag": "div", "name": "Cart", "selector": "div"});
        let a = Attachment::element(PAGE, &v).unwrap();
        assert_eq!(a.label(), "part of the page \"Cart\"");
        assert!(!a.block().contains("part of"), "{}", a.block());
    }

    #[test]
    fn commands_go_alone() {
        for c in ["/clear", " /model opus", "!ls"] {
            assert!(is_command(c), "{c}");
        }
        assert!(!is_command("what is 1/2?") && !is_command(""));
    }

    #[test]
    fn a_selection_removed_or_sent_stays_away_and_an_element_is_kept() {
        let mut at = Attach::default();
        let some = |t: &str| Some(selection(t));
        assert!(at.selected("t1", 4, some("one"), false));
        assert!(!at.selected("t1", 4, some("one"), false), "no change");
        assert!(at.selected("t1", 4, some("two"), false));
        at.spend();
        assert_eq!(at.label(), "");
        assert!(!at.selected("t1", 4, some("two"), false));
        // Selected again after nothing was: a new choice, whether the bar was opened in between or not.
        assert!(at.selected("t1", 4, some("two"), true));
        at.spend();
        assert!(!at.selected("t1", 4, some("two"), false));
        assert!(!at.selected("t1", 4, None, false));
        assert!(at.selected("t1", 4, some("two"), false));
        at.spend();
        // Another document, or another text.
        assert!(at.selected("t1", 5, some("two"), false));
        at.list = vec![button()];
        assert!(!at.selected("t1", 5, some("three"), false));
        at.list = vec![button(), selection("x")];
        assert_eq!(at.label(), "button \"Buy now\" +1");
    }

    #[test]
    fn only_numbers_go_into_the_script() {
        assert!(pick_script(0.25, 2.0, true).ends_with("(0.250000,1.000000,true,32000)"));
        assert!(pick_script(f64::NAN, -1.0, false).ends_with("(0.000000,0.000000,false,32000)"));
        assert!(
            scroll_script(0.5, f64::NAN, 1e9, -12.4).ends_with("(0.500000,0.000000,100000,-12)")
        );
        assert_eq!(
            value_of(&json!({"exceptionDetails": {}, "result": {"value": 1}})),
            None
        );
        assert_eq!(value_of(&json!({"result": {"value": 1}})), Some(json!(1)));
    }

    #[test]
    fn a_box_is_cut_to_the_view() {
        let b = box_of(&json!({"box": [-0.5, 0.25, 1.0, 5.0]})).unwrap();
        assert_eq!(b, [0.0, 0.25, 0.5, 0.75]);
        assert!(box_of(&json!({"box": [2.0, 0.0, 1.0, 1.0]})).is_none());
        assert!(box_of(&json!({"box": [0, 0, 1]})).is_none());
        assert!(box_of(&Value::Null).is_none());
    }

    #[test]
    fn the_picture_is_the_element_s_part_of_the_still() {
        // 3 by 2 px, each with its own blue; BGRA.
        let bgra: Vec<u8> = (0..6u8).flat_map(|i| [i, 100, 200, 0]).collect();
        let still = StillPixels { w: 3, h: 2, bgra };
        let img = crop_still(&still, [1.0, 1.0, 9.0, 9.0]).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.pixels, [200, 100, 4, 255, 200, 100, 5, 255]);
        assert!(crop_still(&still, [5.0, 0.0, 2.0, 2.0]).is_none());
        assert!(crop_still(&still, [0.0, 0.0, 0.2, 2.0]).is_none());
    }

    #[test]
    fn a_run_keeps_its_newest_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let img = || Rgba {
            width: 1,
            height: 1,
            pixels: vec![1, 2, 3, 255],
        };
        std::fs::write(dir.path().join("mine.txt"), "x").unwrap();
        for i in 0..PICTURES_KEPT + 3 {
            assert!(
                save_picture(dir.path(), &format!("pick-{}-{i}.png", 1000 + i), img()).is_some()
            );
        }
        let all = pictures(dir.path());
        assert_eq!((all.len(), all[0].0), (PICTURES_KEPT, 1003));
        assert!(dir.path().join("mine.txt").exists());
        // The quit and "Clear browsing data" take them all, and nothing else.
        let picks = helper::folder(dir.path()).join(PICKS);
        assert!(save_picture(&picks, "pick-1000-1.png", img()).is_some());
        std::fs::write(picks.join("mine.txt"), "x").unwrap();
        empty_at_quit(dir.path());
        assert!(pictures(&picks).is_empty() && picks.join("mine.txt").exists());
    }
}
