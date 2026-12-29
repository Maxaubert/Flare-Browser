//! The card a tile's icon is picked in (docs/tiles.md; Max, 2026-12-29: mockup A, "by the tile"): a search, the icons in lines
//! of eight, the colours, and the way back to the site's own icon. Only the lines in sight are made. A pick shows on the
//! tile at once and the card stays, so another can be tried.

use std::collections::HashMap;
use std::rc::Rc;

use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use crate::icon_pack::{self, AI, Face, Kind, POPULAR, Pack};
use crate::shell::WinId;
use crate::{AppWindow, Ctl, IconCell, IconLine, TileIcons, icon_px, with_win};

const COLS: usize = 8;
const LINE_H: f32 = 44.0;
const HEAD_H: f32 = 30.0;
/// An icon's side in the card.
const SIDE: f32 = 22.0;
/// The picked icon's own colour is the first; then these.
const COLOURS: [[u8; 3]; 7] = [
    [0xe9, 0xe7, 0xe0],
    [0xf0, 0x4f, 0x4f],
    [0xf5, 0x9e, 0x0b],
    [0x22, 0xc5, 0x5e],
    [0x38, 0xbd, 0xf8],
    [0x81, 0x8c, 0xf8],
    [0xe8, 0x79, 0xf9],
];

const NAMES: [&str; 7] = ["White", "Red", "Orange", "Green", "Blue", "Violet", "Pink"];

/// What the first tab offers, after `icon_pack`'s AI and POPULAR.
const EVERYDAY: &str = "l:mail l:inbox l:calendar l:message-circle l:phone l:video l:music l:headphones l:play l:tv l:film \
    l:gamepad-2 l:newspaper l:book-open l:graduation-cap l:briefcase l:code l:terminal l:server l:cloud l:folder l:file-text \
    l:image l:camera l:map-pin l:house l:shopping-cart l:shopping-bag l:credit-card l:banknote l:chart-line l:heart l:star \
    l:bookmark l:bell l:clock l:search l:globe l:link l:lock l:key l:user l:users l:settings l:wrench l:sparkles l:bot l:zap \
    l:flame l:sun l:moon l:coffee l:utensils l:car l:plane l:train-front l:bike l:dumbbell l:dog l:cat l:leaf l:flower";

enum What {
    Head(String),
    /// The icons of the line: from this place in [`Picker::all`], and how many.
    Icons(usize, usize),
}

struct Line {
    y: f32,
    what: What,
}

/// An icon's side in pixels, the theme's text colour, and a dark ground.
type Look = (u32, [u8; 3], bool);

/// The card while it is open.
pub struct Picker {
    tile: String,
    pack: Option<Rc<Pack>>,
    find: String,
    tab: usize,
    /// The icons on offer, in order, and the lines they stand in.
    all: Vec<usize>,
    lines: Vec<Line>,
    height: f32,
    /// How far down it is, and how much of it is in sight.
    top: f32,
    room: f32,
    /// The icon the arrow keys are at.
    at: Option<usize>,
    /// Drawn icons, for the side and the ink they were drawn in.
    drawn: HashMap<usize, Image>,
    drawn_as: Look,
    /// The card shows this face, in that look: a sync that changes neither draws nothing.
    showed: Option<(Option<Face>, Look)>,
}

impl Picker {
    fn new(tile: String) -> Self {
        let mut p = Self {
            tile,
            pack: icon_pack::pack(),
            find: String::new(),
            tab: 0,
            all: Vec::new(),
            lines: Vec::new(),
            height: 0.0,
            top: 0.0,
            room: 400.0,
            at: None,
            drawn: HashMap::new(),
            drawn_as: (0, [0; 3], true),
            showed: None,
        };
        p.fill();
        p
    }

    fn part(&mut self, head: &str, icons: &[usize]) {
        if icons.is_empty() {
            return;
        }
        let mut y = self.height;
        self.lines.push(Line {
            y,
            what: What::Head(head.to_string()),
        });
        y += HEAD_H;
        for some in icons.chunks(COLS) {
            self.lines.push(Line {
                y,
                what: What::Icons(self.all.len(), some.len()),
            });
            self.all.extend(some);
            y += LINE_H;
        }
        self.height = y;
    }

