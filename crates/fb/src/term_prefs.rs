//! The terminal's settings on the settings page (PR 28): the key that opens and hides the panel, and what a new
//! terminal tab starts with (the shell only, Claude, Codex, Antigravity since PR 30, or a command of the person's own).
//!
//! Kept in `settings.json` under its own key, `terminal_options`, apart from the dock's `terminal` object (which
//! the dock writes whole): `toggle_key` (the key's name, as `Ctrl+Shift+K`), `start_with` (`shell`, `claude`, `codex`,
//! `agy` or `custom`) and `custom_command`. A missing or broken value keeps its default; a key the settings page would
//! refuse is not used.

use fb_tabs::keymap::{self, Chord, DEFAULT_TERMINAL_KEY, Key};
use serde_json::{Value, json};

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "terminal_options";
/// The longest command kept (characters).
pub const COMMAND_MAX: usize = 1000;

/// What a new terminal tab starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartWith {
    /// The shell only (the default).
    #[default]
    Shell,
    /// `claude`, through the helper's shim on the panel's PATH (PR 18), so Claude Code is the browsing helper.
    Claude,
    /// `codex`, as it is.
    Codex,
    /// `agy`, Google's Antigravity command line (PR 30, Max: "support agy out of the box"), as it is. On Windows its
    /// installer puts `agy.exe` in `%LOCALAPPDATA%\agy\bin` on the PATH (seen 2026-12-07), so the shell finds it; when
    /// it is not installed the shell says so and stays usable.
    Agy,
    /// The person's own command.
    Custom,
}

impl StartWith {
    pub const ALL: [StartWith; 5] = [
        StartWith::Shell,
        StartWith::Claude,
        StartWith::Codex,
        StartWith::Agy,
        StartWith::Custom,
    ];

    pub fn word(self) -> &'static str {
        match self {
            StartWith::Shell => "shell",
            StartWith::Claude => "claude",
            StartWith::Codex => "codex",
            StartWith::Agy => "agy",
            StartWith::Custom => "custom",
        }
    }

    pub fn from_word(w: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == w)
    }

    /// The number the settings page's choice takes (0 shell, 1 Claude, 2 Codex, 3 Antigravity, 4 custom: the order
    /// of `SettingsSections.start-labels`).
    pub fn index(self) -> i32 {
        match self {
            StartWith::Shell => 0,
            StartWith::Claude => 1,
            StartWith::Codex => 2,
            StartWith::Agy => 3,
            StartWith::Custom => 4,
        }
    }

    /// The tool's name for "Starting <name>..." while a new terminal tab waits for it (PR 30); None for the shell.
    pub fn tool_name(self) -> Option<&'static str> {
        match self {
            StartWith::Shell => None,
            StartWith::Claude => Some("Claude"),
            StartWith::Codex => Some("Codex"),
            StartWith::Agy => Some("Antigravity"),
            StartWith::Custom => Some("your command"),
        }
    }

    pub fn from_index(i: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.index() == i)
    }
}

/// The terminal's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermPrefs {
    pub key: Key,
    pub start: StartWith,
    /// The custom command, kept while another choice is made.
    pub custom: String,
}

impl Default for TermPrefs {
    fn default() -> Self {
        Self {
            key: DEFAULT_TERMINAL_KEY,
            start: StartWith::Shell,
            custom: String::new(),
        }
    }
}

/// A command as typed into the settings page: one line (control characters, line breaks included, become spaces),
/// trimmed, at most [`COMMAND_MAX`] characters.
pub fn clean_command(text: &str) -> String {
    let one_line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(COMMAND_MAX)
        .collect();
    one_line.trim().to_string()
}

impl TermPrefs {
    /// What a new tab types into its shell, if anything (no line end).
    pub fn command(&self) -> Option<String> {
        match self.start {
            StartWith::Shell => None,
            StartWith::Claude => Some("claude".to_string()),
            StartWith::Codex => Some("codex".to_string()),
            StartWith::Agy => Some("agy".to_string()),
            StartWith::Custom => Some(clean_command(&self.custom)).filter(|c| !c.is_empty()),
        }
    }

    /// The bytes a new tab sends its shell: the command and Enter.
    pub fn start_bytes(&self) -> Option<Vec<u8>> {
        self.command().map(|c| format!("{c}\r").into_bytes())
    }

