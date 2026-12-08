//! An extension's `_locales` (PR 14): the `__MSG_name__` placeholders of its manifest (its name, description and
//! button title) filled in from `_locales/<language>/messages.json`, as Chrome does, so the install prompt and the
//! list show "Bitwarden Password Manager" and not `__MSG_extName__`.
//!
//! The languages tried, in order: each of the person's UI languages (`en-US` as `en_US`, then `en`), then the
//! manifest's `default_locale`. A message's name is matched without regard to case. A text whose message is found
//! nowhere is left as it was.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use crate::manifest::Manifest;

/// The largest `messages.json` read.
const MESSAGES_MAX: u64 = 2 * 1024 * 1024;

/// The message name of a whole-text placeholder: `__MSG_extName__` gives `extName`.
pub fn message_key(text: &str) -> Option<&str> {
    let key = text.trim().strip_prefix("__MSG_")?.strip_suffix("__")?;
    (!key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '@'))
    .then_some(key)
}

/// A language as `_locales` names its folders: `en-US` gives `en_US`.
fn folder_name(lang: &str) -> String {
    lang.trim().replace('-', "_")
}

/// The `_locales` folders to try, in order, for the UI languages `ui` and the manifest's `default_locale`: each
/// language in full, then its base (`en_US`, then `en`), then the default; no name twice.
pub fn languages_to_try(ui: &[String], default_locale: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |name: String| {
        if !name.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    };
    for lang in ui {
        let full = folder_name(lang);
        let base = full.split('_').next().unwrap_or_default().to_string();
        push(full);
        push(base);
    }
    if let Some(d) = default_locale {
        push(folder_name(d));
    }
    out
}

/// A language folder name is a plain name (letters, digits, `_`), never a path.
fn safe_language(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 16
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The messages of `_locales/<lang>/messages.json` in `folder`, by name in lower case. None when it cannot be read.
pub fn read_messages(folder: &Path, lang: &str) -> Option<HashMap<String, String>> {
    if !safe_language(lang) {
        return None;
    }
    let path = folder.join("_locales").join(lang).join("messages.json");
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MESSAGES_MAX {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(&path)
        .ok()?
        .take(MESSAGES_MAX)
        .read_to_string(&mut text)
        .ok()?;
    parse_messages(&text)
}

/// The messages of a `messages.json` text: `{"name": {"message": "..."}}`, names in lower case.
pub fn parse_messages(text: &str) -> Option<HashMap<String, String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let v: serde_json::Value = serde_json::from_str(&crate::manifest::strip_comments(text)).ok()?;
    let map = v.as_object()?;
    Some(
        map.iter()
            .filter_map(|(k, v)| Some((k.to_lowercase(), v.get("message")?.as_str()?.to_string())))
            .collect(),
    )
}

/// Fills in the placeholders of an extension's manifest.
pub struct Localizer {
    /// The message tables to look in, in order.
    tables: Vec<HashMap<String, String>>,
}

impl Localizer {
    /// The tables of the extension in `folder` for the UI languages `ui`.
    pub fn new(folder: &Path, ui: &[String], default_locale: Option<&str>) -> Self {
        let tables = languages_to_try(ui, default_locale)
            .iter()
            .filter_map(|lang| read_messages(folder, lang))
            .collect();
        Self { tables }
    }

    /// Message tables given as they are (tests).
    #[cfg(test)]
    pub fn of_tables(tables: Vec<HashMap<String, String>>) -> Self {
        Self { tables }
    }

    /// The text with its placeholder filled in, or the text as it is (no placeholder, or one found nowhere).
    pub fn text(&self, text: &str) -> String {
        let Some(key) = message_key(text) else {
            return text.to_string();
        };
        let key = key.to_lowercase();
        self.tables
            .iter()
            .find_map(|t| t.get(&key))
            .filter(|m| !m.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| text.to_string())
    }

    /// The manifest's name, description and button title filled in.
    pub fn manifest(&self, m: &mut Manifest) {
        m.name = self.text(&m.name);
        if let Some(d) = &m.description {
            m.description = Some(self.text(d));
        }
        if let Some(a) = &mut m.action
            && let Some(t) = &a.default_title
        {
            a.default_title = Some(self.text(t));
        }
    }
}

/// Fills in the placeholders of the manifest `m` of the extension in `folder` for the UI languages `ui`.
pub fn localize(m: &mut Manifest, folder: &Path, ui: &[String]) {
    if message_key(&m.name).is_none()
        && m.description.as_deref().and_then(message_key).is_none()
        && m.action
            .as_ref()
            .and_then(|a| a.default_title.as_deref())
            .and_then(message_key)
            .is_none()
    {
        return;
    }
    Localizer::new(folder, ui, m.default_locale.as_deref()).manifest(m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placeholder_is_the_whole_text() {
        assert_eq!(message_key("__MSG_extName__"), Some("extName"));
        assert_eq!(message_key(" __MSG_app_name__ "), Some("app_name"));
        assert_eq!(message_key("Bitwarden"), None);
        assert_eq!(message_key("__MSG___"), None);
        assert_eq!(message_key("__MSG_a b__"), None);
    }

    #[test]
    fn the_ui_languages_come_first_then_their_bases_then_the_default() {
        let ui = vec!["nb-NO".to_string(), "en-US".to_string()];
        assert_eq!(
            languages_to_try(&ui, Some("en")),
            ["nb_NO", "nb", "en_US", "en"]
        );
        assert_eq!(languages_to_try(&[], Some("de")), ["de"]);
        assert!(languages_to_try(&[], None).is_empty());
    }

    #[test]
    fn names_are_found_without_regard_to_case_and_an_unknown_one_stays() {
        let en = parse_messages(
            r#"{"extName": {"message": "Bitwarden Password Manager", "description": "x"},
                "appTitle": {"message": "Bitwarden"}}"#,
        )
        .unwrap();
        let nb =
            parse_messages(r#"{"EXTNAME": {"message": "Bitwarden passordbehandler"}}"#).unwrap();
        let l = Localizer::of_tables(vec![nb, en.clone()]);
        assert_eq!(l.text("__MSG_extName__"), "Bitwarden passordbehandler");
        assert_eq!(l.text("__MSG_appTitle__"), "Bitwarden");
        assert_eq!(l.text("__MSG_missing__"), "__MSG_missing__");
        assert_eq!(l.text("Plain"), "Plain");
        assert!(parse_messages("[1]").is_none());
        assert_eq!(
            Localizer::of_tables(vec![en]).text("__MSG_EXTNAME__"),
            "Bitwarden Password Manager"
        );
    }

    #[test]
    fn a_manifest_is_filled_in_from_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let en = dir.path().join("_locales").join("en");
        std::fs::create_dir_all(&en).unwrap();
        std::fs::write(
            en.join("messages.json"),
            "\u{feff}{\"extName\": {\"message\": \"Probe Name\"}, \"tip\": {\"message\": \"Probe tip\"}}",
        )
        .unwrap();
        let mut m = Manifest::parse(
            r#"{"manifest_version":3,"name":"__MSG_extName__","version":"1.0","default_locale":"en",
                "action":{"default_title":"__MSG_tip__"}}"#,
        )
        .unwrap();
        localize(&mut m, dir.path(), &["fr-FR".to_string()]);
        assert_eq!(m.name, "Probe Name");
        assert_eq!(m.action_title(), "Probe tip");
        // A language folder name that is a path is never read.
        assert!(read_messages(dir.path(), "../en").is_none());
    }
}
