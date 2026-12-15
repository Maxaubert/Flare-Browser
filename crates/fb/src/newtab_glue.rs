//! The window's side of the new tab page (look picks 10.3E and 10.7A): the settings page's New tab group, the
//! tiles of the most visited sites and the picture behind them.
//!
//! The picture's file work (choosing, reading, decoding, cutting to the page area) runs on threads of their own and
//! comes back through the event loop; the window never waits on a disk. Under `--e2e` the file dialog never opens
//! (nothing may take the screen): the request is only counted.

use std::path::PathBuf;
use std::sync::Arc;

use crate::newtab_picture;
use crate::newtab_prefs::{self, Background, NewTabPrefs};
use crate::png_image::Rgba;
use crate::settings_writer;
use crate::shell::ShellView;
use crate::{AppWindow, Ctl, MARK_LARGE, NewTile, with_ctl};

/// What the picture row says when nothing is wrong.
const HINT: &str = "PNG or JPEG, up to 24 MB. A copy is kept in your profile folder; the file you pick is not changed.";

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
    /// The picture cut to the page area: its size and the image.
    cut: Option<((u32, u32), slint::Image)>,
    /// The size a cut is being made for.
    cutting: Option<(u32, u32)>,
    /// The tiles as last shown: the records' and the icons' counts of changes.
    tiles_key: Option<(u64, u64)>,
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
            cut: None,
            cutting: None,
            tiles_key: None,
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
}

/// The page area's size (device pixels), when it can take a picture.
fn page_size(app: &AppWindow) -> Option<(u32, u32)> {
    let w = u32::try_from(app.get_page_w()).ok()?;
    let h = u32::try_from(app.get_page_h()).ok()?;
    (w > 0 && h > 0 && w <= newtab_picture::CUT_MAX && h <= newtab_picture::CUT_MAX)
        .then_some((w, h))
}

impl Ctl {
    /// The settings page's New tab choice (0 Plain, 1 Soft, 2 Picture, 3 Theme), saved at once.
    pub(crate) fn set_newtab_background(&mut self, which: i32) {
        let Some(b) = Background::from_index(which) else {
            return;
        };
        self.newtab.prefs.background = b;
        self.newtab.note = None;
        let file = self.newtab.settings_file.clone();
        let prefs = self.newtab.prefs;
        settings_writer::later(
            "the new tab's settings",
            move || newtab_prefs::save(&file, &prefs),
            |c, e| {
                c.newtab.note = Some(format!("Not saved: {e}"));
                c.sync();
            },
        );
        self.sync();
    }

    /// The settings page's "Choose picture": the system's dialog on a thread, then the import on it.
    pub(crate) fn newtab_choose(&mut self) {
        if self.newtab.busy {
            return;
        }
        if self.newtab.e2e {
            self.newtab.dialog_requests += 1;
            return;
        }
        self.newtab.busy = true;
        self.newtab.note = None;
        let owner = self.hwnd;
        let profile = self.newtab.profile.clone();
        let started = std::thread::Builder::new()
            .name("fb-newtab-pick".into())
            .spawn(move || {
                let result = fb_win::file_dialog::pick_picture(owner).map(|path| {
                    newtab_picture::import(&path, &profile).and_then(|()| {
                        newtab_picture::load(&profile)
                            .ok_or_else(|| "The kept picture could not be read.".to_string())
                    })
                });
                let _ = slint::invoke_from_event_loop(move || {
                    with_ctl(move |c| c.newtab_picked(result));
                });
            });
        if let Err(e) = started {
            log::warn!("the new tab's picture: no thread: {e}");
            self.newtab.busy = false;
            self.newtab.note = Some("The picture dialog could not start.".to_string());
        }
        self.sync();
    }

    /// The dialog and the import are over: None (cancelled), the new picture, or why it failed.
    fn newtab_picked(&mut self, result: Option<Result<Rgba, String>>) {
        self.newtab.busy = false;
        match result {
            None => {}
            Some(Ok(img)) => {
                self.newtab.source = Some(Arc::new(img));
                self.newtab.loaded = true;
                self.newtab.cut = None;
                self.newtab.cutting = None;
                self.newtab.note = None;
                // A picture chosen is a picture wanted.
                self.set_newtab_background(Background::Picture.index());
                return;
            }
            Some(Err(e)) => self.newtab.note = Some(e),
        }
        self.sync();
    }

