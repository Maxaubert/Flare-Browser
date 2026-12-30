//! The toolbar's pins (PR 30; Max, 2026-12-07, verbatim: "let me right click stuff in the toolbar to pin or unpin
//! them, and there should always be a way to pin them back in maybe a toolbar tab in settings for example where i can
//! check off things").
//!
//! The title bar's tools are the pinned extensions' buttons, Downloads, Terminal and the settings cog. A right click
//! on one opens a small menu ([`menu`]); Unpin takes it off the toolbar. The settings page's Toolbar section lists
//! every tool with a check box to pin it back ([`rows`]). The cog is always there: it is the way back to that section.
//!
//! The window's own buttons (Collapse sidebar, Back, Forward, Reload, Chat, the bookmark star, the New tab row) hide the
//! same way (Max, 2026-12-30): a right click on one, or "Manage toolbar", a list with check marks that stays open
//! ([`Tool::Manage`]). A right click on the sidebar's empty space has its own menu ([`Tool::Sidebar`]).
//!
//! The pins are kept in `settings.json` under their own key, `toolbar`
//! (`{"downloads": true, "terminal": true, "back": true, ...}`); a missing or broken value is pinned. An extension's pin is its own,
//! in `extensions.json` as before (the extensions section's Pin does the same). Their keys (Ctrl+J, the terminal's
//! key) work with the buttons unpinned.

use serde_json::{Value, json};

use crate::foot_dock::Item;

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "toolbar";

/// A room in a menu: its number, name and colour.
pub type RoomEntry = (u32, fb_tabs::rooms::Label);

/// A button of the window itself that can be hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Collapse,
    Back,
    Forward,
    Reload,
    Star,
    Chat,
    NewTab,
}

impl Button {
    pub const ALL: [Button; 7] = [
        Button::Collapse,
        Button::Back,
        Button::Forward,
        Button::Reload,
        Button::Star,
        Button::Chat,
        Button::NewTab,
    ];

    /// Its name, its key in `settings.json` and what still does its work while it is hidden (`side_key`: the sidebar's key).
    fn facts(self, side_key: &str) -> (&'static str, &'static str, String) {
        let (name, key, line) = match self {
            Button::Collapse => ("Collapse sidebar", "collapse", side_key),
            Button::Back => ("Back", "back", "Alt+Left"),
            Button::Forward => ("Forward", "forward", "Alt+Right"),
            Button::Reload => ("Reload", "reload", "Ctrl+R"),
            Button::Star => ("Bookmark star", "star", "Ctrl+D"),
            Button::Chat => {
                let line = "Hidden, it is in the sidebar's right click menu.";
                return ("Chat", "chat", line.into());
            }
            Button::NewTab => ("New tab row", "new_tab", "Ctrl+T"),
        };
        (name, key, format!("{line} works too."))
    }

    pub fn title(self) -> &'static str {
        self.facts("").0
    }

    fn key(self) -> &'static str {
        self.facts("").1
    }
}

/// A row of "Manage toolbar": the tool, its name, and whether it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManageRow {
    pub tool: Tool,
    pub title: String,
    pub on: bool,
}

/// A tool of the toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    Downloads,
    Terminal,
    /// The settings cog: never unpinned.
    Settings,
    /// An extension's button, by the extension's id.
    Ext(String),
    /// A tile of the foot dock (a right click on it): where it can move, and the tools that could still be added.
    Dock {
        item: Item,
        left: bool,
        right: bool,
        add: Vec<Item>,
    },
    /// The foot dock's "+" tile: the tools that could be added.
    DockAdd(Vec<Item>),
    /// A button of this toolbar for a tool the dock does not hold (History, Bookmarks, Shield, Extensions): it can go back.
    Bar(Item),
    /// A button of the window itself.
    Button(Button),
    /// The sidebar's empty space. `chat`: the chat's button is hidden, so the menu has it.
    Sidebar {
        collapsed: bool,
        reopen: bool,
        private: bool,
        chat: bool,
    },
    /// "Manage toolbar": every button with a check mark while it shows.
    Manage(Vec<ManageRow>),
    /// The switcher above the tab list: the window's rooms, and the one in front.
    Rooms {
        rooms: Vec<RoomEntry>,
        front: u32,
    },
    /// The tab menu's "Move to room...": the tab and the other rooms.
    TabToRoom {
        tab: String,
        rooms: Vec<RoomEntry>,
    },
}

