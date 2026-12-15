//! The window's side of the bars' backgrounds (`backdrop_prefs.rs`, `still_blur.rs`): the settings page's
//! Backgrounds card, and the blurred still the window shows under a bar set to Blur or Both.
//!
//! The sharp still a view waits for is decoded on a thread too (`still_cover::spawn_decode`); the shell waits for it
//! the same way.
//!
//! The blur of a still runs once, on a thread of its own, when a bar that wants it is open over a new still. Until it
//! comes the view stays up (the shell waits up to [`BLUR_WAIT`] instead of its usual time-out), then the window
//! covers the page area with the blurred pixels and draws the same pixels as its still, so the cover's going changes
//! nothing on the screen.

use std::path::PathBuf;
use std::time::Duration;

use crate::backdrop_prefs::{self, Backdrop, BackdropPrefs};
use crate::settings_writer;
use crate::still_cover::{self, Picture, Ready};
use crate::{AppWindow, Ctl, shell, with_ctl};

/// The longest the view waits for the blurred still before it hides anyway (the sharp still is then drawn until
/// the blur comes). A 4K still blurs in well under this in a release build.
pub const BLUR_WAIT: Duration = Duration::from_millis(900);

/// The backgrounds' settings and the blurred still.
pub struct BackdropUi {
    pub prefs: BackdropPrefs,
    pub(crate) settings_file: PathBuf,
    /// The Liquid glass style and strength (`glass_style.rs`).
    pub glass_prefs: crate::glass_style::GlassPrefs,
    /// A failed save, said under the card in red.
    pub note: Option<String>,
    /// The blurred still: the still's count and its picture (None: it could not be made; the sharp one shows).
    blurred: Option<(u64, Option<Picture>)>,
    /// The still's count a blur runs for now.
    pending: Option<u64>,
    /// The still's count the sharp still is being decoded for.
    decoding: Option<u64>,
    /// How many blurs were made and handed to the window (e2e).
    pub made: u64,
    /// The Liquid glass look is on: the bars take the blurred still ([`Backdrop::for_glass`]).
    pub glass: bool,
}

impl BackdropUi {
    pub fn new(profile: &std::path::Path) -> Self {
        let settings_file = profile.join(fb_win::names::SETTINGS_FILE);
        let glass_prefs = crate::glass_style::read(&settings_file);
        crate::glass_style::set(glass_prefs);
        Self {
            glass_prefs,
            prefs: backdrop_prefs::read(&settings_file),
            settings_file,
            note: None,
            blurred: None,
            pending: None,
            decoding: None,
            made: 0,
            glass: false,
        }
    }

    /// What the centered address bar draws now (the saved row, as the look has it).
    pub fn search(&self) -> Backdrop {
        self.prefs.search.for_glass(self.glass)
    }

    /// What the quick message bar draws now.
    pub fn quick(&self) -> Backdrop {
        self.prefs.quick.for_glass(self.glass)
    }

    /// No still: the blurred one goes too (a blur still running is dropped when it comes).
    pub fn forget(&mut self) {
        self.blurred = None;
        self.pending = None;
        self.decoding = None;
    }

    /// The sharp still `generation` is being decoded.
    pub fn decoding(&self, generation: u64) -> bool {
        self.decoding == Some(generation)
    }

    /// The blurred still `generation`: Some(picture) when made, Some(None) when it could not be, None while it is
    /// not made (yet).
    pub fn blurred(&self, generation: u64) -> Option<Option<&Picture>> {
        self.blurred
            .as_ref()
            .filter(|b| b.0 == generation)
            .map(|b| b.1.as_ref())
    }

    /// A blur of the still `generation` is running.
    pub fn waiting(&self, generation: u64) -> bool {
        self.pending == Some(generation)
    }
}

