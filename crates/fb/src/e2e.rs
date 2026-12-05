//! The e2e hook (only under `--e2e`). There is no control pipe (spec section 4.2): the hook is a
//! folder inside the run's own profile, `<profile>\e2e\`.
//!
//! - The app writes `state.json` there (whole, through a temporary file and a rename) whenever the
//!   page says something: its pid and window, the page's URL and title, the view's bounds, the
//!   browser's pid, and the park report (the window is off-screen and unfocusable).
//! - The runner asks the app to quit by creating the file `quit` there; the app looks every 50 ms.
//! - The runner asks the app to run one script by writing `script.json` (`{"id", "view", "js"}`, `view`
//!   `page` or `popup`); the app takes the file every 50 ms and writes the answer under `scripts` in the
//!   state. These are the runner's own scripts, read only from the run's own profile under `--e2e`.
//!
//! The app and the runner (`tools/e2e`) read these names from `fb_win::names`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::shell::{ExtPlan, ExtState, PageState, Shell, TAB};
use fb_web::ControllerProbe;

use fb_win::names::{
    E2E_QUIT_FILE as QUIT_FILE, E2E_SCRIPT_FILE as SCRIPT_FILE, E2E_STATE_FILE as STATE_FILE,
};

/// A script the runner asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptAsk {
    pub id: u64,
    /// In the popup view, else in the page.
    pub popup: bool,
    pub js: String,
}

/// Reads a `script.json` request.
pub fn parse_script(text: &str) -> Option<ScriptAsk> {
    let v: Value = serde_json::from_str(text).ok()?;
    let popup = match v["view"].as_str().unwrap_or("page") {
        "page" => false,
        "popup" => true,
        _ => return None,
    };
    Some(ScriptAsk {
        id: v["id"].as_u64()?,
        popup,
        js: v["js"].as_str()?.to_string(),
    })
}

pub struct Hook {
    dir: PathBuf,
}

