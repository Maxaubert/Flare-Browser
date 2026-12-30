//! The e2e hook (only under `--e2e`). There is no control pipe (spec section 4.2): the hook is a
//! folder inside the run's own profile, `<profile>\e2e\`.
//!
//! - The app writes `state.json` there (whole, through a temporary file and a rename) whenever the
//!   page says something: its pid and window, the page's URL and title, the view's bounds, the
//!   browser's pid, and the park report (the window is off-screen and unfocusable).
//! - The runner asks the app to quit by creating the file `quit` there; the app looks every 50 ms.
//! - The runner asks the app to run one script by writing `script.json` (`{"id", "view", "js"}`, `view`
//!   `page` or `popup`); the app takes the file every 50 ms and writes the answer under `scripts` in the
//!   state. These are the runner's own scripts, read only from the run's own profile under `--e2e`.
//! - The runner asks the app to do one thing the person would by writing `cmd.json` (`{"id", "do", ...}`,
//!   see [`Cmd`]): a key goes through the same handler as a real key press, a click through the same
//!   callback as the sidebar's. The app writes the id under `cmd_done` once it is done. No input ever goes
//!   through the system (build rule 3: the window is unfocusable and nothing may type into another app).
//!
//! The app and the runner (`tools/e2e`) read these names from `fb_win::names`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::shell::{ExtPlan, ExtState, InternalPage, Omni, PageState, Shell};
use fb_tabs::keymap::{Key, vk};
use fb_web::url::Phase;
use fb_web::{ControllerProbe, Slot};

use fb_win::names::{
    E2E_CMD_FILE as CMD_FILE, E2E_QUIT_FILE as QUIT_FILE, E2E_SCRIPT_FILE as SCRIPT_FILE,
    E2E_STATE_FILE as STATE_FILE,
};

/// A script the runner asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptAsk {
    pub id: u64,
    /// In the popup view, else in the page.
    pub popup: bool,
    /// In the chat's page.
    pub chat: bool,
    pub js: String,
}

/// Reads a `script.json` request.
pub fn parse_script(text: &str) -> Option<ScriptAsk> {
    let v: Value = serde_json::from_str(text).ok()?;
    let view = v["view"].as_str().unwrap_or("page");
    if !["page", "popup", "chat"].contains(&view) {
        return None;
    }
    Some(ScriptAsk {
        id: v["id"].as_u64()?,
        popup: view == "popup",
        chat: view == "chat",
        js: v["js"].as_str()?.to_string(),
    })
}

