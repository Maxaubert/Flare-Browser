//! The browser's chord table (the idea of Flare's `flare-tabs/src/keymap.rs`, written new for page tabs):
//! one table, read by the page's key hook (a key the app takes never reaches the page) and by the window's
//! own key handler, so a chord does the same thing wherever the keyboard is. Pure: a key is its Win32
//! virtual-key code and its modifiers.
//!
//! Ctrl+D (bookmark) and Ctrl+H (history) came with PR 5; Ctrl+F (find), F3 and Shift+F3 (the next and the
//! previous match) and Ctrl+J (downloads) with PR 6, so the page never opens its own find for them. Ctrl+` (the
//! terminal panel) came with PR 8, Ctrl+, (the settings page) with PR 24.
//!
//! The terminal's key can be changed on the settings page (PR 28): it is held here ([`set_terminal_key`]), so the
//! page's key hook, the window's handler and the terminal read the same key at once. [`check_terminal_key`] refuses a
//! key the fixed table already uses, a key that types or edits text when pressed alone, Ctrl+Alt (AltGr) and the system's
//! and editing keys. A key alone is fine when it types nothing (F1, for example; Max, 2026-12-08: "remove the
//! requirement that a hotkey has to have ctrl or alt, I wanna be able to just use whatever key I want like f1").
//!
//! The quick message bar's key (Ctrl+Space) can be changed the same way (Max, 2026-12-09: "let it be remappable"):
//! [`set_quick_key`], [`check_quick_key`]. The two settable keys are checked against each other, so they never match.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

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
    /// Ctrl+Shift+N: a private window.
    PrivateWindow,
    /// The AI tool that needs the person, else the one that did something last.
    AgentJump,
    /// Ctrl+Tab: the walk of the used list (most recent first).
    NextTab,
    /// Ctrl+Shift+Tab.
    PrevTab,
    /// Ctrl+PageDown: the next tab in list order.
    NextInOrder,
    /// Ctrl+PageUp.
    PrevInOrder,
    /// Ctrl+Shift+PageDown: the next room, while some window has rooms ([`set_rooms_on`]).
    NextRoom,
    /// Ctrl+Shift+PageUp.
    PrevRoom,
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
    /// Ctrl+Shift+O: the bookmarks page.
    Bookmarks,
    /// Ctrl+F: the find bar opens (or its field takes the keys again).
    Find,
    /// F3: the next match (the find bar opens when it is closed).
    FindNext,
    /// Shift+F3: the match before.
    FindPrevious,
    /// Ctrl+J: the downloads list opens, or closes.
    Downloads,
    /// Ctrl+` (the key left of 1) by default, or the key set on the settings page (PR 28): the terminal panel opens,
    /// or hides.
    Terminal,
    /// Ctrl+, (PR 24): the settings page opens, or closes.
    Settings,
    /// Ctrl+Space by default, or the key set on the settings page: the quick message bar opens over the page. A focused
    /// terminal keeps the key (Ctrl+Space types NUL there).
    QuickMessage,
    /// Ctrl+Shift+Delete: "Clear browsing data" in Settings.
    ClearData,
    /// Ctrl++ (the numpad's too): the page's site a step larger.
    ZoomIn,
    /// Ctrl+-.
    ZoomOut,
    /// Ctrl+0: the site back at the default zoom.
    ZoomReset,
    /// F11: the window covers its monitor with no bars, or comes back.
    FullScreen,
    /// Alt+V: the video floats over other windows, or goes back into its page.
    FloatVideo,
    /// Ctrl+S by default, or the key set on the settings page: the sidebar collapses, or opens.
    Sidebar,
}

/// Win32 virtual-key codes the table uses.
pub mod vk {
    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const SHIFT: u32 = 0x10;
    pub const MENU: u32 = 0x12;
    pub const ESCAPE: u32 = 0x1B;
    pub const SPACE: u32 = 0x20;
    pub const DELETE: u32 = 0x2E;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const END: u32 = 0x23;
    pub const HOME: u32 = 0x24;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const INSERT: u32 = 0x2D;
    pub const KEY_0: u32 = 0x30;
    pub const KEY_1: u32 = 0x31;
    pub const KEY_9: u32 = 0x39;
    pub const NUMPAD0: u32 = 0x60;
    pub const ADD: u32 = 0x6B;
    pub const SUBTRACT: u32 = 0x6D;
    pub const A: u32 = 0x41;
    pub const C: u32 = 0x43;
    pub const V: u32 = 0x56;
    pub const X: u32 = 0x58;
    pub const Y: u32 = 0x59;
    pub const Z: u32 = 0x5A;
    pub const D: u32 = 0x44;
    pub const F: u32 = 0x46;
    pub const H: u32 = 0x48;
    pub const O: u32 = 0x4f;
    pub const J: u32 = 0x4A;
    pub const L: u32 = 0x4C;
    pub const N: u32 = 0x4E;
    pub const R: u32 = 0x52;
    pub const S: u32 = 0x53;
    pub const T: u32 = 0x54;
    pub const W: u32 = 0x57;
    pub const F1: u32 = 0x70;
    pub const F3: u32 = 0x72;
    pub const F4: u32 = 0x73;
    pub const F5: u32 = 0x74;
    pub const F6: u32 = 0x75;
    pub const F11: u32 = 0x7A;
    pub const F24: u32 = 0x87;
    pub const BROWSER_BACK: u32 = 0xA6;
    pub const BROWSER_FORWARD: u32 = 0xA7;
    pub const BROWSER_REFRESH: u32 = 0xA8;
    pub const CONTROL: u32 = 0x11;
    /// The key left of 1 (` and ~ on a US layout): VK_OEM_3. In the chord table it means that physical key on
    /// every layout ([`layout_free_vk`]).
    pub const OEM_3: u32 = 0xC0;
    /// The comma key (VK_OEM_COMMA), the settings page's chord.
    pub const OEM_COMMA: u32 = 0xBC;
    /// The plus key (= and + on a US layout).
    pub const OEM_PLUS: u32 = 0xBB;
    /// The minus and the full stop keys (the same keys on the usual layouts).
    pub const OEM_MINUS: u32 = 0xBD;
    pub const OEM_PERIOD: u32 = 0xBE;
}

