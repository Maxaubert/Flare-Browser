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
use crate::helper::{self, clean_lines_cut, clean_text, quoted};
use crate::png_image::Rgba;
use crate::shell;
use crate::still_cover::StillPixels;
use crate::{Ctl, PaneBox, with_win};

/// The most text of the page one attachment carries (characters).
pub const TEXT_MAX: usize = 4_000;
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
    fn new(kind: Kind, (title, url): (&str, &str), text: &str) -> Self {
        let (text, cut) = clean_lines_cut(text, TEXT_MAX);
        Self {
            kind,
            title: title.to_string(),
            url: url.to_string(),
            tag: String::new(),
            name: String::new(),
            selector: String::new(),
            text,
            cut,
            picture: None,
            serial: 0,
        }
    }

    /// The selected text `text` of the page `page` (its title and address). None when it is blank.
    pub fn selection(page: (&str, &str), text: &str) -> Option<Self> {
        let a = Self::new(Kind::Selection, page, text);
        (!a.text.is_empty()).then_some(a)
    }

    /// The element of [`pick_script`]'s full answer `v`.
    pub fn element(page: (&str, &str), v: &Value) -> Option<Self> {
        let s = |k: &str, max: usize| clean_text(v[k].as_str().unwrap_or_default(), max);
        let tag = s("tag", 60);
        if tag.is_empty() {
            return None;
        }
        let mut a = Self::new(Kind::Element, page, v["text"].as_str().unwrap_or_default());
        a.tag = tag;
        a.name = s("name", LABEL_MAX);
        a.selector = s("selector", SELECTOR_MAX);
        Some(a)
    }

    /// The words on the chip.
    pub fn label(&self) -> String {
        match self.kind {
            Kind::Selection => clean_text(&self.text, 2 * LABEL_MAX),
            Kind::Element => element_label(&self.tag, &self.name),
        }
    }

    /// What the message carries for it: the page's words between the helper's fence, then the picture's path.
    pub fn block(&self) -> String {
        let q = |s: &str, max: usize| no_mentions(&quoted(s, max));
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

fn element_label(tag: &str, name: &str) -> String {
    if name.is_empty() {
        tag.to_string()
    } else {
        format!("{tag} \"{name}\"")
    }
}

/// A blank after each `@` that begins a word: in an agent's input `@name` stands for a file.
fn no_mentions(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut before = ' ';
    for c in s.chars() {
        out.push(c);
        if c == '@' && !before.is_alphanumeric() {
            out.push(' ');
        }
        before = c;
    }
    out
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

/// The text selected on the page ("" in a password field), cut to one character more than is kept.
fn select_script() -> String {
    format!(
        "(function(m){{var a=document.activeElement;\
         while(a&&a.shadowRoot&&a.shadowRoot.activeElement)a=a.shadowRoot.activeElement;\
         if(a&&a.localName==='input'&&a.type==='password')return '';\
         return String(window.getSelection()||'').slice(0,m);}})({})",
        TEXT_MAX * 2
    )
}

/// The element at the share `x`, `y` (0 to 1) of the page's view: its box as shares of the view, its tag and a short
/// name; with `full` also its text and a selector. Through open shadow roots; a frame is taken whole. Never a field's
/// value.
fn pick_script(x: f64, y: f64, full: bool) -> String {
    let n = |v: f64| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    format!("({PICK_FN})({:.6},{:.6},{full})", n(x), n(y))
}

const PICK_FN: &str = r"function(fx,fy,full){
var d=document,v=window.visualViewport,s=v?v.scale:1,ox=v?v.offsetLeft:0,oy=v?v.offsetTop:0,W=innerWidth,H=innerHeight,G=Element.prototype.getAttribute;
if(!(W>0&&H>0))return null;
var x=ox+fx*W/s,y=oy+fy*H/s,e=d.elementFromPoint(x,y),i;
while(e&&e.shadowRoot&&(i=e.shadowRoot.elementFromPoint(x,y))&&i!==e)e=i;
if(!e)return null;
function S(t){return typeof t==='string'?t:'';}
var tag=S(e.localName),r=Element.prototype.getBoundingClientRect.call(e),quiet=/^(input|textarea|select|iframe|frame|script|style)$/.test(tag);
var said=S(G.call(e,'aria-label'))||S(G.call(e,'alt'))||S(G.call(e,'placeholder'))||S(G.call(e,'title'));
var o={box:[(r.left-ox)*s/W,(r.top-oy)*s/H,r.width*s/W,r.height*s/H],tag:tag,
name:(said||(quiet||e.childElementCount>12?'':S(e.textContent).slice(0,400))).slice(0,200)};
if(!full)return o;
o.text=((quiet?'':S(e.innerText))||said).slice(0,8000);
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

/// The start: the pictures of the runs before go, on a thread of its own.
pub fn clean_at_start(profile: &Path) {
    let (dir, before) = (helper::folder(profile).join(PICKS), now_ms());
    let spawned = std::thread::Builder::new()
        .name("quick-picks".into())
        .spawn(move || {
            for (ms, path) in pictures(&dir) {
                if ms < before {
                    let _ = std::fs::remove_file(path);
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("the old pictures of picked elements: {e}");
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
    /// element (or more than one thing) is there. True when the chip changes.
    fn selected(&mut self, tab: &str, doc: u64, a: Attachment) -> bool {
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
                    c.attach_ask(Want::Selection);
                }
            });
        });
    }

    /// Asks the page, after the question under way (a click is never displaced by a move of the pointer).
    fn attach_ask(&mut self, want: Want) {
        let at = &mut self.win.quick.attach;
        if at.ask.is_some() {
            if !matches!(at.next, Some(Want::Take(..))) {
                at.next = Some(want);
            }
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
        at.error = format!("{:?}: {answer:?}", ask.step);
        log::info!("the page did not answer the quick bar ({:?})", ask.step);
        if matches!(ask.want, Want::Take(..)) {
            self.quick_pick_back();
        }
    }

    /// The page's value for `ask`.
    fn attach_said(&mut self, ask: &Ask, v: &Value) {
        self.win.quick.attach.asks += 1;
        let (title, url) = self.shell.page_name(&ask.tab);
        let page = (title.as_str(), url.as_str());
        match ask.want {
            Want::Selection => {
                if self.shell.quick() != shell::Omni::Open {
                    return;
                }
                if let Some(a) = Attachment::selection(page, v.as_str().unwrap_or_default())
                    && (self.win.quick.attach).selected(&ask.tab, ask.doc, a)
                {
                    self.sync_attach();
                }
            }
            Want::Hover(..) => {
                if !self.shell.picking() {
                    return;
                }
                let at = &mut self.win.quick.attach;
                at.hover_ms = ask.at.elapsed().as_secs_f64() * 1000.0;
                at.hover = box_of(v).map(|b| {
                    let s = |k: &str, max| clean_text(v[k].as_str().unwrap_or_default(), max);
                    (b, element_label(&s("tag", 60), &s("name", LABEL_MAX)))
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
                    self.win.quick.attach.taking = None;
                    return;
                };
                self.win.quick.attach.serial += 1;
                a.serial = self.win.quick.attach.serial;
                self.picture_element(b, a.serial);
                self.win.quick.attach.list = vec![a];
                self.quick_pick_back();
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

    /// The bar's window shows the chip (hidden while the field holds a command) and whether an element may be picked.
    pub(crate) fn sync_attach(&mut self) {
        let can = self.shell.can_pick();
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        let at = &self.win.quick.attach;
        let label = if is_command(&w.get_text()) {
            String::new()
        } else {
            at.label()
        };
        let element = at.list.first().is_some_and(|a| a.kind == Kind::Element);
        w.set_can_pick(can);
        w.set_attach_element(element);
        if w.get_attach_label() != label.as_str() {
            w.set_attach_label(label.into());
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
            log::info!("no element can be picked on this page");
            return;
        }
        let at = &mut self.win.quick.attach;
        (at.ask, at.next, at.hover, at.taking) = (None, None, None, None);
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

    /// The pointer left the page: no outline.
    pub(crate) fn quick_pick_left(&mut self) {
        let at = &mut self.win.quick.attach;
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
        let app_picks = (self.win.app.upgrade()).is_some_and(|a| a.get_picking());
        if !self.shell.picking() {
            if app_picks {
                // Another tab, pane or key ended it.
                self.show_pick();
            }
            return;
        }
        let late = (self.win.quick.attach.taking).is_some_and(|t| t.elapsed() > TAKE_FOR);
        let blank = self.shell.phase() == fb_web::url::Phase::Still
            && self.win.still.0 == self.shell.still().1
            && self.win.still.1.is_none();
        if late || blank || self.shell.pick_lost() {
            log::info!("the element pick ended: late={late} no picture={blank}");
            self.quick_pick_back();
        }
    }

    /// The pointer at the share `x`, `y` of the page area, through the window's own events (e2e).
    pub(crate) fn pick_at_e2e(&mut self, x: f32, y: f32, click: bool) {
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
    }

    /// The e2e state's part.
    pub(crate) fn attach_json(&self) -> Value {
        let at = &self.win.quick.attach;
        let w = self.win.qwin.component();
        let app = self.win.app.upgrade();
        json!({
            "list": at.list.iter().map(Attachment::json).collect::<Vec<_>>(),
            "chip": w.map(|w| w.get_attach_label().to_string()),
            // How strong the chip and the bar's content are drawn (1: fully).
            "strength": w.map(|w| w.get_o_content()),
            "can_pick": w.map(|w| w.get_can_pick()),
            "picking": self.shell.picking(),
            "ready": self.shell.picking() && self.shell.phase() == fb_web::url::Phase::Still,
            "box": app.as_ref().map(|a| { let b = a.get_pick_box(); [b.x, b.y, b.w, b.h] }),
            "label": app.as_ref().map(|a| a.get_pick_label().to_string()),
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
        Attachment::selection(PAGE, text).unwrap()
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
        assert!(Attachment::selection(PAGE, " \n\t").is_none());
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
        assert!(at.selected("t1", 4, selection("one")));
        assert!(!at.selected("t1", 4, selection("one")), "no change");
        assert!(at.selected("t1", 4, selection("two")));
        at.spend();
        assert_eq!(at.label(), "");
        assert!(!at.selected("t1", 4, selection("two")));
        // Another document, or another text.
        assert!(at.selected("t1", 5, selection("two")));
        at.list = vec![button()];
        assert!(!at.selected("t1", 5, selection("three")));
        at.list = vec![button(), selection("x")];
        assert_eq!(at.label(), "button \"Buy now\" +1");
    }

    #[test]
    fn only_numbers_go_into_the_script() {
        assert!(pick_script(0.25, 2.0, true).ends_with("(0.250000,1.000000,true)"));
        assert!(pick_script(f64::NAN, -1.0, false).ends_with("(0.000000,0.000000,false)"));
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
    }
}