/// One thing the runner asks the app to do, as the person would.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    /// A key press (`"key": "ctrl+shift+tab"`), with `"repeat": true` for an autorepeat.
    Key {
        key: Key,
        repeat: bool,
    },
    /// Ctrl let go (ends a Ctrl+Tab walk).
    CtrlUp,
    /// A click on the zoom chip; the choice at a place of Settings' "Page zoom".
    ZoomChip,
    /// The chat: a click on its button ("button"), its Settings switch ("switch"), or the program that stands in for
    /// the tool ("tool", with its path) or for the microphone and what it hears ("speech", with a folder).
    Chat(String, String),
    ZoomDefault(usize),
    /// A click on the address field's count of errors; on the terminal's offer of a local address, or on its x.
    IssuesSend,
    TermOffer(bool),
    /// A control of "Clear browsing data": its word and place ([`crate::shell::Shell::clear_act`]).
    Clear(String, usize),
    /// In F11's full screen: the pointer is at the window's top edge, or no more; a click on the banner it brings.
    FullEdge(bool),
    /// A click on the page area's click guard at `x`, `y` (thousandths of it), as Windows delivers one.
    GuardClick {
        x: u32,
        y: u32,
    },
    FullBannerClick,
    /// Text typed into the address field, then Enter.
    Address(String),
    /// A click on the tab row at `index`.
    Pick(usize),
    /// A click on the row's close button.
    Close(usize),
    /// The new tab button.
    NewTab,
    /// A button of the now playing card, by its number (`shell::MediaAct::of_index`).
    Media(i32),
    /// The page of the pane `tab` takes the keys (split view): the engine's own focus event.
    PaneFocus(String),
    /// A left press at a point of the window (client pixels), as the split's pane click.
    PaneClick(i32, i32),
    /// A press on the tab row at `index` that stays held (split view's drag).
    DragStart(usize),
    /// The held row's pointer at a point of the window (client pixels).
    DragTo(i32, i32, Option<usize>),
    /// The held button goes up.
    DragDrop,
    /// The held drag is cancelled, as by a right click or a lost grab.
    DragCancel,
    /// The gap at `gap` (in the state's order) dragged by `(dx, dy)` client pixels and let go.
    GapDrag {
        gap: usize,
        dx: i32,
        dy: i32,
    },
    /// The double click on the gap at `gap`.
    GapDouble(usize),
    /// A right click on the row at `index`: the tab menu.
    Menu(usize),
    /// A row of the open menu (its place).
    MenuPick(i32),
    /// A click outside the open menu.
    MenuClose,
    /// The page of a tab goes on while hidden, as when an agent works in it.
    WorkTab(String, bool),
    /// The sidebar's collapse button.
    Sidebar,
    /// The window's size in device pixels.
    Resize(u32, u32),
    /// A drag of the row at `from` to the slot `to` (in the list as it is).
    Drag {
        from: usize,
        to: usize,
    },
    /// A DevTools Protocol call in the tab in front (a click the page sees as the person's); the answer is
    /// kept under `scripts` by the command's id.
    Cdp {
        method: String,
        params: String,
        /// None: the tab in front.
        tab: Option<String>,
    },
    /// Text typed into the address field, without Enter (the suggestions are asked for).
    Type(String),
    /// The arrow keys in the address field (`delta`: down is 1).
    SuggestMove(i32),
    /// A click on the suggestion at `index`.
    SuggestPick(usize),
    /// A click on the star.
    Star,
    /// Text typed into the history page's search.
    HistorySearch(String),
    /// The history page's delete button on the row at `index`.
    HistoryDelete(usize),
    /// Deletes the last `minutes` of history.
    HistoryLast(i64),
    /// The history page's Clear all.
    HistoryClear,
    /// A click on the history page's row at `index`.
    HistoryOpen(usize),
    /// The history page's Close.
    HistoryClose,
    /// A click on the sidebar's bookmark row at `index`.
    BookmarkClick(usize),
    /// The bookmarks section's new folder button.
    BookmarkFolder,
    /// A right click on the bookmark row at `index`.
    BookmarkMenu(usize),
    /// A row of the bookmark menu.
    BookmarkMenuPick(usize),
    /// Text typed into the address field as key events through the window (`TextInput.edited` and its
    /// handler run as for the person's typing), without Enter.
    Keys(String),
    /// Text typed as key events through the window into whatever holds the keys there now (the find bar's
    /// field after Ctrl+F), without moving the keys first.
    TypeHere(String),
    /// One named key (`down`, `up`, `enter`, `escape`) as a key event through the window, to whatever holds
    /// the keys there.
    Press(String),
    /// A left click through the window on the suggestion row at `index` (where the list draws it).
    ClickSuggestion(usize),
    /// A left click through the window in the middle of the page area.
    ClickPage,
    /// A left click through the window on the toolbar's address field (it types there: no centered bar, PR 13).
    ClickAddress,
    /// The permission drawer's button (0 Allow once, 1 Allow always, 2 Block), as its click.
    PermChoose(i32),
    /// A picture of the open menu's window, written to this path.
    MenuShot(String),
    /// Ctrl+F's bar opens and the text is typed into its field.
    Find(String),
    /// The find bar's next and previous buttons.
    FindNext,
    FindPrevious,
    /// The find bar's close button.
    FindClose,
    /// The downloads button.
    Downloads,
    /// The toolbar button's click (opens the popup).
    DownloadsButton,
    /// The popup's foot row.
    DownloadsPopupAll,
    /// The downloads list's buttons on the row at `index`.
    DownloadPause(usize),
    DownloadResume(usize),
    DownloadCancel(usize),
    DownloadOpen(usize),
    DownloadShow(usize),
    DownloadRemove(usize),
    /// The shield button (its page opens or closes).
    Shield,
    /// The shield page's switches: blocking for the site in front, and everywhere.
    ShieldSite,
    ShieldAll,
    /// The shield page's Close.
    ShieldClose,
    /// The shield page scrolled to its foot, where the About block is (PR 21).
    ShieldScrollEnd,
    /// The settings page (Ctrl+,; PR 24): it opens or closes, its "Let AI act in tabs" switch, its Close.
    Settings,
    SettingsActions,
    SettingsClose,
    /// The extensions button (its page opens or closes), and the page's Close.
    Extensions,
    ExtClose,
    /// Text in the extensions page's field, then its Install.
    ExtInstall(String),
    /// The install prompt's Add (true) or Cancel.
    ExtConfirm(bool),
    /// The page's row buttons: on or off, pin, remove, options.
    ExtToggle(usize),
    ExtPin(usize),
    ExtRemove(usize),
    ExtOptions(usize),
    /// A left click through the window on the extension button at `index` (where the bar draws it).
    ExtAction(usize),
    /// The pointer moved onto the extension button at `index`, resting there (its tooltip comes), no click (PR 16).
    ExtHover(usize),
    /// The toolbar's Back (`"which": "back"`) or Forward button: the code its callback runs (`Shell::go`, then the
    /// window's acts), not a click (a Slint callback cannot be called from inside a command) (PR 16).
    NavButton(bool),
    /// A key in the extension popup's view (`"key": "esc"`), through the engine's key path.
    PopupKey(Key),
    /// A key typed into the window that has the keys, as Windows delivers it (`fb_win::page_key`): only under
    /// `--e2e-focus` on the hidden desktop, where the page engine's own window can hold the keys.
    OsKey(Key),
    /// Ctrl and one notch of the wheel, sent to the page as `OsKey` sends a key.
    OsWheel(bool),
    /// Another window comes to the front (true), or this one again, as the person's Alt+Tab does it.
    OsAway(bool),
    /// The terminal panel's dock buttons (`"place": "right" | "bottom" | "left" | "detach"`), as the person's click.
    TermDock(i32),
    /// The panel's New, a tab's close button, and Hide.
    TermNewTab,
    /// A click on an agent's row in the sidebar's list, by its terminal tab's id.
    AgentClick {
        term: u64,
    },
    /// The bar's terminal button, through its Slint callback.
    TermButton,
    TermCloseTab(usize),
    /// A press on a terminal tab's label (`"index"`), through its Slint callback's handler.
    TermPickTab(usize),
    TermHide,
    /// The terminal's body takes the keys (the person's click on it).
    TermFocus,
    /// A pointer on the body (`"kind": 0` down, 1 move, 2 up; `"button"` 0 left (the default), 1 middle, 2 right,
    /// -1 none; device pixels from the body's corner; `"ctrl"`, `"shift"`, `"alt"` as the modifier bits 4, 1, 2).
    TermPointer {
        kind: i32,
        button: i32,
        x: i32,
        y: i32,
        mods: i32,
    },
    /// The panel's find row: open with this text.
    TermFind(String),
    /// A wheel turn on the panel's body, in Slint's units (positive: up, into the scrollback).
    TermWheel {
        dy: i32,
        x: i32,
        y: i32,
        mods: i32,
    },
    /// Pointer events on the terminal panel's body through its window, as the person's pointer (so the body's
    /// TouchArea and its Slint wiring run): `"events": [{"ev": "move"|"press"|"release"|"wheel"|"exit", "x", "y",
    /// "button", "dy"}]`, (x, y) device pixels from the body's corner.
    TermBody(Vec<BodyEv>),
    /// A real click (through the window, as the person's pointer) on the terminal panel's close button (PR 18).
    /// The pointer then leaves the window, unless `"stay": true` (it stays where it clicked, as a person's does).
    TermCloseClick {
        stay: bool,
    },
    /// The pointer onto the close button (its tooltip shows), or off it with `"off": true`.
    TermCloseHover(bool),
    /// `WM_CLOSE` to the main window, as its title bar's X or Alt+F4 send it (the real close path).
    CloseWindow,
    /// Addresses from second launches, one right after the other; with `"close"` the window's close at once after.
    HandOff(Vec<String>, bool),
    /// The window at `index` (oldest first) is the one the commands act on, the state describes, and used last.
    FocusWindow(usize),
    /// `WM_CLOSE` to every shown window of the UI thread, winit's own hidden one among them.
    CloseAllWindows,
    /// Settings > Advanced: the switch "Stay ready after closing", and Quit under it.
    StayReady,
    QuitForReal,
    /// The day's backup, done when the command is.
    BackupNow,
    /// Settings > Advanced > Profile files > Open folder.
    OpenProfile,
    /// What Windows would say of the default browser, and whether its settings did not open.
    DefaultState(fb_win::default_browser::Status, bool),
    /// Settings > Tabs > New room.
    RoomNew,
    /// The room row is pressed: its list opens.
    RoomMenu,
    /// A row of the menu that is open is picked (the rooms' list, a tool's).
    ToolPick(usize),
    /// The settings page's row of the room at this place: a name typed, a colour picked, Remove.
    RoomName(usize, String),
    RoomColour(usize, u8),
    RoomRemove(usize),
    /// Remove's "Close tabs".
    RoomClose(usize),
    /// Tiles (docs/tiles.md): a click on one, one dragged to another's place or out to the list's top, the setting.
    TileOpen(usize),
    TileCarry(usize, usize),
    TileOut(usize),
    TilesToggle,
    /// The card with a tile's icons: "find", "take", "colour", "site" or "done", and with what.
    TileIcon(String, String),
    /// winit's own window is destroyed: no wake-up of the event loop arrives after this.
    LoseLoopWindow,
    /// The detached window's own close (its title bar's X).
    TermCloseWindow,
    /// A key with its modifiers into the panel's key handler (the one its body's key callback calls): `"key"` is
    /// the key's text, one character.
    TermKey {
        text: String,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
    /// The sidebar's slide held `ms` into its time (`"ms": 60`), or let go on (`"ms": null`) (PR 11).
    SlideHold(Option<u32>),
    /// The sidebar's collapse button, its slide held at once `ms` into its time (a slide is shorter than a
    /// command's round trip) (PR 11).
    SidebarAt(u32),
    /// A left click through the window on the extensions' dialog's yes button ("yes": true) or its Cancel, at the
    /// middle of the box it is drawn in, so its TouchArea and callback run (PR 14). No click while it is closed.
    DialogClick(bool),
    /// Shows or hides the extensions' dialog's details, as its Details button does (audit 2026-12-06, 20: the long
    /// list on a short page).
    DialogDetails,
    /// A left click through the window on the extensions page's "Get extensions" button, the same way (PR 11).
    ExtGet,
    /// A left click through the window at a logical point (`"x"`, `"y"`), whatever is drawn there: its TouchArea and
    /// callback run as for the person's click, then the pointer leaves the window (review of PR 20). With `"stay":
    /// true` the pointer stays on the point (review of PR 28: a list closed with the pointer still on its button).
    /// With `"button": "right"` it is a right click (PR 30: the toolbar's menu).
    ClickAt {
        x: i32,
        y: i32,
        stay: bool,
        right: bool,
    },
    /// The pointer onto the window's point (x, y), logical pixels, resting there (a tooltip comes), no click: it leaves
    /// the window first, as `ext-hover` does (PR 23).
    HoverAt {
        x: i32,
        y: i32,
    },
    /// Each still of a page is held back `ms` before the shell takes it, as on a slow screen (PR 23; 0: as it comes).
    StillHold(u64),
    /// A wheel turn through the window at a logical point (`"dy"` logical pixels, up positive), then the pointer leaves
    /// the window (review of PR 20).
    WheelAt {
        x: i32,
        y: i32,
        dy: i32,
    },
    /// The window as Slint draws it, written as a PNG to `path` (PR 12: the pages' design is checked by eye from
    /// these). The answer's state has `snapshot` with the size and how many colours the shot has.
    Snapshot(String),
    /// The downloads popup's window as Slint draws it, as a PNG.
    DownloadsPopupShot(String),
    /// The settings page's switch "Show when AI works in a page", as its click does (PR 25).
    SettingsGlow,
    /// A key with its modifiers pressed through a window, as the person's fingers do (PR 28): the modifier keys go
    /// down, then the key, then all come up. `"key"` as `ctrl+shift+k`; `"in": "detached"` sends it to the detached
    /// terminal window (else the main window).
    Chord {
        key: String,
        detached: bool,
    },
    /// A left click, or the pointer resting (`"hover": true`), at a logical point of the detached terminal window
    /// (PR 28: its dock list). `"off": true` takes the pointer out of the window.
    DetachedPointer {
        x: i32,
        y: i32,
        hover: bool,
        off: bool,
    },
    /// The detached terminal window as Slint draws it, written as a PNG to `path` (PR 28).
    DetachedSnapshot(String),
    /// The settings page's "Reset to Ctrl+`" on the terminal's key, as its callback runs (PR 28).
    TermKeyReset,
    /// The settings page's "Reset to Ctrl+Space" on the quick message key, as its callback runs.
    QuickKeyReset,
    /// The quick message key as Windows hands it to the window in front (its `WM_HOTKEY`, posted to the window:
    /// `fb_win::front_key`; a real hot key cannot be pressed on the e2e's hidden desktop).
    FrontKey,
    /// A click outside the open quick bar by Windows' activation (real focus only): a button held for a moment and the
    /// main window made the active one (`Ctl::quick_click_outside_e2e`; no real input, which would reach the person's
    /// desktop).
    QuickClickOutside,
    /// The quick message bar's tools (docs/quick-message.md 2.7): the stand-in one starts as under the
    /// e2e (`"agent"`: `claude`, `codex` or `agy`; `"command"`), never the real tool.
    QuickAgent {
        agent: String,
        command: String,
    },
    /// A pointer on the open bar through its window (`"what"`: `chip` the model's icon and name, `row` the
    /// open menu's row `"n"`, `undo` the restart line's Undo, `pick` the target button, `attach-x` the attachment
    /// chip's x, `hover-chip` and `hover-pick` the pointer over it only).
    QuickClick {
        what: String,
        n: usize,
    },
    /// The settings page's saved prompts, as its box's callback runs (`"text"`), then written at once.
    QuickPrompts(String),
    /// The pointer over the page area while an element is picked (`"x"`, `"y"`: thousandths of it), and a click there with
    /// `"click"` or a wheel's turn (`"wheel"`: logical pixels, up positive), through the window's own pointer events.
    PickAt {
        x: u32,
        y: u32,
        click: bool,
        wheel: i32,
    },
    /// What new terminal tabs start with from now on (`"command"`; "" the shell only): a stand-in for an AI tool. With
    /// `"hidden"`, a tab with it is made at once, the panel closed.
    TermStart {
        command: String,
        hidden: bool,
    },
    /// A choice on the settings page's Backgrounds card (`"row"`: `search` or `quick`; `"index"`: 0 off, 1 dim, 2
    /// blur, 3 both), as its callback runs.
    Backdrop {
        quick: bool,
        index: i32,
    },
    /// The faces and the Read all button drawn over the window for a snapshot (`"on"`), the quick message's look
    /// check (`faces.slint`).
    FaceLook(bool),
    /// A helper request for the corner card, through the same path as the pipe's (`"method"`: `card`, `question`,
    /// `notice`, or `stop` for the stop hook's turn end; `tabs`, a browser action of Claude's that lights the glow
    /// and ends the send dot's wait; `hello`, `page` (the prompt hook's) and `turn`, through the helper's whole path
    /// as the pipe's are; `"params"` its parameters).
    Card {
        method: String,
        params: Value,
    },
    /// How long the quick message's send dot waits for Claude to start (`"ms"`, for the next dots; 60 s by default).
    QuickDotWait(u64),
    /// Windows' animation effects off (`"on"`: true) or on for the window, as the setting would set them at the start.
    MotionReduce(bool),
    /// A press on the corner card, through its callbacks (`"what"`: `read-all`, `click` (on the card, not a button),
    /// `close` (Escape), `act`, `other`, `pick` with `"n"`, `reply`, `other-text` and `link` with `"text"`, `page` for a
    /// click in the main window, `tap-*` for real clicks: see `Ctl::card_press`).
    CardPress {
        what: String,
        n: usize,
        text: String,
    },
    /// The corner card's window as Slint draws it, written as a PNG to `path`.
    CardSnapshot(String),
    /// The quick message bar's window as it goes to the screen (with its alpha and its glow), written as a PNG to
    /// `path`; with `seen`, also as the screen shows it over the page's colour. With `at` (0 to 1, the bar open and
    /// still; in thousandths), the open's look that far into it for this shot only (the frames of the open,
    /// docs/screenshots/quick).
    QuickSnapshot {
        path: String,
        seen: Option<String>,
        at: Option<u32>,
    },
    /// How the screen blends the quick bar's window, for its glow: "srgb", "linear", or none (as Windows says).
    QuickBlend(Option<String>),
    /// A picture of the front page with the glow at `level` percent and, when `pointer` is given (CSS px of the
    /// page), Claude's pointer there with its label, written as a PNG to `path` (PR 25: the look is checked by eye
    /// from these; the e2e window is off the screen, so the app draws the picture itself from the page's still and
    /// the same pixels its windows show).
    GlowShot {
        path: String,
        level: u8,
        pointer: Option<(i32, i32)>,
    },
}

/// A chord for [`Cmd::Chord`]: Ctrl, Shift, Alt and the key's name (one character, or `esc`, `space`, `enter`,
/// `f1` to `f12`), or `None` for a name it does not know.
pub fn chord_parts(text: &str) -> Option<(bool, bool, bool, String)> {
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    let mut key = None;
    for part in text.split('+') {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            _ if key.is_some() => return None,
            p => key = Some(p.to_string()),
        }
    }
    // A lone "+" splits into empties: not a chord.
    let key = key.filter(|k| !k.is_empty())?;
    let known = key.chars().count() == 1
        || matches!(key.as_str(), "esc" | "space" | "enter" | "pgdn" | "pgup")
        || key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=12).contains(&n));
    known.then_some((ctrl, shift, alt, key))
}

/// Reads a key as the runner names it: modifiers and a key joined by `+` (`ctrl+t`, `alt+left`, `f5`).
pub fn parse_key(text: &str) -> Option<Key> {
    let mut k = Key::new(0, false, false, false);
    for part in text.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => k.ctrl = true,
            "shift" => k.shift = true,
            "alt" => k.alt = true,
            "tab" => k.vk = vk::TAB,
            "left" => k.vk = vk::LEFT,
            "right" => k.vk = vk::RIGHT,
            "pgup" => k.vk = vk::PRIOR,
            "pgdn" => k.vk = vk::NEXT,
            "esc" => k.vk = vk::ESCAPE,
            "enter" => k.vk = vk::RETURN,
            "space" => k.vk = vk::SPACE,
            "delete" => k.vk = vk::DELETE,
            "`" | "backtick" => k.vk = vk::OEM_3,
            "comma" => k.vk = vk::OEM_COMMA,
            "plus" => k.vk = vk::OEM_PLUS,
            "minus" => k.vk = vk::OEM_MINUS,
            f if f.len() >= 2 && f.starts_with('f') && f[1..].parse::<u32>().is_ok() => {
                let n: u32 = f[1..].parse().ok()?;
                if !(1..=12).contains(&n) {
                    return None;
                }
                k.vk = 0x6F + n;
            }
            c if c.len() == 1 => {
                let ch = c.chars().next()?;
                if !ch.is_ascii_alphanumeric() {
                    return None;
                }
                k.vk = u32::from(ch.to_ascii_uppercase());
            }
            _ => return None,
        }
    }
    (k.vk != 0).then_some(k)
}

