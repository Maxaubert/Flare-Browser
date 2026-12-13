//! A sharp page icon. The engine's `GetFavicon` gives 16 x 16 pixels whatever the screen's scale, so the icon's own
//! file (the engine says its address) is read and drawn by the engine at up to [`SIDE`] pixels:
//! `Network.loadNetworkResource` (the engine's cache and cookies, any origin), then a canvas in an isolated world of
//! the page, which the page's scripts cannot see. The engine decodes every format it shows (PNG, ICO, SVG, ...), so
//! the app needs no decoder and asks no site itself.
//!
//! The file load obeys the page's Content-Security-Policy, so a strict page can refuse it; then the icon is loaded as
//! a picture of the sandbox (the page's rules allow its own icon), which a canvas may read when it is of the page's
//! own origin or says it may be shared. No rule of a site is ever turned off.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;

use crate::bridge::{call, main_frame, world_context, world_params};

/// The longer side of the sharp icon, at most (a 16 px place at 400 %). A smaller icon keeps its size.
pub const SIDE: u32 = 64;
/// The most text of an icon's file taken in (base64 is a third longer than the file).
const TEXT_MAX: usize = 700 * 1024;
const WORLD: &str = "fbFavicon";
/// The most icons drawn for one page address: a page that animates its icon keeps the engine's small one after them.
const DRAWS_MAX: u32 = 8;

/// What one view's icon reads keep: the last icon drawn, and how many were drawn for the address it is on.
#[derive(Default)]
pub(crate) struct Drawn {
    last: Option<(String, Vec<u8>)>,
    page: String,
    draws: u32,
}

impl Drawn {
    /// The sharp icon of `uri`, when it was the last one drawn.
    pub(crate) fn kept(&self, uri: &str) -> Option<Vec<u8>> {
        let (of, png) = self.last.as_ref()?;
        (of == uri).then(|| png.clone())
    }

    /// Whether another icon may be drawn for the page at `page`; counts it.
    pub(crate) fn may_draw(&mut self, page: &str) -> bool {
        if self.page != page {
            self.page = page.to_string();
            self.draws = 0;
        }
        self.draws += 1;
        self.draws <= DRAWS_MAX
    }

    pub(crate) fn keep(&mut self, uri: String, png: &[u8]) {
        self.last = Some((uri, png.to_vec()));
    }
}

/// Reads the icon at `uri` and hands `then` its PNG, or nothing at all when it cannot be had (the small one stays).
pub(crate) fn sharp(webview: &ICoreWebView2, uri: String, then: impl FnOnce(Vec<u8>) + 'static) {
    let data = uri.starts_with("data:");
    if !data && !uri.starts_with("http://") && !uri.starts_with("https://") {
        return;
    }
    let view = webview.clone();
    call(webview, "Page.getFrameTree", "{}", move |answer| {
        let Some(frame) = answer.as_deref().and_then(main_frame) else {
            return;
        };
        if data {
            if uri.len() <= TEXT_MAX {
                draw(&view, &frame, json!({ "url": uri }), None, then);
            }
            return;
        }
        let params = json!({
            "frameId": frame,
            "url": uri,
            "options": { "disableCache": false, "includeCredentials": true },
        });
        let view2 = view.clone();
        let again = uri.clone();
        call(
            &view,
            "Network.loadNetworkResource",
            &params.to_string(),
            move |answer| {
                let Some(stream) = answer.as_deref().and_then(stream_of) else {
                    draw(&view2, &frame, json!({ "src": again }), None, then);
                    return;
                };
                let parts = Rc::new(RefCell::new(Vec::new()));
                let view = view2.clone();
                read(&view2, stream, parts, 0, move |parts| {
                    draw(&view, &frame, json!({ "parts": parts }), Some(again), then);
                });
            },
        );
    });
}

/// The stream of a good `Network.loadNetworkResource` answer.
fn stream_of(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    let r = &v["resource"];
    let ok = r["success"].as_bool()? && r["httpStatusCode"].as_u64().is_none_or(|c| c < 400);
    ok.then(|| r["stream"].as_str().map(str::to_string))?
}

/// One `IO.read` answer: the part (its text, and whether it is base64) and whether the stream ended.
fn part_of(json: &str) -> Option<(Value, usize, bool)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let data = v["data"].as_str()?;
    let part = json!([data, v["base64Encoded"].as_bool().unwrap_or(false)]);
    Some((part, data.len(), v["eof"].as_bool()?))
}

/// Reads `stream` to its end into `parts`; a longer one than [`TEXT_MAX`] or a failed read is dropped.
fn read(
    webview: &ICoreWebView2,
    stream: String,
    parts: Rc<RefCell<Vec<Value>>>,
    taken: usize,
    then: impl FnOnce(Vec<Value>) + 'static,
) {
    let view = webview.clone();
    let params = json!({ "handle": stream }).to_string();
    call(webview, "IO.read", &params, move |answer| {
        let close = json!({ "handle": stream }).to_string();
        let Some((part, len, end)) = answer.as_deref().and_then(part_of) else {
            call(&view, "IO.close", &close, |_| {});
            return;
        };
        let taken = taken + len;
        parts.borrow_mut().push(part);
        if taken > TEXT_MAX || (!end && len == 0) {
            call(&view, "IO.close", &close, |_| {});
        } else if end {
            call(&view, "IO.close", &close, |_| {});
            then(parts.take());
        } else {
            read(&view, stream, parts, taken, then);
        }
    });
}