/// Ctrl+`, the terminal's key unless the person set another (PR 28).
pub const DEFAULT_TERMINAL_KEY: Key = Key {
    vk: vk::OEM_3,
    ctrl: true,
    shift: false,
    alt: false,
};

/// Ctrl+Space, the quick message bar's key unless the person set another (Max, 2026-12-09: "let it be remappable").
pub const DEFAULT_QUICK_KEY: Key = Key {
    vk: vk::SPACE,
    ctrl: true,
    shift: false,
    alt: false,
};

/// Ctrl+S, the sidebar's key unless the person set another (Max, 2026-12-30).
pub const DEFAULT_SIDEBAR_KEY: Key = Key {
    vk: vk::S,
    ctrl: true,
    shift: false,
    alt: false,
};

/// The terminal's key now, packed ([`pack`]). One for the process: the page's key hook asks from a closure that holds
/// no state, and every key arrives on the UI thread.
static TERMINAL_KEY: AtomicU32 = AtomicU32::new(pack(DEFAULT_TERMINAL_KEY));

/// The quick message bar's key now, packed, as [`TERMINAL_KEY`].
static QUICK_KEY: AtomicU32 = AtomicU32::new(pack(DEFAULT_QUICK_KEY));

/// The sidebar's key now, packed, as [`TERMINAL_KEY`].
static SIDEBAR_KEY: AtomicU32 = AtomicU32::new(pack(DEFAULT_SIDEBAR_KEY));

/// Some window has rooms: their two keys are the app's. Else pages and the terminal get them.
static ROOMS_ON: AtomicBool = AtomicBool::new(false);

pub fn set_rooms_on(on: bool) {
    ROOMS_ON.store(on, Ordering::Relaxed);
}

const fn pack(k: Key) -> u32 {
    (k.vk & 0xFFFF) | ((k.ctrl as u32) << 16) | ((k.shift as u32) << 17) | ((k.alt as u32) << 18)
}

const fn unpack(v: u32) -> Key {
    Key {
        vk: v & 0xFFFF,
        ctrl: v & (1 << 16) != 0,
        shift: v & (1 << 17) != 0,
        alt: v & (1 << 18) != 0,
    }
}

/// The key that opens and hides the terminal panel now.
pub fn terminal_key() -> Key {
    unpack(TERMINAL_KEY.load(Ordering::Relaxed))
}

/// Sets the terminal's key (checked by [`check_terminal_key`] first; this only stores it).
pub fn set_terminal_key(k: Key) {
    TERMINAL_KEY.store(pack(k), Ordering::Relaxed);
}

/// The key that opens the quick message bar now.
pub fn quick_key() -> Key {
    unpack(QUICK_KEY.load(Ordering::Relaxed))
}

/// Sets the quick message bar's key (checked by [`check_quick_key`] first; this only stores it).
pub fn set_quick_key(k: Key) {
    QUICK_KEY.store(pack(k), Ordering::Relaxed);
}

/// The key that collapses and opens the sidebar now.
pub fn sidebar_key() -> Key {
    unpack(SIDEBAR_KEY.load(Ordering::Relaxed))
}