impl Ctl {
    /// The settings page's Backgrounds card: a row's choice (0 off, 1 dim, 2 blur, 3 both), saved at once. `quick`:
    /// the quick message bar's row, else the search bar's.
    pub(crate) fn set_backdrop(&mut self, quick: bool, which: i32) {
        if let Some(b) = Backdrop::from_index(which) {
            if quick {
                self.backdrop.prefs.quick = b;
            } else {
                self.backdrop.prefs.search = b;
            }
            self.backdrop.note = None;
            let file = self.backdrop.settings_file.clone();
            let prefs = self.backdrop.prefs;
            settings_writer::later(
                "the backgrounds' settings",
                move || backdrop_prefs::save(&file, &prefs),
                |c, e| {
                    c.backdrop.note = Some(format!("Not saved: {e}"));
                    c.sync();
                },
            );
        }
        // Only Blur and Both need the page's still under the quick bar (it is a window of its own over the page).
        self.shell.set_quick_still(self.backdrop.quick().blurs());
        self.sync();
    }

    /// Shows the Backgrounds card and gives the search bar its background.
    pub(crate) fn show_backdrop(&mut self, app: &AppWindow, settings_open: bool) {
        if !settings_open {
            self.backdrop.note = None;
        }
        self.shell.set_quick_still(self.backdrop.quick().blurs());
        app.set_search_backdrop(self.backdrop.search().index());
        app.set_quick_backdrop(self.backdrop.quick().index());
        app.set_backdrop_note(self.backdrop.note.clone().unwrap_or_default().into());
        app.set_glass_style(self.backdrop.glass_prefs.style.index());
        app.set_glass_strength(self.backdrop.glass_prefs.strength as f32);
    }

    /// The still shown now should be blurred: a bar set to Blur or Both is open (or fading): the centered address bar
    /// by the search row, the quick message bar by its own.
    pub(crate) fn still_wants_blur(&self) -> bool {
        (self.shell.omni() != shell::Omni::Closed && self.backdrop.search().blurs())
            || (self.shell.quick() != shell::Omni::Closed && self.backdrop.quick().blurs())
    }

    /// Starts the blur of the still `generation` unless it is made or running.
    pub(crate) fn start_blur(&mut self, generation: u64, png: &[u8]) {
        if self.backdrop.blurred(generation).is_some() || self.backdrop.waiting(generation) {
            return;
        }
        let started = crate::still_blur::spawn(generation, png.to_vec(), |g, img| {
            // Still on the blur's thread: the cover's pixels are made here too.
            let ready = img.and_then(Ready::of);
            // Back on the UI thread; a still that went since is dropped there.
            let posted = slint::invoke_from_event_loop(move || {
                with_ctl(move |c| c.still_blurred(g, ready));
            });
            if let Err(e) = posted {
                log::warn!("the still's blur: {e}");
            }
        });
        if started {
            self.backdrop.pending = Some(generation);
        } else {
            self.backdrop.blurred = Some((generation, None));
        }
    }

    /// The blur of the still `generation` came (None: it could not be made).
    fn still_blurred(&mut self, generation: u64, ready: Option<Ready>) {
        if !self.backdrop.waiting(generation) {
            return;
        }
        self.backdrop.pending = None;
        let picture = ready.map(Picture::from);
        if picture.is_some() {
            self.backdrop.made += 1;
        }
        self.backdrop.blurred = Some((generation, picture));
        self.sync();
    }

    /// Starts the decode of the sharp still `generation` on a thread of its own, unless one runs.
    pub(crate) fn start_decode(&mut self, generation: u64, png: &[u8]) {
        if self.backdrop.decoding(generation) {
            return;
        }
        let started = still_cover::spawn_decode(generation, png.to_vec(), |g, ready| {
            let posted = slint::invoke_from_event_loop(move || {
                with_ctl(move |c| c.still_decoded(g, ready));
            });
            if let Err(e) = posted {
                log::warn!("the still: {e}");
            }
        });
        if started {
            self.backdrop.decoding = Some(generation);
        } else {
            self.still = (generation, None);
        }
    }

    /// The sharp still `generation` came (None: it could not be decoded; it is not tried again).
    fn still_decoded(&mut self, generation: u64, ready: Option<Ready>) {
        if !self.backdrop.decoding(generation) {
            return;
        }
        self.backdrop.decoding = None;
        self.still = (generation, ready.map(Picture::from));
        self.sync();
    }
}