/// What a row of a tool's menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAct {
    /// Takes the tool off the toolbar.
    Unpin,
    /// Hides a button of the window.
    Hide,
    /// Opens the list of every button ([`Tool::Manage`]) in the menu's place.
    ManageToolbar,
    /// Shows or hides the button of this row; the list stays open.
    Toggle(usize),
    NewTab,
    ReopenTab,
    PrivateWindow,
    ToggleSidebar,
    Chat,
    OpenSettings,
    /// Opens the settings page's Toolbar section.
    ToolbarSettings,
    /// Opens the settings page's Extensions section (an extension's button).
    Manage,
    /// Takes a tile out of the foot dock (its button is then in this toolbar).
    RemoveFromDock,
    /// Moves a tile one place in the dock.
    MoveLeft,
    MoveRight,
    /// Puts a tool in the foot dock (it leaves this toolbar).
    AddToDock(Item),
    /// The room with this number: it comes to the front, or the tab goes there.
    Room(u32),
    /// Opens the settings page's Tabs section, where the rooms are.
    RoomSettings,
}

/// The rows of `tool`'s menu: what each does and its words.
pub fn menu(tool: &Tool) -> Vec<(MenuAct, String)> {
    match tool {
        Tool::Downloads | Tool::Terminal => {
            vec![(MenuAct::Unpin, "Unpin from the toolbar".into()), manage()]
        }
        // The cog stays: its menu only leads to the list that pins the others back.
        Tool::Settings => vec![manage()],
        Tool::Button(_) => vec![(MenuAct::Hide, "Hide this button".into()), manage()],
        Tool::Sidebar {
            collapsed,
            reopen,
            private,
            chat,
        } => {
            let mut rows = vec![(MenuAct::NewTab, "New tab".into())];
            if *reopen {
                rows.push((MenuAct::ReopenTab, "Reopen closed tab".into()));
            }
            rows.push((MenuAct::PrivateWindow, "New private window".into()));
            if *chat && !*private {
                rows.push((MenuAct::Chat, "Chat".into()));
            }
            let words = if *collapsed {
                "Expand sidebar"
            } else {
                "Collapse sidebar"
            };
            rows.push((MenuAct::ToggleSidebar, words.into()));
            rows.push(manage());
            rows.push((MenuAct::OpenSettings, "Settings".into()));
            rows
        }
        Tool::Manage(list) => {
            let mut rows: Vec<_> = (list.iter().enumerate())
                .map(|(i, r)| (MenuAct::Toggle(i), r.title.clone()))
                .collect();
            rows.push((MenuAct::ToolbarSettings, "Toolbar settings".into()));
            rows
        }
        Tool::Ext(_) => vec![
            (MenuAct::Unpin, "Unpin from the toolbar".into()),
            (MenuAct::Manage, "Manage in Settings".into()),
            manage(),
        ],
        Tool::Dock {
            item,
            left,
            right,
            add,
        } => {
            let mut rows = Vec::new();
            if *left {
                rows.push((MenuAct::MoveLeft, "Move left".into()));
            }
            if *right {
                rows.push((MenuAct::MoveRight, "Move right".into()));
            }
            rows.push((MenuAct::RemoveFromDock, "Remove from the dock".into()));
            if *item == Item::Settings {
                rows.push(manage());
            }
            rows.extend(
                add.iter()
                    .map(|i| (MenuAct::AddToDock(*i), i.add_label().into())),
            );
            rows
        }
        Tool::DockAdd(add) => add
            .iter()
            .map(|i| (MenuAct::AddToDock(*i), i.add_label().into()))
            .collect(),
        Tool::Bar(item) => vec![
            (MenuAct::AddToDock(*item), "Move to the dock".into()),
            manage(),
        ],
        Tool::Rooms { rooms, .. } => {
            let mut rows = room_rows(rooms);
            rows.push((MenuAct::RoomSettings, "Room settings".into()));
            rows
        }
        Tool::TabToRoom { rooms, .. } => room_rows(rooms),
    }
}

fn manage() -> (MenuAct, String) {
    (MenuAct::ManageToolbar, "Manage toolbar".into())
}

