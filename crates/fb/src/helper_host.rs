//! The browsing helper's app side (plan PR 18): the pipe server, started at the terminal panel's first open, the
//! token and the environment every shell in the panel gets, and the answers to the helper's requests. The pure
//! parts are `helper.rs`; the pipe is `fb_win::helper_pipe`.
//!
//! A request comes in on a pipe thread. Its token is checked there; the method then runs on the UI thread (through
//! `with_ctl`), and the pipe thread waits for its answer at most [`ANSWER_WAIT`]. A page's text and a picture of
//! the page come back later, as the engine's answers (`Shell::take_helper`); they are matched to the waiting
//! request by id.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::helper;
use crate::shell::{HELPER_IDS, HelperDone};
use crate::{Ctl, with_ctl};
use fb_win::helper_pipe::{Handler, HelperServer};
use fb_win::names;

/// How long a request waits for the UI thread's answer.
pub const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// A request still waiting after this is dropped (its pipe thread gave up already).
const WAIT_DROP: Duration = Duration::from_secs(20);

/// What every shell started in the panel gets, once the helper runs.
#[derive(Clone)]
struct ShellEnv {
    pipe: String,
    pid: u32,
    token: String,
    bin: PathBuf,
}

/// The helper's environment for the shells: set at the helper's start, read by `term::shell_env` on the
/// panel's thread and the shells' start.
static SHELL_ENV: Mutex<Option<ShellEnv>> = Mutex::new(None);

/// The names the helper sets in a shell's environment (dropped from the inherited one first).
pub const ENV_NAMES: [&str; 4] = [
    names::ENV_HELPER_PIPE,
    names::ENV_HELPER_PID,
    names::ENV_HELPER_TOKEN,
    names::ENV_HELPER_CLAUDE,
];

/// Adds the helper's variables to a shell's environment `env` (when the helper runs): the pipe, the app's pid,
/// the token, the real `claude`, and the shims' folder first on `PATH`.
pub fn add_env(env: &mut Vec<(String, String)>) {
    let Some(e) = SHELL_ENV.lock().ok().and_then(|g| g.clone()) else {
        return;
    };
    let path_at = env.iter().position(|(k, _)| k.eq_ignore_ascii_case("PATH"));
    let old_path = path_at.map(|i| env[i].1.clone()).unwrap_or_default();
    let pathext = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATHEXT"))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let claude = helper::find_claude(&old_path, &pathext, &e.bin)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let new_path = helper::path_with(&old_path, &e.bin);
    match path_at {
        Some(i) => env[i].1 = new_path,
        None => env.push(("PATH".into(), new_path)),
    }
    env.push((names::ENV_HELPER_PIPE.into(), e.pipe));
    env.push((names::ENV_HELPER_PID.into(), e.pid.to_string()));
    env.push((names::ENV_HELPER_TOKEN.into(), e.token));
    env.push((names::ENV_HELPER_CLAUDE.into(), claude));
}

/// 32 random bytes from the system's generator, as hex.
fn new_token() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut bytes = [0u8; 32];
    // SAFETY: the buffer is live and its length is given; a null algorithm with the flag uses the system RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    (status >= 0).then(|| helper::hex(&bytes))
}

/// Whether `settings.json` allows navigation: `"helper": {"allow_navigation": true}`. Off by default.
pub fn navigation_allowed(settings: &Path) -> bool {
    crate::settings_file::read(settings).get("helper")["allow_navigation"] == true
}

/// What a request waits for.
enum Want {
    /// The page's text, at most `max` characters; the address and title the browser had for the tab when the
    /// request came (never the page script's own: a page can make those up).
    Text {
        max: usize,
        url: String,
        title: String,
    },
    Shot,
}

/// The helper's part of the controller.
pub struct Host {
    profile: PathBuf,
    server: Option<HelperServer>,
    tried: bool,
    navigation: bool,
    waits: HashMap<u64, (Sender<String>, Want, Instant)>,
    seq: u64,
    served: u64,
}

impl Host {
    pub fn new(profile: &Path) -> Self {
        Self {
            profile: profile.to_path_buf(),
            server: None,
            tried: false,
            navigation: false,
            waits: HashMap::new(),
            seq: HELPER_IDS,
            served: 0,
        }
    }

    /// Starts the helper once (the panel's first open): files, token, pipe, the shells' environment. A failure
    /// is logged and the panel works without the helper.
    pub fn start(&mut self) {
        if self.tried {
            return;
        }
        self.tried = true;
        let t0 = Instant::now();
        match self.try_start() {
            Ok(()) => log::info!("the browsing helper started in {:?}", t0.elapsed()),
            Err(e) => log::warn!("the browsing helper did not start: {e}"),
        }
    }