    /// The lines anew, from the search or the tab.
    fn fill(&mut self) {
        (self.all, self.lines) = (Vec::new(), Vec::new());
        (self.height, self.top, self.at) = (0.0, 0.0, None);
        let Some(pack) = self.pack.clone() else {
            return;
        };
        if !self.find.trim().is_empty() {
            let [ai, logos, symbols] = pack.search(&self.find);
            self.part(&format!("AI ({})", ai.len()), &ai);
            self.part(&format!("Logos ({})", logos.len()), &logos);
            self.part(&format!("Symbols ({})", symbols.len()), &symbols);
            return;
        }
        let some = |keys: &str| -> Vec<usize> {
            keys.split_whitespace()
                .filter_map(|k| pack.find_key(k))
                .collect()
        };
        let kind = |p: &mut Self, k: Kind, name: &str| {
            let all = pack.of_kind(k);
            p.part(&format!("All {} {name}", all.len()), &all);
        };
        match self.tab {
            1 => kind(self, Kind::Ai, "AI logos"),
            2 => kind(self, Kind::Logo, "other logos"),
            3 => kind(self, Kind::Symbol, "symbols"),
            _ => {
                self.part("AI", &some(AI));
                self.part("Popular", &some(POPULAR));
                self.part("Everyday", &some(EVERYDAY));
            }
        }
    }

    /// The line the icon at `at` stands in.
    fn line_of(&self, at: usize) -> Option<usize> {
        self.lines
            .iter()
            .position(|l| matches!(l.what, What::Icons(from, n) if (from..from + n).contains(&at)))
    }

    /// An arrow key: the icon beside, or the one over or under (`by` lines; the ends of a line that is not full).
    fn step(&mut self, dx: i32, dy: i32) {
        let Some(last) = self.all.len().checked_sub(1) else {
            return;
        };
        let Some(at) = self.at else {
            // Up in the field does nothing.
            if dy < 0 {
                return;
            }
            self.at = Some(0);
            return self.show_at();
        };
        if dx != 0 {
            self.at = Some(at.saturating_add_signed(dx as isize).min(last));
        } else if let Some(line) = self.line_of(at) {
            let col = match self.lines[line].what {
                What::Icons(from, _) => at - from,
                What::Head(_) => 0,
            };
            let icons = |l: &Line| match l.what {
                What::Icons(from, n) => Some((from, n)),
                What::Head(_) => None,
            };
            let to = if dy > 0 {
                self.lines[line + 1..].iter().find_map(icons)
            } else {
                self.lines[..line].iter().rev().find_map(icons)
            };
            // Up from the first line: back to the field.
            self.at = match to {
                Some((from, n)) => Some(from + col.min(n - 1)),
                None if dy < 0 => None,
                None => Some(at),
            };
        }
        self.show_at();
    }

    /// Scrolls so that the icon of the keys is in sight, with its heading when it is the first line under one.
    fn show_at(&mut self) {
        let Some(line) = self.at.and_then(|a| self.line_of(a)) else {
            self.top = 0.0;
            return;
        };
        let y = self.lines[line].y;
        let head = line > 0 && matches!(self.lines[line - 1].what, What::Head(_));
        let from = if head { y - HEAD_H } else { y };
        let most = (y + LINE_H - self.room).max(0.0);
        self.top = self.top.clamp(most, from.max(most));
    }

    fn in_sight(&self) -> std::ops::Range<usize> {
        let from = (self.lines).partition_point(|l| l.y + LINE_H < self.top - LINE_H);
        let to = (self.lines).partition_point(|l| l.y < self.top + self.room + LINE_H);
        from..to.max(from)
    }

