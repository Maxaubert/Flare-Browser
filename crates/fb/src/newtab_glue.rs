//! The window's side of the new tab page (look picks 10.3E and 10.7A): the settings page's New tab group, the
//! tiles of the most visited sites and the picture behind them.
//!
//! The picture's file work (choosing, reading, decoding, cutting to the page area) runs on threads of their own and
//! comes back through the event loop; the window never waits on a disk. Under `--e2e` the file dialog never opens
//! (nothing may take the screen): the request is only counted.

use std::path::PathBuf;
use std::sync::Arc;

use slint::ComponentHandle;

use crate::newtab_art::{self, Kind, Palette};
use crate::newtab_picture;
use crate::newtab_prefs::{self, Background, NewTabPrefs};
use crate::png_image::Rgba;
use crate::settings_writer;
use crate::shell::ShellView;
use crate::start_page;
use crate::{AppWindow, Ctl, MARK_LARGE, NewThumb, NewTile, Theme, with_win};

/// What the picture row says when nothing is wrong.
const HINT: &str = "PNG or JPEG, up to 24 MB. A copy is kept in your profile folder; the file you pick is not changed.";

/// The size a swatch's picture and the mini window's page are made at (device pixels, a little larger than they show).
const SWATCH: (u32, u32) = (176, 52);
const PREVIEW: (u32, u32) = (192, 130);

/// A drawn frame: what it is of, where, and in which colours.
type ArtKey = (Kind, u32, u32, Palette);
/// The settings' pictures: the colours, the background chosen, and which picture of the person's is kept.
type ThumbKey = (Palette, i32, u64);

/// The drawn background: the frame on show and the one being made.
struct ArtState {
    frame: Option<(ArtKey, slint::Image)>,
    making: Option<ArtKey>,
}

/// The settings' swatches and mini window page.
struct ThumbState {
    /// What is on show, and what is being made.
    shown: Option<ThumbKey>,
    making: Option<ThumbKey>,
}

/// The pictures a thumbnail job made, by background number (a `SharedPixelBuffer` is sendable, an image is not).
type Pix = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

fn pix(img: &Rgba) -> Pix {
    Pix::clone_from_slice(&img.pixels, img.width, img.height)
}

/// The new tab's settings and picture.
pub struct NewTabUi {
    pub prefs: NewTabPrefs,
    profile: PathBuf,
    settings_file: PathBuf,
    /// A failed save or import, said in red under the picture row.
    pub note: Option<String>,
    /// The file dialog or an import is running.
    pub busy: bool,
    /// The kept picture, read again from the profile (None: none, or not read yet).
    source: Option<Arc<Rgba>>,
    /// The kept picture was read (or there is none).
    loaded: bool,
    loading: bool,
    /// Counts the kept picture's changes (a new one chosen, or read).
    picture_gen: u64,
    /// The picture cut to the page area: its size and the image.
    cut: Option<((u32, u32), slint::Image)>,
    /// The size a cut is being made for.
    cutting: Option<(u32, u32)>,
    /// The tiles as last shown: the records', the icons' and the choices' counts of changes.
    tiles_key: Option<(u64, u64, u64)>,
    /// Counts the changes of the choices that make the tiles (hidden, added, how many).
    pub prefs_gen: u64,
    /// Why the plus tile did not take the address, and that it did (the window closes the field).
    add_note: String,
    add_done: bool,
    art: ArtState,
    thumbs: ThumbState,
    /// Dialog requests under `--e2e` (e2e).
    pub dialog_requests: u64,
    e2e: bool,
}

impl NewTabUi {
    pub fn new(profile: &std::path::Path, e2e: bool) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        Self {
            prefs: newtab_prefs::read(&settings_file),
            profile: profile.to_path_buf(),
            settings_file,
            note: None,
            busy: false,
            source: None,
            loaded: false,
            loading: false,
            picture_gen: 0,
            cut: None,
            cutting: None,
            tiles_key: None,
            prefs_gen: 0,
            add_note: String::new(),
            add_done: false,
            art: ArtState {
                frame: None,
                making: None,
            },
            thumbs: ThumbState {
                shown: None,
                making: None,
            },
            dialog_requests: 0,
            e2e,
        }
    }

    /// The picture row's line: an error in red, else what is in use, else the hint.
    fn line(&self) -> (String, bool) {
        if let Some(n) = &self.note {
            return (n.clone(), true);
        }
        if self.prefs.background == Background::Picture && self.loaded && self.source.is_none() {
            return (
                "No picture yet. Choose one with the button.".to_string(),
                false,
            );
        }
        (HINT.to_string(), false)
    }

    /// The drawn background stays still: chosen so, or Windows' animation effects are off.
    pub fn art_state(&self) -> (Option<&'static str>, bool) {
        (
            self.prefs
                .background
                .art()
                .map(|_| self.prefs.background.word()),
            self.prefs.still,
        )
    }
}

