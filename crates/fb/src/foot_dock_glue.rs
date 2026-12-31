//! The foot dock's list in the window (Max, 2026-12-17; the pure side is [`crate::foot_dock`]): the tiles handed to the
//! sidebar, the right-click menus that remove, move and add a tile, the saved list, and which tools the toolbar shows
//! now that the dock holds some (every tool in exactly one place).

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::Model;

use crate::foot_dock::{self, DockList, Item};
use crate::toolbar::{self, MenuAct, Tool};
use crate::{AppWindow, Ctl, DockTile, set_rows, shell::WinId};

/// The menu's width in `menus.slint` (`ListMenu`).
const MENU_W: f32 = 208.0;

/// The dock's part of the controller.
pub struct DockUi {
    pub list: DockList,
    file: PathBuf,
    /// The tiles as one model, so a tile's state lives through an update.
    model: Rc<slint::VecModel<DockTile>>,
    model_set: bool,
    /// A failed write of the list (logged; the e2e reads it).
    pub error: Option<String>,
}

impl DockUi {
    pub fn new(profile: &Path) -> Self {
        let file = profile.join(fb_win::names::SETTINGS_FILE);
        Self {
            list: foot_dock::read(&file),
            file,
            model: Rc::new(slint::VecModel::default()),
            model_set: false,
            error: None,
        }
    }
}

impl Ctl {
    /// A right click on a tile, or a click on the "+" tile (`kind`: the tool's number, -1 the "+" tile), with its box
    /// in the window: the menu stands above the row, or beside the rail.
    pub(crate) fn open_dock_menu(&mut self, kind: i32, x: f32, y: f32, w: f32, h: f32) {
        let list = &self.win.dock.list;
        let tool = match Item::from_kind(kind) {
            Some(item) => {
                let Some(at) = list.position(item) else {
                    return;
                };
                Tool::Dock {
                    item,
                    left: at > 0,
                    right: at + 1 < list.items().len(),
                    add: list.addable(),
                }
            }
            None => Tool::DockAdd(list.addable()),
        };
        let rows = toolbar::menu(&tool).len();
        if rows == 0 {
            return;
        }
        let tall = rows as f32 * 28.0 + 8.0;
        let collapsed = self
            .win
            .app
            .upgrade()
            .is_some_and(|a| a.get_collapsed() && !a.get_side_sliding());
        let at = if collapsed {
            (x + w + 6.0, y + h / 2.0 - tall / 2.0)
        } else {
            ((x + w / 2.0 - MENU_W / 2.0).max(4.0), y - tall - 8.0)
        };
        self.open_menu_at(tool, at);
    }

    /// A pick of a dock row: remove, move or add. A tool taken out is back in the toolbar, pinned.
    pub(crate) fn dock_act(&mut self, tool: &Tool, act: MenuAct) {
        let mut list = self.win.dock.list.clone();
        let changed = match (tool, act) {
            (Tool::Dock { item, .. }, MenuAct::RemoveFromDock) => {
                let gone = list.remove(*item);
                if gone && matches!(item, Item::Downloads | Item::Terminal) {
                    // Its pin may be off (Toolbar settings): it must show somewhere.
                    let t = if *item == Item::Downloads {
                        Tool::Downloads
                    } else {
                        Tool::Terminal
                    };
                    self.set_tool_pinned(&t, true);
                }
                gone
            }
            (Tool::Dock { item, .. }, MenuAct::MoveLeft) => list.shift(*item, -1),
            (Tool::Dock { item, .. }, MenuAct::MoveRight) => list.shift(*item, 1),
            (_, MenuAct::AddToDock(item)) => list.add(item),
            _ => false,
        };
        if changed {
            self.set_dock_list(list);
        }
    }

    /// A tile was dragged to place `to`.
    pub(crate) fn dock_reorder(&mut self, kind: i32, to: i32) {
        let mut list = self.win.dock.list.clone();
        let (Some(item), Ok(to)) = (Item::from_kind(kind), usize::try_from(to)) else {
            return;
        };
        if list.move_to(item, to) {
            self.set_dock_list(list);
            self.sync();
        }
    }

