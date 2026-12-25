//! The saved prompts of the quick message bar (docs/quick-message.md 2.9): how they are kept in `settings.json`
//! (`quick_message.prompts`: `[{"name", "text"}]`), how the settings page's box writes them (one per line, `name: text`;
//! a line that starts with a space goes on the one above it), and which of them a text that starts with `/` names.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use slint::{ModelRc, VecModel};

use crate::helper::clean_text;
use crate::{Ctl, PickRow, quick_prefs, with_win};

/// How long after the last keystroke the settings page's box is written.
const SAVE_WAIT: Duration = Duration::from_millis(400);
/// The bar's menu of prompts (`QuickBar.menu`).
const MENU: i32 = 3;

/// The field of `quick_message` they are kept in.
pub const FIELD: &str = "prompts";
/// The most prompts kept, and the longest name and text (characters).
pub const MAX: usize = 50;
pub const NAME_MAX: usize = 40;
pub const TEXT_MAX: usize = 2000;

/// One saved prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub name: String,
    pub text: String,
}

/// Why a prompt is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bad {
    Name,
    LongName,
    Text,
    LongText,
    Twice,
    Many,
}

/// `name` and `text` as a prompt beside `others`: the name one line with no colon and no `/` before it, the text's lines
/// cleaned.
fn check(name: &str, text: &str, others: &[Prompt]) -> Result<Prompt, Bad> {
    let name = name.trim().trim_start_matches('/').replace(':', " ");
    if name.chars().count() > NAME_MAX {
        return Err(Bad::LongName);
    }
    let name = clean_text(&name, NAME_MAX);
    if name.is_empty() {
        return Err(Bad::Name);
    }
    if text.chars().count() > TEXT_MAX {
        return Err(Bad::LongText);
    }
    let lines: Vec<String> = text
        .lines()
        .map(|l| clean_text(l, TEXT_MAX))
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Err(Bad::Text);
    }
    if others.iter().any(|p| same(&p.name, &name)) {
        return Err(Bad::Twice);
    }
    if others.len() >= MAX {
        return Err(Bad::Many);
    }
    Ok(Prompt {
        name,
        text: lines.join("\n"),
    })
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The prompts of `settings.json`'s `quick_message` object `quick`; a broken one is left out.
pub fn from_json(quick: &Value) -> Vec<Prompt> {
    let mut out: Vec<Prompt> = Vec::new();
    for v in quick[FIELD].as_array().into_iter().flatten() {
        if let (Some(name), Some(text)) = (v["name"].as_str(), v["text"].as_str())
            && let Ok(p) = check(name, text, &out)
        {
            out.push(p);
        }
    }
    out
}

pub fn to_json(prompts: &[Prompt]) -> Value {
    prompts
        .iter()
        .map(|p| json!({"name": p.name, "text": p.text}))
        .collect()
}

/// The settings page's box for `prompts`.
pub fn to_box(prompts: &[Prompt]) -> String {
    prompts
        .iter()
        .map(|p| format!("{}: {}", p.name, p.text.replace('\n', "\n  ")))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The prompts the settings page's box holds, and what is wrong with the first line that is not one ("" when all are).
pub fn from_box(text: &str) -> (Vec<Prompt>, String) {
    // Each prompt's first line number (from 1), name and text.
    let mut parts: Vec<(usize, String, String)> = Vec::new();
    let mut note = String::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with([' ', '\t'])
            && let Some(last) = parts.last_mut()
        {
            last.2.push('\n');
            last.2.push_str(line);
            continue;
        }
        match line.split_once(':') {
            Some((n, t)) => parts.push((i + 1, n.to_string(), t.to_string())),
            None => parts.push((i + 1, String::new(), line.to_string())),
        }
    }
    let mut out = Vec::new();
    for (line, name, text) in parts {
        match check(&name, &text, &out) {
            Ok(p) => out.push(p),
            Err(why) if note.is_empty() => {
                note = format!("Line {line} is not saved: {}", say(why));
            }
            Err(_) => {}
        }
    }
    (out, note)
}

