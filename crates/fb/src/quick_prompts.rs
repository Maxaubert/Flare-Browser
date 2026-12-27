//! The saved prompts of the quick message bar (docs/quick-message.md 2.9): how they are kept in `settings.json`
//! (`quick_message.prompts`: `[{"name", "text"}]`), how the settings page's box writes them (one per line, `name: text`;
//! a line that starts with a space goes on the one above it), and which of them a text that starts with `/` names.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use slint::{Model as _, ModelRc, VecModel};

use crate::helper::clean_text;
use crate::{Ctl, PickRow, quick_prefs, with_win};

/// How long after the last keystroke the settings page's box is written.
const SAVE_WAIT: Duration = Duration::from_millis(400);
/// The bar's menu of prompts (`QuickBar.menu`).
const MENU: i32 = 3;

/// The field of `quick_message` they are kept in.
pub const FIELD: &str = "prompts";
/// The field of the box's whole text, while a line of it is no prompt yet.
const DRAFT: &str = "prompts_draft";
/// The commands of the AI tools' own that a prompt whose name only begins so does not take Enter from.
const COMMANDS: &[&str] = &[
    "agents",
    "clear",
    "compact",
    "config",
    "context",
    "cost",
    "diff",
    "doctor",
    "effort",
    "exit",
    "export",
    "fast",
    "help",
    "hooks",
    "init",
    "login",
    "logout",
    "mcp",
    "memory",
    "model",
    "new",
    "permissions",
    "plan",
    "quit",
    "resume",
    "review",
    "rewind",
    "skills",
    "status",
    "usage",
];

/// The most prompts kept, and the longest name and text (characters).
pub const MAX: usize = 50;
pub const NAME_MAX: usize = 40;
pub const TEXT_MAX: usize = 2000;
/// The most of the box's text kept while a line of it is no prompt (characters).
const DRAFT_MAX: usize = 2 * MAX * (NAME_MAX + TEXT_MAX);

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
    let lines: Vec<String> = text
        .lines()
        .map(|l| clean_text(l, TEXT_MAX + 1))
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Err(Bad::Text);
    }
    // Of the text as it is kept: the blanks before a line are not of it.
    let text = lines.join("\n");
    if text.chars().count() > TEXT_MAX {
        return Err(Bad::LongText);
    }
    if others.iter().any(|p| same(&p.name, &name)) {
        return Err(Bad::Twice);
    }
    if others.len() >= MAX {
        return Err(Bad::Many);
    }
    Ok(Prompt { name, text })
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

/// The box's text kept in `quick` while a line of it was no prompt, and what is wrong with it.
fn draft_of(quick: &Value) -> (Option<String>, String) {
    let text = quick[DRAFT].as_str().unwrap_or_default();
    let text: String = text.chars().take(DRAFT_MAX).collect();
    match from_box(&text).1 {
        note if note.is_empty() => (None, note),
        note => (Some(text), note),
    }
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
                note = format!("Line {line} is not in use yet: {}", say(why));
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

/// The words after `/name` in the field's text `typed`, when it begins with the whole name of `p` ("" for the name alone).
fn words_after<'a>(p: &Prompt, typed: &'a str) -> Option<&'a str> {
    let rest = typed.strip_prefix('/')?;
    let end = (rest.char_indices().map(|(i, _)| i))
        .chain([rest.len()])
        .nth(p.name.chars().count())?;
    let (name, words) = rest.split_at(end);
    (same(name, &p.name) && (words.is_empty() || words.starts_with(char::is_whitespace)))
        .then_some(words.trim())
}

/// The prompts the field's text `typed` names, by their place in the list: `/` alone names all, `/su` the ones whose
/// names begin with "su" (case ignored; the one of just that name first), `/summary of this` the one whose whole name
/// the text begins with. None for any other text, so `/clear` with no such prompt goes to the agent.
pub fn matches(prompts: &[Prompt], typed: &str) -> Vec<usize> {
    let Some(rest) = typed.strip_prefix('/') else {
        return Vec::new();
    };
    let mut found: Vec<usize> = Vec::new();
    if !rest.contains('\n') && rest.chars().count() <= NAME_MAX {
        let rest = rest.to_lowercase();
        found = (0..prompts.len())
            .filter(|&i| prompts[i].name.to_lowercase().starts_with(&rest))
            .collect();
        found.sort_by_key(|&i| prompts[i].name.to_lowercase() != rest);
    }
    let whole = (0..prompts.len())
        .filter(|i| !found.contains(i) && words_after(&prompts[*i], typed).is_some())
        .max_by_key(|&i| prompts[i].name.chars().count());
    found.extend(whole);
    found
}