    /// The lines in sight, for the tile's `face`, on a ground with this text colour.
    pub(crate) fn draw(
        &mut self,
        app: &AppWindow,
        (text, dark): ([u8; 3], bool),
        face: Option<Face>,
        scroll: bool,
    ) {
        let px = icon_px(SIDE, app.window().scale_factor());
        let p = self;
        if p.drawn_as != (px, text, dark) {
            p.drawn_as = (px, text, dark);
            p.drawn.clear();
        }
        p.showed = Some((face.clone(), p.drawn_as));
        let g = app.global::<TileIcons>();
        g.set_none(if p.pack.is_none() {
            "This build has no icons.".into()
        } else if p.all.is_empty() {
            "Nothing found.".into()
        } else {
            "".into()
        });
        g.set_total(p.pack.as_ref().map_or(0, |k| k.entries.len()) as i32);
        g.set_tab(if p.find.trim().is_empty() {
            p.tab as i32
        } else {
            -1
        });
        let colour = face.as_ref().and_then(|f| f.colour);
        g.set_has_face(face.is_some());
        g.set_colour(match (&face, colour) {
            (None, _) => -1,
            (_, None) => 0,
            (_, Some(c)) => COLOURS
                .iter()
                .position(|k| *k == c)
                .map_or(-1, |k| k as i32 + 1),
        });
        g.set_content_h(p.height + 6.0);
        let sight = p.in_sight();
        if p.drawn.len() > 600 {
            p.drawn.clear();
        }
        let lines: Vec<IconLine> = p.lines[sight]
            .iter()
            .map(|l| {
                let (head, cells) = match &l.what {
                    What::Head(h) => (h.as_str(), Vec::new()),
                    What::Icons(from, n) => {
                        let cell = |k: usize| {
                            let pack = p.pack.as_ref()?;
                            let (i, e) = (p.all[k], pack.entries.get(p.all[k])?);
                            let img = match p.drawn.get(&i) {
                                Some(img) => img.clone(),
                                None => {
                                    let img =
                                        own_picture(pack, i, (px, text, dark)).unwrap_or_default();
                                    p.drawn.insert(i, img.clone());
                                    img
                                }
                            };
                            Some(IconCell {
                                key: e.key.as_str().into(),
                                name: e.name.as_str().into(),
                                icon: img,
                                at: p.at == Some(k),
                                on: face.as_ref().is_some_and(|f| f.key == e.key),
                            })
                        };
                        ("", (*from..from + n).filter_map(cell).collect())
                    }
                };
                IconLine {
                    y: l.y,
                    head: head.into(),
                    cells: ModelRc::new(VecModel::from(cells)),
                }
            })
            .collect();
        let at = (p.at.and_then(|a| Some((p.pack.as_ref()?, *p.all.get(a)?))))
            .and_then(|(k, i)| k.entries.get(i))
            .map_or("", |e| e.name.as_str());
        g.set_at_name(at.into());
        g.set_lines(ModelRc::new(VecModel::from(lines)));
        if scroll {
            app.invoke_icon_pick_to(p.top);
        }
    }
}

fn open_card(app: &AppWindow) {
    let g = app.global::<TileIcons>();
    let cs = COLOURS.map(|[r, g, b]| slint::Color::from_rgb_u8(r, g, b));
    g.set_colours(ModelRc::new(VecModel::from(cs.to_vec())));
    g.set_colour_names(ModelRc::new(VecModel::from(NAMES.map(Into::into).to_vec())));
    g.set_wheel(wheel(icon_px(14.0, app.window().scale_factor())).unwrap_or_default());
    g.set_find("".into());
    g.set_open(true);
}

/// An icon as a picture `px` wide.
fn picture(pack: &Pack, i: usize, px: u32, ink: [u8; 3], own: bool) -> Option<Image> {
    // Drawn once: the renderer would draw an SVG again with every frame.
    let svg = pack.svg(i, px, ink, own)?;
    let img = Image::load_from_svg_data(svg.as_bytes()).ok()?;
    Some(Image::from_rgba8(img.to_rgba8()?))
}

/// The same in the icon's own colours, or in `text`, the theme's, when those are lost on its ground.
fn own_picture(pack: &Pack, i: usize, (px, text, dark): Look) -> Option<Image> {
    let e = pack.entries.get(i)?;
    // In a picture with colours of its own, `currentColor` is the text's.
    let ink = if e.in_colours() {
        text
    } else {
        icon_pack::ink(e.colour, None, text, dark)
    };
    let img = picture(pack, i, px, ink, true)?;
    let pixels: Vec<[u8; 4]> = (img.to_rgba8()?.as_slice().iter())
        .map(|p| [p.r, p.g, p.b, p.a])
        .collect();
    if icon_pack::lost(&pixels, dark) {
        return picture(pack, i, px, text, false);
    }
    Some(img)
}

/// The round for "the icon's own colour": a wheel of the others.
fn wheel(px: u32) -> Option<Image> {
    let part = |k: usize| {
        let at = |k: usize| (k as f32 * std::f32::consts::TAU / 6.0).sin_cos();
        let ((y1, x1), (y2, x2)) = (at(k), at(k + 1));
        let [r, g, b] = COLOURS[k + 1];
        format!("<path fill=\"#{r:02x}{g:02x}{b:02x}\" d=\"M0 0L{x1} {y1}A1 1 0 0 1 {x2} {y2}z\"/>")
    };
    let parts: String = (0..6).map(part).collect();
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{px}\" height=\"{px}\" viewBox=\"-1 -1 2 2\">{parts}</svg>"
    );
    let img = Image::load_from_svg_data(svg.as_bytes()).ok()?;
    Some(Image::from_rgba8(img.to_rgba8()?))
}