/// One pointer event of [`Cmd::TermBody`]: (x, y) device pixels from the body's corner; `button` 0 left, 1 middle,
/// 2 right; `dy` logical pixels of wheel (up positive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyEv {
    Move {
        x: i32,
        y: i32,
    },
    Press {
        x: i32,
        y: i32,
        button: i32,
    },
    Release {
        x: i32,
        y: i32,
        button: i32,
    },
    Wheel {
        x: i32,
        y: i32,
        dy: i32,
    },
    /// The pointer leaves the window (Slint ends a grab with a cancel).
    Exit,
}

fn body_ev(v: &serde_json::Value) -> Option<BodyEv> {
    let x = v["x"].as_f64().unwrap_or(0.0) as i32;
    let y = v["y"].as_f64().unwrap_or(0.0) as i32;
    let button = || {
        i32::try_from(v["button"].as_i64().unwrap_or(0))
            .ok()
            .filter(|b| (0..=2).contains(b))
    };
    Some(match v["ev"].as_str()? {
        "move" => BodyEv::Move { x, y },
        "press" => BodyEv::Press {
            x,
            y,
            button: button()?,
        },
        "release" => BodyEv::Release {
            x,
            y,
            button: button()?,
        },
        "wheel" => BodyEv::Wheel {
            x,
            y,
            dy: i32::try_from(v["dy"].as_i64()?).ok()?,
        },
        "exit" => BodyEv::Exit,
        _ => return None,
    })
}

/// Reads a `cmd.json` request: its id and what to do.
pub fn parse_cmd(text: &str) -> Option<(u64, Cmd)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let id = v["id"].as_u64()?;
    let index = |name: &str| v[name].as_u64().and_then(|n| usize::try_from(n).ok());
    let cmd = match v["do"].as_str()? {
        "key" => Cmd::Key {
            key: parse_key(v["key"].as_str()?)?,
            repeat: v["repeat"].as_bool().unwrap_or(false),
        },
        "ctrl-up" => Cmd::CtrlUp,
        "address" => Cmd::Address(v["text"].as_str()?.to_string()),
        "pick" => Cmd::Pick(index("index")?),
        "close" => Cmd::Close(index("index")?),
        "new-tab" => Cmd::NewTab,
        "media" => Cmd::Media(i32::try_from(index("action")?).ok()?),
        "pane-focus" => Cmd::PaneFocus(v["tab"].as_str()?.to_string()),
        "pane-click" => Cmd::PaneClick(
            i32::try_from(v["x"].as_i64()?).ok()?,
            i32::try_from(v["y"].as_i64()?).ok()?,
        ),
        "drag-start" => Cmd::DragStart(index("index")?),
        "drag-to" => Cmd::DragTo(
            i32::try_from(v["x"].as_i64()?).ok()?,
            i32::try_from(v["y"].as_i64()?).ok()?,
            index("window"),
        ),
        "drag-drop" => Cmd::DragDrop,
        "drag-cancel" => Cmd::DragCancel,
        "gap-drag" => Cmd::GapDrag {
            gap: index("gap")?,
            dx: i32::try_from(v["dx"].as_i64().unwrap_or(0)).ok()?,
            dy: i32::try_from(v["dy"].as_i64().unwrap_or(0)).ok()?,
        },
        "gap-double" => Cmd::GapDouble(index("gap")?),
        "menu" => Cmd::Menu(index("index")?),
        "menu-pick" => Cmd::MenuPick(i32::try_from(v["item"].as_i64()?).ok()?),
        "menu-close" => Cmd::MenuClose,
        "work-tab" => Cmd::WorkTab(v["tab"].as_str()?.to_string(), v["on"] == true),
        "sidebar" => Cmd::Sidebar,
        "resize" => Cmd::Resize(
            u32::try_from(v["w"].as_u64()?).ok()?,
            u32::try_from(v["h"].as_u64()?).ok()?,
        ),
        "drag" => Cmd::Drag {
            from: index("from")?,
            to: index("to")?,
        },
        "cdp" => Cmd::Cdp {
            method: v["method"].as_str()?.to_string(),
            params: v["params"].as_str().unwrap_or("{}").to_string(),
            tab: v["tab"].as_str().map(str::to_string),
        },
        "type" => Cmd::Type(v["text"].as_str()?.to_string()),
        "suggest-move" => Cmd::SuggestMove(i32::try_from(v["delta"].as_i64()?).ok()?),
        "suggest-pick" => Cmd::SuggestPick(index("index")?),
        "star" => Cmd::Star,
        "keys" => Cmd::Keys(v["text"].as_str()?.to_string()),
        "type-here" => Cmd::TypeHere(v["text"].as_str()?.to_string()),
        "press" => {
            let key = v["key"].as_str()?;
            if !matches!(
                key,
                "down"
                    | "up"
                    | "home"
                    | "end"
                    | "page-up"
                    | "page-down"
                    | "enter"
                    | "escape"
                    | "backspace"
                    | "f11"
            ) {
                return None;
            }
            Cmd::Press(key.to_string())
        }
        "click-suggestion" => Cmd::ClickSuggestion(index("index")?),
        "click-page" => Cmd::ClickPage,
        "click-address" => Cmd::ClickAddress,
        "history-search" => Cmd::HistorySearch(v["text"].as_str()?.to_string()),
        "history-delete" => Cmd::HistoryDelete(index("index")?),
        "history-last" => Cmd::HistoryLast(v["minutes"].as_i64()?),
        "history-clear" => Cmd::HistoryClear,
        "history-open" => Cmd::HistoryOpen(index("index")?),
        "history-close" => Cmd::HistoryClose,
        "bookmark-click" => Cmd::BookmarkClick(index("index")?),
        "bookmark-folder" => Cmd::BookmarkFolder,
        "bookmark-menu" => Cmd::BookmarkMenu(index("index")?),
        "bookmark-menu-pick" => Cmd::BookmarkMenuPick(index("item")?),
        "find" => Cmd::Find(v["text"].as_str()?.to_string()),
        "find-next" => Cmd::FindNext,
        "find-prev" => Cmd::FindPrevious,
        "find-close" => Cmd::FindClose,
        "downloads" => Cmd::Downloads,
        "downloads-button" => Cmd::DownloadsButton,
        "downloads-popup-all" => Cmd::DownloadsPopupAll,
        "download-pause" => Cmd::DownloadPause(index("index")?),
        "download-resume" => Cmd::DownloadResume(index("index")?),
        "download-cancel" => Cmd::DownloadCancel(index("index")?),
        "download-open" => Cmd::DownloadOpen(index("index")?),
        "download-show" => Cmd::DownloadShow(index("index")?),
        "download-remove" => Cmd::DownloadRemove(index("index")?),
        "shield" => Cmd::Shield,
        "shield-site" => Cmd::ShieldSite,
        "shield-all" => Cmd::ShieldAll,
        "shield-close" => Cmd::ShieldClose,
        "shield-scroll-end" => Cmd::ShieldScrollEnd,
        "settings" => Cmd::Settings,
        "settings-actions" => Cmd::SettingsActions,
        "settings-close" => Cmd::SettingsClose,
        "zoom-chip" => Cmd::ZoomChip,
        "chat" => Cmd::Chat(
            v["what"]
                .as_str()
                .filter(|w| {
                    matches!(
                        *w,
                        "button"
                            | "switch"
                            | "tool"
                            | "codex"
                            | "agy"
                            | "row"
                            | "drop"
                            | "all"
                            | "sweep"
                            | "speech"
                    )
                })?
                .to_string(),
            v["path"].as_str().unwrap_or_default().to_string(),
        ),
        "issues-send" => Cmd::IssuesSend,
        "term-offer" => Cmd::TermOffer(v["open"].as_bool().unwrap_or(true)),
        "full-edge" => Cmd::FullEdge(v["on"].as_bool()?),
        "full-banner-click" => Cmd::FullBannerClick,
        "clear" => Cmd::Clear(
            v["op"].as_str()?.to_string(),
            v["index"].as_u64().unwrap_or(0) as usize,
        ),
        "zoom-default" => Cmd::ZoomDefault(index("index")?),
        "extensions" => Cmd::Extensions,
        "ext-close" => Cmd::ExtClose,
        "ext-install" => Cmd::ExtInstall(v["text"].as_str()?.to_string()),
        "ext-confirm" => Cmd::ExtConfirm(v["yes"].as_bool()?),
        "ext-toggle" => Cmd::ExtToggle(index("index")?),
        "ext-pin" => Cmd::ExtPin(index("index")?),
        "ext-remove" => Cmd::ExtRemove(index("index")?),
        "ext-options" => Cmd::ExtOptions(index("index")?),
        "ext-action" => Cmd::ExtAction(index("index")?),
        "ext-hover" => Cmd::ExtHover(index("index")?),
        "nav-button" => Cmd::NavButton(match v["which"].as_str()? {
            "back" => true,
            "forward" => false,
            _ => return None,
        }),
        "popup-key" => Cmd::PopupKey(parse_key(v["key"].as_str()?)?),
        "os-wheel" => Cmd::OsWheel(v["up"].as_bool()?),
        "os-away" => Cmd::OsAway(v["on"].as_bool()?),
        "os-key" => Cmd::OsKey(parse_key(v["key"].as_str()?)?),
        "term-dock" => Cmd::TermDock(match v["place"].as_str()? {
            "right" => 0,
            "bottom" => 1,
            "left" => 2,
            "detach" => 3,
            _ => return None,
        }),
        "term-new-tab" => Cmd::TermNewTab,
        "agent-click" => Cmd::AgentClick {
            term: v["term"].as_u64()?,
        },
        "term-button" => Cmd::TermButton,
        "term-close-tab" => Cmd::TermCloseTab(index("index")?),
        "term-pick-tab" => Cmd::TermPickTab(index("index")?),
        "term-hide" => Cmd::TermHide,
        "term-focus" => Cmd::TermFocus,
        "term-pointer" => Cmd::TermPointer {
            kind: i32::try_from(v["kind"].as_i64()?)
                .ok()
                .filter(|k| (0..=2).contains(k))?,
            button: match &v["button"] {
                serde_json::Value::Null => 0,
                b => i32::try_from(b.as_i64()?)
                    .ok()
                    .filter(|b| (-1..=2).contains(b))?,
            },
            x: v["x"].as_f64()? as i32,
            y: v["y"].as_f64()? as i32,
            mods: mods_of(&v),
        },
        "term-find" => Cmd::TermFind(v["text"].as_str()?.to_string()),
        "term-wheel" => Cmd::TermWheel {
            dy: i32::try_from(v["dy"].as_i64()?).ok()?,
            x: v["x"].as_f64().unwrap_or(0.0) as i32,
            y: v["y"].as_f64().unwrap_or(0.0) as i32,
            mods: mods_of(&v),
        },
        "term-body" => Cmd::TermBody(
            v["events"]
                .as_array()?
                .iter()
                .map(body_ev)
                .collect::<Option<Vec<_>>>()?,
        ),
        "term-close-click" => Cmd::TermCloseClick {
            stay: v["stay"].as_bool().unwrap_or(false),
        },
        "term-close-hover" => Cmd::TermCloseHover(!v["off"].as_bool().unwrap_or(false)),
        "close-window" => Cmd::CloseWindow,
        "hand-off" => Cmd::HandOff(
            match v["url"].as_array() {
                Some(urls) => urls
                    .iter()
                    .filter_map(|u| Some(u.as_str()?.to_string()))
                    .collect(),
                None => vec![v["url"].as_str()?.to_string()],
            },
            v["close"] == true,
        ),
        "focus-window" => Cmd::FocusWindow(index("index")?),
        "close-all-windows" => Cmd::CloseAllWindows,
        "stay-ready" => Cmd::StayReady,
        "quit-for-real" => Cmd::QuitForReal,
        "backup-now" => Cmd::BackupNow,
        "open-profile" => Cmd::OpenProfile,
        "default-state" => Cmd::DefaultState(
            crate::default_glue::from_word(v["state"].as_str()?)?,
            v["failed"] == true,
        ),
        "room-new" => Cmd::RoomNew,
        "room-menu" => Cmd::RoomMenu,
        "tool-pick" => Cmd::ToolPick(index("item")?),
        "room-name" => Cmd::RoomName(index("index")?, v["text"].as_str()?.to_string()),
        "room-colour" => {
            Cmd::RoomColour(index("index")?, u8::try_from(v["colour"].as_u64()?).ok()?)
        }
        "room-remove" => Cmd::RoomRemove(index("index")?),
        "room-close" => Cmd::RoomClose(index("index")?),
        "tile-open" => Cmd::TileOpen(index("index")?),
        "tile-carry" => Cmd::TileCarry(index("index")?, index("to")?),
        "tile-out" => Cmd::TileOut(index("index")?),
        "tiles-toggle" => Cmd::TilesToggle,
        "tile-icon" => {
            let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            Cmd::TileIcon(text("act"), text("with"))
        }
        "lose-loop-window" => Cmd::LoseLoopWindow,
        "term-close-window" => Cmd::TermCloseWindow,
        "term-key" => Cmd::TermKey {
            text: v["key"]
                .as_str()
                .filter(|k| k.chars().count() == 1)?
                .to_string(),
            ctrl: v["ctrl"].as_bool().unwrap_or(false),
            shift: v["shift"].as_bool().unwrap_or(false),
            alt: v["alt"].as_bool().unwrap_or(false),
        },
        "sidebar-hold" => Cmd::SlideHold(match &v["ms"] {
            serde_json::Value::Null => None,
            ms => Some(u32::try_from(ms.as_u64()?).ok()?),
        }),
        "sidebar-at" => Cmd::SidebarAt(u32::try_from(v["ms"].as_u64()?).ok()?),
        "dialog-click" => Cmd::DialogClick(v["yes"].as_bool()?),
        "ext-get" => Cmd::ExtGet,
        "dialog-details" => Cmd::DialogDetails,
        "click-at" => Cmd::ClickAt {
            x: i32::try_from(v["x"].as_i64()?).ok()?,
            y: i32::try_from(v["y"].as_i64()?).ok()?,
            stay: v["stay"].as_bool().unwrap_or(false),
            right: v["button"].as_str() == Some("right"),
        },
        "hover-at" => Cmd::HoverAt {
            x: i32::try_from(v["x"].as_i64()?).ok()?,
            y: i32::try_from(v["y"].as_i64()?).ok()?,
        },
        "still-hold" => Cmd::StillHold(v["ms"].as_u64()?),
        "wheel-at" => Cmd::WheelAt {
            x: i32::try_from(v["x"].as_i64()?).ok()?,
            y: i32::try_from(v["y"].as_i64()?).ok()?,
            dy: i32::try_from(v["dy"].as_i64()?).ok()?,
        },
        "snapshot" => Cmd::Snapshot(v["path"].as_str()?.to_string()),
        "menu-shot" => Cmd::MenuShot(v["path"].as_str()?.to_string()),
        "perm-choose" => Cmd::PermChoose(i32::try_from(index("button")?).ok()?),
        "downloads-popup-shot" => Cmd::DownloadsPopupShot(v["path"].as_str()?.to_string()),
        "settings-glow" => Cmd::SettingsGlow,
        "chord" => Cmd::Chord {
            key: v["key"]
                .as_str()
                .filter(|k| chord_parts(k).is_some())?
                .to_string(),
            detached: v["in"].as_str() == Some("detached"),
        },
        "detached-snapshot" => Cmd::DetachedSnapshot(v["path"].as_str()?.to_string()),
        "term-key-reset" => Cmd::TermKeyReset,
        "quick-key-reset" => Cmd::QuickKeyReset,
        "front-key" => Cmd::FrontKey,
        "quick-click-outside" => Cmd::QuickClickOutside,
        "quick-agent-cmd" => Cmd::QuickAgent {
            agent: v["agent"]
                .as_str()
                .filter(|a| matches!(*a, "claude" | "codex" | "agy"))?
                .to_string(),
            command: v["command"].as_str()?.to_string(),
        },
        "quick-click" => Cmd::QuickClick {
            what: v["what"]
                .as_str()
                .filter(|w| {
                    let all = "chip row undo hover-chip pick attach-x hover-pick send";
                    all.split(' ').any(|k| k == *w)
                })?
                .to_string(),
            n: usize::try_from(v["n"].as_u64().unwrap_or(0)).ok()?,
        },
        "quick-prompts" => Cmd::QuickPrompts(v["text"].as_str()?.to_string()),
        "guard-click" => Cmd::GuardClick {
            x: u32::try_from(v["x"].as_u64()?).ok()?,
            y: u32::try_from(v["y"].as_u64()?).ok()?,
        },
        "pick-at" => Cmd::PickAt {
            x: u32::try_from(v["x"].as_u64()?).ok()?,
            y: u32::try_from(v["y"].as_u64()?).ok()?,
            click: v["click"].as_bool().unwrap_or(false),
            wheel: i32::try_from(v["wheel"].as_i64().unwrap_or(0)).ok()?,
        },
        "term-start" => Cmd::TermStart {
            command: v["command"].as_str()?.to_string(),
            hidden: v["hidden"].as_bool().unwrap_or(false),
        },
        "backdrop" => Cmd::Backdrop {
            quick: match v["row"].as_str()? {
                "search" => false,
                "quick" => true,
                _ => return None,
            },
            index: i32::try_from(v["index"].as_i64()?)
                .ok()
                .filter(|i| (0..=3).contains(i))?,
        },
        "face-look" => Cmd::FaceLook(v["on"].as_bool()?),
        "card" => Cmd::Card {
            method: match v["method"].as_str()? {
                m @ ("card" | "question" | "notice" | "stop" | "tabs" | "page_text" | "hello"
                | "page" | "turn" | "navigate" | "open_tab" | "switch_tab" | "close_tab"
                | "screenshot" | "snapshot" | "click" | "type" | "press" | "scroll"
                | "wait") => m.to_string(),
                _ => return None,
            },
            params: v["params"].clone(),
        },
        "quick-dot-wait" => Cmd::QuickDotWait(v["ms"].as_u64().filter(|&n| n > 0)?),
        "motion-reduce" => Cmd::MotionReduce(v["on"].as_bool()?),
        "card-press" => Cmd::CardPress {
            what: v["what"].as_str()?.to_string(),
            n: usize::try_from(v["n"].as_u64().unwrap_or(0)).ok()?,
            text: v["text"].as_str().unwrap_or_default().to_string(),
        },
        "card-snapshot" => Cmd::CardSnapshot(v["path"].as_str()?.to_string()),
        "quick-snapshot" => Cmd::QuickSnapshot {
            path: v["path"].as_str()?.to_string(),
            seen: v["seen"].as_str().map(str::to_string),
            at: v["at"]
                .as_f64()
                .map(|t| (t.clamp(0.0, 1.0) * 1000.0).round() as u32),
        },
        "quick-blend" => Cmd::QuickBlend(v["blend"].as_str().map(str::to_string)),
        "detached-pointer" => Cmd::DetachedPointer {
            x: i32::try_from(v["x"].as_i64().unwrap_or(0)).ok()?,
            y: i32::try_from(v["y"].as_i64().unwrap_or(0)).ok()?,
            hover: v["hover"].as_bool().unwrap_or(false),
            off: v["off"].as_bool().unwrap_or(false),
        },
        "glow-shot" => Cmd::GlowShot {
            path: v["path"].as_str()?.to_string(),
            level: u8::try_from(v["level"].as_u64()?)
                .ok()
                .filter(|l| *l <= 100)?,
            pointer: match &v["pointer"] {
                Value::Null => None,
                p => Some((
                    i32::try_from(p[0].as_i64()?).ok()?,
                    i32::try_from(p[1].as_i64()?).ok()?,
                )),
            },
        },
        _ => return None,
    };
    Some((id, cmd))
}