fn room_rows(rooms: &[RoomEntry]) -> Vec<(MenuAct, String)> {
    (rooms.iter())
        .map(|(id, l)| (MenuAct::Room(*id), l.name.clone()))
        .collect()
}

/// The rooms of `tool`'s menu, its first rows: each row's icon is its room's colour.
pub fn rooms_of(tool: &Tool) -> &[RoomEntry] {
    match tool {
        Tool::Rooms { rooms, .. } | Tool::TabToRoom { rooms, .. } => rooms,
        _ => &[],
    }
}

/// How wide a menu with these rooms wants to be (logical px; 0: as every menu): a long name shows whole. About 7 px a
/// character, and 66 for the dot, the check mark and the padding.
pub fn rooms_width(rooms: &[RoomEntry]) -> f32 {
    let longest = rooms.iter().map(|(_, l)| l.name.chars().count()).max();
    longest.map_or(0.0, |n| 66.0 + 7.0 * n as f32)
}

/// The name of the icon each row of `tool`'s menu shows (`ui/menus.slint`, `MenuGlyph`), in [`menu`]'s order.
pub fn glyphs(tool: &Tool) -> Vec<&'static str> {
    let in_front = |id| matches!(tool, Tool::Rooms { front, .. } if *front == id);
    menu(tool)
        .into_iter()
        .map(|(act, _)| match act {
            MenuAct::Room(id) if in_front(id) => "room-front",
            MenuAct::Room(_) => "room",
            MenuAct::RoomSettings => "settings",
            MenuAct::Unpin => "unpin",
            MenuAct::ToolbarSettings if matches!(tool, Tool::Manage(_)) => "settings",
            MenuAct::ToolbarSettings | MenuAct::ManageToolbar => "toolbar",
            MenuAct::Hide => "hide",
            MenuAct::Toggle(i) => match tool {
                Tool::Manage(rows) if rows.get(i).is_some_and(|r| r.on) => "on",
                _ => "off",
            },
            MenuAct::NewTab => "new-tab",
            MenuAct::ReopenTab => "reopen",
            MenuAct::PrivateWindow => "private",
            MenuAct::ToggleSidebar => "sidebar",
            MenuAct::Chat => "chat",
            MenuAct::OpenSettings => "settings",
            MenuAct::Manage => "manage",
            MenuAct::RemoveFromDock => "undock",
            MenuAct::MoveLeft => "left",
            MenuAct::MoveRight => "right",
            // "Move to the dock" shows the dock; an "Add ..." row the tool it adds.
            MenuAct::AddToDock(_) if matches!(tool, Tool::Bar(_)) => "dock",
            MenuAct::AddToDock(item) => match item {
                Item::Settings => "settings",
                Item::History => "history",
                Item::Downloads => "downloads",
                Item::Shield => "shield",
                Item::Terminal => "terminal",
                Item::Extensions => "extensions",
                Item::Bookmarks => "bookmarks",
            },
        })
        .collect()
}

/// The pins of the built-in tools and the window's own buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pins {
    pub downloads: bool,
    pub terminal: bool,
    /// By [`Button::ALL`]'s order.
    buttons: [bool; Button::ALL.len()],
}

impl Default for Pins {
    fn default() -> Self {
        Self {
            downloads: true,
            terminal: true,
            buttons: [true; Button::ALL.len()],
        }
    }
}

impl Pins {
    /// Whether a button of the window shows.
    pub fn shows(&self, b: Button) -> bool {
        self.buttons[b as usize]
    }

    /// Pins or unpins a built-in tool. False when it cannot change (the cog, an extension).
    pub fn set(&mut self, tool: &Tool, on: bool) -> bool {
        match tool {
            Tool::Downloads => self.downloads = on,
            Tool::Terminal => self.terminal = on,
            Tool::Button(b) => self.buttons[*b as usize] = on,
            _ => return false,
        }
        true
    }

    pub fn to_json(self) -> Value {
        let mut v = json!({"downloads": self.downloads, "terminal": self.terminal});
        for b in Button::ALL {
            v[b.key()] = self.shows(b).into();
        }
        v
    }

