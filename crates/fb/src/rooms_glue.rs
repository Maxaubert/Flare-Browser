//! Rooms in the window (docs/rooms.md): the row above the tab list with its menu, and the settings page's rows. What
//! they do is the shell's (`shell/rooms.rs`).

use std::rc::Rc;

use fb_tabs::sidebar::SidebarMode;
use fb_theme::custom::to_hex;
use fb_theme::look::Palette;
use fb_theme::marks::floor_mark;
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};

use crate::shell::WinId;
use crate::toolbar::Tool;
use crate::{AppWindow, Ctl, RoomItem, RoomList, set_rows, with_win};

/// The rooms' colours, by their number in `session.json`: never put in another order.
pub(crate) const COLOURS: [(&str, &str); fb_tabs::rooms::COLOURS as usize] = [
    ("Blue", "#3d8bfd"),
    ("Green", "#35b06b"),
    ("Yellow", "#e8b021"),
    ("Red", "#f0605a"),
    ("Purple", "#a06af7"),
    ("Pink", "#e85ca8"),
];

/// The least contrast of a dot against the sidebar and the page: WCAG's for a mark.
const FLOOR: f64 = 3.0;

/// The colours as they read on this palette's grounds.
pub(crate) fn colours(p: &Palette) -> Vec<Color> {
    let hex = |c: [u8; 4]| to_hex([c[0], c[1], c[2]]);
    let grounds = [hex(p.ground_solid), hex(p.side_flat)];
    let grounds: Vec<&str> = grounds.iter().map(String::as_str).collect();
    COLOURS
        .iter()
        .map(|(_, c)| {
            let [r, g, b] = fb_theme::ansi::hex_to_rgb(&floor_mark(c, &grounds, FLOOR));
            Color::from_rgb_u8(r as u8, g as u8, b as u8)
        })
        .collect()
}

/// The rooms' part of a window.
#[derive(Default)]
pub struct RoomsUi {
    model: Rc<VecModel<RoomItem>>,
    /// The palette's grounds the colours were made for, and the colours (None: the window has none yet).
    colours: Option<([[u8; 4]; 2], Vec<Color>)>,
}

impl RoomsUi {
    /// The room colour `i` as the window draws it.
    pub(crate) fn colour(&self, i: u8) -> Color {
        let all = self.colours.as_ref().map_or(&[][..], |(_, c)| c);
        all.get(usize::from(i)).copied().unwrap_or_default()
    }
}

/// The room's mark in the narrow sidebar, where its name has no room: the number the name ends in ("Room 7"), else its
/// first letter. The colour alone tells no two rooms apart: there are six, and a person may give one twice.
pub(crate) fn mark(name: &str) -> String {
    let last = name.split_whitespace().last().unwrap_or_default();
    let number = !last.is_empty() && last.len() <= 2 && last.bytes().all(|b| b.is_ascii_digit());
    if number {
        return last.to_string();
    }
    let first = name.trim_start().chars().next();
    first.map_or(String::new(), |c| c.to_uppercase().collect())
}

/// What Remove asks about the room `k`: where its tabs would go, and what else goes.
fn remove_words(tabs: &fb_tabs::model::TabModel, k: usize) -> String {
    let rooms = tabs.rooms();
    let Some(front) = tabs.front_room() else {
        return String::new();
    };
    // As `merge_room` does it: the room in front takes in the next one.
    let to = if k == front {
        (k + 1) % rooms.len()
    } else {
        front
    };
    let Some(to) = rooms.get(to).map(|r| r.label.name.as_str()) else {
        return String::new();
    };
    let mut words = match tabs.room_tabs(k).len() {
        0 => String::new(),
        1 => format!("Its tab can move to {to}, or close."),
        n => format!("Its {n} tabs can move to {to}, or close."),
    };
    if rooms.len() == 2 {
        if !words.is_empty() {
            words.push(' ');
        }
        words += &format!("The window then has no rooms, so the name {to} goes too.");
    }
    words
}

impl Ctl {
    /// The room row, its colours and the settings page's rows follow the shell.
    pub(crate) fn show_rooms(&mut self, app: &AppWindow) {
        let palette = self.theme.look().palette;
        let grounds = [palette.ground_solid, palette.side_flat];
        let g = app.global::<RoomList>();
        let ui = &mut self.win.rooms;
        if ui.colours.as_ref().is_none_or(|(at, _)| *at != grounds) {
            if ui.colours.is_none() {
                g.set_rooms(ModelRc::from(Rc::clone(&ui.model)));
                let names = COLOURS.iter().map(|(n, _)| SharedString::from(*n));
                g.set_colour_names(ModelRc::new(VecModel::from(names.collect::<Vec<_>>())));
            }
            let made = colours(&palette);
            g.set_colours(ModelRc::new(VecModel::from(made.clone())));
            ui.colours = Some((grounds, made));
        }
        let tabs = self.shell.tabs();
        let items = (tabs.rooms().iter().enumerate())
            .map(|(k, r)| {
                let n = tabs.room_tabs(k).len();
                RoomItem {
                    id: r.id() as i32,
                    name: r.label.name.as_str().into(),
                    mark: mark(&r.label.name).into(),
                    fill: ui.colour(r.label.colour),
                    colour: r.label.colour.into(),
                    tabs: n as i32,
                    ask: remove_words(tabs, k).into(),
                    line: format!("{n} tab{}", if n == 1 { "" } else { "s" }).into(),
                }
            })
            .collect();
        set_rows(&ui.model, items, |a, b| a.id == b.id);
        let front = tabs.front_room();
        g.set_front(front.map_or(-1, |k| k as i32));
        let row = tabs.active().and_then(|a| tabs.index_of(a)).unwrap_or(0);
        g.set_front_row(row.saturating_sub(self.win.tiles.shown) as i32);
        // Last: the list scrolls to the front row when this changes.
        g.set_front_id(front.map_or(0, |k| tabs.rooms()[k].id() as i32));
        g.set_can_add(tabs.rooms().len() < fb_tabs::rooms::MAX_ROOMS);
        g.set_most(fb_tabs::rooms::MAX_ROOMS as i32);
        g.set_private(self.shell.private());
    }