/// The window's colours, read from the `Theme` tokens (so every theme gives its own).
pub(crate) fn palette(app: &AppWindow) -> Palette {
    let t = app.global::<Theme>();
    let c = |c: slint::Color| [c.red(), c.green(), c.blue()];
    Palette {
        ground: c(t.get_ground()),
        ink: c(t.get_text()),
        accent: c(t.get_accent()),
    }
}

/// The page area's size (device pixels), when it can take a picture.
fn page_size(app: &AppWindow) -> Option<(u32, u32)> {
    let w = u32::try_from(app.get_page_w()).ok()?;
    let h = u32::try_from(app.get_page_h()).ok()?;
    (w > 0 && h > 0 && w <= newtab_picture::CUT_MAX && h <= newtab_picture::CUT_MAX)
        .then_some((w, h))
}

/// Picks a file with the system's dialog and keeps a copy: None when the dialog was cancelled, else the kept
/// picture or why it could not be. A panic in the dialog or the decoder is an answer too (the button must not stay
/// on "Working..." for good).
fn pick_and_keep(
    pick: impl FnOnce() -> Option<PathBuf>,
    profile: &std::path::Path,
) -> Option<Result<Rgba, String>> {
    let run = std::panic::AssertUnwindSafe(|| pick().map(|path| keep_and_load(&path, profile)));
    std::panic::catch_unwind(run)
        .unwrap_or_else(|_| Some(Err("The picture could not be read.".to_string())))
}

/// Keeps a copy of the picture at `path` in the profile and reads the copy back (what the page then draws).
fn keep_and_load(path: &std::path::Path, profile: &std::path::Path) -> Result<Rgba, String> {
    newtab_picture::import(path, profile)?;
    newtab_picture::load(profile).ok_or_else(|| "The kept picture could not be read.".to_string())
}

/// Index of a number of tiles in the settings' choice (4, 8, 12).
fn count_index(n: usize) -> i32 {
    newtab_prefs::COUNTS
        .iter()
        .position(|c| *c == n)
        .map_or(1, |i| i as i32)
}

