//! An extension's `manifest.json`: the fields the browser needs to install it, show its button and open its
//! popup (spec section 12). Unknown fields are ignored; the browser engine reads the whole file itself.
//!
//! Only Manifest V3 is accepted: the engine (WebView2, like Chrome and Edge) no longer runs V2 extensions.
//!
//! Like Chrome, a manifest may hold `//` and `/* */` comments outside strings; they are dropped before the
//! JSON is read ([`strip_comments`]).

use std::path::Path;

use serde::Deserialize;

/// The name of the manifest file in an extension's folder.
pub const MANIFEST_FILE: &str = "manifest.json";

/// The largest manifest read (a real one is a few kB).
const MANIFEST_MAX: u64 = 1024 * 1024;

/// Why a manifest is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestError {
    /// The folder has no `manifest.json`, or it could not be read.
    Missing(String),
    /// The file is larger than [`MANIFEST_MAX`].
    TooLarge,
    /// The text is not JSON of the expected shape.
    Json(String),
    /// A required field is missing or empty.
    Field(&'static str),
    /// `manifest_version` is not 3.
    Version(u64),
    /// A path in the manifest leaves the extension's folder or is not a plain relative path.
    BadPath(String),
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManifestError::Missing(e) => write!(f, "no readable manifest.json: {e}"),
            ManifestError::TooLarge => write!(f, "manifest.json is too large"),
            ManifestError::Json(e) => write!(f, "manifest.json is not valid: {e}"),
            ManifestError::Field(name) => write!(f, "manifest.json has no {name}"),
            ManifestError::Version(v) => {
                write!(f, "manifest_version {v} is not supported (only 3)")
            }
            ManifestError::BadPath(p) => write!(f, "manifest.json names a bad path: {p}"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// The `background` key of a V3 manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Background {
    pub service_worker: Option<String>,
    /// `"module"` when the worker is an ES module.
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

/// One entry of `content_scripts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ContentScript {
    #[serde(default)]
    pub matches: Vec<String>,
    #[serde(default)]
    pub js: Vec<String>,
    #[serde(default)]
    pub css: Vec<String>,
    pub run_at: Option<String>,
}

/// The `action` key: the toolbar button.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Action {
    pub default_popup: Option<String>,
    pub default_title: Option<String>,
    /// One path, or sizes to paths (`{"16": "icon16.png"}`).
    #[serde(default)]
    pub default_icon: Option<serde_json::Value>,
}

/// `options_ui`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct OptionsUi {
    pub page: Option<String>,
}

#[derive(Deserialize)]
struct Raw {
    manifest_version: Option<u64>,
    name: Option<String>,
    version: Option<String>,
    description: Option<String>,
    background: Option<Background>,
    #[serde(default)]
    content_scripts: Vec<ContentScript>,
    action: Option<Action>,
    #[serde(default)]
    permissions: Vec<serde_json::Value>,
    #[serde(default)]
    host_permissions: Vec<String>,
    options_page: Option<String>,
    options_ui: Option<OptionsUi>,
    key: Option<String>,
    default_locale: Option<String>,
    #[serde(default)]
    icons: Option<serde_json::Value>,
}

/// A checked V3 manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// As written: it may be a `__MSG_name__` placeholder that `_locales` fills in.
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub background: Option<Background>,
    pub content_scripts: Vec<ContentScript>,
    pub action: Option<Action>,
    /// API permissions (`"storage"`, `"tabs"`). Non-string entries are left out.
    pub permissions: Vec<String>,
    pub host_permissions: Vec<String>,
    /// The options page, from `options_ui.page` or the older `options_page`.
    pub options_page: Option<String>,
    /// The public key (base64) that fixes the extension's id, when the manifest has one.
    pub key: Option<String>,
    pub default_locale: Option<String>,
    /// The extension's icons by size (`icons`), paths checked like the others (bad ones are left out).
    pub icons: Vec<(u32, String)>,
}

/// Sizes to paths from an icon value: one path (size 0, any size) or an object of sizes. Paths that leave the
/// extension, and sizes that are not numbers, are left out.
fn icon_list(v: Option<&serde_json::Value>) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = match v {
        Some(serde_json::Value::String(p)) => vec![(0, p.clone())],
        Some(serde_json::Value::Object(m)) => m
            .iter()
            .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?.to_string())))
            .collect(),
        _ => Vec::new(),
    };
    out.retain(|(_, p)| relative_path_ok(p));
    out.sort();
    out
}

