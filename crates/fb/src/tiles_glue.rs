//! The tiles in the window (docs/tiles.md): the grid over the tab list, its clicks and its drag, and the setting. What a
//! tile is and does is the shell's (`shell/tiles.rs`).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use fb_tabs::restore::SavedTint;
use fb_tabs::sidebar::{ROW_PITCH, SidebarMode};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::icon_pack::Face;
use crate::shell::{RowView, UiAct, WinId};
use crate::tab_colour::{Base, hashed};
use crate::{
    AppWindow, Ctl, MARK_LARGE, TileItem, TileList, icon_image, icon_px, page_look, set_rows,
    with_win,
};

pub(crate) const SETTINGS_KEY: &str = "sidebar_tiles";

type Picked = (slint::Image, Option<[u8; 3]>);

/// The tiles' part of a window.
#[derive(Default)]
pub struct TilesUi {
    model: Rc<VecModel<TileItem>>,
    wired: bool,
    /// How many of the first tabs are drawn as tiles, and not as rows of the list.
    pub(crate) shown: usize,
    cols: usize,
    /// The icons as drawn, by tab: what they were made from, and the picture.
    icons: HashMap<String, (u64, slint::Image)>,
    /// The same for the icons the person picked, with their colour (`None`: this build does not have that one).
    faces: HashMap<String, (u64, Option<Picked>)>,
    /// The carried tile is over the list, `y` in the window.
    leaving: Option<f32>,
}

impl TilesUi {
    /// Where the first tab of all would stand if the tiles were rows: the shell counts every tab.
    pub(crate) fn list_top(&self, app: &AppWindow) -> f32 {
        app.get_list_top() - ROW_PITCH * self.shown as f32
    }
}

/// How many tiles stand side by side: one fills the width, two and four make pairs, else three.
pub(crate) fn columns(n: usize, rail: bool) -> usize {
    match n {
        _ if rail => 1,
        0 | 1 => 1,
        2 | 4 => 2,
        _ => 3,
    }
}

/// The place in the grid the pointer is at: `(x, y)` in it, `w` its width.
pub(crate) fn place_at(n: usize, cols: usize, (x, y): (f32, f32), w: f32, pitch: f32) -> usize {
    let cols = cols.max(1);
    let col = ((x / (w / cols as f32)).floor().max(0.0) as usize).min(cols - 1);
    let line = (y / pitch).floor().max(0.0) as usize;
    (line * cols + col).min(n.saturating_sub(1))
}

/// The heights of a line of tiles with its gap (`ui/tiles.slint`).
fn pitch(rail: bool) -> f32 {
    if rail { 38.0 } else { 50.0 }
}

impl Ctl {
    /// The grid follows the shell. After it, `self.win.tiles.shown` says which tabs the list leaves out.
    pub(crate) fn show_tiles(&mut self, app: &AppWindow, rows: &[RowView]) {
        let g = app.global::<TileList>();
        if !self.win.tiles.wired {
            self.win.tiles.wired = true;
            g.set_tiles(ModelRc::from(Rc::clone(&self.win.tiles.model)));
        }
        g.set_on(self.tiles_on);
        let n = if self.tiles_on {
            rows.iter().take_while(|r| r.tile).count()
        } else {
            0
        };
        self.win.tiles.shown = n;
        self.win.tiles.cols = columns(n, self.shell.sidebar() == SidebarMode::Collapsed);
        g.set_cols(self.win.tiles.cols as i32);
        g.set_front(rows[..n].iter().any(|r| r.active));
        g.set_leaving(self.win.tiles.leaving.is_some());
        g.set_aimed(self.over_tiles(app).is_some());
        let items = rows[..n].iter().map(|r| self.tile_item(app, r)).collect();
        self.win
            .tiles
            .icons
            .retain(|id, _| rows[..n].iter().any(|r| r.id == *id));
        (self.win.tiles.faces).retain(|id, _| rows[..n].iter().any(|r| r.id == *id));
        set_rows(&self.win.tiles.model, items, |a, b| a.id == b.id);
    }

    /// The icon the person picked for the tile `id`, and its colour.
    fn tile_face(&mut self, id: &str, face: Option<&str>, px: u32) -> Option<Picked> {
        let face = face.and_then(Face::read)?;
        let mut h = DefaultHasher::new();
        (face.text(), px, self.icon_ground()).hash(&mut h);
        let made = h.finish();
        if let Some((_, img)) = self.win.tiles.faces.get(id).filter(|(of, _)| *of == made) {
            return img.clone();
        }
        let img = self.face_picture(&face, px);
        (self.win.tiles.faces).insert(id.to_string(), (made, img.clone()));
        img
    }