impl Ctl {
    /// Saves the choices (on the writer's thread) and makes the tiles read them again.
    pub(crate) fn newtab_save(&mut self) {
        self.win.newtab.prefs_gen += 1;
        let file = self.win.newtab.settings_file.clone();
        let prefs = self.win.newtab.prefs.clone();
        settings_writer::later(
            "the new tab's settings",
            move || newtab_prefs::save(&file, &prefs),
            |c, e| {
                c.win.newtab.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
    }

    /// "Default" (0) or "Custom address" (1) on the settings page, for every window at once.
    pub(crate) fn set_start_mode(&mut self, which: i32) {
        let mut start = self.shell.start_page().clone();
        start.custom = which == 1;
        self.start_save(start);
    }

    /// The new tab icon on the settings page, for every window at once.
    pub(crate) fn set_start_icon(&mut self, which: i32) {
        let mut start = self.shell.start_page().clone();
        start.icon = start_page::StartIcon::from_index(which);
        self.start_save(start);
    }

    /// The switch for the links on the person's page, for every window at once.
    pub(crate) fn toggle_start_links(&mut self) {
        let mut start = self.shell.start_page().clone();
        start.links_apart = !start.links_apart;
        self.start_save(start);
    }

    /// The address field on the settings page was typed in. What the field holds now is taken, not the text the
    /// call was made with: calls that find the window busy are queued and may come out of order.
    pub(crate) fn set_start_address(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let mut start = self.shell.start_page().clone();
        start.address = app.get_start_address().to_string();
        self.start_save(start);
    }

    fn start_save(&mut self, start: start_page::StartPage) {
        self.shell.set_start_page(start.clone());
        let file = self.win.newtab.settings_file.clone();
        settings_writer::later(
            "the new tab page's address",
            move || start_page::save(&file, &start),
            |c, e| {
                c.win.newtab.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        self.sync();
    }

    /// The settings page's choice of background (the grid's number, see `Background::index`), saved at once.
    pub(crate) fn set_newtab_background(&mut self, which: i32) {
        let Some(b) = Background::from_index(which) else {
            return;
        };
        self.win.newtab.prefs.background = b;
        self.win.newtab.note = None;
        self.newtab_save();
        self.sync();
    }

    /// The settings page's number of tiles (0 for 4, 1 for 8, 2 for 12).
    pub(crate) fn set_newtab_count(&mut self, which: i32) {
        let Some(n) = usize::try_from(which)
            .ok()
            .and_then(|i| newtab_prefs::COUNTS.get(i).copied())
        else {
            return;
        };
        self.win.newtab.prefs.count = n;
        self.newtab_save();
        self.sync();
    }

    /// "Show hidden sites".
    pub(crate) fn newtab_unhide(&mut self) {
        if !self.win.newtab.prefs.hidden.is_empty() {
            self.win.newtab.prefs.hidden.clear();
            self.newtab_save();
            self.sync();
        }
    }

    /// The x of a tile: a site that was added leaves the added list, and either way its site is hidden (its history
    /// stays).
    pub(crate) fn newtab_hide_tile(&mut self, url: &str, kind: i32) {
        if self.win.newtab.prefs.remove_tile(url, kind) {
            self.newtab_save();
            self.sync();
        }
    }

    /// A tile was dragged from place `from` to place `to` (counted over the tiles on show, the plus tile last): the
    /// order is saved, and the tiles are made again in it.
    pub(crate) fn newtab_reorder_tile(&mut self, from: i32, to: i32) {
        let (Some(app), Ok(from), Ok(to)) = (
            self.win.app.upgrade(),
            usize::try_from(from),
            usize::try_from(to),
        ) else {
            return;
        };
        use slint::Model;
        let shown: Vec<String> = app
            .get_newtab_tiles()
            .iter()
            .filter(|t| t.kind != 2)
            .map(|t| t.host.to_string())
            .collect();
        if self.win.newtab.prefs.reorder(&shown, from, to) {
            self.newtab_save();
            self.sync();
        }
    }

    /// An address typed in the plus tile: added when it is an `http` or `https` address, else the field says why.
    pub(crate) fn newtab_add_tile(&mut self, text: &str) {
        match self.win.newtab.prefs.add(text) {
            Ok(_) => {
                self.win.newtab.add_note.clear();
                self.win.newtab.add_done = true;
                self.newtab_save();
            }
            Err(why) => self.win.newtab.add_note = why,
        }
        self.sync();
    }

    /// The settings page's "Choose picture": the system's dialog on a thread, then the import on it.
    pub(crate) fn newtab_choose(&mut self) {
        let win = self.win_id;
        if self.win.newtab.busy {
            return;
        }
        if self.win.newtab.e2e {
            self.win.newtab.dialog_requests += 1;
            return;
        }
        self.win.newtab.busy = true;
        self.win.newtab.note = None;
        let owner = self.win.hwnd;
        let profile = self.win.newtab.profile.clone();
        let started = std::thread::Builder::new()
            .name("fb-newtab-pick".into())
            .spawn(move || {
                let result = pick_and_keep(|| fb_win::file_dialog::pick_picture(owner), &profile);
                // The event loop may be gone (a quit): then nobody is waiting for the answer.
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.newtab_picked(result));
                });
            });
        if let Err(e) = started {
            log::warn!("the new tab's picture: no thread: {e}");
            self.win.newtab.busy = false;
            self.win.newtab.note = Some("The picture dialog could not start.".to_string());
        }
        self.sync();
    }

    /// The dialog and the import are over: None (cancelled), the new picture, or why it failed.
    fn newtab_picked(&mut self, result: Option<Result<Rgba, String>>) {
        self.win.newtab.busy = false;
        match result {
            None => {}
            Some(Ok(img)) => {
                self.win.newtab.source = Some(Arc::new(img));
                self.win.newtab.loaded = true;
                self.win.newtab.picture_gen += 1;
                self.win.newtab.cut = None;
                self.win.newtab.cutting = None;
                self.win.newtab.note = None;
                // A picture chosen is a picture wanted.
                self.set_newtab_background(Background::Picture.index());
                return;
            }
            Some(Err(e)) => self.win.newtab.note = Some(e),
        }
        self.sync();
    }

    /// The kept picture was read on its thread.
    fn newtab_loaded(&mut self, img: Option<Rgba>) {
        self.win.newtab.loading = false;
        self.win.newtab.loaded = true;
        self.win.newtab.picture_gen += 1;
        self.win.newtab.source = img.map(Arc::new);
        self.sync();
    }

    /// The cut of the picture for `size` is ready (a pixel buffer, made on the thread).
    fn newtab_cut(&mut self, size: (u32, u32), buf: Option<Pix>) {
        self.win.newtab.cutting = None;
        if let Some(b) = buf {
            self.win.newtab.cut = Some((size, slint::Image::from_rgba8(b)));
        }
        self.sync();
    }

    /// A drawn frame is ready (None: it could not be made).
    fn newtab_art_made(&mut self, key: ArtKey, buf: Option<Pix>) {
        self.win.newtab.art.making = None;
        if let Some(b) = buf {
            self.win.newtab.art.frame = Some((key, slint::Image::from_rgba8(b)));
        }
        // Another frame may be wanted already (the size or the colours changed).
        if let Some(app) = self.win.app.upgrade() {
            let on = app.get_newtab_open();
            self.show_newtab_art(&app, on);
        }
    }

    /// The settings' pictures are ready, by background number.
    fn newtab_thumbs_made(
        &mut self,
        key: ThumbKey,
        swatches: Vec<Option<Pix>>,
        preview: Option<Pix>,
    ) {
        self.win.newtab.thumbs.making = None;
        self.win.newtab.thumbs.shown = Some(key);
        if let Some(app) = self.win.app.upgrade() {
            let one = |p: Option<Pix>| match p {
                Some(b) => NewThumb {
                    has: true,
                    img: slint::Image::from_rgba8(b),
                },
                None => NewThumb {
                    has: false,
                    img: slint::Image::default(),
                },
            };
            let list: Vec<NewThumb> = swatches.into_iter().map(one).collect();
            app.set_newtab_thumbs(slint::ModelRc::new(slint::VecModel::from(list)));
            app.set_newtab_preview(one(preview));
        }
        self.sync();
    }

    /// Starts the thread that draws the settings' swatches and the mini window's page, when the settings show and
    /// what they show changed.
    fn show_newtab_thumbs(&mut self, app: &AppWindow, settings_open: bool) {
        let win = self.win_id;
        if !settings_open || self.win.newtab.thumbs.making.is_some() {
            return;
        }
        let bg = self.win.newtab.prefs.background;
        let key: ThumbKey = (palette(app), bg.index(), self.win.newtab.picture_gen);
        if self.win.newtab.thumbs.shown == Some(key) {
            return;
        }
        // The picture of the person's is read first (the sync that follows its reading comes back here).
        if bg == Background::Picture && !self.win.newtab.loaded {
            return;
        }
        self.win.newtab.thumbs.making = Some(key);
        let source = self.win.newtab.source.clone();
        let started = std::thread::Builder::new()
            .name("fb-newtab-thumbs".into())
            .spawn(move || {
                let (pal, sel, _) = key;
                let cut = |size: (u32, u32)| {
                    source
                        .as_ref()
                        .and_then(|s| newtab_picture::cover(s, size.0, size.1))
                        .map(|c| pix(&c))
                };
                let art = |k: Kind, size: (u32, u32)| {
                    newtab_art::render(k, size.0, size.1, newtab_art::STILL_STEP, &pal)
                        .map(|c| pix(&c))
                };
                let swatches: Vec<Option<Pix>> = Background::ALL
                    .iter()
                    .map(|b| match b.art() {
                        Some(k) => art(k, SWATCH),
                        None if *b == Background::Picture => cut(SWATCH),
                        None => None,
                    })
                    .collect();
                let preview = match Background::from_index(sel) {
                    Some(b) if b.art().is_some() => b.art().and_then(|k| art(k, PREVIEW)),
                    Some(Background::Picture) => cut(PREVIEW),
                    _ => None,
                };
                let _ = slint::invoke_from_event_loop(move || {
                    with_win(win, move |c| c.newtab_thumbs_made(key, swatches, preview));
                });
            });
        if started.is_err() {
            self.win.newtab.thumbs.making = None;
        }
    }

    /// The drawn background: one still frame, made on a thread when the page wants one it does not have. It never
    /// drifts: a full page drawn again and again in software is too dear on a large screen.
    fn show_newtab_art(&mut self, app: &AppWindow, on: bool) {
        let win = self.win_id;
        let kind = self.win.newtab.prefs.background.art();
        let (true, Some(kind), Some(size)) = (on, kind, page_size(app)) else {
            return;
        };
        let key: ArtKey = (kind, size.0, size.1, palette(app));
        if self.win.newtab.art.frame.as_ref().map(|f| f.0) != Some(key)
            && self.win.newtab.art.making.is_none()
        {
            self.win.newtab.art.making = Some(key);
            let started = std::thread::Builder::new()
                .name("fb-newtab-art".into())
                .spawn(move || {
                    let buf =
                        newtab_art::render(key.0, key.1, key.2, newtab_art::STILL_STEP, &key.3)
                            .map(|f| pix(&f));
                    let _ = slint::invoke_from_event_loop(move || {
                        with_win(win, move |c| c.newtab_art_made(key, buf));
                    });
                });
            if started.is_err() {
                self.win.newtab.art.making = None;
            }
        }
        if let Some((k, img)) = &self.win.newtab.art.frame
            && k.0 == kind
        {
            app.set_newtab_picture(img.clone());
            app.set_newtab_has_picture(true);
        } else if self.win.newtab.prefs.background.art().is_some() {
            app.set_newtab_has_picture(false);
        }
    }

    /// Shows the new tab page and its settings rows: the background, the tiles, the picture (read and cut on threads
    /// when the page needs it).
    pub(crate) fn show_newtab(&mut self, app: &AppWindow, v: &ShellView) {
        let win = self.win_id;
        let (line, error) = self.win.newtab.line();
        let prefs = self.win.newtab.prefs.clone();
        app.set_newtab_open(v.newtab);
        app.set_newtab_web(self.shell.web_ntp_active());
        app.set_newtab_widgets(self.ntp_settings_widget_count());
        app.set_newtab_note(self.ntp.note.clone().into());
        app.set_newtab_background(prefs.background.index());
        app.set_newtab_line(line.into());
        app.set_newtab_line_error(error);
        app.set_newtab_busy(self.win.newtab.busy);
        app.set_newtab_count(count_index(prefs.count));
        app.set_newtab_hidden(i32::try_from(prefs.hidden.len()).unwrap_or(i32::MAX));
        let start = self.shell.start_page();
        app.set_start_custom(start.custom);
        app.set_start_icon(start.icon.index());
        app.set_start_links(!start.links_apart);
        app.set_start_letter(start.letter().into());
        app.set_start_error(start.error().into());
        // Not under the person's typing: an edit still queued would be typed over.
        if !app.get_start_field_focused() && app.get_start_address().as_str() != start.address {
            app.set_start_address(start.address.as_str().into());
        }
        // The plus tile's field: closed once the site was added, and its note gone with it.
        if std::mem::take(&mut self.win.newtab.add_done) {
            app.set_newtab_adding(false);
        }
        // The field belongs to the new tab page: it closes when the page goes (the page is hidden, not removed).
        if !v.newtab {
            app.set_newtab_adding(false);
        }
        if !app.get_newtab_adding() {
            self.win.newtab.add_note.clear();
        }
        app.set_newtab_add_note(self.win.newtab.add_note.as_str().into());
        let wants_picture = prefs.background == Background::Picture;
        // The kept picture is read once, when the page or the settings first want it.
        if (wants_picture || v.settings_open) && !self.win.newtab.loaded && !self.win.newtab.loading
        {
            self.win.newtab.loading = true;
            let profile = self.win.newtab.profile.clone();
            let started = std::thread::Builder::new()
                .name("fb-newtab-load".into())
                .spawn(move || {
                    let img = newtab_picture::load(&profile);
                    let _ = slint::invoke_from_event_loop(move || {
                        with_win(win, move |c| c.newtab_loaded(img));
                    });
                });
            if started.is_err() {
                self.win.newtab.loading = false;
                self.win.newtab.loaded = true;
            }
        }
        // The picture cut to the page area, again when the area changed (only while the page shows).
        if let (true, true, Some(size), Some(src)) = (
            v.newtab,
            wants_picture,
            page_size(app),
            self.win.newtab.source.clone(),
        ) && self.win.newtab.cut.as_ref().map(|c| c.0) != Some(size)
            && self.win.newtab.cutting.is_none()
        {
            self.win.newtab.cutting = Some(size);
            let started = std::thread::Builder::new()
                .name("fb-newtab-cut".into())
                .spawn(move || {
                    let buf = newtab_picture::cover(&src, size.0, size.1).map(|c| pix(&c));
                    let _ = slint::invoke_from_event_loop(move || {
                        with_win(win, move |c| c.newtab_cut(size, buf));
                    });
                });
            if started.is_err() {
                self.win.newtab.cutting = None;
            }
        }
        match &self.win.newtab.cut {
            Some((_, img)) if wants_picture => {
                app.set_newtab_picture(img.clone());
                app.set_newtab_has_picture(true);
            }
            _ if prefs.background.art().is_some() => {}
            _ => app.set_newtab_has_picture(false),
        }
        self.show_newtab_art(app, v.newtab);
        self.show_newtab_thumbs(app, v.settings_open);
        // The tiles: only while the page shows, and when the records, the icons or the choices changed.
        if v.newtab {
            let key = (
                self.shell.library().generation(),
                self.site_icons_gen,
                self.win.newtab.prefs_gen,
            );
            // Not while an address is being typed: a new list would take the field's keys away (it is made after).
            if self.win.newtab.tiles_key != Some(key) && !app.get_newtab_adding() {
                self.win.newtab.tiles_key = Some(key);
                let tile = |this: &Self, url: &str, title: &str, host: &str, kind: i32| {
                    let mark = this.site_mark(url, title, MARK_LARGE);
                    let named = prefs.names.get(&newtab_prefs::name_key(url, host, kind));
                    NewTile {
                        label: if let Some(n) = named {
                            n.as_str().into()
                        } else if title.trim().is_empty() {
                            host.into()
                        } else {
                            title.trim().into()
                        },
                        host: host.into(),
                        url: url.into(),
                        has_icon: mark.icon.is_some(),
                        icon: mark.icon.unwrap_or_default(),
                        letter: mark.letter.into(),
                        tint: mark.tint,
                        kind,
                    }
                };
                // The sites the person added come first; the most visited fill the rest of the count.
                let mut skip = prefs.hidden.clone();
                let mut tiles: Vec<NewTile> = Vec::new();
                for url in &prefs.added {
                    let host = crate::page_look::host_of(url).to_ascii_lowercase();
                    skip.push(host.clone());
                    tiles.push(tile(self, url, "", &host, 1));
                }
                let room = prefs.count.saturating_sub(prefs.added.len());
                for t in self.shell.library().tiles(room, &skip) {
                    tiles.push(tile(self, &t.url, &t.title, &t.host, 0));
                }
                // The places the person gave some of them (dragged): those first, then the rest as they were.
                let tiles = newtab_prefs::apply_order(tiles, &prefs.order, |t| t.host.to_string());
                let mut tiles = tiles;
                if prefs.added.len() < newtab_prefs::ADDED_MAX {
                    tiles.push(NewTile {
                        label: "Add site".into(),
                        host: "".into(),
                        url: "".into(),
                        has_icon: false,
                        icon: slint::Image::default(),
                        letter: "+".into(),
                        tint: slint::Color::default(),
                        kind: 2,
                    });
                }
                app.set_newtab_tiles(slint::ModelRc::new(slint::VecModel::from(tiles)));
            }
        }
    }

    /// A click on a tile: the tab in front goes to the site.
    pub(crate) fn newtab_open_tile(&mut self, url: &str) {
        let acts = self.shell.open_tile(url);
        self.apply(acts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small PNG made with the `png` crate itself (not our encoder): 3 by 2, RGB, each pixel different.
    fn small_png() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, 3, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[
                255, 0, 0, 0, 255, 0, 0, 0, 255, //
                10, 20, 30, 40, 50, 60, 70, 80, 90,
            ])
            .unwrap();
        }
        out
    }