    /// What a new tab starts with, with the tool's name for its loading cover (PR 30).
    pub fn start_cmd(&self) -> Option<crate::term::StartCmd> {
        self.start_bytes().map(|bytes| crate::term::StartCmd {
            bytes,
            name: self.start.tool_name().map(str::to_string),
        })
    }

    /// The key's name as the page shows it.
    pub fn key_label(&self) -> String {
        keymap::key_name(&self.key).unwrap_or_else(|| "Ctrl+`".to_string())
    }

    pub fn to_json(&self) -> Value {
        json!({
            "toggle_key": self.key_label(),
            "start_with": self.start.word(),
            "custom_command": self.custom,
        })
    }

    /// The settings `settings.json`'s object holds; anything missing, broken or refused keeps its default (checked
    /// against the quick message bar's key as it is set now).
    pub fn from_json(v: &Value) -> Self {
        Self::from_json_with(v, keymap::quick_key())
    }

    /// As [`TermPrefs::from_json`], with `quick` as the quick message bar's key.
    pub fn from_json_with(v: &Value, quick: Key) -> Self {
        let mut p = TermPrefs::default();
        if let Some(k) = v["toggle_key"].as_str().and_then(keymap::parse_key_name)
            && keymap::check_key(&k, (Chord::QuickMessage, quick)).is_ok()
        {
            p.key = k;
        }
        if let Some(s) = v["start_with"].as_str().and_then(StartWith::from_word) {
            p.start = s;
        }
        if let Some(c) = v["custom_command"].as_str() {
            p.custom = clean_command(c);
        }
        p
    }
}

/// The line the settings page shows when the saved key is one the browser took since (Ctrl+Space, the quick message
/// bar's key) or one it refuses: why, and that Ctrl+` is the key again. None when the saved key is fine or missing.
pub fn refused_note(v: &Value) -> Option<String> {
    refused_note_with(v, keymap::quick_key())
}

/// As [`refused_note`], with `quick` as the quick message bar's key.
pub fn refused_note_with(v: &Value, quick: Key) -> Option<String> {
    let k = v["toggle_key"].as_str().and_then(keymap::parse_key_name)?;
    let why = keymap::check_key(&k, (Chord::QuickMessage, quick)).err()?;
    Some(format!(
        "{} The terminal's key is Ctrl+` again.",
        why.message(&k)
    ))
}

/// The settings as `settings.json` at `file` holds them, and the [`refused_note`] for the saved key.
pub fn read_noting(file: &std::path::Path) -> (TermPrefs, Option<String>) {
    let v = crate::settings_file::read(file).get(SETTINGS_KEY);
    (TermPrefs::from_json(&v), refused_note(&v))
}

