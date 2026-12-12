//! The browser's chord table (the idea of Flare's `flare-tabs/src/keymap.rs`, written new for page tabs):
//! one table, read by the page's key hook (a key the app takes never reaches the page) and by the window's
//! own key handler, so a chord does the same thing wherever the keyboard is. Pure: a key is its Win32
//! virtual-key code and its modifiers.
//!
//! Ctrl+D (bookmark) and Ctrl+H (history) came with PR 5; Ctrl+F (find), F3 and Shift+F3 (the next and the
//! previous match) and Ctrl+J (downloads) with PR 6, so the page never opens its own find for them. Ctrl+` (the
//! terminal panel) came with PR 8, Ctrl+, (the settings page) with PR 24.

/// A key press: the Win32 virtual-key code and the modifiers held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub vk: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Key {
    pub fn new(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self {
            vk,
            ctrl,
            shift,
            alt,
        }
    }
}

/// What a chord does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chord {
    /// Ctrl+T.
    NewTab,
    /// Ctrl+W, Ctrl+F4.
    CloseTab,
    /// Ctrl+Shift+T: the tab closed last comes back.
    ReopenTab,
    /// Ctrl+Tab: the walk of the used list (most recent first).
    NextTab,
    /// Ctrl+Shift+Tab.
    PrevTab,
    /// Ctrl+PageDown: the next tab in list order.
    NextInOrder,
    /// Ctrl+PageUp.
    PrevInOrder,
    /// Ctrl+1..9 (9 is the last tab).
    Jump(u8),
    /// Ctrl+L, Alt+D, F6: the address field holds the keys, its text selected.
    Address,
    /// Ctrl+R, F5, Ctrl+Shift+R, the keyboard's Refresh key.
    Reload,
    /// Alt+Left, the keyboard's Back key.
    Back,
    /// Alt+Right, the keyboard's Forward key.
    Forward,
    /// Ctrl+D: the page in front is bookmarked, or its bookmark removed.
    Bookmark,
    /// Ctrl+H: the history page opens, or closes.
    History,
    /// Ctrl+F: the find bar opens (or its field takes the keys again).
    Find,
    /// F3: the next match (the find bar opens when it is closed).
    FindNext,
    /// Shift+F3: the match before.
    FindPrevious,
    /// Ctrl+J: the downloads list opens, or closes.
    Downloads,
    /// Ctrl+` (the key left of 1): the terminal panel opens, or hides.
    Terminal,
    /// Ctrl+, (PR 24): the settings page opens, or closes.
    Settings,
}

/// Win32 virtual-key codes the table uses.
pub mod vk {
    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const ESCAPE: u32 = 0x1B;
    pub const DELETE: u32 = 0x2E;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const KEY_0: u32 = 0x30;
    pub const KEY_1: u32 = 0x31;
    pub const KEY_9: u32 = 0x39;
    pub const D: u32 = 0x44;
    pub const F: u32 = 0x46;
    pub const H: u32 = 0x48;
    pub const J: u32 = 0x4A;
    pub const L: u32 = 0x4C;
    pub const R: u32 = 0x52;
    pub const T: u32 = 0x54;
    pub const W: u32 = 0x57;
    pub const F3: u32 = 0x72;
    pub const F4: u32 = 0x73;
    pub const F5: u32 = 0x74;
    pub const F6: u32 = 0x75;
    pub const BROWSER_BACK: u32 = 0xA6;
    pub const BROWSER_FORWARD: u32 = 0xA7;
    pub const BROWSER_REFRESH: u32 = 0xA8;
    pub const CONTROL: u32 = 0x11;
    /// The key left of 1 (` and ~ on a US layout): VK_OEM_3. In the chord table it means that physical key on
    /// every layout ([`layout_free_vk`]).
    pub const OEM_3: u32 = 0xC0;
    /// The comma key (VK_OEM_COMMA), the settings page's chord.
    pub const OEM_COMMA: u32 = 0xBC;
}

/// The scan code of the key left of 1 (`KeyCode::Backquote`), the same on every layout.
pub const BACKQUOTE_SCAN: u32 = 0x29;

