//! The toolbar's pins in the window (PR 30, [`crate::toolbar`]): the right-click menu on a tool, the Downloads and
//! Terminal buttons shown or not, and the settings page's Toolbar section.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::foot_dock::Item;
use crate::toolbar::{self, MenuAct, Tool};
use crate::{AppWindow, Ctl, ToolbarItem, set_rows, shell::WinId, with_win};

/// The menu's width in `menus.slint` (`ListMenu`), to put its right end under a button at the window's right.
const MENU_W: f32 = 208.0;

/// The toolbar's part of the controller.
pub struct ToolbarUi {
    pub pins: toolbar::Pins,
    file: PathBuf,
    /// Where the menu opens (logical pixels, window coordinates).
    pub(crate) menu_at: (f32, f32),
    /// The menu's rows as last handed to the window.
    menu_shown: Vec<slint::SharedString>,
    glyphs_shown: Vec<slint::SharedString>,
    /// The Toolbar section's rows, kept as one model so a box's hover lives through an update.
    model: Rc<slint::VecModel<ToolbarItem>>,
    /// The model is the window's.
    model_set: bool,
    /// A failed write of the pins (logged; the e2e reads it).
    pub error: Option<String>,
}

impl ToolbarUi {
    pub fn new(profile: &Path) -> Self {
        let file = profile.join(fb_win::names::SETTINGS_FILE);
        Self {
            pins: toolbar::read(&file),
            file,
            menu_at: (0.0, 0.0),
            menu_shown: Vec::new(),
            glyphs_shown: Vec::new(),
            model: Rc::new(slint::VecModel::default()),
            model_set: false,
            error: None,
        }
    }
}

impl Ctl {
    /// A right click on a tool (`which`: 0 Downloads, 1 Terminal, 2 the cog, 10 + i the window's button i of
    /// `Button::ALL`, 100 + i an extension's button) with its
    /// box: its menu opens under it, its right end at the button's when the window's edge is near.
    pub(crate) fn open_tool_menu(&mut self, which: i32, x: f32, y: f32, w: f32, h: f32) {
        let tool = match which {
            0 => Some(Tool::Downloads),
            1 => Some(Tool::Terminal),
            2 => Some(Tool::Settings),
            3 => Some(Tool::Bar(Item::History)),
            4 => Some(Tool::Bar(Item::Shield)),
            5 => Some(Tool::Bar(Item::Extensions)),
            6 => Some(Tool::Bar(Item::Bookmarks)),
            i @ 10..=16 => Some(Tool::Button(toolbar::Button::ALL[i as usize - 10])),
            i if i >= 100 => usize::try_from(i - 100)
                .ok()
                .and_then(|i| self.shell.ext_button_tool(i)),
            _ => None,
        };
        let Some(tool) = tool else { return };
        self.hide_tip();
        self.win.toolbar.menu_at = ((x + w - MENU_W).max(4.0), y + h + 4.0);
        self.shell.open_tool_menu(tool);
        self.sync();
    }

    /// A right click on the sidebar's empty space (or its New tab row) at `at`.
    pub(crate) fn open_side_menu(&mut self, at: (f32, f32)) {
        let private = self.shell.private();
        let pins = self.win.toolbar.pins;
        let tool = Tool::Sidebar {
            collapsed: self.shell.sidebar() == fb_tabs::sidebar::SidebarMode::Collapsed,
            reopen: self.shell.can_reopen(),
            private,
            chat: self.chat.on && !pins.shows(toolbar::Button::Chat),
        };
        self.open_menu_at(tool, at);
    }

    /// "Manage toolbar" as it stands now.
    fn manage_list(&self) -> Tool {
        let dock = &self.win.dock.list;
        Tool::Manage(toolbar::manage_rows(
            self.win.toolbar.pins,
            &self.shell.exts().toolbar_tools(),
            |t| match t {
                Tool::Downloads => dock.has(Item::Downloads),
                Tool::Terminal => dock.has(Item::Terminal),
                Tool::Button(toolbar::Button::Chat) => !self.chat.on || self.shell.private(),
                _ => false,
            },
        ))
    }

    /// Opens `tool`'s menu with its top left at `at` (the foot dock's menus stand above or beside the dock).
    pub(crate) fn open_menu_at(&mut self, tool: Tool, at: (f32, f32)) {
        self.hide_tip();
        self.win.toolbar.menu_at = at;
        self.shell.open_tool_menu(tool);
        self.sync();
    }

