//! The pictures of the chat's cards (docs/chat-plan.md step 7). An answer names a page, never a picture; the picture is
//! the one that an open page shows beside its own link there.
//!
//! No request is made for it: the engine gives the bytes it loaded for that page (`Page.getResourceContent`; one it does
//! not have is an error). An address in an answer could otherwise carry what the tool knows to somebody else.

use std::collections::VecDeque;

use serde_json::{Value, json};

use super::*;
use crate::act_web;

/// The most pages asked for one answer, and pictures taken of one page.
const PAGES: usize = 6;
const OF_PAGE: usize = 24;
/// The longest picture (base64).
const PICTURE_MAX: usize = 2 * 1024 * 1024;
/// A page that says nothing for this long never will.
const ASK_FOR: Duration = Duration::from_secs(10);

/// Finds for each wanted address the largest picture in, or close to, a link to it. It runs in the app's own world, and
/// the page's words in its answer are only ever looked up or compared.
const FIND: &str = r"(function(want){
const norm=(u)=>{try{const x=new URL(u,location.href);x.hash='';for(const k of [...x.searchParams.keys()])if(/^(utm_.*|gclid|fbclid|msclkid|srsltid)$/i.test(k))x.searchParams.delete(k);return x.href}catch(e){return ''}};
const good=(i)=>i.complete&&i.naturalWidth>=48&&i.naturalHeight>=48&&/^https?:/.test(i.currentSrc);
const best=(all)=>{let b=null,s=0;for(const i of all){if(!good(i))continue;const r=i.getBoundingClientRect(),n=(r.width*r.height)||1;if(n>s){b=i;s=n}}return b};
const links=[...document.querySelectorAll('a[href]')].slice(0,5000),out=[];
for(const w of want){
let b=null;
const t=norm(w);
for(const a of links){
if(norm(a.href)!==t)continue;
b=best(a.querySelectorAll('img'));
for(let e=a.parentElement,n=0;!b&&e&&n<5&&e!==document.body;e=e.parentElement,n++){
const near=new Set([...e.querySelectorAll('a[href]')].slice(0,40).map((x)=>norm(x.href)));
if(near.size>4)break;
b=best(e.querySelectorAll('img'));
}
if(b)break;
}
if(!b&&norm(location.href)===t)b=best(document.images);
if(b)out.push([w,b.currentSrc]);
}
return out;
})(";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Tree,
    World,
    Find,
    /// The engine's page part is on: it is needed for the pictures' bytes.
    On,
    Bytes,
}

/// One page that is asked.
#[derive(Debug)]
pub struct PicAsk {
    /// Whose card it is for (the chat's id).
    chat: String,
    tab: String,
    doc: u64,
    at: Instant,
    step: Step,
    want: Vec<String>,
    frame: String,
    /// The card's address and its picture's, still to be read; the first one is being read.
    left: VecDeque<(String, String)>,
}

/// A picture for a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub chat: String,
    pub url: String,
    /// Base64.
    pub data: String,
}

impl Shell {
    /// Looks for the pictures of the pages `want` on the pages that are open: `first` (the tab the tool works in), those on
    /// the screen, then the others. Never on a private one.
    pub fn pics_ask(&mut self, chat: &str, want: &[String], first: Option<&str>) {
        let mut tabs: Vec<String> = first.map(String::from).into_iter().collect();
        let all: Vec<String> = self.pages.keys().cloned().collect();
        let (seen, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|t| self.is_visible(t));
        tabs.extend(seen);
        tabs.extend(rest);
        let mut asked = Vec::new();
        for tab in tabs {
            if asked.len() >= PAGES {
                break;
            }
            if asked.contains(&tab) || fb_win::private::is_private(&tab) || !self.media_tab(&tab) {
                continue;
            }
            let Some(doc) = self.doc_of(&tab) else {
                continue;
            };
            let ask = PicAsk {
                chat: chat.to_string(),
                tab: tab.clone(),
                doc,
                at: Instant::now(),
                step: Step::Tree,
                want: want.to_vec(),
                frame: String::new(),
                left: VecDeque::new(),
            };
            self.pic_call(ask, "Page.getFrameTree", &json!({}));
            asked.push(tab);
        }
    }

