//! The settings page's list of sections (look round H3): one place for the numbers. The list at the page's left
//! (`SettingsSections.names` in `settings.slint`) has these ten entries in this order. Eight are drawn by the settings
//! page itself (its `section` is the entry's number); Privacy and Shield and Extensions are the pages that had their
//! own buttons, shown in the same frame.

#[allow(dead_code)] // named so the list reads whole; tests use them
pub const LOOK: i32 = 0;
pub const LAYOUT: i32 = 1;
#[allow(dead_code)] // named so the list reads whole; tests use them
pub const TABS: i32 = 2;
#[allow(dead_code)] // named so the list reads whole; tests use them
pub const NEW_TAB: i32 = 3;
#[allow(dead_code)] // named so the list reads whole; tests use them
pub const SEARCH: i32 = 4;
pub const SHIELD: i32 = 5;
pub const EXTENSIONS: i32 = 6;
pub const TERMINAL: i32 = 7;
pub const KEYBOARD: i32 = 8;
#[allow(dead_code)] // named so the list reads whole; tests use them
pub const ADVANCED: i32 = 9;

/// The names, in the list's order.
pub const SECTIONS: [&str; 10] = [
    "Look",
    "Layout",
    "Tabs",
    "New tab",
    "Search and Downloads",
    "Privacy and Shield",
    "Extensions",
    "Terminal and AI",
    "Keyboard",
    "Advanced",
];

/// Whether the entry is one of the two pages shown beside the list (not drawn by the settings page).
#[allow(dead_code)] // the pictures and tests skip the two pages
pub fn is_page(i: i32) -> bool {
    i == SHIELD || i == EXTENSIONS
}

/// Whether the terminal's and the quick message bar's key rows are on screen (the Keyboard section of the open page):
/// the wait for a new key and the line under it end when they are not.
pub fn keys_shown(settings_open: bool, sub: i32) -> bool {
    settings_open && sub == KEYBOARD
}

/// Whether the "Start with" row is on screen (the Terminal and AI section of the open page).
pub fn start_shown(settings_open: bool, sub: i32) -> bool {
    settings_open && sub == TERMINAL
}

/// The settings page's own section for an entry of the list (the entry's number, kept inside the list).
pub fn own_section(i: i32) -> i32 {
    i.clamp(0, SECTIONS.len() as i32 - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::ComponentHandle;

    #[test]
    fn the_list_in_the_window_has_these_names_in_this_order() {
        let _ = slint::platform::set_platform(Box::new(crate::layout_test::Headless));
        let app = crate::AppWindow::new().expect("the window");
        let names = slint::Model::iter(&app.global::<crate::SettingsSections>().get_names())
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, SECTIONS);
    }

    #[test]
    fn the_numbers_name_their_entries() {
        assert_eq!(SECTIONS[LOOK as usize], "Look");
        assert_eq!(SECTIONS[LAYOUT as usize], "Layout");
        assert_eq!(SECTIONS[TABS as usize], "Tabs");
        assert_eq!(SECTIONS[NEW_TAB as usize], "New tab");
        assert_eq!(SECTIONS[SEARCH as usize], "Search and Downloads");
        assert_eq!(SECTIONS[SHIELD as usize], "Privacy and Shield");
        assert_eq!(SECTIONS[EXTENSIONS as usize], "Extensions");
        assert_eq!(SECTIONS[TERMINAL as usize], "Terminal and AI");
        assert_eq!(SECTIONS[KEYBOARD as usize], "Keyboard");
        assert_eq!(SECTIONS[ADVANCED as usize], "Advanced");
        assert!(is_page(SHIELD) && is_page(EXTENSIONS) && !is_page(LOOK));
        assert!(
            keys_shown(true, KEYBOARD)
                && !keys_shown(true, TERMINAL)
                && !keys_shown(false, KEYBOARD)
        );
        assert!(start_shown(true, TERMINAL) && !start_shown(true, KEYBOARD));
        assert_eq!(own_section(-3), 0);
        assert_eq!(own_section(40), 9);
    }
}