impl Ctl {
    /// The theme's text colour, and whether its ground is dark.
    pub(crate) fn icon_ground(&self) -> ([u8; 3], bool) {
        let look = self.theme.look();
        let [r, g, b, _] = look.palette.text;
        ([r, g, b], look.dark)
    }

    /// The icon the person picked for a tile, `px` wide, and its colour. `None`: this build does not have it.
    pub(crate) fn face_picture(&self, face: &Face, px: u32) -> Option<(Image, Option<[u8; 3]>)> {
        let pack = icon_pack::pack()?;
        let i = pack.find_key(&face.key)?;
        let (text, dark) = self.icon_ground();
        let own = pack.entries[i].colour;
        let img = match face.colour {
            Some(ink) => picture(&pack, i, px, ink, false)?,
            None => own_picture(&pack, i, (px, text, dark))?,
        };
        // The list is not kept for the few tiles that are drawn from it.
        if self.win.icon_pick.is_none() {
            slint::Timer::single_shot(std::time::Duration::from_secs(5), || {
                crate::with_app(|c| {
                    if !c.any_icon_pick() {
                        icon_pack::forget();
                    }
                });
            });
        }
        Some((img, face.colour.or(own)))
    }

    fn any_icon_pick(&self) -> bool {
        self.win.icon_pick.is_some() || self.parked.values().any(|w| w.icon_pick.is_some())
    }

    /// The card follows the shell: open for a tile, or gone.
    pub(crate) fn show_icon_pick(&mut self, app: &AppWindow) {
        let tile = self.shell.icon_edited().map(str::to_string);
        let g = app.global::<TileIcons>();
        let Some(tile) = tile else {
            if self.win.icon_pick.take().is_some() {
                g.set_open(false);
                g.set_lines(ModelRc::default());
                if !self.any_icon_pick() {
                    icon_pack::forget();
                }
            }
            return;
        };
        if self.win.icon_pick.as_ref().is_none_or(|p| p.tile != tile) {
            self.win.icon_pick = Some(Picker::new(tile));
            open_card(app);
            return self.draw_icon_pick(app, true);
        }
        let (text, dark) = self.icon_ground();
        let now = (icon_px(SIDE, app.window().scale_factor()), text, dark);
        let now = Some((self.icon_face(), now));
        if self.win.icon_pick.as_ref().is_some_and(|p| p.showed != now) {
            self.draw_icon_pick(app, false);
        }
    }

    /// The lines in sight. `scroll`: the card goes to where the picker is; else it is the card that moved.
    fn draw_icon_pick(&mut self, app: &AppWindow, scroll: bool) {
        let (ground, face) = (self.icon_ground(), self.icon_face());
        if let Some(p) = self.win.icon_pick.as_mut() {
            p.draw(app, ground, face, scroll);
        }
    }

    fn icon_face(&self) -> Option<Face> {
        let id = self.shell.icon_edited()?;
        Face::read(self.shell.tile_home(id)?.face.as_deref()?)
    }