/// Sets the sidebar's key (checked by [`check_sidebar_key`] first; this only stores it).
pub fn set_sidebar_key(k: Key) {
    SIDEBAR_KEY.store(pack(k), Ordering::Relaxed);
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

/// The chord a key press is, if it is one (the terminal's and the quick message bar's keys as they are set now).
pub fn chord_of(k: &Key) -> Option<Chord> {
    chord_with(k, terminal_key(), quick_key())
        // After those two: one of them may be saved with this key from before the sidebar had one.
        .or_else(|| (*k == sidebar_key()).then_some(Chord::Sidebar))
        .or_else(|| room_chord(k).filter(|_| ROOMS_ON.load(Ordering::Relaxed)))
}

/// The rooms' keys. They come last: a key the person gave to the terminal or the quick message bar stays theirs.
fn room_chord(k: &Key) -> Option<Chord> {
    match k.vk {
        _ if !k.ctrl || !k.shift || k.alt => None,
        vk::NEXT => Some(Chord::NextRoom),
        vk::PRIOR => Some(Chord::PrevRoom),
        _ => None,
    }
}

/// The chord a key press is, with `terminal` as the terminal's key and `quick` as the quick message bar's.
pub fn chord_with(k: &Key, terminal: Key, quick: Key) -> Option<Chord> {
    if *k == terminal {
        return Some(Chord::Terminal);
    }
    if *k == quick {
        return Some(Chord::QuickMessage);
    }
    fixed_chord(k)
}

/// The chords that cannot be changed: every one but the terminal's and the quick message bar's.
fn fixed_chord(k: &Key) -> Option<Chord> {
    let (c, s, a) = (k.ctrl, k.shift, k.alt);
    let chord = match k.vk {
        vk::T if c && !s && !a => Chord::NewTab,
        vk::T if c && s && !a => Chord::ReopenTab,
        vk::N if c && s && !a => Chord::PrivateWindow,
        vk::A if c && s && !a => Chord::AgentJump,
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
        // Ctrl+Shift+O: the bookmarks, which live at the top of the history page (look K4).
        vk::O if c && s && !a => Chord::Bookmarks,
        vk::DELETE if c && s && !a => Chord::ClearData,
        vk::F if c && !s && !a => Chord::Find,
        vk::J if c && !s && !a => Chord::Downloads,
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
        // Shift too: + is Shift+= on a US layout.
        vk::OEM_PLUS | vk::ADD if c && !a => Chord::ZoomIn,
        vk::OEM_MINUS | vk::SUBTRACT if c && !s && !a => Chord::ZoomOut,
        vk::KEY_0 | vk::NUMPAD0 if c && !s && !a => Chord::ZoomReset,
        vk::F11 if !c && !s && !a => Chord::FullScreen,
        vk::V if a && !c && !s => Chord::FloatVideo,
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
            | Chord::PrivateWindow
            | Chord::AgentJump
            | Chord::NextRoom
            | Chord::PrevRoom
            | Chord::Address
            | Chord::Bookmark
            | Chord::History
            | Chord::Bookmarks
            | Chord::Find
            | Chord::Downloads
            | Chord::Terminal
            | Chord::Settings
            | Chord::QuickMessage
            | Chord::ClearData
            | Chord::ZoomReset
            | Chord::FullScreen
            | Chord::FloatVideo
            | Chord::Sidebar
    )
}

impl Chord {
    /// What the chord does, in a few words (the settings page names it when a key is refused).
    pub fn what(self) -> &'static str {
        match self {
            Chord::NewTab => "a new tab",
            Chord::CloseTab => "closing the tab",
            Chord::ReopenTab => "reopening a closed tab",
            Chord::PrivateWindow => "a private window",
            Chord::AgentJump => "the AI tool that needs you",
            Chord::NextTab | Chord::PrevTab | Chord::NextInOrder | Chord::PrevInOrder => {
                "moving between tabs"
            }
            Chord::Jump(_) => "jumping to a tab",
            Chord::NextRoom | Chord::PrevRoom => "moving between rooms",
            Chord::Address => "the address bar",
            Chord::Reload => "reloading the page",
            Chord::Back => "going back",
            Chord::Forward => "going forward",
            Chord::Bookmark => "bookmarking the page",
            Chord::History => "the history",
            Chord::Bookmarks => "the bookmarks",
            Chord::Find | Chord::FindNext | Chord::FindPrevious => "find in page",
            Chord::Downloads => "the downloads",
            Chord::Terminal => "the terminal",
            Chord::Settings => "the settings",
            Chord::QuickMessage => "the quick message bar",
            Chord::ClearData => "clearing browsing data",
            Chord::ZoomIn | Chord::ZoomOut | Chord::ZoomReset => "the page's zoom",
            Chord::FullScreen => "full screen",
            Chord::FloatVideo => "floating the video",
            Chord::Sidebar => "the sidebar",
        }
    }
}

/// Why a key cannot be the terminal's or the quick message bar's: what the settings page says under the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyRefusal {
    /// A key with no Ctrl or Alt (Shift alone included) that types or edits text (a letter, Space, an arrow): taken
    /// by the app, it could never be typed into pages and the terminal again. The F keys are fine alone.
    Typed,
    /// Ctrl+Alt, which is AltGr on many layouts (it types characters).
    AltGr,
    /// A key the app has no name for (it cannot be saved or shown).
    Unnamed,
    /// The browser already uses it.
    Browser(Chord),
    /// Windows or the usual editing keys use it (copy, paste, word moves, Alt+F4 and the like).
    Reserved,
    /// The terminal panel's own find (Ctrl+Shift+F).
    PanelFind,
}

impl KeyRefusal {
    /// The line the settings page shows.
    pub fn message(&self, k: &Key) -> String {
        let name = key_name(k).unwrap_or_else(|| "That key".to_string());
        match self {
            KeyRefusal::Typed => {
                format!(
                    "{name} alone types or edits text: pick an F key, or hold Ctrl or Alt with it."
                )
            }
            KeyRefusal::AltGr => {
                "Ctrl+Alt types characters on many keyboards (AltGr): pick another key.".to_string()
            }
            KeyRefusal::Unnamed => {
                "That key cannot be used: pick a letter, a digit, an F key or a key like ` , . -"
                    .to_string()
            }
            KeyRefusal::Browser(c) => format!("{name} is the browser's key for {}.", c.what()),
            KeyRefusal::Reserved => {
                format!(
                    "{name} is kept for Windows and for editing (copy, paste, moving by words)."
                )
            }
            KeyRefusal::PanelFind => format!("{name} is the terminal's key for find."),
        }
    }
}

/// Whether `k` may be the terminal's key: [`check_key`] against the quick message bar's key as it is set now.
pub fn check_terminal_key(k: &Key) -> Result<(), KeyRefusal> {
    check_new(k, terminal_key())?;
    check_other(k, terminal_key(), (Chord::Sidebar, sidebar_key()))?;
    check_key(k, (Chord::QuickMessage, quick_key()))
}

/// Whether `k` may be the quick message bar's key: [`check_key`] against the terminal's key as it is set now.
pub fn check_quick_key(k: &Key) -> Result<(), KeyRefusal> {
    check_new(k, quick_key())?;
    check_other(k, quick_key(), (Chord::Sidebar, sidebar_key()))?;
    check_key(k, (Chord::Terminal, terminal_key()))
}

/// Whether `k` may be the sidebar's key: [`check_key`] against the terminal's and the quick message bar's as they are now.
pub fn check_sidebar_key(k: &Key) -> Result<(), KeyRefusal> {
    check_new(k, sidebar_key())?;
    if *k == quick_key() {
        return Err(KeyRefusal::Browser(Chord::QuickMessage));
    }
    check_key(k, (Chord::Terminal, terminal_key()))
}

