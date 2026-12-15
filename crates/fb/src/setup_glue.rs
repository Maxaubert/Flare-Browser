//! The first-run setup (look round H4): when it shows, and how it ends.
//!
//! The page is `ui/setup.slint`, an app page in its own tab (`AppPage::Setup`) in the page area, as Settings is. Its
//! picks go through the same code as Settings > Look (`Ctl::set_appearance`, `set_accent_swatch`,
//! `set_window_look`, `set_material`), so each one is applied at once and saved the same way. This file holds only the
//! flag `setup_done` in `settings.json` and the two ways to end the page (Start browsing, Skip).

use serde_json::json;

use crate::Ctl;
use crate::settings_file::Settings;
use crate::settings_writer;

/// The `settings.json` key: true once the setup was finished or skipped.
pub const DONE_KEY: &str = "setup_done";

/// The keys that say a person already chose a look in this profile (the Look section's own, saved since H2 and H3).
const LOOK_KEYS: [&str; 7] = [
    crate::theme_glue::SETTINGS_KEY,
    crate::theme_glue::ACCENT_KEY,
    crate::theme_glue::TINT_KEY,
    crate::theme_glue::TINT_STRENGTH_KEY,
    crate::theme_glue::MATERIAL_KEY,
    crate::theme_glue::SUN_KEY,
    crate::window_look::SETTINGS_KEY,
];

/// Whether the setup page opens at the start. Never under `--e2e`; not when the flag is set; not for a profile that
/// already has a saved look (it counts as done); not when the file cannot be read (the flag could not be saved, so
/// the page would come back at every start).
pub fn needed(saved: &Settings, e2e: bool) -> bool {
    if e2e {
        return false;
    }
    match saved {
        Settings::Missing => true,
        Settings::Unreadable(_) => false,
        Settings::Read(m) => {
            let done = m.get(DONE_KEY).and_then(|v| v.as_bool()).unwrap_or(false);
            !done
                && !LOOK_KEYS
                    .iter()
                    .any(|k| m.get(*k).is_some_and(|v| !v.is_null()))
        }
    }
}

impl Ctl {
    /// Start browsing, or Skip, or Escape: the flag is written (what was picked stays, it is saved already) and the
    /// setup tab closes.
    pub(crate) fn setup_end(&mut self) {
        let file = self.theme.settings_file().to_path_buf();
        settings_writer::later(
            "the setup flag",
            move || crate::settings_file::update(&file, DONE_KEY, json!(true)),
            |c, e| {
                c.theme.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        let acts = self.shell.close_setup();
        self.apply(acts);
    }

    /// Settings > Look > Run setup again: the setup tab opens (or comes to the front). The flag stays set.
    pub(crate) fn run_setup(&mut self) {
        let acts = self.shell.open_setup();
        self.apply(acts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &tempfile::TempDir) -> std::path::PathBuf {
        dir.path().join(fb_win::names::SETTINGS_FILE)
    }

    #[test]
    fn a_new_profile_gets_the_setup_and_the_flag_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        assert!(needed(&crate::settings_file::read(&f), false));
        // Other settings alone do not count as a chosen look.
        crate::settings_file::update(&f, "sleep", json!({"on": true})).unwrap();
        assert!(needed(&crate::settings_file::read(&f), false));
        crate::settings_file::update(&f, DONE_KEY, json!(true)).unwrap();
        assert!(!needed(&crate::settings_file::read(&f), false));
        // A false flag is not done.
        crate::settings_file::update(&f, DONE_KEY, json!(false)).unwrap();
        assert!(needed(&crate::settings_file::read(&f), false));
    }

    #[test]
    fn never_under_e2e_and_never_for_a_saved_look() {
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        assert!(!needed(&crate::settings_file::read(&f), true), "e2e");
        for key in LOOK_KEYS {
            let dir = tempfile::tempdir().unwrap();
            let f = file(&dir);
            crate::settings_file::update(&f, key, json!("x")).unwrap();
            assert!(!needed(&crate::settings_file::read(&f), false), "{key}");
        }
        // A key set to null is nothing saved.
        crate::settings_file::update(&f, crate::theme_glue::ACCENT_KEY, serde_json::Value::Null)
            .unwrap();
        assert!(needed(&crate::settings_file::read(&f), false));
    }

    #[test]
    fn a_file_that_cannot_be_read_does_not_ask() {
        assert!(!needed(&Settings::Unreadable("locked".into()), false));
    }

    #[test]
    fn the_picks_the_setup_makes_are_the_looks_own_settings() {
        // The setup saves nothing of its own but the flag: a pick is read back as the Look section reads it, and
        // then the profile counts as done even without the flag.
        let dir = tempfile::tempdir().unwrap();
        let f = file(&dir);
        crate::theme_glue::save(&f, fb_theme::look::Appearance::Cream).unwrap();
        crate::settings_file::update(&f, crate::theme_glue::ACCENT_KEY, json!("#3d8bfd")).unwrap();
        crate::window_look::save(&f, fb_theme::look::WindowLook::Quiet).unwrap();
        crate::settings_file::update(&f, crate::theme_glue::MATERIAL_KEY, json!("mica")).unwrap();
        let t = crate::theme_glue::ThemeUi::new(dir.path());
        assert_eq!(t.appearance, fb_theme::look::Appearance::Cream);
        assert_eq!(t.custom.accent, Some([0x3d, 0x8b, 0xfd]));
        assert_eq!(t.custom.material, fb_theme::custom::Material::Mica);
        assert_eq!(
            crate::window_look::read(&f),
            fb_theme::look::WindowLook::Quiet
        );
        assert!(!needed(&crate::settings_file::read(&f), false));
    }
}