    #[test]
    fn a_picked_png_is_kept_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("pic.png");
        std::fs::write(&from, small_png()).unwrap();
        let profile = dir.path().join("profile");
        let got = pick_and_keep(|| Some(from.clone()), &profile)
            .expect("the dialog answered")
            .expect("the picture was kept");
        assert_eq!((got.width, got.height), (3, 2));
        assert_eq!(&got.pixels[..4], &[255, 0, 0, 255]);
        assert_eq!(&got.pixels[4..8], &[0, 255, 0, 255]);
        assert_eq!(&got.pixels[20..24], &[70, 80, 90, 255]);
        // The copy is a file of the fixed name; no half-written one is left.
        let kept = profile.join(newtab_picture::DIR);
        assert!(kept.join(newtab_picture::FILE).is_file());
        assert!(!kept.join(format!("{}.tmp", newtab_picture::FILE)).exists());
    }

    #[test]
    fn a_cancelled_dialog_is_not_an_error_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(pick_and_keep(|| None, dir.path()).is_none());
        assert!(!dir.path().join(newtab_picture::DIR).exists());
    }

    #[test]
    fn a_bad_file_says_why_and_keeps_the_old_picture() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("profile");
        let good = dir.path().join("good.png");
        std::fs::write(&good, small_png()).unwrap();
        assert!(keep_and_load(&good, &profile).is_ok());
        let bad = |name: &str, bytes: &[u8]| {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            keep_and_load(&p, &profile)
        };
        let png = small_png();
        // Text under a picture's name, an empty file, a cut-off PNG, a program, a JPEG header with nothing after.
        for (name, bytes) in [
            ("text.png", &b"hello"[..]),
            ("empty.png", &b""[..]),
            ("cut.png", &png[..png.len() / 2]),
            ("prog.jpg", &b"MZ\x90\x00\x03"[..]),
            ("head.jpg", &[0xFF, 0xD8, 0xFF, 0xE0, 0, 0][..]),
        ] {
            let e = bad(name, bytes).expect_err(name);
            assert!(!e.is_empty(), "{name} gave an empty reason");
        }
        // A folder, a missing file and a file over the size cap.
        assert!(keep_and_load(dir.path(), &profile).is_err());
        assert!(keep_and_load(&dir.path().join("none.png"), &profile).is_err());
        let big = dir.path().join("big.png");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(newtab_picture::SOURCE_MAX + 1).unwrap();
        let e = keep_and_load(&big, &profile).unwrap_err();
        assert!(e.contains("too large"), "{e}");
        // The first picture is still the kept one, and no half-written copy lies beside it.
        let kept = newtab_picture::load(&profile).unwrap();
        assert_eq!((kept.width, kept.height), (3, 2));
        let names: Vec<_> = std::fs::read_dir(profile.join(newtab_picture::DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }

    #[test]
    fn a_new_picture_replaces_the_kept_one() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("profile");
        let a = dir.path().join("a.png");
        std::fs::write(&a, small_png()).unwrap();
        keep_and_load(&a, &profile).unwrap();
        let other = png_one_pixel();
        let b = dir.path().join("b.png");
        std::fs::write(&b, other).unwrap();
        let got = keep_and_load(&b, &profile).unwrap();
        assert_eq!((got.width, got.height), (1, 1));
        assert_eq!(newtab_picture::load(&profile).unwrap().width, 1);
    }

    fn png_one_pixel() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, 1, 1);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[1, 2, 3, 255]).unwrap();
        }
        out
    }

    #[test]
    fn a_panic_in_the_dialog_is_an_answer() {
        let dir = tempfile::tempdir().unwrap();
        let r = pick_and_keep(|| panic!("the dialog fell over"), dir.path());
        assert!(matches!(r, Some(Err(_))));
    }

    #[test]
    fn the_count_choice_has_a_place() {
        assert_eq!(count_index(4), 0);
        assert_eq!(count_index(8), 1);
        assert_eq!(count_index(12), 2);
        assert_eq!(count_index(5), 1);
    }
}