    fn icon_pick_do(&mut self, scroll: bool, f: impl FnOnce(&mut Picker)) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if let Some(p) = self.win.icon_pick.as_mut() {
            f(p);
            self.draw_icon_pick(&app, scroll);
        }
    }

    pub(crate) fn icon_find(&mut self, text: &str) {
        let text: String = text.chars().take(80).collect();
        self.icon_pick_do(true, |p| {
            p.find = text;
            p.fill();
        });
    }

    fn icon_tab(&mut self, tab: i32) {
        if let Some(app) = self.win.app.upgrade() {
            app.global::<TileIcons>().set_find("".into());
        }
        self.icon_pick_do(true, |p| {
            (p.tab, p.find) = (usize::try_from(tab).unwrap_or(0), String::new());
            p.fill();
        });
    }

    fn icon_scrolled(&mut self, top: f32, room: f32) {
        let Some(p) = self.win.icon_pick.as_mut() else {
            return;
        };
        let before = p.in_sight();
        (p.top, p.room) = (top.max(0.0), room.max(LINE_H));
        // The same lines: nothing to make.
        if p.in_sight() != before {
            self.icon_pick_do(false, |_| {});
        }
    }

    /// The tile gets the icon `key`, in the colour it has.
    pub(crate) fn icon_take(&mut self, key: &str) {
        let colour = self.icon_face().and_then(|f| f.colour);
        let face = Face::read(key).map(|f| Face { colour, ..f });
        if let (Some(face), Some(id)) = (face, self.shell.icon_edited().map(str::to_string)) {
            self.shell.set_face(&id, Some(face.text()));
            self.sync();
        }
    }

    /// The colour `i` (0: the icon's own) for the icon the tile has.
    pub(crate) fn icon_colour(&mut self, i: i32) {
        let colour = usize::try_from(i - 1).ok().and_then(|k| COLOURS.get(k));
        if let (Some(face), Some(id)) = (
            self.icon_face(),
            self.shell.icon_edited().map(str::to_string),
        ) {
            let face = Face {
                colour: colour.copied(),
                ..face
            };
            self.shell.set_face(&id, Some(face.text()));
            self.sync();
        }
    }

    /// The site's own icon again.
    pub(crate) fn icon_of_site(&mut self) {
        if let Some(id) = self.shell.icon_edited().map(str::to_string) {
            self.shell.set_face(&id, None);
            self.sync();
        }
    }

    /// Enter: the icon the keys are at, or the first one found; and the card goes.
    fn icon_enter(&mut self) {
        let key = self.win.icon_pick.as_ref().and_then(|p| {
            let first = (!p.find.trim().is_empty()).then_some(0);
            let i = *p.all.get(p.at.or(first)?)?;
            Some(p.pack.as_ref()?.entries.get(i)?.key.clone())
        });
        if let Some(key) = key {
            self.icon_take(&key);
            self.icon_done();
        }
    }

    pub(crate) fn icon_done(&mut self) {
        let acts = self.shell.close_icon_edit();
        self.apply(acts);
    }

    /// The card's field takes the keys.
    pub(crate) fn focus_icon_pick(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        if self.real_focus && self.shell.front() == self.win_id {
            // SAFETY: SetFocus on our own live window, from its own thread.
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.win.hwnd as *mut _);
            }
        }
        self.show_icon_pick(&app);
        app.invoke_focus_icon_pick();
    }

    pub(crate) fn icon_pick_e2e(&mut self, act: &str, with: &str) {
        match act {
            "find" => self.icon_find(with),
            "take" => self.icon_take(with),
            "colour" => self.icon_colour(with.parse().unwrap_or(0)),
            "site" => self.icon_of_site(),
            _ => self.icon_done(),
        }
    }

    pub(crate) fn icon_pick_json(&self, app: &AppWindow) -> serde_json::Value {
        let Some(p) = &self.win.icon_pick else {
            return serde_json::Value::Null;
        };
        let g = app.global::<TileIcons>();
        let drawn: usize = g.get_lines().iter().map(|l| l.cells.row_count()).sum();
        let first: Vec<_> = (p.all.iter().take(4))
            .filter_map(|&i| Some(p.pack.as_ref()?.entries.get(i)?.key.clone()))
            .collect();
        serde_json::json!({
            "tile": p.tile, "find": p.find, "offered": p.all.len(), "drawn": drawn, "first": first,
            "keys": g.get_has_keys(), "colour": g.get_colour(),
        })
    }
}