    /// The main tick while a tile is lifted: the keys may be in the page's process, where the window never sees
    /// Escape, so the key itself is looked at.
    pub(crate) fn dock_drag_tick(&mut self) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
        if self.e2e {
            return;
        }
        if let Some(app) = self.win.app.upgrade()
            && (app.get_dock_lifted() || app.get_tile_lifted())
            // SAFETY: a plain query of a key's state.
            && unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) } < 0
        {
            // Outside this borrow: a tile that goes back calls the controller again.
            let app = self.win.app.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = app.upgrade() {
                    app.invoke_cancel_dock_drag();
                    app.invoke_cancel_tile_drag();
                }
            });
        }
    }

    /// Keeps `list` as the dock's and saves it.
    pub(crate) fn set_dock_list(&mut self, list: DockList) {
        if list == self.win.dock.list {
            return;
        }
        self.win.dock.list = list.clone();
        self.win.dock.error = None;
        let file = self.win.dock.file.clone();
        crate::settings_writer::later(
            "the foot dock's list",
            move || foot_dock::save(&file, &list),
            |c, e| {
                c.win.dock.error = Some(e);
                c.sync();
            },
        );
    }

    /// The dock's tiles, and the toolbar's buttons for what the dock does not hold.
    pub(crate) fn show_foot_dock(&mut self, app: &AppWindow) {
        let list = &self.win.dock.list;
        let pins = self.win.toolbar.pins;
        let bar = |i: Item, pinned: bool| foot_dock::in_toolbar(i, list, pinned);
        app.set_show_downloads(bar(Item::Downloads, pins.downloads));
        app.set_show_terminal(bar(Item::Terminal, pins.terminal));
        use crate::toolbar::Button;
        app.set_show_collapse(pins.shows(Button::Collapse));
        app.set_show_back(pins.shows(Button::Back));
        app.set_show_forward(pins.shows(Button::Forward));
        app.set_show_reload(pins.shows(Button::Reload));
        app.set_show_star(pins.shows(Button::Star));
        app.set_show_new_tab(pins.shows(Button::NewTab));
        app.set_show_history(bar(Item::History, true));
        app.set_show_bookmarks(bar(Item::Bookmarks, true));
        app.set_show_shield(bar(Item::Shield, true));
        app.set_show_extensions(bar(Item::Extensions, true));
        app.set_show_settings(bar(Item::Settings, true));
        let theme = self.theme.appearance;
        let style = self.theme.dock_styles.get(theme);
        let [r, g, b, _] = self.theme.look().palette.accent;
        set_rows(
            &self.win.dock.model,
            crate::dock_style::slint_tiles(list, theme, style, [r, g, b]),
            |a, b| a.kind == b.kind,
        );
        if !self.win.dock.model_set {
            app.set_dock_tiles(slint::ModelRc::from(Rc::clone(&self.win.dock.model)));
            self.win.dock.model_set = true;
        }
    }

    /// The e2e's view of the dock: its list, the tiles' tool numbers, and what the toolbar shows.
    pub(crate) fn dock_json(&self, app: &AppWindow) -> serde_json::Value {
        let boxes = app.get_dock_boxes();
        let boxes: Vec<f32> = (0..slint::Model::row_count(&boxes))
            .filter_map(|i| slint::Model::row_data(&boxes, i))
            .collect();
        serde_json::json!({
            "visible": true,
            "items": self.win.dock.list.items().iter().map(|i| i.id()).collect::<Vec<_>>(),
            "tiles": self.win.dock.model.iter().map(|t| t.kind).collect::<Vec<_>>(),
            "boxes": boxes.chunks(3).filter(|c| c[2] > 0.0).collect::<Vec<_>>(),
            "error": self.win.dock.error,
            "toolbar": {
                "downloads": app.get_show_downloads(),
                "terminal": app.get_show_terminal(),
                "history": app.get_show_history(),
                "bookmarks": app.get_show_bookmarks(),
                "shield": app.get_show_shield(),
                "extensions": app.get_show_extensions(),
                "settings": app.get_show_settings(),
            },
        })
    }
}

/// The dock's callbacks.
pub fn wire_dock(app: &AppWindow, win: WinId) {
    app.on_dock_menu(move |k, x, y, w, h| {
        crate::with_win(win, move |c| c.open_dock_menu(k, x, y, w, h))
    });
    app.on_dock_reorder(move |k, to| crate::with_win(win, move |c| c.dock_reorder(k, to)));
}