    /// A tile's box: its home's icon, wherever the tab is now, and the tab's own title.
    fn tile_item(&mut self, app: &AppWindow, r: &RowView) -> TileItem {
        let home = self.shell.tile_home(&r.id).cloned().unwrap_or_default();
        let px = icon_px(MARK_LARGE, app.window().scale_factor());
        let face = self.tile_face(&r.id, home.face.as_deref(), px);
        let own = home
            .icon
            .as_ref()
            .filter(|_| face.is_none())
            .and_then(|png| {
                let mut h = DefaultHasher::new();
                (png, px).hash(&mut h);
                let made = h.finish();
                let kept = self.win.tiles.icons.get(&r.id);
                if let Some((_, img)) = kept.filter(|(of, _)| *of == made) {
                    return Some(img.clone());
                }
                let img = icon_image(png, px)?;
                self.win
                    .tiles
                    .icons
                    .insert(r.id.clone(), (made, img.clone()));
                Some(img)
            });
        let mark = self.site_mark(&home.url, &home.title, MARK_LARGE);
        let picked = face.as_ref().map(|(_, c)| match c {
            Some([r, g, b]) => Base::Colour((*r, *g, *b)),
            None => Base::Neutral,
        });
        let icon = face.map(|(img, _)| img).or(own).or(mark.icon);
        // The colour of the icon that is shown: the home's, also while the tab is at another site.
        let host = page_look::host_of(&home.url);
        let kept = || {
            home.tint.map(|t| match t {
                SavedTint::Colour(r, g, b) => Base::Colour((r, g, b)),
                SavedTint::Neutral => Base::Neutral,
            })
        };
        let base = picked
            .or_else(|| self.tint_cache.get(&host).or_else(kept))
            .unwrap_or_else(|| hashed(&host));
        TileItem {
            id: r.id.as_str().into(),
            title: r.title.as_str().into(),
            has_icon: icon.is_some(),
            icon: icon.unwrap_or_default(),
            letter: mark.letter.into(),
            tint: mark.tint,
            active: r.active,
            loading: r.loading,
            coloured: self.tint_prefs.on,
            front: self.washes(base).0,
        }
    }

    pub(crate) fn list_top(&self, app: &AppWindow) -> f32 {
        self.win.tiles.list_top(app)
    }

    /// The place among all tabs of the list's row `i`.
    pub(crate) fn tab_at_row(&self, i: i32) -> usize {
        crate::row_index(i).saturating_add(self.win.tiles.shown)
    }

    /// The carried tab the pointer has over the grid, when a tile can be made of it.
    fn over_tiles(&self, app: &AppWindow) -> Option<String> {
        let id = self.shell.carry_id().filter(|_| self.shell.dragging())?;
        let scale = app.window().scale_factor().max(0.1);
        let (x, y) = self.win.drag_ui.pointer;
        let (x, y) = (x as f32 / scale, y as f32 / scale);
        let top = app.get_tiles_y();
        let over = self.win.tiles.shown > 0
            && x >= 0.0
            && x < app.get_sidebar_w() as f32 / scale
            && y >= top
            && y < top + app.get_tiles_h();
        (over && self.shell.can_tile(id)).then(|| id.to_string())
    }

    /// The carried tab was let go over the grid: which one becomes a tile (asked before the carry ends).
    pub(crate) fn tile_landing(&self) -> Option<String> {
        self.over_tiles(&self.win.app.upgrade()?)
    }

    pub(crate) fn tile_open(&mut self, id: &str) {
        self.hide_tip();
        let mut acts = self.shell.pick(id);
        if acts.is_empty() {
            acts = vec![UiAct::FocusPage];
        }
        self.apply(acts);
    }

    fn tile_close(&mut self, id: &str) {
        self.hide_tip();
        let acts = self.shell.close_tab(id);
        self.apply(acts);
    }

    fn tile_menu(&mut self, id: &str, x: f32, y: f32) {
        if let Some(i) = self.shell.tabs().index_of(id) {
            self.open_menu(i, x, y);
        }
    }