/// Writes them to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, p: &TermPrefs) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_tabs::keymap::vk;

    #[test]
    fn the_defaults_are_ctrl_backtick_and_the_shell_only() {
        let p = TermPrefs::default();
        assert_eq!(p.key_label(), "Ctrl+`");
        assert_eq!(p.command(), None);
        assert_eq!(TermPrefs::from_json(&Value::Null), p);
        assert_eq!(
            p.to_json(),
            json!({"toggle_key": "Ctrl+`", "start_with": "shell", "custom_command": ""})
        );
    }

    #[test]
    fn each_choice_types_its_command() {
        let mut p = TermPrefs {
            start: StartWith::Claude,
            ..TermPrefs::default()
        };
        assert_eq!(p.start_bytes(), Some(b"claude\r".to_vec()));
        p.start = StartWith::Codex;
        assert_eq!(p.command().as_deref(), Some("codex"));
        p.start = StartWith::Agy;
        assert_eq!(p.start_bytes(), Some(b"agy\r".to_vec()));
        p.start = StartWith::Custom;
        assert_eq!(p.command(), None, "an empty custom command types nothing");
        p.custom = "  aider --model x \r\n".into();
        assert_eq!(p.command().as_deref(), Some("aider --model x"));
        p.custom = "echo a\necho b".into();
        assert_eq!(
            p.start_bytes(),
            Some(b"echo a echo b\r".to_vec()),
            "one line only: a line break cannot run a second command"
        );
    }

    #[test]
    fn the_start_names_its_tool_for_the_loading_cover() {
        let mut p = TermPrefs::default();
        assert_eq!(p.start_cmd(), None, "the shell only: no start, no cover");
        p.start = StartWith::Agy;
        let s = p.start_cmd().expect("a start");
        assert_eq!(
            (s.bytes, s.name.as_deref()),
            (b"agy\r".to_vec(), Some("Antigravity"))
        );
        p.start = StartWith::Claude;
        assert_eq!(p.start_cmd().unwrap().name.as_deref(), Some("Claude"));
        p.start = StartWith::Custom;
        p.custom = "aider".into();
        assert_eq!(p.start_cmd().unwrap().name.as_deref(), Some("your command"));
    }

    #[test]
    fn the_settings_round_trip_and_bad_values_keep_the_defaults() {
        let p = TermPrefs {
            key: Key::new(0x4B, true, true, false),
            start: StartWith::Custom,
            custom: "my-ai --fast".into(),
        };
        assert_eq!(TermPrefs::from_json(&p.to_json()), p);
        let bad = TermPrefs::from_json(&json!({
            "toggle_key": "Ctrl+T",
            "start_with": "gemini",
            "custom_command": 5,
        }));
        assert_eq!(bad, TermPrefs::default(), "a refused key is not used");
        let bare = TermPrefs::from_json(&json!({"toggle_key": "K"}));
        assert_eq!(bare.key, DEFAULT_TERMINAL_KEY);
        let long = TermPrefs::from_json(&json!({"custom_command": "x".repeat(5000)}));
        assert_eq!(long.custom.chars().count(), COMMAND_MAX);
        let alt = TermPrefs::from_json(&json!({"toggle_key": "alt+f2"}));
        assert_eq!(alt.key, Key::new(vk::F1 + 1, false, false, true));
    }

    /// Ctrl+Space was a valid terminal key before the quick message bar took it: a saved one falls back to Ctrl+`,
    /// and the settings page says so.
    #[test]
    fn a_saved_ctrl_space_falls_back_to_ctrl_backtick() {
        let v = json!({"toggle_key": "Ctrl+Space", "start_with": "claude"});
        let p = TermPrefs::from_json(&v);
        assert_eq!(p.key, DEFAULT_TERMINAL_KEY);
        assert_eq!(p.start, StartWith::Claude, "the rest is kept");
        assert_eq!(
            refused_note(&v).as_deref(),
            Some(
                "Ctrl+Space is the browser's key for the quick message bar. The terminal's key is Ctrl+` again."
            )
        );
        assert_eq!(refused_note(&json!({"toggle_key": "Ctrl+Shift+K"})), None);
        assert_eq!(refused_note(&json!({"toggle_key": "Banana"})), None);
        assert_eq!(refused_note(&Value::Null), None);
        // Through the file: once saved again (the app does so when it notes it), the note is gone.
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal_options": {"toggle_key": "Ctrl+Space"}}"#).unwrap();
        let (p, note) = read_noting(&f);
        assert!(note.is_some());
        save(&f, &p).unwrap();
        assert_eq!(read_noting(&f), (TermPrefs::default(), None));
    }

    #[test]
    fn the_choice_numbers_match_the_page() {
        for s in StartWith::ALL {
            assert_eq!(StartWith::from_index(s.index()), Some(s));
            assert_eq!(StartWith::from_word(s.word()), Some(s));
        }
        assert_eq!(StartWith::from_index(9), None);
        assert_eq!(StartWith::from_index(3), Some(StartWith::Agy));
        assert_eq!(StartWith::from_index(4), Some(StartWith::Custom));
        // The page's labels are in the same order (`SettingsSections.start-labels`).
        let ui = include_str!("../ui/settings.slint");
        let line = ui
            .lines()
            .find(|l| l.contains("start-labels:"))
            .expect("the labels");
        let order = [
            "Shell only",
            "Claude",
            "Codex",
            "Antigravity (agy)",
            "Custom",
        ];
        let mut at = 0;
        for (i, label) in order.iter().enumerate() {
            let found = line[at..].find(&format!("\"{label}\"")).map(|p| p + at);
            assert!(found.is_some(), "label {i} {label} in {line}");
            at = found.unwrap_or(0) + 1;
        }
    }

    #[test]
    fn saving_keeps_the_dock_and_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal": {"place": "left"}, "helper": {"x": 1}}"#).unwrap();
        let p = TermPrefs {
            start: StartWith::Codex,
            ..TermPrefs::default()
        };
        save(&f, &p).unwrap();
        assert_eq!(read_noting(&f), (p, None));
        let s = crate::settings_file::read(&f);
        assert_eq!(s.get("terminal"), json!({"place": "left"}));
        assert_eq!(s.get("helper"), json!({"x": 1}));
    }
}