/// The script that draws the icon of `from` (`{url}` for a data address, `{parts}` for a read file, `{src}` to
/// load it as a picture) and gives its PNG's bytes.
fn script(from: &Value) -> String {
    format!(
        r#"(async (from, side) => {{
  let blob, img, scale = null;
  if (from.src) {{
    img = new Image();
    img.crossOrigin = 'anonymous';
    img.src = from.src;
    await img.decode();
    if (/\.svg([?#]|$)/i.test(from.src)) scale = side / Math.max(img.width || side, img.height || side);
  }} else if (from.url) {{
    blob = await (await fetch(from.url)).blob();
  }} else {{
    const bytes = from.parts.map(([text, b64]) =>
      b64 ? Uint8Array.from(atob(text), (c) => c.charCodeAt(0)) : new TextEncoder().encode(text));
    blob = new Blob(bytes);
  }}
  if (!img) try {{
    img = await createImageBitmap(blob);
  }} catch {{
    // Not a bitmap: an SVG, which only an image element draws, and draws sharp at any size.
    const url = await new Promise((done) => {{
      const r = new FileReader();
      r.onload = () => done(r.result);
      r.readAsDataURL(new Blob([blob], {{ type: 'image/svg+xml' }}));
    }});
    img = new Image();
    img.src = url;
    await img.decode();
    scale = side / Math.max(img.width || side, img.height || side);
  }}
  const w = img.width || side, h = img.height || side;
  const k = scale ?? Math.min(1, side / Math.max(w, h));
  const canvas = new OffscreenCanvas(Math.max(1, Math.round(w * k)), Math.max(1, Math.round(h * k)));
  const pen = canvas.getContext('2d');
  pen.imageSmoothingQuality = 'high';
  pen.drawImage(img, 0, 0, canvas.width, canvas.height);
  return Array.from(new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer()));
}})({from}, {SIDE})"#
    )
}

/// The PNG in the script's `Runtime.evaluate` answer.
fn png_of(json: &str) -> Option<Vec<u8>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let bytes: Vec<u8> = v["result"]["value"]
        .as_array()?
        .iter()
        .map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok()))
        .collect::<Option<_>>()?;
    bytes.starts_with(b"\x89PNG").then_some(bytes)
}

/// Draws `from` in a new sandbox of the page; `or` is the icon's address to load as a picture when that fails.
fn draw(
    webview: &ICoreWebView2,
    frame: &str,
    from: Value,
    or: Option<String>,
    then: impl FnOnce(Vec<u8>) + 'static,
) {
    let view = webview.clone();
    let frame_again = frame.to_string();
    call(
        webview,
        "Page.createIsolatedWorld",
        &world_params(frame, WORLD),
        move |answer| {
            let Some(context) = answer.as_deref().and_then(world_context) else {
                return;
            };
            let params = json!({
                "expression": script(&from),
                "contextId": context,
                "awaitPromise": true,
                "returnByValue": true,
                "userGesture": false,
                "silent": true,
            });
            let view2 = view.clone();
            call(
                &view,
                "Runtime.evaluate",
                &params.to_string(),
                move |answer| match answer.as_deref().and_then(png_of) {
                    Some(png) => then(png),
                    None => {
                        if let Some(src) = or {
                            draw(&view2, &frame_again, json!({ "src": src }), None, then);
                        }
                    }
                },
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_good_load_has_a_stream() {
        let ok = r#"{"resource":{"success":true,"httpStatusCode":200,"stream":"7"}}"#;
        assert_eq!(stream_of(ok), Some("7".to_string()));
        let missing = r#"{"resource":{"success":true,"httpStatusCode":404,"stream":"8"}}"#;
        assert_eq!(stream_of(missing), None);
        assert_eq!(
            stream_of(r#"{"resource":{"success":false,"netErrorName":"x"}}"#),
            None
        );
    }

    #[test]
    fn a_page_that_animates_its_icon_is_drawn_only_so_often() {
        let mut d = Drawn::default();
        assert!((0..DRAWS_MAX).all(|_| d.may_draw("a")));
        assert!(!d.may_draw("a"), "no more for this address");
        assert!(d.may_draw("b"), "another address starts again");
        d.keep("i".into(), b"png");
        assert_eq!(d.kept("i"), Some(b"png".to_vec()));
        assert_eq!(d.kept("j"), None);
    }

    #[test]
    fn only_a_png_answer_is_an_icon() {
        let png = r#"{"result":{"type":"object","value":[137,80,78,71,1]}}"#;
        assert_eq!(png_of(png), Some(vec![137, 80, 78, 71, 1]));
        assert_eq!(png_of(r#"{"result":{"value":[1,2,3]}}"#), None);
        assert_eq!(png_of(r#"{"result":{"value":[137,80,78,71,999]}}"#), None);
        assert_eq!(png_of(r#"{"result":{"type":"undefined"}}"#), None);
    }
}