    /// The pins `settings.json`'s object holds; a missing or broken value is pinned. There is no key for the cog: a
    /// hand-written one is not read.
    pub fn from_json(v: &Value) -> Self {
        Self {
            downloads: v["downloads"].as_bool().unwrap_or(true),
            terminal: v["terminal"].as_bool().unwrap_or(true),
            buttons: Button::ALL.map(|b| v[b.key()].as_bool().unwrap_or(true)),
        }
    }
}

/// The pins as `settings.json` at `file` holds them.
pub fn read(file: &std::path::Path) -> Pins {
    Pins::from_json(&crate::settings_file::read(file).get(SETTINGS_KEY))
}

/// Writes them to `settings.json` at `file`, every other key kept.
pub fn save(file: &std::path::Path, p: Pins) -> Result<(), String> {
    crate::settings_file::update(file, SETTINGS_KEY, p.to_json())
}

/// An extension the Toolbar section lists: one with a toolbar button (an action in its manifest).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtTool {
    pub id: String,
    pub name: String,
    pub pinned: bool,
    pub enabled: bool,
    pub icon: Option<std::path::PathBuf>,
}

/// One row of the Toolbar section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub tool: Tool,
    pub title: String,
    pub line: String,
    pub on: bool,
    /// The box cannot be unchecked (the cog).
    pub locked: bool,
    pub icon: Option<std::path::PathBuf>,
}

/// "Manage toolbar"'s rows: the window's own buttons, then the tools as [`rows`] has them. The cog cannot be hidden, and a
/// tool the dock holds (`docked`) has no button here to show.
pub fn manage_rows(pins: Pins, exts: &[ExtTool], docked: impl Fn(&Tool) -> bool) -> Vec<ManageRow> {
    let (own, tools): (Vec<Row>, Vec<Row>) = rows(pins, exts, "", "")
        .into_iter()
        .filter(|r| !r.locked && !docked(&r.tool))
        .partition(|r| matches!(r.tool, Tool::Button(_)));
    own.into_iter()
        .chain(tools)
        .map(|r| ManageRow {
            tool: r.tool,
            title: r.title,
            on: r.on,
        })
        .collect()
}