    /// A row of the toolbar's menu.
    pub(crate) fn tool_menu_picked(&mut self, item: usize) {
        match self.shell.tool_menu_pick(item) {
            Some((tool, MenuAct::Unpin | MenuAct::Hide)) => self.set_tool_pinned(&tool, false),
            Some((_, MenuAct::ManageToolbar)) => {
                let list = self.manage_list();
                self.shell.swap_tool_menu(list);
            }
            Some((Tool::Manage(rows), MenuAct::Toggle(i))) => {
                if let Some(r) = rows.get(i) {
                    self.set_tool_pinned(&r.tool, !r.on);
                }
                let list = self.manage_list();
                self.shell.swap_tool_menu(list);
            }
            Some((_, MenuAct::NewTab)) => {
                let acts = self.shell.new_blank_tab();
                self.apply(acts);
                return;
            }
            Some((_, MenuAct::ReopenTab)) => {
                let acts = self.shell.reopen_closed();
                self.apply(acts);
                return;
            }
            Some((_, MenuAct::PrivateWindow)) => {
                self.apply(vec![crate::shell::UiAct::NewPrivateWindow]);
                return;
            }
            Some((_, MenuAct::ToggleSidebar)) => self.shell.toggle_sidebar(),
            Some((_, MenuAct::Chat)) => {
                self.chat_toggle();
                return;
            }
            Some((_, MenuAct::OpenSettings)) => {
                let acts = self.shell.toggle_settings();
                self.apply(acts);
                return;
            }
            Some((_, MenuAct::ToolbarSettings)) => {
                self.settings_section(crate::settings_nav::LAYOUT);
                return;
            }
            Some((_, MenuAct::Manage)) => {
                self.settings_section(crate::settings_nav::EXTENSIONS);
                return;
            }
            Some((_, MenuAct::RoomSettings)) => {
                self.open_room_settings();
                return;
            }
            Some((tool, MenuAct::Room(id))) => self.room_picked(&tool, id),
            Some((tool, act)) => self.dock_act(&tool, act),
            None => {}
        }
        self.sync();
    }

    /// The toolbar's menu closed with no pick.
    pub(crate) fn tool_menu_dismissed(&mut self) {
        self.shell.close_tool_menu();
        self.sync();
    }

    /// A box on the Toolbar section flipped (its row). The cog's is locked.
    pub(crate) fn toolbar_toggled(&mut self, row: usize) {
        if let Some(r) = self.toolbar_rows().into_iter().nth(row)
            && !r.locked
        {
            self.set_tool_pinned(&r.tool, !r.on);
        }
        self.sync();
    }

    /// Pins or unpins a tool: an extension's pin is its own (`extensions.json`), Downloads' and Terminal's are
    /// written to `settings.json`. The cog never changes.
    pub(crate) fn set_tool_pinned(&mut self, tool: &Tool, on: bool) {
        match tool {
            Tool::Ext(id) => self.shell.set_ext_pinned(id, on),
            Tool::Settings => {}
            _ => {
                if self.win.toolbar.pins.set(tool, on) {
                    self.win.toolbar.error = None;
                    let file = self.win.toolbar.file.clone();
                    let pins = self.win.toolbar.pins;
                    crate::settings_writer::later(
                        "the toolbar's pins",
                        move || toolbar::save(&file, pins),
                        |c, e| {
                            c.win.toolbar.error = Some(e);
                            c.sync();
                        },
                    );
                }
            }
        }
    }

    /// The Toolbar section's rows now.
    fn toolbar_rows(&self) -> Vec<toolbar::Row> {
        toolbar::rows(
            self.win.toolbar.pins,
            &self.shell.exts().toolbar_tools(),
            &self.win.term.prefs.key_label(),
            &crate::side_key_glue::key_label(),
        )
    }