/// The modifier bits of a pointer or wheel command: `"shift"` 1, `"alt"` 2, `"ctrl"` 4.
fn mods_of(v: &serde_json::Value) -> i32 {
    let on = |k: &str| v[k].as_bool().unwrap_or(false);
    i32::from(on("shift")) | (i32::from(on("alt")) << 1) | (i32::from(on("ctrl")) << 2)
}

/// The largest request file read (a script or a command): a bigger one is dropped unread.
pub const REQUEST_MAX: u64 = 1024 * 1024;

/// The bytes of the file at `path`, read only when it is at most `max` bytes (its size is looked at first).
pub fn read_small_bytes(path: &Path, max: u64) -> Option<Vec<u8>> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > max {
        log::warn!("a file of {len} bytes was not read (over {max})");
        return None;
    }
    let mut bytes = Vec::with_capacity(len as usize);
    use std::io::Read as _;
    std::fs::File::open(path)
        .ok()?
        .take(max)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// The text of the file at `path`, read only when it is at most `max` bytes (its size is looked at first, so a
/// huge file is never read into memory).
pub fn read_small(path: &Path, max: u64) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > max {
        log::warn!("e2e: a request file of {len} bytes was dropped unread");
        let _ = std::fs::remove_file(path);
        return None;
    }
    let mut text = String::new();
    use std::io::Read as _;
    std::fs::File::open(path)
        .ok()?
        .take(max)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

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
        // The runner may hold the file open for a moment as it reads it: the swap is tried again a few times, or
        // the last state would stay unwritten until something else changes.
        let mut done = Ok(());
        for attempt in 0..5 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            done = std::fs::write(&tmp, &text)
                .and_then(|()| std::fs::rename(&tmp, self.dir.join(STATE_FILE)));
            if done.is_ok() {
                break;
            }
        }
        if let Err(e) = done {
            log::warn!("e2e: the state could not be written: {e}");
        }
    }

    /// Takes the runner's script request, if one is there (the file is removed, so it runs once).
    pub fn take_script(&self) -> Option<ScriptAsk> {
        let path = self.dir.join(SCRIPT_FILE);
        let text = read_small(&path, REQUEST_MAX)?;
        let _ = std::fs::remove_file(&path);
        let ask = parse_script(&text);
        if ask.is_none() {
            log::warn!("e2e: a script request could not be read");
        }
        ask
    }

    /// Takes the runner's command, if one is there (the file is removed, so it runs once). A command that
    /// cannot be read is dropped; its id, when it has one, is still reported done (with nothing done), so the
    /// runner does not wait for it.
    pub fn take_cmd(&self) -> Option<Result<(u64, Cmd), Option<u64>>> {
        let path = self.dir.join(CMD_FILE);
        let text = read_small(&path, REQUEST_MAX)?;
        let _ = std::fs::remove_file(&path);
        Some(parse_cmd(&text).ok_or_else(|| {
            log::warn!("e2e: a command could not be read");
            serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["id"].as_u64())
        }))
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

/// The extensions' dialog as the e2e reads it (PR 14).
fn dialog_json(d: Option<&crate::extensions::DialogView>) -> Value {
    use crate::extensions::DialogView;
    match d {
        None => Value::Null,
        Some(DialogView::Getting) => json!({"mode": "getting"}),
        Some(DialogView::Prompt(p)) => json!({
            "mode": "prompt",
            "id": p.id,
            "name": p.name,
            "version": p.version,
            "warnings": p.warnings,
            "replaces": p.replaces,
        }),
        Some(DialogView::Remove { id, name, .. }) => {
            json!({"mode": "remove", "id": id, "name": name})
        }
        Some(DialogView::Failed(why)) => json!({"mode": "failed", "error": why}),
        Some(DialogView::EndDownloads(files)) => {
            json!({"mode": "end-downloads", "count": files.len()})
        }
    }
}