    fn pic_call(&mut self, ask: PicAsk, method: &str, params: &Value) {
        self.own_seq += 1;
        let tab = ask.tab.clone();
        self.pic_asks.retain(|_, a| a.at.elapsed() < ASK_FOR);
        self.pic_asks.insert(self.own_seq, ask);
        self.web
            .cdp(&tab, self.own_seq, method, &params.to_string());
    }

    /// Reads the next picture, or is done with the page.
    fn pic_next(&mut self, mut ask: PicAsk) {
        // Another page may have had it.
        let have = |url: &String| {
            let mut all = self.pics.iter();
            all.any(|f| f.chat == ask.chat && f.url == *url)
        };
        while ask.left.front().is_some_and(|(url, _)| have(url)) {
            ask.left.pop_front();
        }
        if let Some((_, src)) = ask.left.front() {
            let p = json!({"frameId": ask.frame, "url": src});
            ask.step = Step::Bytes;
            self.pic_call(ask, "Page.getResourceContent", &p);
        } else if !(self.pic_asks.values())
            .any(|a| a.tab == ask.tab && matches!(a.step, Step::On | Step::Bytes))
        {
            // The last one that needs it: another answer's cards may be read from the same page.
            self.own_seq += 1;
            self.web.cdp(&ask.tab, self.own_seq, "Page.disable", "{}");
        }
    }

    /// The answer `id` of a page. False when it is not one of the questions here.
    pub(super) fn pic_answer(&mut self, id: u64, result: &Result<String, String>) -> bool {
        let Some(mut ask) = self.pic_asks.remove(&id) else {
            return false;
        };
        let v: Value = (result.as_ref().ok())
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        // The document it was asked of is gone.
        if self.doc_of(&ask.tab) != Some(ask.doc) {
            if matches!(ask.step, Step::On | Step::Bytes) {
                ask.left.clear();
                self.pic_next(ask);
            }
            return true;
        }
        match ask.step {
            Step::Tree => {
                if let Some(frame) = act_web::main_frame(&v) {
                    (ask.step, ask.frame) = (Step::World, frame);
                    let p = act_web::world_params(&ask.frame);
                    self.pic_call(ask, "Page.createIsolatedWorld", &p);
                }
            }
            Step::World => {
                if let Some(context) = act_web::world_context(&v) {
                    let want = act_web::js_literal_of(&json!(ask.want));
                    ask.step = Step::Find;
                    let p = json!({
                        "expression": format!("{FIND}{want})"), "contextId": context,
                        "returnByValue": true, "silent": true, "timeout": 1000,
                    });
                    self.pic_call(ask, "Runtime.evaluate", &p);
                }
            }
            Step::Find => {
                let rows = v["result"]["value"].as_array().into_iter().flatten();
                let rows = rows.filter_map(|r| {
                    let (url, src) = (r[0].as_str()?, r[1].as_str()?);
                    // Only what was asked for, whatever comes back.
                    ask.want
                        .iter()
                        .any(|w| w == url)
                        .then(|| (url.to_string(), src.to_string()))
                });
                ask.left = rows.take(OF_PAGE).collect();
                if !ask.left.is_empty() {
                    ask.step = Step::On;
                    self.pic_call(ask, "Page.enable", &json!({}));
                }
            }
            Step::On => self.pic_next(ask),
            Step::Bytes => {
                if let Some((url, _)) = ask.left.pop_front()
                    && v["base64Encoded"] == true
                    && let Some(data) = v["content"].as_str().filter(|d| d.len() <= PICTURE_MAX)
                {
                    self.pics.push(Found {
                        chat: ask.chat.clone(),
                        url,
                        data: data.to_string(),
                    });
                }
                self.pic_next(ask);
            }
        }
        true
    }

    /// The pictures that came since the last time.
    pub fn take_pics(&mut self) -> Vec<Found> {
        std::mem::take(&mut self.pics)
    }
}