    /// The room row was pressed (its box): the list of rooms opens under it, beside it in the rail.
    pub(crate) fn open_rooms_menu(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let tabs = self.shell.tabs();
        let Some(front) = tabs.front_room() else {
            return;
        };
        let rooms: Vec<_> = (tabs.rooms().iter())
            .map(|r| (r.id(), r.label.clone()))
            .collect();
        let tool = Tool::Rooms {
            front: rooms[front].0,
            rooms,
        };
        let rail = self.shell.sidebar() == SidebarMode::Collapsed;
        let at = if rail {
            (x + w + 6.0, y)
        } else {
            (x, y + h + 4.0)
        };
        self.open_menu_at(tool, at);
    }

    /// The list's "Room settings": the settings page, scrolled to the rooms.
    pub(crate) fn open_room_settings(&mut self) {
        if let Some(app) = self.win.app.upgrade() {
            app.set_settings_query("".into());
        }
        self.settings_section(crate::settings_nav::TABS);
        if let Some(app) = self.win.app.upgrade() {
            app.global::<RoomList>().set_find(-1);
        }
    }

    /// New room: on the settings page the new one scrolls into view, and its name takes the keys.
    pub(crate) fn add_room(&mut self) {
        let page = self.shell.internal_page() == Some(crate::shell::InternalPage::Settings);
        if !self.shell.new_room() || !page {
            return;
        }
        let made = self.shell.tabs().rooms().last().map(|r| r.id());
        if let (Some(id), Some(app)) = (made, self.win.app.upgrade()) {
            app.global::<RoomList>().set_find(id as i32);
        }
    }

    /// Remove's "Close tabs".
    pub(crate) fn close_room(&mut self, k: usize) {
        let acts = self.shell.close_room(k);
        self.apply(acts);
    }

    /// A room picked in a menu: it comes to the front, or the menu's tab goes there.
    pub(crate) fn room_picked(&mut self, tool: &Tool, room: u32) {
        let acts = match tool {
            Tool::TabToRoom { tab, .. } => self.shell.move_to_room(tab, room),
            _ => self.shell.switch_room_id(room),
        };
        self.apply(acts);
    }
}

/// The rooms' callbacks.
pub fn wire_rooms(app: &AppWindow, win: WinId) {
    app.on_room_menu(move |x, y, w, h| with_win(win, move |c| c.open_rooms_menu(x, y, w, h)));
    /// Runs `f` on the room with the number `id`.
    fn on_room(win: WinId, id: i32, f: impl FnOnce(&mut Ctl, usize) + 'static) {
        with_win(win, move |c| {
            let at = u32::try_from(id).ok();
            if let Some(k) = at.and_then(|id| c.shell.tabs().room_at(id)) {
                f(c, k);
                c.sync();
            }
        });
    }
    let g = app.global::<RoomList>();
    g.on_add(move || {
        with_win(win, |c| {
            c.add_room();
            c.sync();
        })
    });
    g.on_renamed(move |id, name| {
        on_room(win, id, move |c, k| {
            c.shell.rename_room(k, &name);
        })
    });
    g.on_coloured(move |id, i| {
        let Ok(i) = u8::try_from(i) else { return };
        on_room(win, id, move |c, k| c.shell.set_room_colour(k, i));
    });
    g.on_removed(move |id| on_room(win, id, |c, k| c.shell.remove_room(k)));
    g.on_closed(move |id| on_room(win, id, Ctl::close_room));
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_theme::ansi::contrast_ratio;
    use fb_theme::look::Appearance;

    #[test]
    fn remove_says_where_the_tabs_go_and_what_else_goes() {
        use fb_tabs::rooms::Label;
        use fb_tabs::tabs::Place;
        let mut m = fb_tabs::model::TabModel::new();
        m.open(&Place::End, true);
        m.add_room();
        for (k, name) in ["Work", "Home"].into_iter().enumerate() {
            let name = name.into();
            m.set_label(k, Label { name, colour: 0 });
        }
        let gone = "The window then has no rooms, so the name";
        assert_eq!(remove_words(&m, 1), format!("{gone} Work goes too."));
        assert_eq!(
            remove_words(&m, 0),
            format!("Its tab can move to Home, or close. {gone} Home goes too.")
        );
        m.add_room();
        m.open(&Place::End, true);
        assert_eq!(
            remove_words(&m, 0),
            "Its 2 tabs can move to Home, or close."
        );
        assert_eq!(remove_words(&m, 1), "");
    }

    #[test]
    fn every_colour_reads_on_every_theme() {
        for a in Appearance::ALL {
            let p = a.resolve().palette;
            for c in colours(&p) {
                let c = to_hex([c.red(), c.green(), c.blue()]);
                for g in [p.ground_solid, p.side_flat] {
                    let r = contrast_ratio(&c, &to_hex([g[0], g[1], g[2]]));
                    assert!(r >= FLOOR - 0.05, "{a:?}: {c} at {r}");
                }
            }
        }
    }
}