fn probe_json(probe: Option<&ControllerProbe>) -> Value {
    json!(probe.map(|p| {
        json!({
            "bounds": [p.bounds.x, p.bounds.y, p.bounds.w, p.bounds.h],
            "visible": p.visible,
            "url": p.url,
            "title": p.title,
            "browser_pid": p.browser_pid,
            "child_windows": p.child_windows.len(),
            "suspended": p.suspended,
            "memory_low": p.memory_low,
            "muted": p.muted,
            "zoom": p.zoom_milli,
            "in_private": p.in_private,
        })
    }))
}

fn page_json(page: &PageState) -> Value {
    json!({
        "ready": page.ready,
        "url": page.url,
        "title": page.title,
        "loaded": page.loaded,
        "failed": page.failed,
    })
}

/// What the window itself says (the glue reads it from Slint): the address field, the page area it lays out,
/// the sidebar's width and the last command done.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiFacts {
    /// The toolbar popup's frame window as the system has it (PR 17), or null when none shows.
    pub popup_frame: Value,
    /// The address field's text and whether it holds the keys.
    pub address: String,
    pub address_focused: bool,
    /// The page's view as Slint lays it out (device pixels): the page area less the resize band.
    pub page_rect: (i32, i32, i32, i32),
    /// The resize band and whether the page's view covers it (audit 2026-12-06, 4).
    pub edges: Value,
    /// The processes in the app's own job (audit 2026-12-06, 2), or null without one.
    pub app_job: Value,
    /// The sidebar's width (device pixels).
    pub sidebar_w: i32,
    /// The window's client size (device pixels).
    pub window: (i32, i32),
    /// The window's scale (device pixels per logical pixel).
    pub scale: f32,
    /// The tab menu is drawn.
    pub menu_shown: bool,
    /// A still is drawn in the page area, and whether it holds a picture.
    pub still_shown: bool,
    pub still_picture: bool,
    /// The find bar is drawn, its field holds the keys, and its text.
    pub find_shown: bool,
    pub find_focused: bool,
    pub find_text: String,
    /// The downloads list is drawn, and it holds the keys.
    pub downloads_shown: bool,
    pub downloads_focused: bool,
    /// The shield page is drawn, it holds the keys, and the count its button shows.
    pub shield_shown: bool,
    pub shield_focused: bool,
    pub shield_count: i32,
    /// The shield page's line about the lists (its status, with the last check's trouble).
    pub shield_lists: String,
    /// The shield page's About line (PR 21).
    pub shield_about: String,
    /// The extensions page is drawn, and it holds the keys.
    pub extensions_shown: bool,
    pub extensions_focused: bool,
    /// The settings page is drawn, and it holds the keys (PR 24).
    pub settings_shown: bool,
    pub settings_focused: bool,
    /// Where the first extension button sits (logical pixels, window coordinates).
    pub ext_row: (f32, f32),
    /// The sidebar slides now, and its width now (logical pixels) (PR 11).
    pub sidebar_sliding: bool,
    pub sidebar_now: f32,
    /// The last slide's steps: by a frame, by the fallback tick, and how many showed a width strictly between the
    /// rests (PR 11).
    pub sidebar_steps: (u32, u32, u32),
    /// The slide's 16 ms fallback timer runs (it must stop once nothing is owed) (PR 11).
    pub sidebar_timer: bool,
    /// The tools' left end (the extensions button), their right end (the terminal button) and where the window
    /// buttons start (logical pixels, window coordinates) (PR 11).
    pub tools: (f32, f32, f32),
    /// The extension buttons' row (its left end and top) and the address field's left end, logical pixels (PR 23:
    /// the e2e rests the pointer on each icon of the top row).
    pub tool_row: (f32, f32, f32),
    /// The box the tooltip asked for belongs to (logical pixels), while one is asked for (PR 23).
    pub tip_box: Option<[f32; 4]>,
    /// The extensions' dialog (PR 14): drawn, it holds the keys, its yes and Cancel buttons' boxes, and the added
    /// bubble is drawn (logical pixels, window coordinates; x, y, width, height).
    pub dialog_drawn: bool,
    pub dialog_focused: bool,
    pub dialog_yes: [f32; 4],
    pub dialog_no: [f32; 4],
    pub bubble_drawn: bool,
    /// The address row's right end, and the "Get extensions" button's box (PR 11).
    pub bar_right: f32,
    pub ext_get_btn: [f32; 4],
    /// The toolbar's tooltip: shown, and the text asked for (none: no rest under way) (PR 16).
    pub tip: (bool, Option<String>),
    /// The tooltip's own window (PR 23, `tip_window.rs`) as the system has it, or null when none shows.
    pub tip_window: Value,
    /// The tooltip's window shows and its bubble reaches over the page area (PR 23: the page stays live under it).
    pub tip_over_page: bool,
    /// The page area's click guard (`click_guard.rs`) as the system has it, or null when none shows.
    pub click_guard: Value,
    /// The glow around the page while Claude works and Claude's pointer (PR 25, `glow.rs`): the model and the
    /// windows.
    pub glow: Value,
    /// The centered address bar (PR 13): drawn, its field holds the keys, its text, how far its entrance has come
    /// (1: fully shown), its box and its first row's top (logical pixels, window coordinates).
    /// Where the window's parts sit (logical pixels), for the small-window layout check (audit 2026-12-06):
    /// `LayoutFacts` as a JSON object, or null.
    pub layout: Value,
    /// The id of the last command done.
    pub cmd_done: u64,
}

fn phase_word(p: Phase) -> &'static str {
    match p {
        Phase::Hidden => "hidden",
        Phase::Live => "live",
        Phase::Capturing(_) => "capturing",
        Phase::Covering(_) => "covering",
        Phase::Still => "still",
    }
}

/// Every tab: its page, whether it is in front, and what its view says of itself.
pub fn tabs_json(shell: &Shell) -> Value {
    let web = shell.web();
    let active = shell.active();
    Value::Array(
        shell
            .tabs()
            .tabs()
            .iter()
            .map(|t| {
                let page = shell.page_of(&t.id).cloned().unwrap_or_default();
                let mut v = page_json(&page);
                v["id"] = json!(t.id);
                v["pinned"] = json!(t.pinned);
                v["active"] = json!(Some(t.id.as_str()) == active);
                v["loading"] = json!(page.loading);
                v["can_back"] = json!(page.can_back);
                v["can_forward"] = json!(page.can_forward);
                v["favicon"] = json!(page.favicon.as_ref().map(Vec::len));
                // The icon's width: a PNG's header holds it (`favicon-sharp`).
                v["favicon_w"] =
                    json!(page.favicon.as_ref().and_then(|b| {
                        Some(u32::from_be_bytes(b.get(16..20)?.try_into().ok()?))
                    }));
                v["opened"] = json!(page.opened);
                // A new tab: its row says so and may have the browser's own icon.
                v["new_tab"] = json!(page.new_tab);
                v["start_icon"] = json!(shell.start_icon(&t.id));
                v["asleep"] = json!(shell.is_asleep(&t.id));
                v["sleep"] = json!(shell.sleep_level(&t.id).word());
                v["region"] = json!(shell.web().view_region(&fb_web::Slot::page(&t.id)));
                v["keep_awake"] = json!(shell.kept_awake(&t.id));
                v["audio"] = json!(shell.playing(&t.id));
                // The small picture of the page is made (the Ctrl+Tab switcher's).
                v["pictured"] = json!(shell.thumb_of(&t.id).is_some());
                v["guard"] = json!(shell.sleep_guard(&t.id).map(|g| g.word()));
                v["probe"] = probe_json(web.probe(&t.id).as_ref());
                // The browser's own page the tab shows (2026-12-12: pages open as tabs), else null.
                if let Some(app) = shell.app_page_of(&t.id) {
                    v["app_page"] = json!(app.title());
                    v["title"] = json!(app.title());
                } else {
                    v["app_page"] = Value::Null;
                }
                v
            })
            .collect(),
    )
}

/// The extension part of the state: the plan, what the engine said, and the popup view.
pub fn ext_json(
    plan: Option<&ExtPlan>,
    st: &ExtState,
    popup: &PageState,
    popup_probe: Option<&ControllerProbe>,
) -> Value {
    let Some(plan) = plan else {
        return Value::Null;
    };
    json!({
        "folder": plan.folder.to_string_lossy(),
        "manifest_error": plan.manifest_error,
        "asked": st.asked,
        "id": st.loaded.as_ref().map(|e| e.id.clone()),
        "name": st.loaded.as_ref().map(|e| e.name.clone()),
        "enabled": st.loaded.as_ref().map(|e| e.enabled),
        "error": st.error,
        "popup_url": st.popup_url,
        "popup_error": st.popup_error,
        "popup": page_json(popup),
        "popup_probe": probe_json(popup_probe),
    })
}

/// The answers of the runner's scripts, by id: `{"ok": <the script's JSON text>}` or `{"err": why}`.
pub fn scripts_json(shell: &Shell) -> Value {
    let map: serde_json::Map<String, Value> = shell
        .scripts()
        .iter()
        .map(|(id, r)| {
            let v = match r {
                Ok(text) => json!({ "ok": text }),
                Err(e) => json!({ "err": e }),
            };
            (id.to_string(), v)
        })
        .collect();
    Value::Object(map)
}

/// The records as the window shows them: the star, the suggestions, the history page and the bookmarks.
pub fn records_json(shell: &Shell) -> Value {
    let v = shell.view();
    let r = shell.records();
    let lib = shell.library();
    json!({
        "bookmarks_loaded": lib.bookmarks().is_some(),
        "can_star": v.can_star,
        "starred": v.starred,
        "suggestions": r.suggestions.iter().map(|s| json!({
            "url": s.url,
            "title": s.title,
            "visits": s.visits,
            "bookmarked": s.bookmarked,
        })).collect::<Vec<_>>(),
        "suggest_selected": r.suggest_selected,
        "suggest_recent": r.recent_rows,
        "tab_hits": r.tab_hits.iter().map(|t| json!({
            "id": t.id,
            "url": t.url,
            "title": t.title,
        })).collect::<Vec<_>>(),
        "history": r.history.as_ref().map(|h| json!({
            "query": h.query,
            "loaded": h.loaded,
            "error": h.error,
            "entries": h.entries.iter().map(|e| json!({
                "url": e.url,
                "title": e.title,
                "visits": e.visits,
            })).collect::<Vec<_>>(),
        })),
        "bookmarks": r.bookmarks.iter().map(|b| json!({
            "id": b.id,
            "title": b.title,
            "url": b.url,
            "folder": b.folder,
            "open": b.open,
            "inner": b.inner,
        })).collect::<Vec<_>>(),
        "bookmark_menu": r.bookmark_menu,
        "store_error": lib.error(),
    })
}

/// The find bar: the shell's and the window's sides.
pub fn find_json(shell: &Shell, ui: &UiFacts) -> Value {
    let f = shell.find_bar();
    json!({
        "open": f.open,
        "query": f.query,
        "count": f.matches.map(|m| m.count),
        "active": f.matches.map(|m| m.active),
        "error": f.error,
        "readout": f.readout(),
        "shown": ui.find_shown,
        "focused": ui.find_focused,
        "text": ui.find_text,
    })
}