    fn try_start(&mut self) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| format!("the exe's path: {e}"))?;
        self.navigation = navigation_allowed(&self.profile.join(names::SETTINGS_FILE));
        helper::write_files(&self.profile, &exe, self.navigation)
            .map_err(|e| format!("the helper's files: {e}"))?;
        let pipe = fb_win::helper_pipe::pipe_name(&self.profile).ok_or("no pipe name")?;
        let token = new_token().ok_or("no random token")?;
        let check = Arc::new(token.clone());
        let handler: Handler = Arc::new(move |line: &str| serve(line, &check));
        let server = HelperServer::start(&pipe, handler)?;
        if let Ok(mut g) = SHELL_ENV.lock() {
            *g = Some(ShellEnv {
                pipe,
                pid: std::process::id(),
                token,
                bin: helper::bin_folder(&self.profile),
            });
        }
        self.server = Some(server);
        Ok(())
    }

    /// The quit: the pipe closes.
    pub fn stop(&mut self) {
        if let Some(s) = self.server.take() {
            s.stop();
        }
        if let Ok(mut g) = SHELL_ENV.lock() {
            *g = None;
        }
    }

    /// The e2e's view: running, the pipe's name (never the token), navigation, requests served.
    pub fn json(&self) -> Value {
        json!({
            "running": self.server.is_some(),
            "pipe": self.server.as_ref().map(HelperServer::pipe),
            "navigation": self.navigation,
            "served": self.served,
            "waiting": self.waits.len(),
        })
    }
}

/// One request line on a pipe thread: the token checked, the method run on the UI thread, its answer line.
fn serve(line: &str, token: &str) -> String {
    let (method, params) = match helper::parse_request(line, token) {
        Ok(r) => r,
        Err(e) => return helper::answer_err(&e),
    };
    let (tx, rx) = channel::<String>();
    let posted = slint::invoke_from_event_loop(move || {
        with_ctl(move |c| c.helper_request(&method, &params, tx));
    });
    if posted.is_err() {
        return helper::answer_err("the browser is closing");
    }
    rx.recv_timeout(ANSWER_WAIT)
        .unwrap_or_else(|_| helper::answer_err("the browser did not answer in time"))
}

impl Ctl {
    /// One helper request on the UI thread; the answer goes to `tx` now or when the engine answers.
    pub(crate) fn helper_request(&mut self, method: &str, params: &Value, tx: Sender<String>) {
        let host = &mut self.term.helper;
        host.served += 1;
        let now = Instant::now();
        host.waits
            .retain(|_, w| now.duration_since(w.2) < WAIT_DROP);
        let navigation = host.navigation;
        let front = self.shell.active().map(str::to_string);
        let internal = self.shell.internal_page().map(|p| p.label());
        let answer = match method {
            "hello" => helper::answer_ok(
                json!({"navigation": navigation, "product": names::PRODUCT_TITLE}),
            ),
            "page" => {
                let p = self.shell.page();
                helper::answer_ok(json!({
                    "tab": front,
                    "url": helper::clean_text(&p.url, helper::HREF_MAX),
                    "title": helper::clean_text(&p.title, helper::FIELD_MAX),
                    "loading": p.loading,
                    "internal": internal,
                }))
            }
            "tabs" => {
                let tabs: Vec<Value> = self
                    .shell
                    .tabs()
                    .ids()
                    .iter()
                    .map(|id| {
                        let p = self.shell.page_of(id);
                        json!({
                            "front": front.as_deref() == Some(id.as_str()),
                            "url": helper::clean_text(p.map_or("", |p| p.url.as_str()), helper::HREF_MAX),
                            "title": helper::clean_text(p.map_or("", |p| p.title.as_str()), helper::FIELD_MAX),
                        })
                    })
                    .collect();
                helper::answer_ok(json!({ "tabs": tabs }))
            }
            "page_text" | "screenshot" => {
                let Some(tab) = front else {
                    let _ = tx.send(helper::answer_err("no tab is open"));
                    return;
                };
                if let Some(label) = internal {
                    let _ = tx.send(helper::answer_err(&format!(
                        "the front tab shows the browser's own {label} page, not a web page"
                    )));
                    return;
                }
                let host = &mut self.term.helper;
                host.seq += 1;
                let id = host.seq;
                if method == "page_text" {
                    let max = params["max"].as_u64().map_or(helper::TEXT_DEFAULT, |n| {
                        (n as usize).clamp(1, helper::TEXT_MAX)
                    });
                    let (url, title) = self
                        .shell
                        .page_of(&tab)
                        .map(|p| (p.url.clone(), p.title.clone()))
                        .unwrap_or_default();
                    let host = &mut self.term.helper;
                    host.waits
                        .insert(id, (tx, Want::Text { max, url, title }, now));
                    self.shell.helper_script(&tab, id, helper::PAGE_TEXT_JS);
                } else {
                    host.waits.insert(id, (tx, Want::Shot, now));
                    self.shell.helper_still(&tab, id);
                }
                // A backend that answers at once (no view) answers inside the call.
                self.helper_drain();
                return;
            }
            "open_tab" | "navigate" => {
                if !navigation {
                    helper::answer_err(
                        "navigation is off (settings.json: \"helper\": {\"allow_navigation\": true} turns it on)",
                    )
                } else {
                    match fb_web::url::normalize_url(params["url"].as_str().unwrap_or_default()) {
                        Err(_) => helper::answer_err("refused: only http and https addresses open"),
                        Ok(url) => {
                            if method == "open_tab" {
                                self.shell.new_tab(&url, fb_tabs::tabs::Place::End, true);
                                self.sync();
                                helper::answer_ok(json!({ "url": url }))
                            } else if self.shell.helper_navigate(&url) {
                                self.sync();
                                helper::answer_ok(json!({ "url": url }))
                            } else {
                                helper::answer_err("no tab is open")
                            }
                        }
                    }
                }
            }
            _ => helper::answer_err("unknown method"),
        };
        let _ = tx.send(answer);
    }