    /// The carried tile is at `at` in the grid (`w` wide) and at `y` in the window: it takes the place it is over at once.
    /// Under the grid it is on its way to the list.
    pub(crate) fn tile_carried(&mut self, id: &str, at: (f32, f32), w: f32, y: f32) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let end = app.get_tiles_y() + app.get_tiles_h();
        // Beside the sidebar nothing changes.
        let beside = at.0 < -24.0 || at.0 > w + 24.0;
        self.win.tiles.leaving = (y > end + 6.0 && !beside).then_some(y);
        if self.win.tiles.leaving.is_none() && !beside {
            let rail = self.shell.sidebar() == SidebarMode::Collapsed;
            let (n, cols) = (self.win.tiles.shown, self.win.tiles.cols);
            self.shell
                .place_tile(id, place_at(n, cols, at, w, pitch(rail)));
        }
        self.sync();
    }

    pub(crate) fn tile_dropped(&mut self, id: &str, kept: bool) {
        let leaving = self.win.tiles.leaving.take().filter(|_| kept);
        if let (Some(y), Some(app)) = (leaving, self.win.app.upgrade()) {
            let row = ((y - app.get_list_top()) / ROW_PITCH).floor().max(0.0) as usize;
            self.shell
                .tile_to_list(id, self.win.tiles.shown.saturating_sub(1) + row);
        }
        self.sync();
    }

    /// The id of the tile at the place `i` (the e2e).
    pub(crate) fn tile_id(&self, i: usize) -> Option<String> {
        let t = self.shell.tabs().tabs().get(i).filter(|t| t.tile)?;
        Some(t.id.clone())
    }

    /// The e2e drags the tile at `i` to the place `to`, or out to the top of the list: what the grid says of a real one.
    pub(crate) fn tile_carry_e2e(&mut self, app: &AppWindow, i: usize, to: Option<usize>) {
        let Some(id) = self.tile_id(i) else {
            return;
        };
        let w = 200.0;
        let (cols, pitch) = (self.win.tiles.cols.max(1), pitch(false));
        let (at, y) = match to {
            Some(k) => {
                let x = w * ((k % cols) as f32 + 0.5) / cols as f32;
                let y = pitch * ((k / cols) as f32 + 0.5);
                ((x, y), app.get_tiles_y() + y)
            }
            None => ((w / 2.0, 400.0), app.get_list_top() + 10.0),
        };
        self.tile_carried(&id, at, w, y);
        self.tile_dropped(&id, true);
    }

    pub(crate) fn tiles_json(&self, app: &AppWindow) -> serde_json::Value {
        let v = self.shell.view();
        let list = v.rows.iter().filter(|r| r.tile).map(|r| {
            let h = self.shell.tile_home(&r.id);
            let (home, face) = (h.map(|h| &h.url), h.and_then(|h| h.face.as_ref()));
            let drawn = self.win.tiles.faces.get(&r.id).is_some_and(|f| f.1.is_some());
            serde_json::json!({"id": r.id, "home": home, "face": face, "face_drawn": drawn, "away": r.tile_away, "title": r.title})
        });
        serde_json::json!({
            "on": self.tiles_on,
            "shown": self.win.tiles.shown,
            "cols": self.win.tiles.cols,
            "y": app.get_tiles_y(),
            "h": app.get_tiles_h(),
            "aimed": app.global::<TileList>().get_aimed(),
            "list": list.collect::<Vec<_>>(),
            "picker": self.icon_pick_json(app),
        })
    }

    /// The settings page's switch: flipped, in force at once and saved.
    pub(crate) fn toggle_tiles(&mut self) {
        let on = !self.tiles_on;
        self.tiles_on = on;
        let file = self.tab_effect_file.clone();
        crate::settings_writer::later(
            "the sidebar's tiles",
            move || crate::settings_file::update(&file, SETTINGS_KEY, serde_json::json!(on)),
            move |c, _| {
                // Not saved: the switch goes back to what the file holds.
                c.tiles_on = !on;
                c.sync();
            },
        );
        self.each_window(Ctl::sync);
    }
}

pub(crate) fn wire_tiles(app: &AppWindow, win: WinId) {
    let g = app.global::<TileList>();
    g.on_toggled(move || with_win(win, Ctl::toggle_tiles));
    g.on_open(move |id| with_win(win, move |c| c.tile_open(&id)));
    g.on_closed(move |id| with_win(win, move |c| c.tile_close(&id)));
    g.on_menu(move |id, x, y| with_win(win, move |c| c.tile_menu(&id, x, y)));
    g.on_carried(move |id, x, y, w, at| {
        with_win(win, move |c| c.tile_carried(&id, (x, y), w, at));
    });
    g.on_dropped(move |id, kept| with_win(win, move |c| c.tile_dropped(&id, kept)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_has_the_columns_of_the_mockup() {
        let cols: Vec<usize> = (0..8).map(|n| columns(n, false)).collect();
        assert_eq!(cols, [1, 1, 2, 3, 2, 3, 3, 3]);
        assert_eq!(columns(5, true), 1);
    }

    #[test]
    fn the_pointer_is_over_the_tile_under_it() {
        // Five tiles, three and two, in 210 px.
        let at = |x, y| place_at(5, 3, (x, y), 210.0, 50.0);
        assert_eq!((at(5.0, 5.0), at(75.0, 5.0), at(205.0, 49.0)), (0, 1, 2));
        assert_eq!((at(5.0, 51.0), at(100.0, 60.0)), (3, 4));
        // Past the ends: the nearest there is.
        assert_eq!(
            (at(-20.0, -9.0), at(500.0, 5.0), at(205.0, 90.0)),
            (0, 2, 4)
        );
    }
}