/// The icon closest to `want` pixels: the smallest at least that large, else the largest.
pub fn pick_icon(list: &[(u32, String)], want: u32) -> Option<&str> {
    list.iter()
        .find(|(size, _)| *size >= want)
        .or_else(|| list.last())
        .map(|(_, p)| p.as_str())
}

impl Manifest {
    /// Parses and checks the text of a `manifest.json`.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        // A manifest may start with a byte-order mark (Chrome accepts it).
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let raw: Raw = serde_json::from_str(&strip_comments(text))
            .map_err(|e| ManifestError::Json(e.to_string()))?;
        let version_number = raw
            .manifest_version
            .ok_or(ManifestError::Field("manifest_version"))?;
        if version_number != 3 {
            return Err(ManifestError::Version(version_number));
        }
        let name = non_empty(raw.name).ok_or(ManifestError::Field("name"))?;
        let version = non_empty(raw.version).ok_or(ManifestError::Field("version"))?;
        if !version_ok(&version) {
            return Err(ManifestError::Field(
                "version (1 to 4 dot-separated numbers)",
            ));
        }
        let options_page = raw
            .options_ui
            .and_then(|o| o.page)
            .or(raw.options_page)
            .and_then(|p| non_empty(Some(p)));
        let m = Manifest {
            name,
            version,
            description: raw.description,
            background: raw.background,
            content_scripts: raw.content_scripts,
            action: raw.action,
            permissions: raw
                .permissions
                .into_iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            host_permissions: raw.host_permissions,
            options_page,
            key: raw.key,
            default_locale: raw.default_locale,
            icons: icon_list(raw.icons.as_ref()),
        };
        for p in m.own_paths() {
            if !relative_path_ok(p) {
                return Err(ManifestError::BadPath(p.to_string()));
            }
        }
        Ok(m)
    }

    /// Reads and checks `<folder>\manifest.json`.
    pub fn read_dir(folder: &Path) -> Result<Self, ManifestError> {
        Self::parse(&read_manifest_text(folder)?)
    }

    /// The popup page of the toolbar button, as a path inside the extension (`popup.html`).
    pub fn popup(&self) -> Option<&str> {
        self.action
            .as_ref()
            .and_then(|a| a.default_popup.as_deref())
            .filter(|p| !p.is_empty())
    }

    /// The toolbar button's icon for about `want` pixels: the action's own, else the extension's.
    pub fn action_icon(&self, want: u32) -> Option<String> {
        let own = self
            .action
            .as_ref()
            .map(|a| icon_list(a.default_icon.as_ref()))
            .unwrap_or_default();
        pick_icon(&own, want)
            .or_else(|| pick_icon(&self.icons, want))
            .map(str::to_string)
    }

    /// The toolbar button's title: the action's, else the extension's name.
    pub fn action_title(&self) -> &str {
        self.action
            .as_ref()
            .and_then(|a| a.default_title.as_deref())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(&self.name)
    }

    /// The service worker's script, when the extension has one.
    pub fn service_worker(&self) -> Option<&str> {
        self.background
            .as_ref()
            .and_then(|b| b.service_worker.as_deref())
            .filter(|p| !p.is_empty())
    }

    /// Every file path the manifest names inside the extension.
    fn own_paths(&self) -> Vec<&str> {
        let mut out = Vec::new();
        out.extend(self.service_worker());
        out.extend(self.popup());
        out.extend(self.options_page.as_deref());
        for cs in &self.content_scripts {
            out.extend(cs.js.iter().map(String::as_str));
            out.extend(cs.css.iter().map(String::as_str));
        }
        out
    }
}

/// The text of `<folder>\manifest.json`, refused when it is larger than [`MANIFEST_MAX`]. The size is
/// checked before the read and the read stops one byte past the limit, so a file that grows meanwhile is
/// refused too.
pub fn read_manifest_text(folder: &Path) -> Result<String, ManifestError> {
    use std::io::Read;
    let path = folder.join(MANIFEST_FILE);
    let meta = std::fs::metadata(&path).map_err(|e| ManifestError::Missing(e.to_string()))?;
    if meta.len() > MANIFEST_MAX {
        return Err(ManifestError::TooLarge);
    }
    let file = std::fs::File::open(&path).map_err(|e| ManifestError::Missing(e.to_string()))?;
    let mut text = String::new();
    file.take(MANIFEST_MAX + 1)
        .read_to_string(&mut text)
        .map_err(|e| ManifestError::Missing(e.to_string()))?;
    if text.len() as u64 > MANIFEST_MAX {
        return Err(ManifestError::TooLarge);
    }
    Ok(text)
}