/// `k` is not `other`'s key, unless it is this one's already (`own`: saved before the sidebar had a key).
fn check_other(k: &Key, own: Key, other: (Chord, Key)) -> Result<(), KeyRefusal> {
    if *k == other.1 && *k != own {
        return Err(KeyRefusal::Browser(other.0));
    }
    Ok(())
}

/// The browser's own chords that came later than the settable keys (Alt+V, Ctrl+Shift+A).
fn came_later(c: Chord) -> bool {
    matches!(c, Chord::FloatVideo | Chord::AgentJump)
}

/// Who has a key that [`came_later`] as `own` keeps it, but it is not set anew.
fn check_new(k: &Key, own: Key) -> Result<(), KeyRefusal> {
    match fixed_chord(k).filter(|c| came_later(*c)) {
        Some(c) if *k != own => Err(KeyRefusal::Browser(c)),
        _ => Ok(()),
    }
}

/// Whether `k` may be one of the keys the person sets (the terminal's, the quick message bar's): a key the app can
/// name, not Ctrl and Alt together, alone (or with Shift) only a key that types nothing (the F keys), and no use in the
/// browser's fixed table, as the other settable key (`other`: its chord and its key now), in Windows or in editing.
pub fn check_key(k: &Key, other: (Chord, Key)) -> Result<(), KeyRefusal> {
    check_settable(k)?;
    if *k == other.1 {
        return Err(KeyRefusal::Browser(other.0));
    }
    check_editing(k)
}

/// [`check_key`]'s rules up to the browser's fixed table.
fn check_settable(k: &Key) -> Result<(), KeyRefusal> {
    if !k.ctrl && !k.alt && !(vk::F1..=vk::F24).contains(&k.vk) {
        if vk_name(k.vk).is_none() {
            return Err(KeyRefusal::Unnamed);
        }
        return Err(KeyRefusal::Typed);
    }
    if k.ctrl && k.alt {
        return Err(KeyRefusal::AltGr);
    }
    if vk_name(k.vk).is_none() {
        return Err(KeyRefusal::Unnamed);
    }
    // One that came later may be saved already ([`check_new`]): the table reads the person's keys first.
    if let Some(c) = fixed_chord(k).filter(|c| !came_later(*c)) {
        return Err(KeyRefusal::Browser(c));
    }
    Ok(())
}

/// [`check_key`]'s rules after the browser's own keys: the terminal's find, Windows' and the editing keys.
fn check_editing(k: &Key) -> Result<(), KeyRefusal> {
    // The terminal panel's find: the app's key handler runs first, so the panel would never see it.
    if k.vk == vk::F && k.ctrl && k.shift {
        return Err(KeyRefusal::PanelFind);
    }
    let reserved = match k.vk {
        // Copy, cut, paste, select all, undo and redo, with Shift too (the terminal's copy and paste).
        vk::A | vk::C | vk::V | vk::X | vk::Y | vk::Z => k.ctrl,
        // Moving and selecting by words and to the ends, deleting a word, Ctrl+Insert's copy (the app takes its key
        // everywhere, so these would stop working in every field and page).
        vk::LEFT | vk::RIGHT | vk::UP | vk::DOWN | vk::HOME | vk::END | vk::DELETE | vk::INSERT => {
            k.ctrl
        }
        // Alt+F4 closes the window, Alt+Tab, Alt+Esc and Ctrl+Esc are Windows', Alt+Space the window's menu.
        vk::F4 | vk::TAB | vk::SPACE => k.alt,
        vk::ESCAPE => true,
        _ => false,
    };
    if reserved {
        return Err(KeyRefusal::Reserved);
    }
    Ok(())
}

/// The name of a key the terminal's key can be: a letter, a digit, F1 to F24, the arrows and page keys, Space, and
/// ` , . - (by what they type on a US layout). None for any other key.
pub fn vk_name(v: u32) -> Option<String> {
    let name = match v {
        vk::A..=vk::Z | vk::KEY_0..=vk::KEY_9 => char::from_u32(v)?.to_string(),
        vk::F1..=vk::F24 => format!("F{}", v - vk::F1 + 1),
        vk::OEM_3 => "`".into(),
        vk::OEM_COMMA => ",".into(),
        vk::OEM_PERIOD => ".".into(),
        vk::OEM_MINUS => "-".into(),
        vk::SPACE => "Space".into(),
        vk::TAB => "Tab".into(),
        vk::ESCAPE => "Esc".into(),
        vk::PRIOR => "PageUp".into(),
        vk::NEXT => "PageDown".into(),
        vk::HOME => "Home".into(),
        vk::END => "End".into(),
        vk::INSERT => "Insert".into(),
        vk::DELETE => "Delete".into(),
        vk::UP => "Up".into(),
        vk::DOWN => "Down".into(),
        vk::LEFT => "Left".into(),
        vk::RIGHT => "Right".into(),
        _ => return None,
    };
    Some(name)
}

/// A key as the settings file and the page show it: `Ctrl+Shift+K`, `Alt+F2`, `Ctrl+``. None for a key with no name.
pub fn key_name(k: &Key) -> Option<String> {
    let mut s = String::new();
    if k.ctrl {
        s.push_str("Ctrl+");
    }
    if k.alt {
        s.push_str("Alt+");
    }
    if k.shift {
        s.push_str("Shift+");
    }
    s.push_str(&vk_name(k.vk)?);
    Some(s)
}