fn say(why: Bad) -> String {
    match why {
        Bad::Name => "it needs a name and a colon first.".into(),
        Bad::LongName => format!("the name is longer than {NAME_MAX} characters."),
        Bad::Text => "there is no text after the colon.".into(),
        Bad::LongText => format!("the text is longer than {TEXT_MAX} characters."),
        Bad::Twice => "another prompt has that name.".into(),
        Bad::Many => format!("{MAX} prompts are the most."),
    }
}

/// The prompts the field's text `typed` names, by their place in the list: `/` alone names all, `/su` the ones whose
/// names begin with "su" (case ignored). None for any other text, so `/clear` with no such prompt goes to the agent.
pub fn matches(prompts: &[Prompt], typed: &str) -> Vec<usize> {
    let Some(rest) = typed.strip_prefix('/') else {
        return Vec::new();
    };
    if rest.contains('\n') || rest.chars().count() > NAME_MAX {
        return Vec::new();
    }
    let rest = rest.to_lowercase();
    prompts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.name.to_lowercase().starts_with(&rest))
        .map(|(i, _)| i)
        .collect()
}

/// The prompts of the running browser: one list for every window.
pub struct Prompts {
    file: PathBuf,
    pub list: Vec<Prompt>,
    /// What is wrong with a line of the settings page's box, and with the last save.
    note: String,
    save_note: String,
    save: slint::Timer,
    unsaved: bool,
}

impl Prompts {
    pub fn new(profile: &Path) -> Self {
        let file = profile.join(fb_win::names::SETTINGS_FILE);
        let list = from_json(&crate::settings_file::read(&file).get(quick_prefs::SETTINGS_KEY));
        Self {
            file,
            list,
            note: String::new(),
            save_note: String::new(),
            save: slint::Timer::default(),
            unsaved: false,
        }
    }

    /// The settings page's box.
    pub fn shown(&self) -> String {
        to_box(&self.list)
    }

    fn said(&self) -> &str {
        if self.save_note.is_empty() {
            &self.note
        } else {
            &self.save_note
        }
    }

    /// The e2e state's part.
    pub fn json(&self) -> Value {
        json!({ "list": to_json(&self.list), "note": self.said() })
    }
}

impl Ctl {
    /// The settings page's box was typed in: its good lines are in force at once, written a moment after the last
    /// keystroke.
    pub(crate) fn prompts_edited(&mut self, text: &str) {
        let win = self.win_id;
        (self.prompts.list, self.prompts.note) = from_box(text);
        self.prompts.unsaved = true;
        self.prompts
            .save
            .start(slint::TimerMode::SingleShot, SAVE_WAIT, move || {
                with_win(win, Ctl::flush_prompts)
            });
        self.sync_prompts_page(false);
        self.write_state();
    }

    /// Writes the prompts if they are not written yet (their wait ended, the quit); the other windows' pages show them.
    pub(crate) fn flush_prompts(&mut self) {
        if !std::mem::take(&mut self.prompts.unsaved) {
            return;
        }
        let (file, list) = (self.prompts.file.clone(), to_json(&self.prompts.list));
        self.prompts.save_note.clear();
        crate::settings_writer::later(
            "the saved prompts",
            move || quick_prefs::save_field(&file, FIELD, list),
            |c, e| {
                c.prompts.save_note = format!("Not saved: {e}");
                c.sync_prompts_page(false);
            },
        );
        self.sync_prompts_page(false);
        if self.ending || self.parked.is_empty() {
            return;
        }
        let from = self.win_id;
        self.each_window(|c| {
            if c.win_id != from {
                c.sync_prompts_page(true);
            }
        });
    }