    /// Hands the engine's answers to the requests waiting for them.
    pub(crate) fn helper_drain(&mut self) {
        for done in self.shell.take_helper() {
            let id = match &done {
                HelperDone::Script(id, _) | HelperDone::Still(id, _) => *id,
            };
            let Some((tx, want, _)) = self.term.helper.waits.remove(&id) else {
                continue;
            };
            match (done, want) {
                (HelperDone::Script(_, result), Want::Text { max, url, title }) => {
                    let answer = match result {
                        Ok(json) => match helper::script_object(&json) {
                            Some(obj) => {
                                helper::answer_ok(helper::page_text_result(&obj, max, &url, &title))
                            }
                            None => helper::answer_err("the page gave no text"),
                        },
                        Err(e) => helper::answer_err(&format!(
                            "the page could not be read: {}",
                            helper::clean_text(&e, helper::FIELD_MAX)
                        )),
                    };
                    let _ = tx.send(answer);
                }
                (HelperDone::Still(_, png), Want::Shot) => {
                    let Some(png) = png else {
                        let _ =
                            tx.send(helper::answer_err("no picture of the page could be taken"));
                        continue;
                    };
                    // Shrinking and encoding take a moment: off the UI thread.
                    let _ = std::thread::Builder::new()
                        .name("fb-helper-shot".into())
                        .spawn(move || {
                            let _ = tx.send(shot_answer(&png));
                        });
                }
                _ => {
                    let _ = tx.send(helper::answer_err("a mixed-up answer"));
                }
            }
        }
    }
}

/// A picture of the page as the answer: shrunk to [`helper::SHOT_SIDE`], PNG, base64.
fn shot_answer(png: &[u8]) -> String {
    use crate::png_image::{STILL_MAX_PIXELS, decode_png, encode_png, shrink};
    let Some(img) = decode_png(png, STILL_MAX_PIXELS) else {
        return helper::answer_err("the picture could not be read");
    };
    let img = shrink(img, helper::SHOT_SIDE);
    let Some(bytes) = encode_png(&img) else {
        return helper::answer_err("the picture could not be made");
    };
    helper::answer_ok(json!({
        "png": base64::engine::general_purpose::STANDARD.encode(bytes),
        "width": img.width,
        "height": img.height,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_is_off_unless_set() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("settings.json");
        assert!(!navigation_allowed(&f));
        std::fs::write(&f, r#"{"helper": {"allow_navigation": "yes"}}"#).unwrap();
        assert!(!navigation_allowed(&f));
        std::fs::write(
            &f,
            r#"{"terminal": {}, "helper": {"allow_navigation": true}}"#,
        )
        .unwrap();
        assert!(navigation_allowed(&f));
        // A file over the old 64 KiB read is read now, and never deleted (audit 2026-12-06, 12).
        let pad = " ".repeat(70 * 1024);
        std::fs::write(
            &f,
            format!(r#"{{"helper": {{"allow_navigation": true}}}}{pad}"#),
        )
        .unwrap();
        assert!(navigation_allowed(&f));
        assert!(f.exists());
    }

    #[test]
    fn tokens_are_random_hex() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn a_shot_is_shrunk_and_encoded() {
        let img = crate::png_image::Rgba {
            width: 3200,
            height: 100,
            pixels: vec![200; 3200 * 100 * 4],
        };
        let png = crate::png_image::encode_png(&img).unwrap();
        let a = helper::parse_answer(&shot_answer(&png)).unwrap();
        assert_eq!(a["width"], 1600);
        assert!(a["png"].as_str().unwrap().len() > 10);
        assert!(helper::parse_answer(&shot_answer(b"nope")).is_err());
    }
}