/// The Toolbar section's rows: the extensions' buttons, Downloads, Terminal, Settings, then the window's own buttons.
/// `term_key` and `side_key` are the names of the terminal's and the sidebar's keys.
pub fn rows(pins: Pins, exts: &[ExtTool], term_key: &str, side_key: &str) -> Vec<Row> {
    let mut out: Vec<Row> = exts
        .iter()
        .map(|e| Row {
            tool: Tool::Ext(e.id.clone()),
            title: e.name.clone(),
            line: if e.enabled {
                "An extension's button.".to_string()
            } else {
                "The extension is off. Its button shows once it is on.".to_string()
            },
            on: e.pinned,
            locked: false,
            icon: e.icon.clone(),
        })
        .collect();
    out.push(Row {
        tool: Tool::Downloads,
        title: "Downloads".into(),
        line: "Ctrl+J opens the list too.".into(),
        on: pins.downloads,
        locked: false,
        icon: None,
    });
    out.push(Row {
        tool: Tool::Terminal,
        title: "Terminal".into(),
        line: format!("{term_key} opens it too."),
        on: pins.terminal,
        locked: false,
        icon: None,
    });
    out.push(Row {
        tool: Tool::Settings,
        title: "Settings".into(),
        line: "Always at the bottom of the sidebar.".into(),
        on: true,
        locked: true,
        icon: None,
    });
    out.extend(Button::ALL.into_iter().map(|b| Row {
        tool: Tool::Button(b),
        title: b.title().into(),
        line: b.facts(side_key).2,
        on: pins.shows(b),
        locked: false,
        icon: None,
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pins_default_to_on_and_round_trip() {
        let p = Pins::default();
        assert!(p.downloads && p.terminal);
        assert_eq!(Pins::from_json(&Value::Null), p);
        let off = Pins {
            downloads: false,
            terminal: true,
            ..Pins::default()
        };
        assert_eq!(Pins::from_json(&off.to_json()), off);
        assert_eq!(
            Pins::from_json(&json!({"downloads": "no", "terminal": false, "settings": false})),
            Pins {
                downloads: true,
                terminal: false,
                ..Pins::default()
            },
            "a broken value is pinned, and a key for the cog is not read"
        );
    }

    #[test]
    fn the_cog_cannot_be_unpinned() {
        let mut p = Pins::default();
        assert!(!p.set(&Tool::Settings, false));
        assert!(!p.set(&Tool::Ext("x".into()), false));
        assert_eq!(p, Pins::default());
        assert!(p.set(&Tool::Terminal, false));
        assert!(!p.terminal && p.downloads);
        assert!(
            !menu(&Tool::Settings)
                .iter()
                .any(|(a, _)| *a == MenuAct::Unpin)
        );
        let r = rows(p, &[], "Ctrl+`", "Ctrl+S");
        let cog = r.iter().find(|r| r.tool == Tool::Settings).expect("a row");
        assert!(cog.on && cog.locked);
    }

    #[test]
    fn each_tool_has_its_menu() {
        let words = |t: &Tool| menu(t).into_iter().map(|(_, w)| w).collect::<Vec<_>>();
        assert_eq!(
            words(&Tool::Downloads),
            ["Unpin from the toolbar", "Manage toolbar"]
        );
        assert_eq!(
            words(&Tool::Ext("x".into())),
            [
                "Unpin from the toolbar",
                "Manage in Settings",
                "Manage toolbar"
            ]
        );
        assert_eq!(words(&Tool::Settings), ["Manage toolbar"]);
    }

    #[test]
    fn the_rows_list_every_tool_in_the_toolbar_s_order() {
        let exts = [ExtTool {
            id: "abc".into(),
            name: "Probe".into(),
            pinned: false,
            enabled: true,
            icon: None,
        }];
        let r = rows(
            Pins {
                downloads: false,
                terminal: true,
                ..Pins::default()
            },
            &exts,
            "Ctrl+Shift+K",
            "Ctrl+S",
        );
        let tools: Vec<&Tool> = r.iter().map(|r| &r.tool).collect();
        assert_eq!(
            tools[..4],
            [
                &Tool::Ext("abc".into()),
                &Tool::Downloads,
                &Tool::Terminal,
                &Tool::Settings
            ]
        );
        assert!(!r[0].on && !r[1].on && r[2].on);
        assert!(r[2].line.contains("Ctrl+Shift+K"));
        assert!(
            r.iter()
                .all(|r| !r.title.contains("Claude") && !r.line.contains("Claude"))
        );
    }

    #[test]
    fn the_dock_s_menus_offer_moves_removal_and_the_missing_tools() {
        let words = |t: &Tool| menu(t).into_iter().map(|(_, w)| w).collect::<Vec<_>>();
        let tile = |item, left, right, add: &[Item]| Tool::Dock {
            item,
            left,
            right,
            add: add.to_vec(),
        };
        // The first tile cannot move left, the last not right; Settings' menu leads to the Toolbar section.
        assert_eq!(
            words(&tile(Item::Settings, false, true, &[])),
            ["Move right", "Remove from the dock", "Manage toolbar"]
        );
        assert_eq!(
            words(&tile(Item::Shield, true, false, &[Item::Extensions])),
            ["Move left", "Remove from the dock", "Add Extensions"]
        );
        assert_eq!(
            menu(&tile(Item::Terminal, true, true, &[]))[0].0,
            MenuAct::MoveLeft
        );
        // The "+" tile lists what can be added; a toolbar button of a tool the dock lacks can go back to it.
        assert_eq!(
            menu(&Tool::DockAdd(vec![Item::History, Item::Terminal])),
            [
                (MenuAct::AddToDock(Item::History), "Add History".into()),
                (MenuAct::AddToDock(Item::Terminal), "Add Terminal".into())
            ]
        );
        assert!(menu(&Tool::DockAdd(vec![])).is_empty());
        assert_eq!(
            words(&Tool::Bar(Item::History)),
            ["Move to the dock", "Manage toolbar"]
        );
        // Only Downloads and Terminal take an Unpin, as before.
        assert!(
            !menu(&tile(Item::Downloads, true, true, &[]))
                .iter()
                .any(|(a, _)| *a == MenuAct::Unpin)
        );
    }

    #[test]
    fn saving_keeps_the_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("settings.json");
        std::fs::write(&f, r#"{"terminal": {"place": "left"}}"#).unwrap();
        let p = Pins {
            downloads: false,
            terminal: false,
            ..Pins::default()
        };
        save(&f, p).unwrap();
        assert_eq!(read(&f), p);
        assert_eq!(
            crate::settings_file::read(&f).get("terminal"),
            json!({"place": "left"})
        );
    }

    #[test]
    fn every_menu_row_has_an_icon() {
        for t in [
            Tool::Downloads,
            Tool::Settings,
            Tool::Ext("x".into()),
            Tool::DockAdd(Item::ALL.to_vec()),
            Tool::Bar(Item::History),
            Tool::Button(Button::Collapse),
            sidebar(true, true),
            Tool::Manage(manage_rows(Pins::default(), &[], |_| false)),
            Tool::Rooms {
                rooms: two_rooms(),
                front: 2,
            },
        ] {
            let g = glyphs(&t);
            assert_eq!(g.len(), menu(&t).len(), "{t:?}");
            assert!(g.iter().all(|g| !g.is_empty()));
        }
        assert_eq!(glyphs(&Tool::Bar(Item::History))[0], "dock");
    }

    fn two_rooms() -> Vec<RoomEntry> {
        let label = |name: &str, colour| fb_tabs::rooms::Label {
            name: name.into(),
            colour,
        };
        vec![(1, label("Work", 0)), (2, label("Home", 5))]
    }

    #[test]
    fn a_room_list_marks_the_one_in_front_and_makes_room_for_its_names() {
        let list = Tool::Rooms {
            rooms: two_rooms(),
            front: 2,
        };
        assert_eq!(glyphs(&list), ["room", "room-front", "settings"]);
        let to = Tool::TabToRoom {
            tab: "t1".into(),
            rooms: two_rooms(),
        };
        assert_eq!(glyphs(&to), ["room", "room"]);
        assert_eq!(rooms_of(&to)[1].1.colour, 5);
        assert!(rooms_of(&Tool::Downloads).is_empty() && rooms_width(&[]) < 1.0);
        let mut long = two_rooms();
        long[0].1.name = "x".repeat(fb_tabs::rooms::NAME_MAX);
        assert!(rooms_width(&long) > 340.0);
    }

    fn sidebar(reopen: bool, chat: bool) -> Tool {
        Tool::Sidebar {
            collapsed: false,
            reopen,
            private: false,
            chat,
        }
    }

    #[test]
    fn the_sidebar_s_menu_has_what_can_be_done_now() {
        let words = |t: &Tool| menu(t).into_iter().map(|(_, w)| w).collect::<Vec<_>>();
        assert_eq!(
            words(&sidebar(true, false)),
            [
                "New tab",
                "Reopen closed tab",
                "New private window",
                "Collapse sidebar",
                "Manage toolbar",
                "Settings"
            ]
        );
        // Nothing to reopen; the chat's button is hidden, so the menu is the way to it.
        let w = words(&sidebar(false, true));
        assert!(w.contains(&"Chat".to_string()) && !w.contains(&"Reopen closed tab".to_string()));
    }

    #[test]
    fn a_window_button_hides_and_comes_back_in_the_list() {
        let mut p = Pins::default();
        for b in Button::ALL {
            assert!(p.shows(b));
            assert!(p.set(&Tool::Button(b), false) && !p.shows(b));
            assert_eq!(Pins::from_json(&p.to_json()), p);
        }
        // A file from before them shows them all.
        let old = Pins::from_json(&json!({"downloads": false, "terminal": true}));
        assert!(!old.downloads && Button::ALL.iter().all(|b| old.shows(*b)));
        let docked = |t: &Tool| *t == Tool::Downloads;
        let list = manage_rows(p, &[], docked);
        assert_eq!(list[0].tool, Tool::Button(Button::Collapse));
        assert!(
            !list
                .iter()
                .any(|r| matches!(r.tool, Tool::Downloads | Tool::Settings))
        );
        let g = glyphs(&Tool::Manage(list.clone()));
        assert_eq!(
            (g[0], g[list.len() - 1], g[list.len()]),
            ("off", "on", "settings")
        );
        // The list hands back which row was clicked.
        assert_eq!(menu(&Tool::Manage(list))[2].0, MenuAct::Toggle(2));
    }
}