/// The downloads: the folder, the list's rows and the button's mark.
pub fn downloads_json(shell: &Shell, ui: &UiFacts) -> Value {
    let d = shell.downloads();
    let which = shell.downloads_here();
    let mark = d.mark(which);
    json!({
        "folder": d.folder().map(|p| p.to_string_lossy().into_owned()),
        "loaded": d.loaded(),
        "open": d.is_open(),
        "shown": ui.downloads_shown,
        "focused": ui.downloads_focused,
        "active": mark.active,
        "fraction": mark.fraction,
        "done_mark": mark.done,
        "items": d.items_for(which).map(|i| json!({
            "id": i.id,
            "file": i.file(),
            "path": i.path.to_string_lossy(),
            "url": i.url,
            "state": i.status.word(),
            "received": i.received,
            "total": i.total,
            "running": i.engine.is_some(),
            "text": d.text_of(i),
            "gone": d.is_gone(i.id),
        })).collect::<Vec<_>>(),
    })
}

/// The ad blocker: its engine's status and what the shield shows for the page in front.
pub fn adblock_json(shell: &Shell, ui: &UiFacts) -> Value {
    let v = shell.view().shield;
    json!({
        "ready": v.status.ready,
        "lists": v.status.lists,
        "checked_ms": v.status.checked_ms,
        "trouble": v.status.trouble,
        "count": v.count,
        "site": v.site,
        "site_on": v.site_on,
        "on": v.on,
        "open": v.open,
        "shown": ui.shield_shown,
        "focused": ui.shield_focused,
        "button_count": ui.shield_count,
        "lists_line": ui.shield_lists,
        "about": ui.shield_about,
        "blocked": shell.tabs().tabs().iter()
            .map(|t| shell.page_of(&t.id).map_or(0, |p| p.blocked))
            .collect::<Vec<_>>(),
        "credits": shell.shield().credits().len(),
    })
}

/// The extensions: the list, the start's settling, the page and its prompt, the buttons and the popup.
pub fn extensions_json(shell: &Shell, ui: &UiFacts) -> Value {
    let x = shell.exts();
    let popup = shell.ext_popup();
    let popup_probe = popup.and_then(|(tab, _, _)| shell.web().probe_view(&Slot::overlay(tab)));
    json!({
        "settle": match x.settle() {
            crate::extensions::Settle::Waiting => "waiting",
            crate::extensions::Settle::Running(_) => "running",
            crate::extensions::Settle::Done => "done",
        },
        "held": shell.held().map(|(t, u)| json!({"tab": t, "url": u})),
        "entries": x.registry().entries.iter().map(|e| json!({
            "id": e.id,
            "engine_id": e.engine_id,
            "name": e.name,
            "version": e.version,
            "enabled": e.enabled,
            "pinned": e.pinned,
            "signed": e.signed,
            "source": serde_json::to_value(&e.source).unwrap_or(Value::Null),
            "folder": e.folder(x.root()).to_string_lossy(),
            "permissions": e.permissions,
            "host_permissions": e.host_permissions,
        })).collect::<Vec<_>>(),
        "open": x.is_open(),
        "shown": ui.extensions_shown,
        "focused": ui.extensions_focused,
        "busy": x.busy(),
        "message": x.message().map(|(err, text)| json!({"error": err, "text": text})),
        "prompt": x.prompt().map(|p| json!({
            "id": p.id,
            "name": p.name,
            "version": p.version,
            "warnings": p.warnings,
            "permissions": p.permissions,
            "signed": p.signed,
            "replaces": p.replaces,
            "icon": p.icon.as_ref().map(|i| i.to_string_lossy().into_owned()),
        })),
        "dialog": dialog_json(if shell.close_asked() { shell.view().ext_dialog } else { x.dialog() }.as_ref()),
        "dialog_drawn": ui.dialog_drawn,
        "dialog_focused": ui.dialog_focused,
        "dialog_yes": ui.dialog_yes,
        "dialog_no": ui.dialog_no,
        "bubble": shell.view().ext_bubble,
        "bubble_drawn": ui.bubble_drawn,
        "stages": x.stages(),
        "buttons": x.buttons().iter().map(|b| json!({
            "id": b.id,
            "title": b.title,
            "has_popup": b.has_popup,
            "icon": b.icon.as_ref().map(|p| p.to_string_lossy().into_owned()),
        })).collect::<Vec<_>>(),
        "button_row": [ui.ext_row.0, ui.ext_row.1],
        "scale": ui.scale,
        "store_on": shell.store().is_some(),
        "store_page": shell.store_page(),
        "store_bridged": shell.store_bridged(),
        "bar_right": ui.bar_right,
        "get_btn": ui.ext_get_btn,
        "popup": popup.map(|(tab, id, a)| json!({
            "tab": tab,
            "id": id,
            "anchor": [a.x, a.y, a.w, a.h],
            "page": page_json(shell.popup()),
            // PR 17: the size its page said (CSS pixels, device pixels per CSS pixel), its box, zoom, and whether it
            // shows yet.
            "fit": shell.popup_fit().map(|f| json!({
                "wish": f.wish.map(|(w, h, d)| json!([w, h, f64::from(d) / 1000.0])),
                "rect": [f.place.rect.x, f.place.rect.y, f.place.rect.w, f.place.rect.h],
                "zoom": f.place.zoom,
                "shown": f.shown,
                "loaded": f.loaded,
            })),
        })),
        // PR 17: the frame the window draws around the shown popup (rounded corners, border, shadow).
        "popup_frame": ui.popup_frame,
        "popup_probe": probe_json(popup_probe.as_ref()),
        // Each open and close of the toolbar popup with its reason (PR 16).
        "popup_log": shell.popup_log(),
        "tip_over_page": ui.tip_over_page,
        "tip": {"shown": ui.tip.0, "want": ui.tip.1, "box": ui.tip_box, "window": ui.tip_window},
    })
}

/// The whole state of a run of the shell. The top level (`url`, `title`, `loaded`, `probe`) is the tab in
/// front's, so a scenario with one tab reads it as before; `tabs` holds every tab.
pub fn shell_json(hwnd: isize, shell: &Shell, park: &Park, ui: &UiFacts) -> Value {
    let web = shell.web();
    let active = shell.active().unwrap_or_default();
    let mut v = state_json(hwnd, shell.page(), web.probe(active).as_ref(), park);
    v["runtime"] = json!(shell.runtime());
    let ext_tab = shell.ext_tab().unwrap_or_default();
    v["extension"] = ext_json(
        shell.ext_plan(),
        shell.ext_state(),
        shell.popup(),
        web.probe_view(&Slot::overlay(ext_tab)).as_ref(),
    );
    v["scripts"] = scripts_json(shell);
    v["tabs"] = tabs_json(shell);
    v["active"] = json!(shell.active());
    v["active_index"] = json!(shell.active().and_then(|a| shell.tabs().index_of(a)));
    v["mru"] = json!(shell.tabs().mru());
    // The split shown: each pane's box (window client pixels) and the browser's page it draws.
    v["split"] = shell.split_shown().map_or(Value::Null, |split| {
        let area = shell.bounds();
        let panes: Vec<Value> = split
            .panes
            .iter()
            .map(|(id, r, page)| {
                json!({
                    "id": id,
                    "box": [area.x + r.x, area.y + r.y, r.w, r.h],
                    "page": page.map(InternalPage::label),
                })
            })
            .collect();
        let gaps: Vec<Value> = split
            .gaps
            .iter()
            .map(|(r, row)| json!({"box": [area.x + r.x, area.y + r.y, r.w, r.h], "row": row}))
            .collect();
        json!({ "panes": panes, "gaps": gaps })
    });
    // The shows and hides of the tabs' views, in order (PR 14: no other tab shows on the way to a new one).
    v["shown_log"] = json!(
        shell
            .shown_log()
            .iter()
            .map(|(n, tab, on)| json!([n, tab, on]))
            .collect::<Vec<_>>()
    );
    v["walking"] = json!(shell.walking());
    v["controllers"] = json!(web.controllers());
    // The new tab page made ahead: in no tab list, its view hidden.
    v["spare"] = shell.spare().map_or(Value::Null, |(id, ready)| {
        let probe = web.probe(id);
        json!({
            "id": id,
            "ready": ready,
            "visible": probe.as_ref().map(|p| p.visible),
        })
    });
    let sc = shell.sleep_config();
    v["sleep"] = json!({
        "on": sc.on,
        "suspend_after_ms": sc.suspend_after.as_millis() as u64,
        "discard_after_ms": sc.discard_after.as_millis() as u64,
        "pinned_awake": sc.pinned_awake,
    });
    v["closed"] = json!(
        shell
            .closed()
            .iter()
            .map(|c| c.tab.url.clone())
            .collect::<Vec<_>>()
    );
    let b = shell.bounds();
    v["bounds"] = json!([b.x, b.y, b.w, b.h]);
    v["sidebar"] = json!({
        "mode": shell.sidebar().word(),
        "width": ui.sidebar_w,
        "sliding": ui.sidebar_sliding,
        "now": ui.sidebar_now,
        "steps": {
            "frames": ui.sidebar_steps.0,
            "ticks": ui.sidebar_steps.1,
            "between": ui.sidebar_steps.2,
        },
        "timer": ui.sidebar_timer,
    });
    v["toolbar"] = json!({
        "ext_x": ui.tools.0,
        "right": ui.tools.1,
        "window_buttons_x": ui.tools.2,
        "row_x": ui.tool_row.0,
        "row_y": ui.tool_row.1,
        "field_x": ui.tool_row.2,
    });
    let (still, _) = shell.still();
    v["overlay"] = json!({
        "menu": shell.menu_tab(),
        "phase": phase_word(shell.phase()),
        "still_bytes": still.map(<[u8]>::len),
        "menu_shown": ui.menu_shown,
        "still_shown": ui.still_shown,
        "still_picture": ui.still_picture,
        "hides": shell.hide_log().iter().map(|(ms, how)| json!([ms, how])).collect::<Vec<_>>(),
        // PR 23: how long the last stills took (ms from the ask, bytes or null when the engine gave none).
        "still_times": shell.still_times().iter().map(|(ms, b)| json!([ms, b])).collect::<Vec<_>>(),
        // The last still asked for (its token, null before the first): a tooltip asks for none.
        "still_ask": shell.last_still_ask(),
        // The click guard over the page area while the view waits for its still (null when none).
        "click_guard": ui.click_guard,
    });
    v["glow"] = ui.glow.clone();
    v["ui"] = json!({
        "address": ui.address,
        "address_focused": ui.address_focused,
        "page_rect": [ui.page_rect.0, ui.page_rect.1, ui.page_rect.2, ui.page_rect.3],
        "edges": ui.edges,
        "app_job": ui.app_job,
        "window": [ui.window.0, ui.window.1],
        "scale": ui.scale,
    });
    let view = shell.view();
    // The internal page up over the tab's page, by its label (PR 16), or null.
    v["internal_page"] = json!(shell.internal_page().map(crate::shell::InternalPage::label));
    v["bar"] = json!({
        "address": view.address,
        "security": view.security.word(),
        "loading": view.loading,
        "can_back": view.can_back,
        "can_forward": view.can_forward,
        "window_title": view.window_title,
    });
    v["omni"] = json!({
        "state": match shell.omni() {
            Omni::Closed => "closed",
            Omni::Open => "open",
            Omni::Closing => "closing",
        },
    });
    v["records"] = records_json(shell);
    v["find"] = find_json(shell, ui);
    v["downloads"] = downloads_json(shell, ui);
    v["adblock"] = adblock_json(shell, ui);
    v["extensions"] = extensions_json(shell, ui);
    v["settings"] = json!({
        "open": shell.view().settings_open,
        "shown": ui.settings_shown,
        "focused": ui.settings_focused,
    });
    v["layout"] = ui.layout.clone();
    v["cmd_done"] = json!(ui.cmd_done);
    v
}