    /// The settings page's note; with `text` its box too (never while it is typed in: the cleaning would fight that).
    pub(crate) fn sync_prompts_page(&self, text: bool) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if text {
            app.set_prompts_box(self.prompts.shown().into());
        }
        app.set_prompts_note(self.prompts.said().into());
    }

    /// The bar's field changed: the prompts its `/...` names show in a menu over it, and a command hides the chip.
    pub(crate) fn quick_typed(&mut self) {
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        let text = w.get_text();
        if !text.starts_with('/') {
            self.win.quick.slash_shut = false;
        }
        let list = &self.prompts.list;
        let rows: Vec<PickRow> = matches(list, &text)
            .into_iter()
            .map(|i| PickRow {
                name: format!("/{}", list[i].name).into(),
                on: false,
                dim: false,
                hint: clean_text(&list[i].text, 80).into(),
            })
            .collect();
        let open = !rows.is_empty() && !self.win.quick.slash_shut;
        if open {
            w.set_prompt_rows(ModelRc::new(VecModel::from(rows)));
            w.set_hi(0);
            // The first row is what Enter takes: said by the keys' ring.
            w.set_kb(true);
            w.set_menu(MENU);
        } else if w.get_menu() == MENU {
            w.set_menu(0);
        }
        // More or fewer rows: another height, with the same menu.
        self.quick_window_reshape();
        self.sync_attach();
    }

    /// Row `i` of the prompts' menu: its text is in the field, to send or to go on typing.
    pub(crate) fn prompt_picked(&mut self, i: i32) {
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        let found = matches(&self.prompts.list, &w.get_text());
        let Some(p) = usize::try_from(i)
            .ok()
            .and_then(|i| found.get(i))
            .and_then(|&n| self.prompts.list.get(n))
        else {
            return;
        };
        w.invoke_fill(p.text.as_str().into(), p.text.len() as i32);
        self.win.quick.slash_shut = true;
        self.quick_typed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<Prompt> {
        let (p, note) = from_box("Summary: Sum it up.\nshort: Make it shorter.\n  Keep the tone.");
        assert_eq!(note, "");
        p
    }

    #[test]
    fn the_box_and_the_file_round_trip() {
        let p = list();
        assert_eq!(p[1].text, "Make it shorter.\nKeep the tone.");
        assert_eq!(from_box(&to_box(&p)), (p.clone(), String::new()));
        assert_eq!(from_json(&json!({"prompts": to_json(&p)})), p);
        // A text with a colon keeps it, a name typed with its / loses that.
        let (p, _) = from_box("/fix: Do this: fix it");
        assert_eq!(
            (p[0].name.as_str(), p[0].text.as_str()),
            ("fix", "Do this: fix it")
        );
    }

    #[test]
    fn a_broken_line_is_left_out_and_said() {
        let (p, note) = from_box("one: 1\n\njust words\nONE: 2\ntwo: 2");
        assert_eq!(
            p.iter().map(|p| &p.name).collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert_eq!(
            note,
            "Line 3 is not saved: it needs a name and a colon first."
        );
        assert!(from_box("ONE: 2\none: 1").1.contains("that name"));
        assert!(from_box("one:").1.contains("no text"));
        let many = (0..60).map(|i| format!("p{i}: x\n")).collect::<String>();
        let (p, note) = from_box(&many);
        assert_eq!(p.len(), MAX);
        assert!(note.starts_with("Line 51"));
        let long = "x".repeat(TEXT_MAX + 1);
        assert!(from_box(&format!("a: {long}")).0.is_empty());
        // In the file: skipped, no matter what they are.
        let v = json!({"prompts": [5, {"name": "a"}, {"name": "b", "text": "ok"}, {"name": "", "text": "x"}]});
        assert_eq!(from_json(&v).len(), 1);
        assert!(from_json(&json!({"prompts": "x"})).is_empty());
        assert!(from_json(&Value::Null).is_empty());
    }

    #[test]
    fn a_slash_names_the_prompts_that_begin_so() {
        let p = list();
        assert_eq!(matches(&p, "/"), [0, 1]);
        assert_eq!(matches(&p, "/su"), [0]);
        assert_eq!(matches(&p, "/S"), [0, 1]);
        assert_eq!(matches(&p, "/short"), [1]);
        for none in ["", "su", " /su", "/clear", "/su\nmore", "/summary of"] {
            assert!(matches(&p, none).is_empty(), "{none:?}");
        }
        assert!(matches(&p, &format!("/{}", "s".repeat(60))).is_empty());
        assert!(matches(&[], "/").is_empty());
    }
}