impl Hook {
    /// The hook of the profile at `profile`: its folder is made now.
    pub fn new(profile: &Path) -> std::io::Result<Self> {
        let dir = profile.join(fb_win::names::E2E_FOLDER);
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    /// Writes the state whole: a reader sees the old file or the new one, never half of one.
    pub fn write(&self, state: &Value) {
        let tmp = self.dir.join("state.json.tmp");
        let text = serde_json::to_string_pretty(state).unwrap_or_default();
        let done = std::fs::write(&tmp, text)
            .and_then(|()| std::fs::rename(&tmp, self.dir.join(STATE_FILE)));
        if let Err(e) = done {
            log::warn!("e2e: the state could not be written: {e}");
        }
    }

    /// Takes the runner's script request, if one is there (the file is removed, so it runs once).
    pub fn take_script(&self) -> Option<ScriptAsk> {
        let path = self.dir.join(SCRIPT_FILE);
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        let ask = parse_script(&text);
        if ask.is_none() {
            log::warn!("e2e: a script request could not be read");
        }
        ask
    }

    /// Has the runner asked for a quit?
    pub fn quit_asked(&self) -> bool {
        self.dir.join(QUIT_FILE).exists()
    }
}

/// What the window's park check says (`fb_win::window_park::report`).
pub struct Park {
    pub rect: (i32, i32, i32, i32),
    pub ex_style: u32,
    pub foreground: bool,
    pub problems: Vec<String>,
}

fn probe_json(probe: Option<&ControllerProbe>) -> Value {
    json!(probe.map(|p| {
        json!({
            "bounds": [p.bounds.x, p.bounds.y, p.bounds.w, p.bounds.h],
            "visible": p.visible,
            "url": p.url,
            "title": p.title,
            "browser_pid": p.browser_pid,
            "child_windows": p.child_windows.len(),
        })
    }))
}

fn page_json(page: &PageState) -> Value {
    json!({
        "ready": page.ready,
        "url": page.url,
        "title": page.title,
        "loaded": page.loaded,
        "failed": page.failed,
    })
}

/// The extension part of the state: the plan, what the engine said, and the popup view.
pub fn ext_json(
    plan: Option<&ExtPlan>,
    st: &ExtState,
    popup: &PageState,
    popup_probe: Option<&ControllerProbe>,
) -> Value {
    let Some(plan) = plan else {
        return Value::Null;
    };
    json!({
        "folder": plan.folder.to_string_lossy(),
        "manifest_error": plan.manifest_error,
        "asked": st.asked,
        "id": st.loaded.as_ref().map(|e| e.id.clone()),
        "name": st.loaded.as_ref().map(|e| e.name.clone()),
        "enabled": st.loaded.as_ref().map(|e| e.enabled),
        "error": st.error,
        "popup_url": st.popup_url,
        "popup_error": st.popup_error,
        "popup": page_json(popup),
        "popup_probe": probe_json(popup_probe),
    })
}

/// The answers of the runner's scripts, by id: `{"ok": <the script's JSON text>}` or `{"err": why}`.
pub fn scripts_json(shell: &Shell) -> Value {
    let map: serde_json::Map<String, Value> = shell
        .scripts()
        .iter()
        .map(|(id, r)| {
            let v = match r {
                Ok(text) => json!({ "ok": text }),
                Err(e) => json!({ "err": e }),
            };
            (id.to_string(), v)
        })
        .collect();
    Value::Object(map)
}

/// The whole state of a run of the shell.
pub fn shell_json(hwnd: isize, shell: &Shell, park: &Park) -> Value {
    let web = shell.web();
    let mut v = state_json(hwnd, shell.page(), web.probe(TAB).as_ref(), park);
    v["runtime"] = json!(shell.runtime());
    v["extension"] = ext_json(
        shell.ext_plan(),
        shell.ext_state(),
        shell.popup(),
        web.probe_view(&fb_web::Slot::overlay(TAB)).as_ref(),
    );
    v["scripts"] = scripts_json(shell);
    v
}

/// The state the hook writes, from the page, the controller's own numbers and the park check.
pub fn state_json(
    hwnd: isize,
    page: &PageState,
    probe: Option<&ControllerProbe>,
    park: &Park,
) -> Value {
    let probe = probe_json(probe);
    json!({
        "pid": std::process::id(),
        "hwnd": hwnd,
        "ready": page.ready,
        "url": page.url,
        "title": page.title,
        "loaded": page.loaded,
        "failed": page.failed,
        "probe": probe,
        "park": {
            "rect": [park.rect.0, park.rect.1, park.rect.2, park.rect.3],
            "ex_style": park.ex_style,
            "foreground": park.foreground,
            "problems": park.problems,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_web::url::PhysRect;

    fn park() -> Park {
        Park {
            rect: (-32000, -32000, -30820, -31220),
            ex_style: 0x0800_0080,
            foreground: false,
            problems: Vec::new(),
        }
    }

    #[test]
    fn the_state_names_the_page_the_view_and_the_park() {
        let page = PageState {
            ready: true,
            url: "http://127.0.0.1:5/".into(),
            title: "fb-e2e boot".into(),
            loaded: 1,
            failed: None,
        };
        let probe = ControllerProbe {
            bounds: PhysRect {
                x: 0,
                y: 36,
                w: 100,
                h: 50,
            },
            visible: true,
            browser_pid: 77,
            ..ControllerProbe::default()
        };
        let v = state_json(12, &page, Some(&probe), &park());
        assert_eq!(v["title"], "fb-e2e boot");
        assert_eq!(v["pid"], std::process::id());
        assert_eq!(v["probe"]["browser_pid"], 77);
        assert_eq!(v["probe"]["bounds"][1], 36);
        assert_eq!(v["park"]["rect"][0], -32000);
        assert!(v["park"]["problems"].as_array().unwrap().is_empty());
        assert!(state_json(1, &page, None, &park())["probe"].is_null());
    }

    #[test]
    fn a_script_request_names_its_view_and_bad_ones_are_dropped() {
        assert_eq!(
            parse_script(r#"{"id":3,"view":"popup","js":"1"}"#),
            Some(ScriptAsk {
                id: 3,
                popup: true,
                js: "1".into()
            })
        );
        assert_eq!(
            parse_script(r#"{"id":4,"js":"2"}"#).map(|a| a.popup),
            Some(false)
        );
        for bad in [
            "",
            "{}",
            r#"{"id":1}"#,
            r#"{"js":"1"}"#,
            r#"{"id":1,"view":"other","js":"1"}"#,
        ] {
            assert_eq!(parse_script(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_script_file_is_taken_once() {
        let dir = tempfile::tempdir().unwrap();
        let hook = Hook::new(dir.path()).unwrap();
        assert_eq!(hook.take_script(), None);
        std::fs::write(
            dir.path().join("e2e").join(SCRIPT_FILE),
            r#"{"id":7,"view":"page","js":"x"}"#,
        )
        .unwrap();
        assert_eq!(hook.take_script().map(|a| a.id), Some(7));
        assert_eq!(hook.take_script(), None);
    }

    #[test]
    fn the_extension_state_is_null_without_one_and_full_with_one() {
        let st = ExtState::default();
        assert!(ext_json(None, &st, &PageState::default(), None).is_null());
        let plan = ExtPlan {
            folder: std::path::PathBuf::from(r"C:\e"),
            popup: Some("popup.html".into()),
            open_popup: true,
            manifest_error: None,
        };
        let st = ExtState {
            asked: true,
            loaded: Some(fb_web::LoadedExtension {
                id: "abc".into(),
                name: "n".into(),
                enabled: true,
            }),
            error: None,
            popup_url: Some("chrome-extension://abc/popup.html".into()),
            popup_error: None,
        };
        let popup = PageState {
            ready: true,
            title: "fb-probe popup".into(),
            ..PageState::default()
        };
        let v = ext_json(Some(&plan), &st, &popup, None);
        assert_eq!(v["id"], "abc");
        assert_eq!(v["enabled"], true);
        assert_eq!(v["popup"]["title"], "fb-probe popup");
        assert!(v["popup_probe"].is_null());
        assert!(v["error"].is_null());
        assert!(v["popup_error"].is_null());
    }

    #[test]
    fn the_hook_writes_whole_files_and_hears_a_quit() {
        let dir = tempfile::tempdir().unwrap();
        let hook = Hook::new(dir.path()).unwrap();
        assert!(!hook.quit_asked());
        hook.write(&json!({"a": 1}));
        let back: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("e2e").join(STATE_FILE)).unwrap(),
        )
        .unwrap();
        assert_eq!(back["a"], 1);
        assert!(!dir.path().join("e2e").join("state.json.tmp").exists());
        std::fs::write(dir.path().join("e2e").join(QUIT_FILE), "").unwrap();
        assert!(hook.quit_asked());
    }
}