    /// The kept picture was read on its thread.
    fn newtab_loaded(&mut self, img: Option<Rgba>) {
        self.newtab.loading = false;
        self.newtab.loaded = true;
        self.newtab.source = img.map(Arc::new);
        self.sync();
    }

    /// The cut of the picture for `size` is ready (a pixel buffer, made on the thread).
    fn newtab_cut(
        &mut self,
        size: (u32, u32),
        buf: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
    ) {
        self.newtab.cutting = None;
        if let Some(b) = buf {
            self.newtab.cut = Some((size, slint::Image::from_rgba8(b)));
        }
        self.sync();
    }

    /// Shows the new tab page and its settings row: the background, the tiles, the picture (read and cut on threads
    /// when the page needs it).
    pub(crate) fn show_newtab(&mut self, app: &AppWindow, v: &ShellView) {
        let (line, error) = self.newtab.line();
        app.set_newtab_open(v.newtab);
        app.set_newtab_background(self.newtab.prefs.background.index());
        app.set_newtab_line(line.into());
        app.set_newtab_line_error(error);
        app.set_newtab_busy(self.newtab.busy);
        let wants_picture = self.newtab.prefs.background == Background::Picture;
        // The kept picture is read once, when it is first wanted.
        if wants_picture && !self.newtab.loaded && !self.newtab.loading {
            self.newtab.loading = true;
            let profile = self.newtab.profile.clone();
            let started = std::thread::Builder::new()
                .name("fb-newtab-load".into())
                .spawn(move || {
                    let img = newtab_picture::load(&profile);
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctl(move |c| c.newtab_loaded(img));
                    });
                });
            if started.is_err() {
                self.newtab.loading = false;
                self.newtab.loaded = true;
            }
        }
        // The picture cut to the page area, again when the area changed (only while the page shows).
        if let (true, true, Some(size), Some(src)) = (
            v.newtab,
            wants_picture,
            page_size(app),
            self.newtab.source.clone(),
        ) && self.newtab.cut.as_ref().map(|c| c.0) != Some(size)
            && self.newtab.cutting.is_none()
        {
            self.newtab.cutting = Some(size);
            let started = std::thread::Builder::new()
                .name("fb-newtab-cut".into())
                .spawn(move || {
                    let buf = newtab_picture::cover(&src, size.0, size.1).map(|c| {
                        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                            &c.pixels, c.width, c.height,
                        )
                    });
                    let _ = slint::invoke_from_event_loop(move || {
                        with_ctl(move |c| c.newtab_cut(size, buf));
                    });
                });
            if started.is_err() {
                self.newtab.cutting = None;
            }
        }
        match &self.newtab.cut {
            Some((_, img)) if wants_picture => {
                app.set_newtab_picture(img.clone());
                app.set_newtab_has_picture(true);
            }
            _ => app.set_newtab_has_picture(false),
        }
        // The tiles: only while the page shows, and when the records or the icons changed.
        if v.newtab {
            let key = (self.shell.library().generation(), self.site_icons_gen);
            if self.newtab.tiles_key != Some(key) {
                self.newtab.tiles_key = Some(key);
                let tiles: Vec<NewTile> = self
                    .shell
                    .library()
                    .tiles()
                    .into_iter()
                    .map(|t| {
                        let mark = self.site_mark(&t.url, &t.title, MARK_LARGE);
                        NewTile {
                            label: if t.title.trim().is_empty() {
                                t.host.clone().into()
                            } else {
                                t.title.trim().into()
                            },
                            host: t.host.into(),
                            url: t.url.into(),
                            has_icon: mark.icon.is_some(),
                            icon: mark.icon.unwrap_or_default(),
                            letter: mark.letter.into(),
                            tint: mark.tint,
                        }
                    })
                    .collect();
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