pub(crate) fn wire(app: &AppWindow, win: WinId) {
    let g = app.global::<TileIcons>();
    g.on_searched(move |t| with_win(win, move |c| c.icon_find(&t)));
    g.on_tabbed(move |t| with_win(win, move |c| c.icon_tab(t)));
    g.on_scrolled(move |top, room| with_win(win, move |c| c.icon_scrolled(top, room)));
    g.on_picked(move |key| with_win(win, move |c| c.icon_take(&key)));
    g.on_coloured(move |i| with_win(win, move |c| c.icon_colour(i)));
    g.on_site(move || with_win(win, Ctl::icon_of_site));
    g.on_step(move |dx, dy| {
        with_win(win, move |c| c.icon_pick_do(true, |p| p.step(dx, dy)));
    });
    g.on_enter(move || with_win(win, Ctl::icon_enter));
    g.on_done(move || with_win(win, Ctl::icon_done));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_that_the_first_tab_offers_is_in_the_pack() {
        let Some(pack) = icon_pack::pack() else {
            return;
        };
        for k in [AI, POPULAR, EVERYDAY].join(" ").split_whitespace() {
            assert!(pack.find_key(k).is_some(), "{k}");
        }
    }

    #[test]
    fn the_keys_walk_the_lines_and_the_card_follows() {
        let mut p = Picker::new("t1".into());
        if p.pack.is_none() {
            return;
        }
        p.room = 100.0;
        p.step(0, 1);
        assert_eq!((p.at, p.top), (Some(0), 0.0));
        p.step(1, 0);
        p.step(0, 1);
        assert_eq!(p.at, Some(COLS + 1));
        for _ in 0..200 {
            p.step(0, 1);
        }
        assert_eq!(p.line_of(p.at.unwrap()), Some(p.lines.len() - 1));
        assert!((p.top + p.room - p.height).abs() < 1.0);
        assert!(p.in_sight().len() < 8, "only what is in sight is made");
        for _ in 0..200 {
            p.step(0, -1);
        }
        assert_eq!((p.at, p.top), (None, 0.0));
        p.find = "no such icon at all".into();
        p.fill();
        p.step(0, 1);
        assert!(p.at.is_none() && p.lines.is_empty() && p.in_sight().is_empty());
    }

    /// Every AI logo, and one in seven of the others, has something in it on a dark and on a light ground.
    #[test]
    fn the_icons_can_be_seen() {
        let Some(pack) = icon_pack::pack() else {
            return;
        };
        let mut blank = Vec::new();
        for (i, e) in pack.entries.iter().enumerate() {
            if e.kind != Kind::Ai && i % 7 != 0 {
                continue;
            }
            for (text, dark) in [([233, 231, 224], true), ([30, 35, 45], false)] {
                let img = own_picture(&pack, i, (24, text, dark)).and_then(|p| p.to_rgba8());
                let drawn = img.map_or(0, |p| p.as_slice().iter().filter(|p| p.a > 40).count());
                if drawn < 12 {
                    blank.push((e.key.clone(), dark, drawn));
                }
            }
        }
        assert!(blank.is_empty(), "{blank:?}");
    }

    /// The card over the page: the first tab, a search, a colour, and all in a small window (`FB_LOOK_SHOT_DIR`).
    #[test]
    fn icon_picker_pictures() {
        use fb_theme::look::Appearance;
        for (tone, a) in [
            ("oled", Appearance::Oled),
            ("light", Appearance::Light),
            ("dark", Appearance::Dark),
        ] {
            let look = a.resolve();
            crate::look::apply_theme(&look.palette, look.dark, false);
            let [r, g, b, _] = look.palette.text;
            let ground = ([r, g, b], look.dark);
            for (name, find, tab, face, (w, h)) in [
                ("first", "", 0, None, (1280, 800)),
                ("search", "chat", 0, Some("a:openai #f04f4f"), (1280, 800)),
                ("all", "", 1, Some("a:claude"), (1280, 800)),
                ("none", "qqqqzz", 0, None, (420, 360)),
            ] {
                let app = crate::layout_test::window(3, w, h, false, 0, true);
                crate::look::join(&app, &app);
                open_card(&app);
                app.global::<TileIcons>().set_find(find.into());
                let mut p = Picker::new("t1".into());
                (p.find, p.tab) = (find.into(), tab);
                p.fill();
                p.draw(&app, ground, face.and_then(Face::read), true);
                crate::layout_test::settle();
                assert!(
                    crate::layout_test::save_win(
                        &format!("icon-picker-{tone}-{name}"),
                        app.window()
                    ) > 1000
                );
            }
        }
    }

    #[test]
    fn an_icon_is_drawn_at_its_size_and_in_its_colour() {
        let Some(pack) = icon_pack::pack() else {
            return;
        };
        for key in ["s:youtube", "l:mail", "a:openai", "a:gemini"] {
            let i = pack.find_key(key).unwrap();
            let img = picture(&pack, i, 40, [255, 0, 0], false).unwrap();
            let px = img.to_rgba8().unwrap();
            assert_eq!((px.width(), px.height()), (40, 40), "{key}");
            let solid = px.as_slice().iter().filter(|p| p.a == 255).count();
            assert!(solid > 60, "{key}: {solid}");
            assert!((px.as_slice().iter()).all(|p| p.a < 255 || (p.r > 250 && p.g < 5)));
        }
    }
}