/// What the prompt `p` puts into the field for `typed`: its text, then the words typed after its name.
fn filled(p: &Prompt, typed: &str) -> String {
    match words_after(p, typed) {
        Some(words) if !words.is_empty() => format!("{} {words}", p.text),
        _ => p.text.clone(),
    }
}

/// Enter sends `typed` as it is, though prompts begin so: it is a command of the AI tool's, and no prompt has just that
/// name.
fn is_tool_command(prompts: &[Prompt], typed: &str) -> bool {
    typed.strip_prefix('/').is_some_and(|c| {
        COMMANDS.iter().any(|k| same(k, c)) && !prompts.iter().any(|p| same(&p.name, c))
    })
}

/// The prompts of the running browser: one list for every window.
pub struct Prompts {
    file: PathBuf,
    pub list: Vec<Prompt>,
    /// The box as it was typed, while a line of it is no prompt: kept, so that line is not lost.
    draft: Option<String>,
    /// What is wrong with a line of the settings page's box, and with the last save.
    note: String,
    save_note: String,
    save: slint::Timer,
    unsaved: bool,
}

impl Prompts {
    pub fn new(profile: &Path) -> Self {
        let file = profile.join(fb_win::names::SETTINGS_FILE);
        let quick = crate::settings_file::read(&file).get(quick_prefs::SETTINGS_KEY);
        let (draft, note) = draft_of(&quick);
        Self {
            file,
            list: from_json(&quick),
            draft,
            note,
            save_note: String::new(),
            save: slint::Timer::default(),
            unsaved: false,
        }
    }

    /// The settings page's box.
    pub fn shown(&self) -> String {
        self.draft.clone().unwrap_or_else(|| to_box(&self.list))
    }

    /// The box now holds `text`: its good lines are the prompts.
    fn typed(&mut self, text: &str) {
        (self.list, self.note) = from_box(text);
        self.draft = (!self.note.is_empty()).then(|| text.chars().take(DRAFT_MAX).collect());
        self.unsaved = true;
    }

    /// What is written: each field with its value.
    fn to_save(&self) -> [(&'static str, Value); 2] {
        // The whole text first: a write cut short loses nothing.
        [(DRAFT, json!(self.draft)), (FIELD, to_json(&self.list))]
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
        self.prompts.typed(text);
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
        let (file, fields) = (self.prompts.file.clone(), self.prompts.to_save());
        self.prompts.save_note.clear();
        crate::settings_writer::later(
            "the saved prompts",
            move || {
                fields
                    .into_iter()
                    .try_for_each(|(field, v)| quick_prefs::save_field(&file, field, v))
            },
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
                hint: clean_text(&list[i].text, 80).into(),
                icon: -1,
                first: false,
            })
            .collect();
        let open = !rows.is_empty() && !self.win.quick.slash_shut;
        // The first row is what Enter takes, but for a command of the AI tool's: then none, till an arrow is pressed.
        let hi = if is_tool_command(list, &text) { -1 } else { 0 };
        let mut taller = false;
        if open {
            // More or fewer rows are another height with the same menu; a menu that opens or closes is told by itself
            // (`Ctl::picker_menu`).
            taller = w.get_menu() == MENU && w.get_prompt_rows().row_count() != rows.len();
            w.set_prompt_rows(ModelRc::new(VecModel::from(rows)));
            w.invoke_show_prompts(hi);
        } else if w.get_menu() == MENU {
            w.set_menu(0);
        }
        self.win.quick.prompt_ready = open && hi == 0;
        if taller {
            self.quick_window_reshape();
        }
        self.sync_attach();
    }

    /// Escape closed the prompts' menu: Enter sends the text as it is.
    pub(crate) fn prompts_shut(&mut self) {
        self.win.quick.slash_shut = true;
        self.win.quick.prompt_ready = false;
        self.sync_attach();
    }