/// The virtual-key code the chord table reads for a key the page saw: the key left of 1 is [`vk::OEM_3`] by its scan
/// code whatever the layout calls it (VK_OEM_5 on a Nordic layout), and a key the layout calls VK_OEM_3 elsewhere
/// (the Ø key on a Norwegian layout) is no chord key (0). A key with no scan code (made up by a program) keeps its
/// code.
pub fn layout_free_vk(vk: u32, scan: u32, extended: bool) -> u32 {
    if scan == 0 {
        vk
    } else if scan == BACKQUOTE_SCAN && !extended {
        vk::OEM_3
    } else if vk == vk::OEM_3 {
        0
    } else {
        vk
    }
}

/// The chord a key press is, if it is one.
pub fn chord_of(k: &Key) -> Option<Chord> {
    let (c, s, a) = (k.ctrl, k.shift, k.alt);
    let chord = match k.vk {
        vk::T if c && !s && !a => Chord::NewTab,
        vk::T if c && s && !a => Chord::ReopenTab,
        vk::W | vk::F4 if c && !s && !a => Chord::CloseTab,
        vk::TAB if c && !a => {
            if s {
                Chord::PrevTab
            } else {
                Chord::NextTab
            }
        }
        vk::NEXT if c && !s && !a => Chord::NextInOrder,
        vk::PRIOR if c && !s && !a => Chord::PrevInOrder,
        n @ vk::KEY_1..=vk::KEY_9 if c && !s && !a => Chord::Jump((n - vk::KEY_0) as u8),
        vk::L if c && !s && !a => Chord::Address,
        vk::D if a && !c && !s => Chord::Address,
        vk::D if c && !s && !a => Chord::Bookmark,
        vk::H if c && !s && !a => Chord::History,
        vk::F if c && !s && !a => Chord::Find,
        vk::J if c && !s && !a => Chord::Downloads,
        vk::OEM_3 if c && !s && !a => Chord::Terminal,
        vk::OEM_COMMA if c && !s && !a => Chord::Settings,
        vk::F3 if !c && !a => {
            if s {
                Chord::FindPrevious
            } else {
                Chord::FindNext
            }
        }
        vk::F6 if !c && !s && !a => Chord::Address,
        vk::R if c && !a => Chord::Reload,
        vk::F5 if !s && !a => Chord::Reload,
        vk::BROWSER_REFRESH => Chord::Reload,
        vk::LEFT if a && !c && !s => Chord::Back,
        vk::RIGHT if a && !c && !s => Chord::Forward,
        vk::BROWSER_BACK => Chord::Back,
        vk::BROWSER_FORWARD => Chord::Forward,
        _ => return None,
    };
    Some(chord)
}

/// Whether a held key's autorepeat acts again. A held Ctrl+Tab keeps walking; a held Ctrl+T or Ctrl+W would
/// open or close a tab per repeat, so only the first press counts.
pub fn repeats(chord: Chord) -> bool {
    !matches!(
        chord,
        Chord::NewTab
            | Chord::CloseTab
            | Chord::ReopenTab
            | Chord::Address
            | Chord::Bookmark
            | Chord::History
            | Chord::Find
            | Chord::Downloads
            | Chord::Terminal
            | Chord::Settings
    )
}