/// A key's name back to the key ([`key_name`]'s form; the modifiers in any order and any case). None when it does not
/// read.
pub fn parse_key_name(text: &str) -> Option<Key> {
    let text = text.trim();
    // The key itself may be "+" only as a name; split at the last '+' that has a name after it.
    let (mods, last) = match text.rsplit_once('+') {
        Some((m, l)) if !l.is_empty() => (m, l),
        _ => ("", text),
    };
    let mut k = Key::new(0, false, false, false);
    for m in mods.split('+').filter(|m| !m.is_empty()) {
        match m.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => k.ctrl = true,
            "shift" => k.shift = true,
            "alt" => k.alt = true,
            _ => return None,
        }
    }
    let last = last.trim();
    k.vk = (0..=0xFFu32).find(|&v| vk_name(v).is_some_and(|n| n.eq_ignore_ascii_case(last)))?;
    Some(k)
}

/// Whether `text` is one of Slint's modifier keys, which come as keys of their own (Shift is U+0010, MetaR U+0018).
/// They have the numbers of Ctrl+P to Ctrl+X, but those never come as control characters here: the winit backend names
/// a key by winit's `logical_key`, which Ctrl does not change (Ctrl+P is "p").
pub fn is_lone_modifier(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some('\u{10}'..='\u{18}'), None)
    )
}

/// The virtual-key code of a key as Slint names it (`KeyEvent.text`): a letter or a digit, Tab, the arrows,
/// the page keys and F1 to F12. Slint's special keys are private-use characters (`Key.F1` is U+F704). A
/// control character for a letter (Ctrl+A as U+0001) is read as the letter, but not those that are Slint's modifier
/// keys ([`is_lone_modifier`]): Shift pressed with Ctrl held would be Ctrl+P.
pub fn vk_of_slint(text: &str) -> Option<u32> {
    if is_lone_modifier(text) {
        return None;
    }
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
        '\u{F704}'..='\u{F71B}' => Some(0x70 + (code - 0xF704)),
        '\u{F727}' => Some(vk::INSERT),
        '\u{F729}' => Some(vk::HOME),
        '\u{F72B}' => Some(vk::END),
        '\u{F72C}' => Some(vk::PRIOR),
        '\u{F72D}' => Some(vk::NEXT),
        ' ' => Some(vk::SPACE),
        '`' | '~' => Some(vk::OEM_3),
        ',' => Some(vk::OEM_COMMA),
        '.' => Some(vk::OEM_PERIOD),
        '-' => Some(vk::OEM_MINUS),
        '+' | '=' => Some(vk::OEM_PLUS),
        // Ctrl+letter as a control character (U+0001 is A); Tab, Return and the like are matched above.
        '\u{1}'..='\u{1a}' => Some(code - 1 + 0x41),
        _ => None,
    }
}