/// The state the hook writes, from the page, the controller's own numbers and the park check.
pub fn state_json(
    hwnd: isize,
    page: &PageState,
    probe: Option<&ControllerProbe>,
    park: &Park,
) -> Value {
    let probe = probe_json(probe);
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
    fn the_drag_commands_parse() {
        for (text, cmd) in [
            (r#""do":"drag-start","index":2"#, Cmd::DragStart(2)),
            (r#""do":"drag-to","x":400,"y":8"#, Cmd::DragTo(400, 8, None)),
            (
                r#""do":"drag-to","x":400,"y":8,"window":1"#,
                Cmd::DragTo(400, 8, Some(1)),
            ),
            (r#""do":"drag-drop""#, Cmd::DragDrop),
            (r#""do":"drag-cancel""#, Cmd::DragCancel),
            (
                r#""do":"gap-drag","gap":0,"dx":40"#,
                Cmd::GapDrag {
                    gap: 0,
                    dx: 40,
                    dy: 0,
                },
            ),
            (r#""do":"gap-double","gap":0"#, Cmd::GapDouble(0)),
        ] {
            let parsed = parse_cmd(&format!(r#"{{"id":1,{text}}}"#));
            assert_eq!(parsed, Some((1, cmd)), "{text}");
        }
        let esc = parse_cmd(r#"{"id":1,"do":"key","key":"esc"}"#);
        assert!(matches!(esc, Some((1, Cmd::Key { .. }))), "{esc:?}");
    }

    #[test]
    fn the_state_names_the_page_the_view_and_the_park() {
        let page = PageState {
            ready: true,
            url: "http://127.0.0.1:5/".into(),
            title: "fb-e2e boot".into(),
            loaded: 1,
            failed: None,
            ..PageState::default()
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
    fn a_script_request_names_its_view_and_bad_ones_are_dropped() {
        assert_eq!(
            parse_script(r#"{"id":3,"view":"popup","js":"1"}"#),
            Some(ScriptAsk {
                id: 3,
                popup: true,
                chat: false,
                js: "1".into()
            })
        );
        assert_eq!(
            parse_script(r#"{"id":4,"js":"2"}"#).map(|a| a.popup),
            Some(false)
        );
        for bad in [
            "",
            "{}",
            r#"{"id":1}"#,
            r#"{"js":"1"}"#,
            r#"{"id":1,"view":"other","js":"1"}"#,
        ] {
            assert_eq!(parse_script(bad), None, "{bad}");
        }
    }

    #[test]
    fn keys_are_read_as_the_runner_names_them() {
        assert_eq!(
            parse_key("ctrl+t"),
            Some(Key::new(vk::T, true, false, false))
        );
        assert_eq!(
            parse_key("Ctrl+Shift+Tab"),
            Some(Key::new(vk::TAB, true, true, false))
        );
        assert_eq!(
            parse_key("alt+left"),
            Some(Key::new(vk::LEFT, false, false, true))
        );
        assert_eq!(parse_key("f5"), Some(Key::new(vk::F5, false, false, false)));
        assert_eq!(
            parse_key("ctrl+1"),
            Some(Key::new(vk::KEY_1, true, false, false))
        );
        assert_eq!(parse_key("ctrl+pgdn").map(|k| k.vk), Some(vk::NEXT));
        assert_eq!(
            parse_key("ctrl+space"),
            Some(Key::new(vk::SPACE, true, false, false))
        );
        for bad in ["", "ctrl", "ctrl+", "f13", "ctrl+%", "banana"] {
            assert_eq!(parse_key(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_terminal_commands_are_read() {
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"term-key","key":"c","ctrl":true}"#),
            Some((
                9,
                Cmd::TermKey {
                    text: "c".into(),
                    ctrl: true,
                    shift: false,
                    alt: false
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":9,"do":"term-key","key":"cc"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":1,"do":"key","key":"ctrl+`"}"#),
            Some((
                1,
                Cmd::Key {
                    key: Key::new(vk::OEM_3, true, false, false),
                    repeat: false
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":2,"do":"term-dock","place":"left"}"#),
            Some((2, Cmd::TermDock(2)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"term-dock","place":"detach"}"#),
            Some((3, Cmd::TermDock(3)))
        );
        assert_eq!(parse_cmd(r#"{"id":4,"do":"term-dock","place":"up"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"term-pointer","kind":1,"x":10,"y":4}"#),
            Some((
                5,
                Cmd::TermPointer {
                    kind: 1,
                    button: 0,
                    x: 10,
                    y: 4,
                    mods: 0
                }
            ))
        );
        assert_eq!(
            parse_cmd(
                r#"{"id":5,"do":"term-pointer","kind":0,"button":2,"x":1,"y":2,"shift":true,"ctrl":true}"#
            ),
            Some((
                5,
                Cmd::TermPointer {
                    kind: 0,
                    button: 2,
                    x: 1,
                    y: 2,
                    mods: 5
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"term-pointer","kind":0,"button":3,"x":1,"y":2}"#),
            None
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"term-wheel","dy":-60,"x":7,"y":9,"alt":true}"#),
            Some((
                5,
                Cmd::TermWheel {
                    dy: -60,
                    x: 7,
                    y: 9,
                    mods: 2
                }
            ))
        );
        assert_eq!(
            parse_cmd(
                r#"{"id":5,"do":"term-body","events":[{"ev":"press","x":3,"y":4,"button":2},{"ev":"exit"},{"ev":"wheel","dy":-60}]}"#
            ),
            Some((
                5,
                Cmd::TermBody(vec![
                    BodyEv::Press {
                        x: 3,
                        y: 4,
                        button: 2
                    },
                    BodyEv::Exit,
                    BodyEv::Wheel {
                        x: 0,
                        y: 0,
                        dy: -60
                    },
                ])
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"term-body","events":[{"ev":"jump"}]}"#),
            None
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"term-close-hover","off":true}"#),
            Some((5, Cmd::TermCloseHover(false)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":6,"do":"term-pointer","kind":7,"x":1,"y":1}"#),
            None
        );
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"term-close-tab","index":0}"#),
            Some((7, Cmd::TermCloseTab(0)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"term-pick-tab","index":1}"#),
            Some((7, Cmd::TermPickTab(1)))
        );
        for (word, cmd) in [
            ("term-new-tab", Cmd::TermNewTab),
            ("term-button", Cmd::TermButton),
            ("term-hide", Cmd::TermHide),
            ("term-focus", Cmd::TermFocus),
            ("term-close-window", Cmd::TermCloseWindow),
            ("backup-now", Cmd::BackupNow),
            ("open-profile", Cmd::OpenProfile),
            ("close-window", Cmd::CloseWindow),
            ("close-all-windows", Cmd::CloseAllWindows),
            ("stay-ready", Cmd::StayReady),
            ("quit-for-real", Cmd::QuitForReal),
            ("lose-loop-window", Cmd::LoseLoopWindow),
            ("term-close-click", Cmd::TermCloseClick { stay: false }),
            ("term-close-hover", Cmd::TermCloseHover(true)),
        ] {
            let text = format!(r#"{{"id":8,"do":"{word}"}}"#);
            assert_eq!(parse_cmd(&text), Some((8, cmd)));
        }
    }

    #[test]
    fn the_point_commands_need_their_point() {
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"click-at","x":10,"y":-4}"#),
            Some((
                3,
                Cmd::ClickAt {
                    x: 10,
                    y: -4,
                    stay: false,
                    right: false
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"click-at","x":10,"y":4,"stay":true,"button":"right"}"#),
            Some((
                3,
                Cmd::ClickAt {
                    x: 10,
                    y: 4,
                    stay: true,
                    right: true
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":4,"do":"click-at","x":10}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"hover-at","x":10,"y":4}"#),
            Some((3, Cmd::HoverAt { x: 10, y: 4 }))
        );
        assert_eq!(parse_cmd(r#"{"id":4,"do":"hover-at","y":10}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":4,"do":"still-hold","ms":600}"#),
            Some((4, Cmd::StillHold(600)))
        );
        assert_eq!(parse_cmd(r#"{"id":4,"do":"still-hold"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"wheel-at","x":1,"y":2,"dy":-300}"#),
            Some((
                5,
                Cmd::WheelAt {
                    x: 1,
                    y: 2,
                    dy: -300
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":6,"do":"wheel-at","x":1,"y":2}"#), None);
    }

    #[test]
    fn the_snapshot_command_needs_its_path() {
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"snapshot","path":"C:\\shots\\a.png"}"#),
            Some((3, Cmd::Snapshot(r"C:\shots\a.png".into())))
        );
        assert_eq!(parse_cmd(r#"{"id":4,"do":"snapshot"}"#), None);
    }

    #[test]
    fn the_glow_commands_are_read() {
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"glow-shot","path":"a.png","level":100,"pointer":[40,60]}"#),
            Some((
                3,
                Cmd::GlowShot {
                    path: "a.png".into(),
                    level: 100,
                    pointer: Some((40, 60))
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"glow-shot","path":"a.png","level":0}"#),
            Some((
                3,
                Cmd::GlowShot {
                    path: "a.png".into(),
                    level: 0,
                    pointer: None
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"glow-shot","path":"a.png","level":101}"#),
            None
        );
        assert_eq!(parse_cmd(r#"{"id":3,"do":"glow-shot","level":1}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"settings-glow"}"#),
            Some((7, Cmd::SettingsGlow))
        );
    }

    #[test]
    fn the_shield_commands_are_read() {
        for (word, cmd) in [
            ("shield", Cmd::Shield),
            ("shield-site", Cmd::ShieldSite),
            ("shield-all", Cmd::ShieldAll),
            ("shield-close", Cmd::ShieldClose),
            ("shield-scroll-end", Cmd::ShieldScrollEnd),
            ("dialog-details", Cmd::DialogDetails),
            ("settings", Cmd::Settings),
            ("settings-actions", Cmd::SettingsActions),
            ("settings-close", Cmd::SettingsClose),
        ] {
            let text = format!(r#"{{"id":7,"do":"{word}"}}"#);
            assert_eq!(parse_cmd(&text), Some((7, cmd)));
        }
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"clear","op":"pick","index":2}"#),
            Some((7, Cmd::Clear("pick".into(), 2)))
        );
        assert!(parse_key("ctrl+shift+delete").is_some_and(|k| k.vk == vk::DELETE));
    }

    #[test]
    fn the_chord_and_detached_pointer_commands_are_read() {
        assert_eq!(
            parse_cmd(r#"{"id":1,"do":"chord","key":"ctrl+shift+k"}"#),
            Some((
                1,
                Cmd::Chord {
                    key: "ctrl+shift+k".into(),
                    detached: false
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":2,"do":"chord","key":"alt+f5","in":"detached"}"#),
            Some((
                2,
                Cmd::Chord {
                    key: "alt+f5".into(),
                    detached: true
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":3,"do":"chord","key":"ctrl+kk"}"#), None);
        assert_eq!(parse_cmd(r#"{"id":3,"do":"chord","key":"ctrl+"}"#), None);
        assert_eq!(parse_cmd(r#"{"id":3,"do":"chord","key":"a+b"}"#), None);
        assert_eq!(
            chord_parts("Ctrl+`"),
            Some((true, false, false, "`".to_string()))
        );
        assert_eq!(
            chord_parts("esc"),
            Some((false, false, false, "esc".to_string()))
        );
        assert_eq!(chord_parts("f13"), None);
        assert_eq!(
            parse_cmd(r#"{"id":6,"do":"term-start","command":"echo hi"}"#),
            Some((
                6,
                Cmd::TermStart {
                    command: "echo hi".into(),
                    hidden: false
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":6,"do":"term-start"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"backdrop","row":"quick","index":3}"#),
            Some((
                7,
                Cmd::Backdrop {
                    quick: true,
                    index: 3
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"backdrop","row":"search","index":0}"#),
            Some((
                7,
                Cmd::Backdrop {
                    quick: false,
                    index: 0
                }
            ))
        );
        for bad in [
            r#"{"id":7,"do":"backdrop","row":"quick","index":4}"#,
            r#"{"id":7,"do":"backdrop","row":"page","index":1}"#,
            r#"{"id":7,"do":"backdrop","index":1}"#,
        ] {
            assert_eq!(parse_cmd(bad), None, "{bad}");
        }
        // The card's time is gone (Max, 2026-12-09): no command sets it.
        assert_eq!(parse_cmd(r#"{"id":8,"do":"card-close","index":0}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":8,"do":"face-look","on":true}"#),
            Some((8, Cmd::FaceLook(true)))
        );
        assert_eq!(parse_cmd(r#"{"id":8,"do":"face-look"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"card","method":"notice","params":{"kind":"x"}}"#),
            Some((
                9,
                Cmd::Card {
                    method: "notice".into(),
                    params: serde_json::json!({"kind": "x"})
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":9,"do":"card","method":"evil"}"#), None);
        // A look at the tab list (PR 37: no action on a page, it lights no glow and ends no send dot's wait), and a
        // read of the page (a browser action: it lights the glow and ends the dot's wait).
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"card","method":"tabs","params":{}}"#),
            Some((
                9,
                Cmd::Card {
                    method: "tabs".into(),
                    params: serde_json::json!({})
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"card","method":"page_text","params":{}}"#),
            Some((
                9,
                Cmd::Card {
                    method: "page_text".into(),
                    params: serde_json::json!({})
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"quick-dot-wait","ms":1500}"#),
            Some((9, Cmd::QuickDotWait(1500)))
        );
        assert_eq!(parse_cmd(r#"{"id":9,"do":"quick-dot-wait","ms":0}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"motion-reduce","on":true}"#),
            Some((9, Cmd::MotionReduce(true)))
        );
        assert_eq!(parse_cmd(r#"{"id":9,"do":"motion-reduce"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"card","method":"hello","params":{}}"#),
            Some((
                9,
                Cmd::Card {
                    method: "hello".into(),
                    params: serde_json::json!({})
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"card-press","what":"pick","n":2}"#),
            Some((
                9,
                Cmd::CardPress {
                    what: "pick".into(),
                    n: 2,
                    text: String::new()
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":9,"do":"card-snapshot"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":6,"do":"term-key-reset"}"#),
            Some((6, Cmd::TermKeyReset))
        );
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"quick-key-reset"}"#),
            Some((7, Cmd::QuickKeyReset))
        );
        assert_eq!(
            parse_cmd(r#"{"id":8,"do":"front-key"}"#),
            Some((8, Cmd::FrontKey))
        );
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"quick-click-outside"}"#),
            Some((9, Cmd::QuickClickOutside))
        );
        assert_eq!(
            parse_cmd(r#"{"id":4,"do":"detached-pointer","x":10,"y":20,"hover":true}"#),
            Some((
                4,
                Cmd::DetachedPointer {
                    x: 10,
                    y: 20,
                    hover: true,
                    off: false
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"detached-pointer","off":true}"#),
            Some((
                5,
                Cmd::DetachedPointer {
                    x: 0,
                    y: 0,
                    hover: false,
                    off: true
                }
            ))
        );
    }

    #[test]
    fn commands_are_read_with_their_ids_and_bad_ones_dropped() {
        assert_eq!(
            parse_cmd(r#"{"id":1,"do":"key","key":"ctrl+w"}"#),
            Some((
                1,
                Cmd::Key {
                    key: Key::new(vk::W, true, false, false),
                    repeat: false
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":2,"do":"address","text":"a.example"}"#),
            Some((2, Cmd::Address("a.example".into())))
        );
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"drag","from":0,"to":3}"#),
            Some((3, Cmd::Drag { from: 0, to: 3 }))
        );
        assert_eq!(
            parse_cmd(r#"{"id":4,"do":"resize","w":900,"h":600}"#),
            Some((4, Cmd::Resize(900, 600)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"menu-pick","item":2}"#),
            Some((5, Cmd::MenuPick(2)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":6,"do":"cdp","method":"Runtime.evaluate","params":"{}"}"#),
            Some((
                6,
                Cmd::Cdp {
                    method: "Runtime.evaluate".into(),
                    params: "{}".into(),
                    tab: None,
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":7,"do":"type","text":"nav 1"}"#),
            Some((7, Cmd::Type("nav 1".into())))
        );
        assert_eq!(
            parse_cmd(r#"{"id":8,"do":"history-last","minutes":60}"#),
            Some((8, Cmd::HistoryLast(60)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":9,"do":"bookmark-menu-pick","item":1}"#),
            Some((9, Cmd::BookmarkMenuPick(1)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":10,"do":"suggest-move","delta":-1}"#),
            Some((10, Cmd::SuggestMove(-1)))
        );
        assert_eq!(parse_cmd(r#"{"id":11,"do":"star"}"#), Some((11, Cmd::Star)));
        assert_eq!(
            parse_cmd(r#"{"id":12,"do":"keys","text":"nav"}"#),
            Some((12, Cmd::Keys("nav".into())))
        );
        assert_eq!(
            parse_cmd(r#"{"id":13,"do":"press","key":"down"}"#),
            Some((13, Cmd::Press("down".into())))
        );
        assert_eq!(parse_cmd(r#"{"id":1,"do":"press","key":"f1"}"#), None);
        assert_eq!(
            parse_cmd(r#"{"id":2,"do":"press","key":"home"}"#),
            Some((2, Cmd::Press("home".into())))
        );
        // The pickers' commands: only the built-in agents get a stand-in, and only the bar's own parts are clicked.
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"quick-agent-cmd","agent":"codex","command":"node x.js"}"#),
            Some((
                3,
                Cmd::QuickAgent {
                    agent: "codex".into(),
                    command: "node x.js".into()
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":3,"do":"quick-agent-cmd","agent":"custom","command":"x"}"#),
            None
        );
        assert_eq!(
            parse_cmd(r#"{"id":4,"do":"quick-click","what":"row","n":2}"#),
            Some((
                4,
                Cmd::QuickClick {
                    what: "row".into(),
                    n: 2
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":4,"do":"quick-click","what":"sent"}"#),
            None
        );
        assert_eq!(
            parse_cmd(r#"{"id":4,"do":"quick-click","what":"attach-x"}"#),
            Some((
                4,
                Cmd::QuickClick {
                    what: "attach-x".into(),
                    n: 0
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":5,"do":"pick-at","x":500,"y":250,"click":true}"#),
            Some((
                5,
                Cmd::PickAt {
                    x: 500,
                    y: 250,
                    click: true,
                    wheel: 0
                }
            ))
        );
        assert_eq!(
            parse_cmd(r#"{"id":6,"do":"quick-prompts","text":"a: b"}"#),
            Some((6, Cmd::QuickPrompts("a: b".into())))
        );
        assert_eq!(
            parse_cmd(r#"{"id":14,"do":"click-suggestion","index":0}"#),
            Some((14, Cmd::ClickSuggestion(0)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":15,"do":"click-page"}"#),
            Some((15, Cmd::ClickPage))
        );
        assert_eq!(
            parse_cmd(r#"{"id":16,"do":"find","text":"kiwi"}"#),
            Some((16, Cmd::Find("kiwi".into())))
        );
        assert_eq!(
            parse_cmd(r#"{"id":17,"do":"find-prev"}"#),
            Some((17, Cmd::FindPrevious))
        );
        assert_eq!(
            parse_cmd(r#"{"id":18,"do":"download-cancel","index":0}"#),
            Some((18, Cmd::DownloadCancel(0)))
        );
        assert_eq!(
            parse_cmd(r#"{"id":19,"do":"downloads"}"#),
            Some((19, Cmd::Downloads))
        );
        assert_eq!(
            parse_cmd(r#"{"id":20,"do":"type-here","text":"kiwi"}"#),
            Some((20, Cmd::TypeHere("kiwi".into())))
        );
        assert_eq!(
            parse_cmd(r#"{"id":21,"do":"key","key":"ctrl+j"}"#),
            Some((
                21,
                Cmd::Key {
                    key: Key::new(u32::from(b'J'), true, false, false),
                    repeat: false
                }
            ))
        );
        assert_eq!(parse_cmd(r#"{"id":1,"do":"type-here"}"#), None);
        assert_eq!(parse_cmd(r#"{"id":1,"do":"find"}"#), None);
        assert_eq!(parse_cmd(r#"{"id":1,"do":"download-open"}"#), None);
        for bad in [
            "",
            r#"{"id":1,"do":"type"}"#,
            r#"{"id":1,"do":"history-open","index":-1}"#,
            r#"{"do":"new-tab"}"#,
            r#"{"id":1,"do":"fly"}"#,
            r#"{"id":1,"do":"pick"}"#,
            r#"{"id":1,"do":"key","key":"nope"}"#,
        ] {
            assert_eq!(parse_cmd(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_command_file_is_taken_once_and_a_bad_one_still_names_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let hook = Hook::new(dir.path()).unwrap();
        assert_eq!(hook.take_cmd(), None);
        let file = dir.path().join("e2e").join(CMD_FILE);
        std::fs::write(&file, r#"{"id":7,"do":"new-tab"}"#).unwrap();
        assert_eq!(hook.take_cmd(), Some(Ok((7, Cmd::NewTab))));
        assert_eq!(hook.take_cmd(), None);
        std::fs::write(&file, r#"{"id":8,"do":"fly"}"#).unwrap();
        assert_eq!(hook.take_cmd(), Some(Err(Some(8))));
    }

    #[test]
    fn a_request_file_too_big_is_dropped_unread() {
        let dir = tempfile::tempdir().unwrap();
        let hook = Hook::new(dir.path()).unwrap();
        let file = dir.path().join("e2e").join(CMD_FILE);
        let big = format!(
            r#"{{"id":7,"do":"find","text":"{}"}}"#,
            "x".repeat(REQUEST_MAX as usize)
        );
        std::fs::write(&file, big).unwrap();
        assert_eq!(hook.take_cmd(), None);
        assert!(!file.exists());
        assert_eq!(read_small(&dir.path().join("none"), 10), None);
    }

    #[test]
    fn a_script_file_is_taken_once() {
        let dir = tempfile::tempdir().unwrap();
        let hook = Hook::new(dir.path()).unwrap();
        assert_eq!(hook.take_script(), None);
        std::fs::write(
            dir.path().join("e2e").join(SCRIPT_FILE),
            r#"{"id":7,"view":"page","js":"x"}"#,
        )
        .unwrap();
        assert_eq!(hook.take_script().map(|a| a.id), Some(7));
        assert_eq!(hook.take_script(), None);
    }

    #[test]
    fn the_extension_state_is_null_without_one_and_full_with_one() {
        let st = ExtState::default();
        assert!(ext_json(None, &st, &PageState::default(), None).is_null());
        let plan = ExtPlan {
            folder: std::path::PathBuf::from(r"C:\e"),
            popup: Some("popup.html".into()),
            open_popup: true,
            manifest_error: None,
        };
        let st = ExtState {
            asked: true,
            loaded: Some(fb_web::LoadedExtension {
                id: "abc".into(),
                name: "n".into(),
                enabled: true,
            }),
            error: None,
            popup_url: Some("chrome-extension://abc/popup.html".into()),
            popup_error: None,
        };
        let popup = PageState {
            ready: true,
            title: "fb-probe popup".into(),
            ..PageState::default()
        };
        let v = ext_json(Some(&plan), &st, &popup, None);
        assert_eq!(v["id"], "abc");
        assert_eq!(v["enabled"], true);
        assert_eq!(v["popup"]["title"], "fb-probe popup");
        assert!(v["popup_probe"].is_null());
        assert!(v["error"].is_null());
        assert!(v["popup_error"].is_null());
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