/// The virtual-key code of a key as Slint names it (`KeyEvent.text`): a letter or a digit, Tab, the arrows,
/// the page keys and F1 to F12. Slint's special keys are private-use characters (`Key.F1` is U+F704). A
/// control character for a letter (Ctrl+T as U+0014) is read as the letter.
pub fn vk_of_slint(text: &str) -> Option<u32> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let code = ch as u32;
    match ch {
        'a'..='z' => Some(code - 'a' as u32 + 0x41),
        'A'..='Z' | '0'..='9' => Some(code),
        '\t' | '\u{19}' => Some(vk::TAB),
        '\r' | '\n' => Some(vk::RETURN),
        '\u{1b}' => Some(vk::ESCAPE),
        // Slint's own Backspace and Delete: never read as Ctrl+H.
        '\u{8}' => Some(vk::BACK),
        '\u{7f}' => Some(vk::DELETE),
        '\u{F700}' => Some(vk::UP),
        '\u{F701}' => Some(vk::DOWN),
        '\u{F702}' => Some(vk::LEFT),
        '\u{F703}' => Some(vk::RIGHT),
        '\u{F704}'..='\u{F70F}' => Some(0x70 + (code - 0xF704)),
        '\u{F72C}' => Some(vk::PRIOR),
        '\u{F72D}' => Some(vk::NEXT),
        '`' | '~' => Some(vk::OEM_3),
        ',' => Some(vk::OEM_COMMA),
        // Ctrl+letter as a control character (U+0001 is A); Tab, Return and the like are matched above.
        '\u{1}'..='\u{1a}' => Some(code - 1 + 0x41),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctrl(vk: u32) -> Key {
        Key::new(vk, true, false, false)
    }

    #[test]
    fn the_tab_keys() {
        assert_eq!(chord_of(&ctrl(vk::T)), Some(Chord::NewTab));
        assert_eq!(chord_of(&ctrl(vk::W)), Some(Chord::CloseTab));
        assert_eq!(chord_of(&ctrl(vk::F4)), Some(Chord::CloseTab));
        assert_eq!(
            chord_of(&Key::new(vk::T, true, true, false)),
            Some(Chord::ReopenTab)
        );
        assert_eq!(chord_of(&Key::new(vk::T, true, true, true)), None);
        assert_eq!(chord_of(&ctrl(vk::TAB)), Some(Chord::NextTab));
        assert_eq!(
            chord_of(&Key::new(vk::TAB, true, true, false)),
            Some(Chord::PrevTab)
        );
        assert_eq!(chord_of(&ctrl(vk::NEXT)), Some(Chord::NextInOrder));
        assert_eq!(chord_of(&ctrl(vk::PRIOR)), Some(Chord::PrevInOrder));
        for n in 1..=9u8 {
            assert_eq!(
                chord_of(&ctrl(vk::KEY_0 + u32::from(n))),
                Some(Chord::Jump(n))
            );
        }
        assert_eq!(chord_of(&ctrl(vk::KEY_0)), None);
    }

    #[test]
    fn the_navigation_keys() {
        assert_eq!(chord_of(&ctrl(vk::L)), Some(Chord::Address));
        assert_eq!(
            chord_of(&Key::new(vk::D, false, false, true)),
            Some(Chord::Address)
        );
        assert_eq!(
            chord_of(&Key::new(vk::F6, false, false, false)),
            Some(Chord::Address)
        );
        assert_eq!(chord_of(&ctrl(vk::R)), Some(Chord::Reload));
        assert_eq!(
            chord_of(&Key::new(vk::R, true, true, false)),
            Some(Chord::Reload)
        );
        assert_eq!(
            chord_of(&Key::new(vk::F5, false, false, false)),
            Some(Chord::Reload)
        );
        assert_eq!(
            chord_of(&Key::new(vk::LEFT, false, false, true)),
            Some(Chord::Back)
        );
        assert_eq!(
            chord_of(&Key::new(vk::RIGHT, false, false, true)),
            Some(Chord::Forward)
        );
        assert_eq!(
            chord_of(&Key::new(vk::BROWSER_BACK, false, false, false)),
            Some(Chord::Back)
        );
    }

    #[test]
    fn plain_keys_and_later_chords_stay_with_the_page() {
        for k in [
            Key::new(vk::T, false, false, false),
            Key::new(vk::LEFT, false, false, false),
            Key::new(vk::LEFT, true, false, false),
            Key::new(vk::TAB, false, false, false),
            Key::new(vk::ESCAPE, false, false, false),
            // Ctrl+Shift+D, Ctrl+Shift+H, Ctrl+Shift+F, Ctrl+F3 and plain F are not chords.
            Key::new(vk::D, true, true, false),
            Key::new(vk::F, true, true, false),
            Key::new(vk::F, false, false, false),
            ctrl(vk::F3),
            Key::new(vk::H, true, true, false),
            // Ctrl+Alt is AltGr on many layouts: never a chord.
            Key::new(vk::T, true, false, true),
            Key::new(vk::TAB, true, false, true),
        ] {
            assert_eq!(chord_of(&k), None, "{k:?}");
        }
    }

    #[test]
    fn only_some_chords_repeat() {
        assert!(repeats(Chord::NextTab));
        assert!(repeats(Chord::Reload));
        assert!(!repeats(Chord::NewTab));
        assert!(!repeats(Chord::CloseTab));
        assert!(!repeats(Chord::ReopenTab));
        assert!(!repeats(Chord::Bookmark));
        assert!(!repeats(Chord::History));
    }

    #[test]
    fn the_bookmark_and_history_keys() {
        assert_eq!(chord_of(&ctrl(vk::D)), Some(Chord::Bookmark));
        assert_eq!(chord_of(&ctrl(vk::H)), Some(Chord::History));
        // Alt+D stays the address field's.
        assert_eq!(
            chord_of(&Key::new(vk::D, false, false, true)),
            Some(Chord::Address)
        );
    }

    #[test]
    fn the_find_and_downloads_keys() {
        assert_eq!(chord_of(&ctrl(vk::F)), Some(Chord::Find));
        assert_eq!(chord_of(&ctrl(vk::J)), Some(Chord::Downloads));
        assert_eq!(
            chord_of(&Key::new(vk::F3, false, false, false)),
            Some(Chord::FindNext)
        );
        assert_eq!(
            chord_of(&Key::new(vk::F3, false, true, false)),
            Some(Chord::FindPrevious)
        );
        // A held F3 walks the matches; a held Ctrl+F or Ctrl+J acts once.
        assert!(repeats(Chord::FindNext));
        assert!(!repeats(Chord::Find));
        assert!(!repeats(Chord::Downloads));
        assert!(!repeats(Chord::Terminal));
        assert!(!repeats(Chord::Settings));
        assert_eq!(chord_of(&ctrl(vk::OEM_COMMA)), Some(Chord::Settings));
        assert_eq!(vk_of_slint(","), Some(vk::OEM_COMMA));
        assert_eq!(chord_of(&ctrl(vk::OEM_3)), Some(Chord::Terminal));
        assert_eq!(vk_of_slint("`"), Some(vk::OEM_3));
        assert_eq!(chord_of(&Key::new(vk::OEM_3, false, false, false)), None);
    }

    #[test]
    fn the_terminal_key_is_the_key_left_of_1_on_every_layout() {
        // US: VK_OEM_3 on scan 0x29.
        assert_eq!(layout_free_vk(vk::OEM_3, BACKQUOTE_SCAN, false), vk::OEM_3);
        // Norwegian: the key left of 1 is VK_OEM_5, and VK_OEM_3 is the Ø key (scan 0x27).
        assert_eq!(layout_free_vk(0xDC, BACKQUOTE_SCAN, false), vk::OEM_3);
        assert_eq!(layout_free_vk(vk::OEM_3, 0x27, false), 0);
        assert_eq!(
            chord_of(&ctrl(layout_free_vk(vk::OEM_3, 0x27, false))),
            None
        );
        // Other keys and keys with no scan code keep their code.
        assert_eq!(layout_free_vk(vk::T, 0x14, false), vk::T);
        assert_eq!(layout_free_vk(vk::OEM_3, 0, false), vk::OEM_3);
        assert_eq!(layout_free_vk(0xDC, BACKQUOTE_SCAN, true), 0xDC);
        assert_eq!(vk_of_slint("\u{F706}"), Some(vk::F3));
    }

    #[test]
    fn slint_key_names_map_to_virtual_keys() {
        assert_eq!(vk_of_slint("t"), Some(vk::T));
        assert_eq!(vk_of_slint("T"), Some(vk::T));
        assert_eq!(vk_of_slint("\u{14}"), Some(vk::T));
        assert_eq!(vk_of_slint("1"), Some(vk::KEY_1));
        assert_eq!(vk_of_slint("\t"), Some(vk::TAB));
        assert_eq!(vk_of_slint("\u{19}"), Some(vk::TAB));
        assert_eq!(vk_of_slint("\u{F702}"), Some(vk::LEFT));
        assert_eq!(vk_of_slint("\u{F703}"), Some(vk::RIGHT));
        assert_eq!(vk_of_slint("\u{F708}"), Some(vk::F5));
        assert_eq!(vk_of_slint("\u{F709}"), Some(vk::F6));
        assert_eq!(vk_of_slint("\u{F72D}"), Some(vk::NEXT));
        assert_eq!(vk_of_slint("\u{8}"), Some(vk::BACK));
        assert_eq!(vk_of_slint("\u{7f}"), Some(vk::DELETE));
        assert_eq!(
            vk_of_slint("\u{8}").and_then(|v| chord_of(&Key::new(v, true, false, false))),
            None
        );
        assert_eq!(vk_of_slint(""), None);
        assert_eq!(vk_of_slint("ab"), None);
        assert_eq!(vk_of_slint("\u{e9}"), None);
    }
}