    /// The toolbar in the window: the buttons pinned, the menu, the Toolbar section's rows.
    pub(crate) fn show_toolbar(&mut self, app: &AppWindow) {
        // The tools the foot dock holds are not here, and the ones it lacks are (every tool in exactly one place).
        self.show_foot_dock(app);
        let menu: Vec<slint::SharedString> = self
            .shell
            .tool_menu()
            .map(|t| {
                toolbar::menu(t)
                    .into_iter()
                    .map(|(_, w)| w.into())
                    .collect()
            })
            .unwrap_or_default();
        let glyphs: Vec<slint::SharedString> = self
            .shell
            .tool_menu()
            .map(|t| toolbar::glyphs(t).into_iter().map(Into::into).collect())
            .unwrap_or_default();
        // A check mark that flipped changes the icons alone.
        if menu != self.win.toolbar.menu_shown
            || glyphs != self.win.toolbar.glyphs_shown
            || (app.get_tool_menu_x(), app.get_tool_menu_y()) != self.win.toolbar.menu_at
                && !menu.is_empty()
        {
            app.set_tool_menu_x(self.win.toolbar.menu_at.0);
            app.set_tool_menu_y(self.win.toolbar.menu_at.1);
            app.set_tool_menu_glyphs(slint::ModelRc::new(slint::VecModel::from(glyphs.clone())));
            self.win.toolbar.glyphs_shown = glyphs;
            app.set_tool_menu_items(slint::ModelRc::new(slint::VecModel::from(menu.clone())));
            self.win.toolbar.menu_shown = menu;
        }
        let rows = self.toolbar_rows();
        let items: Vec<ToolbarItem> = rows
            .iter()
            .map(|r| {
                let icon = r
                    .icon
                    .as_ref()
                    .and_then(|p| Self::ext_icon(&mut self.ext_icons, p));
                let kind = match r.tool {
                    Tool::Ext(_) => 0,
                    Tool::Downloads => 1,
                    Tool::Terminal => 2,
                    Tool::Button(b) => 10 + b as i32,
                    _ => 3,
                };
                ToolbarItem {
                    title: r.title.as_str().into(),
                    line: r.line.as_str().into(),
                    on: r.on,
                    locked: r.locked,
                    kind,
                    has_icon: icon.is_some(),
                    icon: icon.unwrap_or_default(),
                }
            })
            .collect();
        set_rows(&self.win.toolbar.model, items, |a, b| a.title == b.title);
        if !self.win.toolbar.model_set {
            app.set_toolbar_items(slint::ModelRc::from(Rc::clone(&self.win.toolbar.model)));
            self.win.toolbar.model_set = true;
        }
    }

    /// The e2e's view of the toolbar's pins.
    pub(crate) fn toolbar_json(&self, app: &AppWindow) -> serde_json::Value {
        serde_json::json!({
            "pins": self.win.toolbar.pins.to_json(),
            "error": self.win.toolbar.error,
            // Only once its window is up: a run's first menu may wait a tick for it, and a click before that is one
            // beside the menu, which closes it.
            "menu": (self.win.toolbar.menu_shown.iter())
                .filter(|_| self.menu_is_up())
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
            "marks": self.win.toolbar.glyphs_shown.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            "menu_at": [self.win.toolbar.menu_at.0, self.win.toolbar.menu_at.1],
            "downloads": [app.get_dl_btn_x(), app.get_dl_btn_y(), app.get_dl_btn_w()],
            "terminal": [app.get_term_btn_x(), app.get_term_btn_y(), app.get_term_btn_w()],
            "rows": self.toolbar_rows().iter().map(|r| serde_json::json!({
                "title": r.title,
                "on": r.on,
                "locked": r.locked,
            })).collect::<Vec<_>>(),
            "check": [app.get_toolbar_check_x(), app.get_toolbar_check_y(), app.get_toolbar_check_w()],
            "row_step": app.get_toolbar_row_step(),
        })
    }
}

/// The toolbar's callbacks.
pub fn wire_toolbar(app: &AppWindow, win: WinId) {
    app.on_side_menu(move |x, y| with_win(win, move |c| c.open_side_menu((x, y))));
    app.on_tool_menu(move |i, x, y, w, h| with_win(win, move |c| c.open_tool_menu(i, x, y, w, h)));
    app.on_tool_menu_picked(move |i| {
        with_win(win, move |c| c.tool_menu_picked(crate::row_index(i)))
    });
    app.on_tool_menu_dismissed(move || with_win(win, Ctl::tool_menu_dismissed));
    app.on_toolbar_toggled(move |i| with_win(win, move |c| c.toolbar_toggled(crate::row_index(i))));
}