/// The text Slint gives a key ([`vk_of_slint`] the other way), for a key that reached the app some other way (the
/// quick message key from Windows) and is handed on as Slint would have handed it: a letter in upper case with Shift.
/// Every key [`vk_name`] names has one.
pub fn slint_text_of_vk(v: u32, shift: bool) -> Option<String> {
    let ch = match v {
        vk::A..=vk::Z if shift => char::from_u32(v)?,
        vk::A..=vk::Z => char::from_u32(v + 0x20)?,
        vk::KEY_0..=vk::KEY_9 => char::from_u32(v)?,
        vk::F1..=vk::F24 => char::from_u32(0xF704 + (v - vk::F1))?,
        vk::TAB => '\t',
        vk::RETURN => '\r',
        vk::ESCAPE => '\u{1b}',
        vk::BACK => '\u{8}',
        vk::DELETE => '\u{7f}',
        vk::UP => '\u{F700}',
        vk::DOWN => '\u{F701}',
        vk::LEFT => '\u{F702}',
        vk::RIGHT => '\u{F703}',
        vk::INSERT => '\u{F727}',
        vk::HOME => '\u{F729}',
        vk::END => '\u{F72B}',
        vk::PRIOR => '\u{F72C}',
        vk::NEXT => '\u{F72D}',
        vk::SPACE => ' ',
        vk::OEM_3 => '`',
        vk::OEM_COMMA => ',',
        vk::OEM_PERIOD => '.',
        vk::OEM_MINUS => '-',
        _ => return None,
    };
    Some(ch.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_key_has_its_slint_text_back() {
        for v in 0..=0xFFu32 {
            if vk_name(v).is_none() {
                continue;
            }
            for shift in [false, true] {
                let text = slint_text_of_vk(v, shift)
                    .unwrap_or_else(|| panic!("no Slint text for {v:#x}"));
                assert_eq!(vk_of_slint(&text), Some(v), "{v:#x} as {text:?}");
            }
        }
        assert_eq!(slint_text_of_vk(vk::SPACE, false).as_deref(), Some(" "));
        assert_eq!(slint_text_of_vk(0x4B, true).as_deref(), Some("K"));
        assert_eq!(slint_text_of_vk(0x4B, false).as_deref(), Some("k"));
        assert_eq!(slint_text_of_vk(0x0C, false), None);
    }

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
    }

    #[test]
    fn the_zoom_keys_and_full_screen() {
        for (keys, chord) in [
            ([vk::OEM_PLUS, vk::ADD], Chord::ZoomIn),
            ([vk::OEM_MINUS, vk::SUBTRACT], Chord::ZoomOut),
            ([vk::KEY_0, vk::NUMPAD0], Chord::ZoomReset),
        ] {
            for k in keys {
                assert_eq!(chord_of(&ctrl(k)), Some(chord), "{k:#x}");
                assert_eq!(chord_of(&Key::new(k, false, false, false)), None);
                // Ctrl+Alt is AltGr.
                assert_eq!(chord_of(&Key::new(k, true, false, true)), None);
            }
        }
        // Ctrl and the + of a US layout.
        assert_eq!(
            chord_of(&Key::new(vk::OEM_PLUS, true, true, false)),
            Some(Chord::ZoomIn)
        );
        assert_eq!(vk_of_slint("+"), Some(vk::OEM_PLUS));
        assert_eq!(vk_of_slint("="), Some(vk::OEM_PLUS));
        assert_eq!(
            chord_of(&Key::new(vk::F11, false, false, false)),
            Some(Chord::FullScreen)
        );
        for k in [
            Key::new(vk::F11, true, false, false),
            Key::new(vk::F11, false, true, false),
            Key::new(vk::F11, false, false, true),
        ] {
            assert_eq!(chord_of(&k), None);
        }
        assert!(repeats(Chord::ZoomIn) && repeats(Chord::ZoomOut));
        assert!(!repeats(Chord::ZoomReset) && !repeats(Chord::FullScreen));
    }

    #[test]
    fn alt_v_floats_the_video_unless_the_person_set_it() {
        let k = Key::new(vk::V, false, false, true);
        assert_eq!(chord_of(&k), Some(Chord::FloatVideo));
        assert!(!repeats(Chord::FloatVideo));
        // Paste and AltGr are not it.
        for k in [ctrl(vk::V), Key::new(vk::V, true, false, true)] {
            assert_eq!(chord_of(&k), None);
        }
        // Set before the browser had it: it stays, but nobody can set it now.
        assert_eq!(
            check_key(&k, (Chord::QuickMessage, DEFAULT_QUICK_KEY)),
            Ok(())
        );
        assert_eq!(check_new(&k, k), Ok(()));
        for check in [check_terminal_key, check_quick_key] {
            assert_eq!(check(&k), Err(KeyRefusal::Browser(Chord::FloatVideo)));
        }
        assert_eq!(chord_with(&k, k, DEFAULT_QUICK_KEY), Some(Chord::Terminal));
    }

    #[test]
    fn ctrl_shift_a_goes_to_an_agent_unless_the_person_set_it() {
        let k = Key::new(vk::A, true, true, false);
        assert_eq!(chord_of(&k), Some(Chord::AgentJump));
        assert!(!repeats(Chord::AgentJump));
        // Select all is not it.
        assert_eq!(chord_of(&ctrl(vk::A)), None);
        assert_eq!(check_new(&k, k), Ok(()));
        for check in [check_terminal_key, check_quick_key] {
            assert_eq!(check(&k), Err(KeyRefusal::Browser(Chord::AgentJump)));
        }
        assert_eq!(chord_with(&k, k, DEFAULT_QUICK_KEY), Some(Chord::Terminal));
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
        // Ctrl+Shift+O opens the bookmarks page.
        assert_eq!(
            chord_of(&Key::new(vk::O, true, true, false)),
            Some(Chord::Bookmarks)
        );
        assert_eq!(chord_of(&ctrl(vk::O)), None);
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
        let shift_n = Key::new(vk::N, true, true, false);
        assert_eq!(chord_of(&shift_n), Some(Chord::PrivateWindow));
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
    fn ctrl_space_is_the_quick_message_bar() {
        assert_eq!(chord_of(&ctrl(vk::SPACE)), Some(Chord::QuickMessage));
        assert_eq!(vk_of_slint(" "), Some(vk::SPACE));
        // A held Ctrl+Space opens the bar once.
        assert!(!repeats(Chord::QuickMessage));
        // Only Ctrl+Space: with Shift, with Alt, or alone it is no chord (Alt+Space stays the window's menu).
        for k in [
            Key::new(vk::SPACE, true, true, false),
            Key::new(vk::SPACE, false, false, true),
            Key::new(vk::SPACE, false, false, false),
        ] {
            assert_eq!(chord_of(&k), None, "{k:?}");
        }
        // It can no longer be the terminal's key, and the settings page says why.
        let why = check_terminal_key(&ctrl(vk::SPACE));
        assert_eq!(why, Err(KeyRefusal::Browser(Chord::QuickMessage)));
        assert_eq!(
            KeyRefusal::Browser(Chord::QuickMessage).message(&ctrl(vk::SPACE)),
            "Ctrl+Space is the browser's key for the quick message bar."
        );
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

    /// PR 28: the terminal's key can be another; the old one is then nobody's (it goes to the page).
    #[test]
    fn the_terminal_key_can_be_changed() {
        let k = Key::new(vk::KEY_0 + 2, false, false, true);
        let q = DEFAULT_QUICK_KEY;
        assert_eq!(chord_with(&k, k, q), Some(Chord::Terminal));
        assert_eq!(chord_with(&ctrl(vk::OEM_3), k, q), None);
        // The fixed chords stay whatever the terminal's key is.
        assert_eq!(chord_with(&ctrl(vk::T), k, q), Some(Chord::NewTab));
        assert_eq!(
            chord_with(&ctrl(vk::OEM_3), DEFAULT_TERMINAL_KEY, q),
            Some(Chord::Terminal)
        );
        for key in [
            DEFAULT_TERMINAL_KEY,
            Key::new(vk::F24, true, true, false),
            Key::new(vk::Z, false, true, true),
        ] {
            assert_eq!(unpack(pack(key)), key);
        }
        // Through the process-wide key, as the windows and the page hook read it (nextest runs each test in a
        // process of its own, so the change is seen by no other test), and back.
        set_terminal_key(k);
        assert_eq!(terminal_key(), k);
        assert_eq!(chord_of(&k), Some(Chord::Terminal));
        assert_eq!(chord_of(&ctrl(vk::OEM_3)), None);
        set_terminal_key(DEFAULT_TERMINAL_KEY);
        assert_eq!(chord_of(&ctrl(vk::OEM_3)), Some(Chord::Terminal));
        assert_eq!(chord_of(&k), None);
    }

    /// Max, 2026-12-09: "let it be remappable". The quick message bar's key is settable as the terminal's is: the table
    /// reads it, Ctrl+Space is then nobody's, and the same rules refuse a key, the terminal's key included.
    #[test]
    fn the_quick_key_can_be_changed() {
        let t = DEFAULT_TERMINAL_KEY;
        let q = Key::new(vk::F1 + 1, false, false, false);
        assert_eq!(chord_with(&q, t, q), Some(Chord::QuickMessage));
        assert_eq!(
            chord_with(&ctrl(vk::SPACE), t, q),
            None,
            "Ctrl+Space goes to the page"
        );
        assert_eq!(chord_with(&ctrl(vk::T), t, q), Some(Chord::NewTab));
        assert_eq!(chord_with(&ctrl(vk::OEM_3), t, q), Some(Chord::Terminal));
        // The terminal's key wins a tie in the table (the settings never make one).
        assert_eq!(chord_with(&t, t, t), Some(Chord::Terminal));
        // The rules: as the terminal's key's, and never the terminal's key.
        let ok = |k: Key| check_key(&k, (Chord::Terminal, t));
        assert_eq!(ok(DEFAULT_QUICK_KEY), Ok(()));
        assert_eq!(ok(q), Ok(()));
        assert_eq!(ok(Key::new(vk::H + 3, true, true, false)), Ok(()));
        assert_eq!(ok(t), Err(KeyRefusal::Browser(Chord::Terminal)));
        assert_eq!(
            KeyRefusal::Browser(Chord::Terminal).message(&t),
            "Ctrl+` is the browser's key for the terminal."
        );
        assert_eq!(ok(ctrl(vk::L)), Err(KeyRefusal::Browser(Chord::Address)));
        assert_eq!(
            ok(Key::new(vk::SPACE, false, false, false)),
            Err(KeyRefusal::Typed)
        );
        assert_eq!(
            ok(Key::new(vk::SPACE, false, false, true)),
            Err(KeyRefusal::Reserved)
        );
        assert_eq!(ok(ctrl(vk::C)), Err(KeyRefusal::Reserved));
        assert_eq!(
            ok(Key::new(vk::T, true, false, true)),
            Err(KeyRefusal::AltGr)
        );
        assert_eq!(
            ok(Key::new(vk::F, true, true, false)),
            Err(KeyRefusal::PanelFind)
        );
        // Through the process-wide keys: the bar's key moves, and each settable key refuses the other's.
        set_quick_key(q);
        assert_eq!(quick_key(), q);
        assert_eq!(chord_of(&q), Some(Chord::QuickMessage));
        assert_eq!(chord_of(&ctrl(vk::SPACE)), None);
        assert_eq!(
            check_terminal_key(&q),
            Err(KeyRefusal::Browser(Chord::QuickMessage))
        );
        assert_eq!(
            check_terminal_key(&ctrl(vk::SPACE)),
            Ok(()),
            "free for the terminal now"
        );
        assert_eq!(
            check_quick_key(&t),
            Err(KeyRefusal::Browser(Chord::Terminal))
        );
        set_quick_key(DEFAULT_QUICK_KEY);
        assert_eq!(chord_of(&ctrl(vk::SPACE)), Some(Chord::QuickMessage));
        assert_eq!(chord_of(&q), None);
    }

    #[test]
    fn key_names_round_trip() {
        for (k, name) in [
            (DEFAULT_TERMINAL_KEY, "Ctrl+`"),
            (Key::new(vk::H + 3, true, true, false), "Ctrl+Shift+K"),
            (Key::new(vk::F1 + 1, false, false, true), "Alt+F2"),
            (Key::new(vk::OEM_MINUS, true, false, false), "Ctrl+-"),
            (Key::new(vk::SPACE, true, false, false), "Ctrl+Space"),
            (Key::new(vk::NEXT, false, true, true), "Alt+Shift+PageDown"),
            (Key::new(vk::KEY_1 + 2, true, false, false), "Ctrl+3"),
        ] {
            assert_eq!(key_name(&k).as_deref(), Some(name));
            assert_eq!(parse_key_name(name), Some(k), "{name}");
        }
        // Any case, any order, spaces around.
        assert_eq!(
            parse_key_name(" shift+CTRL+k "),
            Some(Key::new(vk::H + 3, true, true, false))
        );
        assert_eq!(
            parse_key_name("`"),
            Some(Key::new(vk::OEM_3, false, false, false))
        );
        for bad in [
            "",
            "Ctrl+",
            "Ctrl+Banana",
            "Hyper+K",
            "Ctrl+Shift+",
            "Ctrl+é",
        ] {
            assert_eq!(parse_key_name(bad), None, "{bad}");
        }
        assert_eq!(key_name(&Key::new(0xDC, true, false, false)), None);
    }

    #[test]
    fn a_terminal_key_types_nothing_and_has_no_other_use() {
        let ok = |k: Key| check_terminal_key(&k);
        assert_eq!(ok(DEFAULT_TERMINAL_KEY), Ok(()));
        assert_eq!(ok(Key::new(vk::H + 3, true, true, false)), Ok(()));
        assert_eq!(ok(Key::new(vk::F1 + 1, false, false, true)), Ok(()));
        assert_eq!(ok(Key::new(vk::OEM_PERIOD, true, false, false)), Ok(()));
        assert_eq!(
            ok(Key::new(vk::OEM_MINUS, true, false, false)),
            Err(KeyRefusal::Browser(Chord::ZoomOut))
        );
        assert_eq!(
            ok(Key::new(vk::F11, false, false, false)),
            Err(KeyRefusal::Browser(Chord::FullScreen))
        );
        // A key alone (or with Shift) that types or edits text is refused; an F key alone is fine.
        for k in [
            Key::new(vk::H + 3, false, false, false),
            Key::new(vk::H + 3, false, true, false),
            Key::new(vk::SPACE, false, false, false),
            Key::new(vk::KEY_1, false, false, false),
            Key::new(vk::OEM_3, false, false, false),
            Key::new(vk::LEFT, false, false, false),
            Key::new(vk::HOME, false, true, false),
            Key::new(vk::TAB, false, false, false),
        ] {
            assert_eq!(ok(k), Err(KeyRefusal::Typed), "{k:?}");
        }
        assert_eq!(ok(Key::new(vk::F1, false, false, false)), Ok(()));
        assert_eq!(ok(Key::new(vk::F1 + 1, false, true, false)), Ok(()));
        assert_eq!(ok(Key::new(vk::F24, false, false, false)), Ok(()));
        // The browser's own bare F keys stay its own.
        assert_eq!(
            ok(Key::new(vk::F5, false, false, false)),
            Err(KeyRefusal::Browser(Chord::Reload))
        );
        assert_eq!(
            ok(Key::new(vk::F3, false, true, false)),
            Err(KeyRefusal::Browser(Chord::FindPrevious))
        );
        assert_eq!(
            ok(Key::new(0xDC, false, false, false)),
            Err(KeyRefusal::Unnamed)
        );
        let m = KeyRefusal::Typed.message(&Key::new(vk::H + 3, false, false, false));
        assert_eq!(
            m,
            "K alone types or edits text: pick an F key, or hold Ctrl or Alt with it."
        );
        assert_eq!(
            ok(Key::new(vk::H + 3, true, false, true)),
            Err(KeyRefusal::AltGr)
        );
        assert_eq!(
            ok(Key::new(0xDC, true, false, false)),
            Err(KeyRefusal::Unnamed)
        );
        // The browser's own keys, with the chord named.
        assert_eq!(ok(ctrl(vk::T)), Err(KeyRefusal::Browser(Chord::NewTab)));
        assert_eq!(
            ok(Key::new(vk::R, true, true, false)),
            Err(KeyRefusal::Browser(Chord::Reload))
        );
        assert_eq!(
            ok(Key::new(vk::TAB, true, true, false)),
            Err(KeyRefusal::Browser(Chord::PrevTab))
        );
        assert_eq!(
            ok(ctrl(vk::OEM_COMMA)),
            Err(KeyRefusal::Browser(Chord::Settings))
        );
        assert_eq!(
            ok(Key::new(vk::LEFT, false, false, true)),
            Err(KeyRefusal::Browser(Chord::Back))
        );
        // Windows' and editing keys.
        for k in [
            ctrl(vk::C),
            Key::new(vk::V, true, true, false),
            ctrl(vk::Z),
            Key::new(vk::F4, false, false, true),
            Key::new(vk::TAB, false, false, true),
            Key::new(vk::SPACE, false, false, true),
            ctrl(vk::ESCAPE),
            // Word moves and selections, to the ends, delete a word, Ctrl+Insert (review of PR 28, 3).
            ctrl(vk::LEFT),
            Key::new(vk::RIGHT, true, true, false),
            ctrl(vk::UP),
            ctrl(vk::DOWN),
            Key::new(vk::HOME, true, true, false),
            ctrl(vk::END),
            ctrl(vk::DELETE),
            ctrl(vk::INSERT),
        ] {
            assert_eq!(ok(k), Err(KeyRefusal::Reserved), "{k:?}");
        }
        // The terminal panel's own find; Ctrl+F stays the browser's.
        assert_eq!(
            ok(Key::new(vk::F, true, true, false)),
            Err(KeyRefusal::PanelFind)
        );
        assert_eq!(ok(ctrl(vk::F)), Err(KeyRefusal::Browser(Chord::Find)));
        // The arrows with Alt alone stay free where the browser has no use for them.
        assert_eq!(ok(Key::new(vk::UP, false, false, true)), Ok(()));
        // Every refusal says something, the browser's names the key and what it does.
        let m = KeyRefusal::Browser(Chord::NewTab).message(&ctrl(vk::T));
        assert_eq!(m, "Ctrl+T is the browser's key for a new tab.");
        assert!(!KeyRefusal::Unnamed.message(&ctrl(0xDC)).is_empty());
    }

    #[test]
    fn slint_key_names_map_to_virtual_keys() {
        assert_eq!(vk_of_slint("t"), Some(vk::T));
        assert_eq!(vk_of_slint("T"), Some(vk::T));
        assert_eq!(vk_of_slint("\u{1}"), Some(vk::A));
        for c in '\u{10}'..='\u{18}' {
            assert_eq!(
                vk_of_slint(&c.to_string()),
                None,
                "a modifier key alone: {c:?}"
            );
        }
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

    /// The sidebar's key is checked against the other two and they against it; a key they have already stays theirs.
    #[test]
    fn the_sidebar_s_key_and_the_other_two_keep_apart() {
        let s = Key::new(vk::S, true, false, false);
        assert_eq!(chord_of(&s), Some(Chord::Sidebar));
        let why = Err(KeyRefusal::Browser(Chord::Sidebar));
        assert_eq!(check_terminal_key(&s), why);
        assert_eq!(check_quick_key(&s), why);
        assert_eq!(
            check_other(&s, s, (Chord::Sidebar, s)),
            Ok(()),
            "saved before"
        );
        assert_eq!(check_sidebar_key(&s), Ok(()));
        let taken = |k, c| assert_eq!(check_sidebar_key(&k), Err(KeyRefusal::Browser(c)));
        taken(terminal_key(), Chord::Terminal);
        taken(quick_key(), Chord::QuickMessage);
        taken(Key::new(vk::T, true, false, false), Chord::NewTab);
        assert_eq!(chord_with(&s, s, quick_key()), Some(Chord::Terminal));
    }
}
