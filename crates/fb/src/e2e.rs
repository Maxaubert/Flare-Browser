//! The e2e hook (only under `--e2e`). There is no control pipe (spec section 4.2): the hook is a
//! folder inside the run's own profile, `<profile>\e2e\`.
//!
//! - The app writes `state.json` there (whole, through a temporary file and a rename) whenever the
//!   page says something: its pid and window, the page's URL and title, the view's bounds, the
//!   browser's pid, and the park report (the window is off-screen and unfocusable).
//! - The runner asks the app to quit by creating the file `quit` there; the app looks every 50 ms.
//!
//! The runner (`tools/e2e`) reads the same names from this file's constants.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::shell::PageState;
use fb_web::ControllerProbe;

/// The state file the app writes.
pub const STATE_FILE: &str = "state.json";
/// The file the runner creates to ask for a quit.
pub const QUIT_FILE: &str = "quit";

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

/// The state the hook writes, from the page, the controller's own numbers and the park check.
pub fn state_json(
    hwnd: isize,
    page: &PageState,
    probe: Option<&ControllerProbe>,
    park: &Park,
) -> Value {
    let probe = probe.map(|p| {
        json!({
            "bounds": [p.bounds.x, p.bounds.y, p.bounds.w, p.bounds.h],
            "visible": p.visible,
            "url": p.url,
            "title": p.title,
            "browser_pid": p.browser_pid,
            "child_windows": p.child_windows.len(),
        })
    });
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
