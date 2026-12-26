//! The toolbar's pins (PR 30; Max, 2026-12-07, verbatim: "let me right click stuff in the toolbar to pin or unpin
//! them, and there should always be a way to pin them back in maybe a toolbar tab in settings for example where i can
//! check off things").
//!
//! The title bar's tools are the pinned extensions' buttons, Downloads, Terminal and the settings cog. A right click
//! on one opens a small menu ([`menu`]); Unpin takes it off the toolbar. The settings page's Toolbar section lists
//! every tool with a check box to pin it back ([`rows`]). The cog is always there: it is the way back to that section.
//!
//! Downloads' and Terminal's pins are kept in `settings.json` under their own key, `toolbar`
//! (`{"downloads": true, "terminal": true}`); a missing or broken value is pinned. An extension's pin is its own,
//! in `extensions.json` as before (the extensions section's Pin does the same). Their keys (Ctrl+J, the terminal's
//! key) work with the buttons unpinned.

use serde_json::{Value, json};

use crate::foot_dock::Item;

/// The `settings.json` key.
pub const SETTINGS_KEY: &str = "toolbar";

/// A room in a menu: its number, name and colour.
pub type RoomEntry = (u32, fb_tabs::rooms::Label);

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
        Tool::Downloads | Tool::Terminal => vec![
            (MenuAct::Unpin, "Unpin from the toolbar".into()),
            (MenuAct::ToolbarSettings, "Toolbar settings".into()),
        ],
        // The cog stays: its menu only leads to the section that pins the others back.
        Tool::Settings => vec![(MenuAct::ToolbarSettings, "Toolbar settings".into())],
        Tool::Ext(_) => vec![
            (MenuAct::Unpin, "Unpin from the toolbar".into()),
            (MenuAct::Manage, "Manage in Settings".into()),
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
                rows.push((MenuAct::ToolbarSettings, "Toolbar settings".into()));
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
            (MenuAct::ToolbarSettings, "Toolbar settings".into()),
        ],
        Tool::Rooms { rooms, .. } => {
            let mut rows = room_rows(rooms);
            rows.push((MenuAct::RoomSettings, "Room settings".into()));
            rows
        }
        Tool::TabToRoom { rooms, .. } => room_rows(rooms),
    }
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
            MenuAct::ToolbarSettings => "toolbar",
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

/// The built-in tools' pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pins {
    pub downloads: bool,
    pub terminal: bool,
}

impl Default for Pins {
    fn default() -> Self {
        Self {
            downloads: true,
            terminal: true,
        }
    }
}

impl Pins {
    /// Pins or unpins a built-in tool. False when it cannot change (the cog, an extension).
    pub fn set(&mut self, tool: &Tool, on: bool) -> bool {
        match tool {
            Tool::Downloads => self.downloads = on,
            Tool::Terminal => self.terminal = on,
            _ => return false,
        }
        true
    }

    pub fn to_json(self) -> Value {
        json!({"downloads": self.downloads, "terminal": self.terminal})
    }

    /// The pins `settings.json`'s object holds; a missing or broken value is pinned. There is no key for the cog: a
    /// hand-written one is not read.
    pub fn from_json(v: &Value) -> Self {
        Self {
            downloads: v["downloads"].as_bool().unwrap_or(true),
            terminal: v["terminal"].as_bool().unwrap_or(true),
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

/// The Toolbar section's rows, in the toolbar's order: the extensions' buttons, Downloads, Terminal, Settings.
/// `term_key` is the terminal's key's name.
pub fn rows(pins: Pins, exts: &[ExtTool], term_key: &str) -> Vec<Row> {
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
        };
        assert_eq!(Pins::from_json(&off.to_json()), off);
        assert_eq!(
            Pins::from_json(&json!({"downloads": "no", "terminal": false, "settings": false})),
            Pins {
                downloads: true,
                terminal: false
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
        let r = rows(p, &[], "Ctrl+`");
        let cog = r.iter().find(|r| r.tool == Tool::Settings).expect("a row");
        assert!(cog.on && cog.locked);
    }

    #[test]
    fn each_tool_has_its_menu() {
        let words = |t: &Tool| menu(t).into_iter().map(|(_, w)| w).collect::<Vec<_>>();
        assert_eq!(
            words(&Tool::Downloads),
            ["Unpin from the toolbar", "Toolbar settings"]
        );
        assert_eq!(
            words(&Tool::Ext("x".into())),
            ["Unpin from the toolbar", "Manage in Settings"]
        );
        assert_eq!(words(&Tool::Settings), ["Toolbar settings"]);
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
            },
            &exts,
            "Ctrl+Shift+K",
        );
        let tools: Vec<&Tool> = r.iter().map(|r| &r.tool).collect();
        assert_eq!(
            tools,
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
            ["Move right", "Remove from the dock", "Toolbar settings"]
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
            ["Move to the dock", "Toolbar settings"]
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
}