/// Drops `//` line comments and `/* */` block comments that are outside JSON strings, as Chrome does for a
/// manifest. Each comment becomes one space (a block comment keeps its line breaks), so a JSON error still
/// names the right line. An unclosed block comment runs to the end.
pub fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                out.push(' ');
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                out.push(' ');
                let mut last = '\0';
                for n in chars.by_ref() {
                    if n == '\n' {
                        out.push('\n');
                    }
                    if last == '*' && n == '/' {
                        break;
                    }
                    last = n;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|v| !v.trim().is_empty())
}

/// Chrome's rule: one to four dot-separated integers, each 0 to 65535, with no leading zero.
pub fn version_ok(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    (1..=4).contains(&parts.len())
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 5
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
                && p.parse::<u32>().is_ok_and(|n| n <= 65535)
        })
}

/// A path inside the extension: relative, no `..`, no drive, no backslash tricks. A leading `/` is allowed
/// (Chrome reads `/popup.html` as the extension's root).
pub fn relative_path_ok(p: &str) -> bool {
    let p = p.strip_prefix('/').unwrap_or(p);
    !p.is_empty()
        && !p.contains('\\')
        && !p.contains(':')
        && !p.contains('\0')
        && p.split('/')
            .all(|seg| seg != ".." && seg != "." && !seg.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{
        "manifest_version": 3,
        "name": "fb ext probe",
        "version": "1.0.0",
        "background": {"service_worker": "sw.js"},
        "content_scripts": [{"matches": ["http://*/*"], "js": ["content.js"], "run_at": "document_end"}],
        "action": {"default_popup": "popup.html", "default_title": "Probe"},
        "permissions": ["storage", "tabs", {"odd": 1}],
        "host_permissions": ["<all_urls>"],
        "options_ui": {"page": "options.html"}
    }"#;

    #[test]
    fn a_v3_manifest_gives_its_popup_worker_and_permissions() {
        let m = Manifest::parse(GOOD).unwrap();
        assert_eq!(m.name, "fb ext probe");
        assert_eq!(m.version, "1.0.0");
        assert_eq!(m.popup(), Some("popup.html"));
        assert_eq!(m.service_worker(), Some("sw.js"));
        assert_eq!(m.permissions, ["storage", "tabs"]);
        assert_eq!(m.host_permissions, ["<all_urls>"]);
        assert_eq!(m.content_scripts[0].js, ["content.js"]);
        assert_eq!(m.options_page.as_deref(), Some("options.html"));
        assert_eq!(m.key, None);
    }

    #[test]
    fn a_byte_order_mark_and_a_localised_name_are_accepted() {
        let m = Manifest::parse(
            "\u{feff}{\"manifest_version\":3,\"name\":\"__MSG_appName__\",\"version\":\"4.9.1.2\",\"default_locale\":\"en\"}",
        )
        .unwrap();
        assert_eq!(m.name, "__MSG_appName__");
        assert_eq!(m.default_locale.as_deref(), Some("en"));
        assert_eq!(m.popup(), None);
        assert_eq!(m.service_worker(), None);
    }

    #[test]
    fn bad_manifests_are_refused_with_the_reason() {
        let cases: &[(&str, ManifestError)] = &[
            ("not json", ManifestError::Json(String::new())),
            ("[]", ManifestError::Json(String::new())),
            (
                r#"{"name":"a","version":"1"}"#,
                ManifestError::Field("manifest_version"),
            ),
            (
                r#"{"manifest_version":2,"name":"a","version":"1"}"#,
                ManifestError::Version(2),
            ),
            (
                r#"{"manifest_version":3,"version":"1"}"#,
                ManifestError::Field("name"),
            ),
            (
                r#"{"manifest_version":3,"name":"  ","version":"1"}"#,
                ManifestError::Field("name"),
            ),
            (
                r#"{"manifest_version":3,"name":"a"}"#,
                ManifestError::Field("version"),
            ),
        ];
        for (text, want) in cases {
            let got = Manifest::parse(text).unwrap_err();
            match (want, &got) {
                (ManifestError::Json(_), ManifestError::Json(_)) => {}
                _ => assert_eq!(&got, want, "{text}"),
            }
        }
    }

    #[test]
    fn the_button_icon_and_title_come_from_the_action_else_the_extension() {
        let m = Manifest::parse(
            r#"{"manifest_version":3,"name":"N","version":"1",
                "icons":{"16":"i16.png","128":"i128.png","x":"bad.png","48":"../up.png"},
                "action":{"default_icon":{"32":"a32.png","16":"a16.png"},"default_title":"T"}}"#,
        )
        .unwrap();
        assert_eq!(m.action_icon(24).as_deref(), Some("a32.png"));
        assert_eq!(m.action_icon(64).as_deref(), Some("a32.png"));
        assert_eq!(m.action_title(), "T");
        assert_eq!(
            m.icons,
            vec![(16, "i16.png".into()), (128, "i128.png".into())]
        );
        let m = Manifest::parse(
            r#"{"manifest_version":3,"name":"N","version":"1","icons":{"16":"i16.png","128":"i128.png"},"action":{}}"#,
        )
        .unwrap();
        assert_eq!(m.action_icon(32).as_deref(), Some("i128.png"));
        assert_eq!(m.action_title(), "N");
        let m = Manifest::parse(
            r#"{"manifest_version":3,"name":"N","version":"1","action":{"default_icon":"one.png"}}"#,
        )
        .unwrap();
        assert_eq!(m.action_icon(32).as_deref(), Some("one.png"));
        let m = Manifest::parse(r#"{"manifest_version":3,"name":"N","version":"1"}"#).unwrap();
        assert_eq!(m.action_icon(32), None);
    }

    #[test]
    fn a_version_must_be_chromes_dotted_numbers() {
        for good in ["1", "1.0", "1.2.3.4", "0.0.1", "65535"] {
            assert!(version_ok(good), "{good}");
        }
        for bad in [
            "",
            "1.",
            ".1",
            "1.2.3.4.5",
            "01",
            "1.a",
            "65536",
            "-1",
            "1 .2",
        ] {
            assert!(!version_ok(bad), "{bad}");
        }
    }

    #[test]
    fn paths_that_leave_the_folder_are_refused() {
        for bad in [
            "../x.js",
            "a/../../x.js",
            "C:/x.js",
            "c:x.js",
            "a\\b.js",
            "a//b.js",
            "./a.js",
            "/",
        ] {
            let text = format!(
                r#"{{"manifest_version":3,"name":"a","version":"1","background":{{"service_worker":{}}}}}"#,
                serde_json::to_string(bad).unwrap()
            );
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::BadPath(_))),
                "{bad}"
            );
        }
        assert!(relative_path_ok("/popup.html"));
        assert!(relative_path_ok("ui/popup.html"));
    }

    #[test]
    fn a_folder_is_read_and_a_missing_or_huge_manifest_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            Manifest::read_dir(dir.path()),
            Err(ManifestError::Missing(_))
        ));
        std::fs::write(dir.path().join(MANIFEST_FILE), GOOD).unwrap();
        assert_eq!(Manifest::read_dir(dir.path()).unwrap().name, "fb ext probe");
        let big = " ".repeat(MANIFEST_MAX as usize + 1);
        std::fs::write(dir.path().join(MANIFEST_FILE), big).unwrap();
        assert_eq!(
            Manifest::read_dir(dir.path()).unwrap_err(),
            ManifestError::TooLarge
        );
    }

    #[test]
    fn comments_outside_strings_are_dropped_and_strings_kept() {
        let text = r#"{
            // The probe's manifest.
            "manifest_version": 3, /* three */
            "name": "a // not a comment /* nor this */",
            "version": "1.0",
            "content_scripts": [{"matches": ["https://*/*"], "js": ["c.js"]}],
            "description": "a \"quoted // part\" here" /* a
            block over lines */
        }"#;
        let m = Manifest::parse(text).unwrap();
        assert_eq!(m.name, "a // not a comment /* nor this */");
        assert_eq!(m.content_scripts[0].matches, ["https://*/*"]);
        assert_eq!(m.description.as_deref(), Some("a \"quoted // part\" here"));
        // Line breaks stay, so an error still names the right line.
        assert_eq!(strip_comments("1 /* a\nb */ 2").lines().count(), 2);
        assert_eq!(strip_comments("[1, // x\n2]"), "[1,  \n2]");
        assert_eq!(strip_comments("\"/*\" /* open"), "\"/*\"  ");
        assert_eq!(strip_comments("a/b"), "a/b");
    }
}