    /// Row `i` of the prompts' menu: its text is in the field, to send or to go on typing.
    pub(crate) fn prompt_picked(&mut self, i: i32) {
        let Some(w) = self.win.qwin.component() else {
            return;
        };
        let typed = w.get_text();
        let found = matches(&self.prompts.list, &typed);
        let Some(p) = usize::try_from(i)
            .ok()
            .and_then(|i| found.get(i))
            .and_then(|&n| self.prompts.list.get(n))
        else {
            return;
        };
        let text = filled(p, &typed);
        w.invoke_fill(text.as_str().into(), text.len() as i32);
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
            "Line 3 is not in use yet: it needs a name and a colon first."
        );
        assert!(from_box("ONE: 2\none: 1").1.contains("that name"));
        assert!(from_box("one:").1.contains("no text"));
        let many = (0..60).map(|i| format!("p{i}: x\n")).collect::<String>();
        let (p, note) = from_box(&many);
        assert_eq!(p.len(), MAX);
        assert!(note.starts_with("Line 51"));
        let long = "x".repeat(TEXT_MAX + 1);
        assert!(from_box(&format!("a: {long}")).0.is_empty());
        // The box's own indents do not count: a text of the most characters stays, whatever line is edited.
        let line = "y".repeat(49);
        let full = vec![line; 40].join("\n") + "z";
        assert_eq!(full.chars().count(), TEXT_MAX);
        let p = from_json(&json!({"prompts": [{"name": "full", "text": full}]}));
        assert_eq!(p.len(), 1);
        assert_eq!(from_box(&to_box(&p)), (p, String::new()));
        // In the file: skipped, no matter what they are.
        let v = json!({"prompts": [5, {"name": "a"}, {"name": "b", "text": "ok"}, {"name": "", "text": "x"}]});
        assert_eq!(from_json(&v).len(), 1);
        assert!(from_json(&json!({"prompts": "x"})).is_empty());
        assert!(from_json(&Value::Null).is_empty());
    }

    /// Audit 2026-12-25: a prompt that an edit made too long for a moment was gone from the file.
    #[test]
    fn a_line_that_is_no_prompt_is_kept_as_it_was_typed() {
        let dir = std::env::temp_dir().join(format!("fb-prompts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Prompts::new(&dir);
        let save = |p: &Prompts| {
            for (field, v) in p.to_save() {
                quick_prefs::save_field(&p.file, field, v).unwrap();
            }
            Prompts::new(&dir)
        };
        p.typed("one: 1\ntwo: 2");
        let again = save(&p);
        assert_eq!(again.shown(), "one: 1\ntwo: 2");
        assert_eq!((again.list.len(), again.said()), (2, ""));
        // The first grows too long: only the second is in use, and nothing typed is lost. (Another window's box and the
        // next start show the same.)
        let text = format!("one: {}\ntwo: 2", "x".repeat(TEXT_MAX + 1));
        p.typed(&text);
        assert_eq!(p.shown(), text);
        let mut again = save(&p);
        assert_eq!(again.shown(), text);
        assert_eq!(
            again.list,
            [Prompt {
                name: "two".into(),
                text: "2".into()
            }]
        );
        assert!(again.said().starts_with("Line 1 is not in use yet"));
        // Right again: the kept text goes.
        again.typed("one: 1\ntwo: 2");
        let last = save(&again);
        assert_eq!((last.list.len(), last.said()), (2, ""));
        assert!(last.draft.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slash_names_the_prompts_that_begin_so() {
        let p = list();
        assert_eq!(matches(&p, "/"), [0, 1]);
        assert_eq!(matches(&p, "/su"), [0]);
        assert_eq!(matches(&p, "/S"), [0, 1]);
        assert_eq!(matches(&p, "/short"), [1]);
        for none in [
            "",
            "su",
            " /su",
            "/clear",
            "/su\nmore",
            "/su of",
            "/summaryof",
        ] {
            assert!(matches(&p, none).is_empty(), "{none:?}");
        }
        assert!(matches(&p, &format!("/{}", "s".repeat(60))).is_empty());
        assert!(matches(&[], "/").is_empty());
    }

    #[test]
    fn words_after_a_prompt_s_name_go_with_its_text() {
        let p = list();
        for typed in ["/summary about the prices", "/SUMMARY  about the prices "] {
            assert_eq!(matches(&p, typed), [0]);
            assert_eq!(filled(&p[0], typed), "Sum it up. about the prices");
        }
        assert_eq!(matches(&p, "/summary "), [0]);
        assert_eq!(filled(&p[0], "/summary "), "Sum it up.");
        assert_eq!(filled(&p[0], "/su"), "Sum it up.");
        // The longest name counts, one still being typed comes first, and any letters are counted right.
        let (p, _) = from_box("sum: 1\nsum up: 2\nsum up all: 3\n\u{e6}\u{f8}: 4");
        assert_eq!(matches(&p, "/sum up this"), [1]);
        assert_eq!(matches(&p, "/sum up"), [1, 2, 0]);
        assert_eq!(matches(&p, "/sum"), [0, 1, 2]);
        assert_eq!(matches(&p, "/\u{c6}\u{d8} x"), [3]);
        assert_eq!(filled(&p[3], "/\u{e6}\u{f8} x"), "4 x");
    }

    #[test]
    fn a_command_of_the_ai_tool_is_not_taken_by_a_longer_name() {
        let (p, _) = from_box("clear up: Tidy this.\nmodel: Name the model.");
        assert_eq!(matches(&p, "/clear"), [0]);
        assert!(is_tool_command(&p, "/clear") && is_tool_command(&p, "/Clear"));
        assert!(!is_tool_command(&p, "/cle") && !is_tool_command(&p, "/clear up"));
        assert!(!is_tool_command(&p, "/model"), "a prompt of just that name");
    }
}
