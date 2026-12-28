//! The toolbar popup.

use super::*;

/// The popup's size before its page says its own: CSS pixels for a toolbar popup, device pixels for the probe's
/// popup ([`popup_rect`]); and the probe popup's gap to the page's top right corner.
pub const POPUP_W: i32 = 360;

pub const POPUP_H: i32 = 480;

pub(super) const POPUP_GAP: i32 = 8;

/// How many opens and closes of the toolbar popup the log keeps.
const POPUP_LOG: usize = 32;

/// Where the popup view sits: the page's top right corner, kept inside the page.
pub fn popup_rect(page: PhysRect) -> PhysRect {
    let w = POPUP_W.min(page.w.max(0));
    let gap_y = POPUP_GAP.min(page.h.max(0));
    let h = POPUP_H.min(page.h.max(0) - gap_y);
    PhysRect {
        x: (page.right() - w - POPUP_GAP).max(page.x),
        y: page.y + gap_y,
        w,
        h,
    }
}

/// The smallest zoom a toolbar popup is given to fit the page area (WebView2's own lower limit).
pub const MIN_POPUP_ZOOM: f64 = 0.25;

/// How long a popup's size must stay the same after its page loaded before the popup shows (PR 17).
pub const POPUP_SETTLE: Duration = Duration::from_millis(120);

/// The longest a popup whose page said a size waits for its load before it shows anyway.
pub const POPUP_SIZED_WAIT: Duration = Duration::from_millis(1000);

/// The longest a popup waits for its page to say any size: then it shows at the default size.
pub const POPUP_WAIT: Duration = Duration::from_millis(2500);

/// Where a toolbar popup sits and the zoom its page gets (PR 17).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupPlace {
    /// Device pixels, in the window's client area.
    pub rect: PhysRect,
    /// 1 unless the page area is too small for the page's size: then the page is zoomed out to fit, so nothing of
    /// it is cut (Bitwarden's dialogs and menus sit at its right and bottom edges).
    pub zoom: f64,
}

/// Where the popup of the toolbar button `anchor` sits for a page that wants `css` (CSS pixels, already in Chrome's
/// limits), in a window at `scale` device pixels per CSS pixel: under the button, its left edge at the button's when
/// it fits in the page area that way, else its right edge at the button's, kept inside the page area `page`. Its
/// box is the page's size in device pixels (rounded up, so the page's viewport is never smaller than its wish);
/// when that does not fit in the page area below the button, the page is zoomed out until it does.
pub fn popup_place(anchor: PhysRect, page: PhysRect, css: (u32, u32), scale: f32) -> PopupPlace {
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale.clamp(0.5, 4.0))
    } else {
        1.0
    };
    let want_w = f64::from(css.0.max(1)) * scale;
    let want_h = f64::from(css.1.max(1)) * scale;
    let top = anchor.bottom().max(page.y);
    let (room_w, room_h) = (page.w.max(0), (page.bottom() - top).max(0));
    let zoom = (f64::from(room_w) / want_w)
        .min(f64::from(room_h) / want_h)
        .clamp(MIN_POPUP_ZOOM, 1.0);
    let px = |v: f64| {
        let v = (v * zoom - 1e-6).ceil();
        if v.is_finite() { v as i32 } else { 0 }
    };
    let (w, h) = (px(want_w).min(room_w), px(want_h).min(room_h));
    let x = if anchor.x.saturating_add(w) <= page.right() {
        anchor.x
    } else {
        anchor.right() - w
    };
    let x = x.min(page.right() - w).max(page.x);
    PopupPlace {
        rect: PhysRect { x, y: top, w, h },
        zoom,
    }
}

/// The box a toolbar popup waits in until its size is known (see [`Shell::ext_action`]): as big as the biggest popup
/// (Chrome's 800 x 600 CSS px at `scale` and the place's `zoom`), so a page that reads its viewport at the start sees a
/// popup's room, as in Chrome, where the popup's viewport grows with its page (Bitwarden picks a shorter layout below
/// 600 px). It sits just past the client area's top left corner: shown (a hidden page's timers are slowed to about
/// once a second) but out of sight. Checked 2026-12-06: the probe's 60 ms timer still runs there.
pub fn waiting_box(scale: f32, zoom: f64) -> PhysRect {
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale.clamp(0.5, 4.0))
    } else {
        1.0
    };
    let px = |css: u32| {
        let v = (f64::from(css) * scale * zoom.clamp(MIN_POPUP_ZOOM, 1.0)).ceil();
        if v.is_finite() { v as i32 } else { 1 }
    };
    let (w, h) = (px(MAX_POPUP_CSS.0), px(MAX_POPUP_CSS.1));
    PhysRect { x: -w, y: -h, w, h }
}

/// The size of a window an extension asked for, CSS px (the engine does not say what it asked). Bitwarden's page is 480
/// wide unless the person chose another width in it, and its toolbar popup is this size too.
pub const EXT_WINDOW_CSS: (u32, u32) = (480, 600);

/// How long such a window may load, out of sight, before it goes.
pub const EXT_WINDOW_WAIT: Duration = Duration::from_secs(15);

/// Chrome's largest action popup, CSS px.
pub const MAX_POPUP_CSS: (u32, u32) = (800, 600);

/// How the open toolbar popup is sized and when it shows (PR 17): it opens out of sight (not hidden), follows the
/// size its page says ([`WebEvent::ContentSize`]), and shows once that size has settled after the page's load (or
/// after [`POPUP_SIZED_WAIT`], or [`POPUP_WAIT`] with no size at all).
#[derive(Clone, Debug)]
pub struct PopupFit {
    /// A window the extension asked for itself ([`Shell::ext_window`]): its size is [`EXT_WINDOW_CSS`], it shows only
    /// once its page has loaded, and it goes when that fails.
    pub window: bool,
    /// The page's wish: CSS pixels and its device pixels per CSS pixel (thousandths). None: not said yet.
    pub wish: Option<(u32, u32, u32)>,
    pub place: PopupPlace,
    pub shown: bool,
    pub loaded: bool,
    pub(super) opened: Instant,
    pub(super) changed: Instant,
}

impl Shell {
    /// The window's scale (device pixels per logical pixel): a split's gap and smallest pane, and a drag's pointer,
    /// are in logical px times it. A new one lays the panes out again.
    pub fn set_ui_scale(&mut self, scale: f32) {
        if scale != self.win.ui_scale {
            self.win.ui_scale = scale;
            self.sync_panes();
        }
    }

    /// A toolbar popup is open.
    pub fn ext_popup_open(&self) -> bool {
        self.win.ext_popup.is_some()
    }

    /// A window an extension asked for is still to show.
    pub(super) fn popup_waits(&self) -> bool {
        (self.win.popup_fit.as_ref()).is_some_and(|f| f.window && !f.shown)
    }

    /// The toolbar popup closes (its view goes), for the reason `why` (logged, and kept for the e2e).
    pub fn close_ext_popup(&mut self, why: &str) {
        if let Some((tab, _, _)) = self.win.ext_popup.take() {
            self.note_popup(format!("close: {why}"));
            self.web.close_view(&Slot::overlay(&tab));
            self.win.popup = PageState::default();
        }
        self.win.popup_fit = None;
        self.win.popup_focus_due = false;
    }

    /// The open toolbar popup's size and place (PR 17), for the window's frame around it and the e2e.
    pub fn popup_fit(&self) -> Option<&PopupFit> {
        self.win.popup_fit.as_ref()
    }

    /// The open toolbar popup shows on screen now (its size is known): the window draws its frame.
    pub fn popup_shown(&self) -> Option<PhysRect> {
        self.win
            .popup_fit
            .as_ref()
            .filter(|f| f.shown && self.win.ext_popup.is_some())
            .map(|f| f.place.rect)
    }

    /// The rounded region on the open toolbar popup's view (its window's pixels), for the e2e.
    pub fn popup_view_region(&self) -> Option<[i32; 4]> {
        let (tab, _, _) = self.win.ext_popup.as_ref()?;
        self.web.view_region(&Slot::overlay(tab))
    }

    /// True once after the popup showed: the window gives it the keys then.
    pub fn take_popup_focus(&mut self) -> bool {
        std::mem::take(&mut self.win.popup_focus_due)
    }

    /// The popup's page said its size (CSS pixels, in Chrome's limits): the popup takes it, under its button.
    fn popup_sized(&mut self, w: u32, h: u32, dpr_milli: u32) {
        let (Some((tab, _, anchor)), Some(fit)) =
            (self.win.ext_popup.clone(), self.win.popup_fit.as_mut())
        else {
            return;
        };
        if fit.window || fit.wish == Some((w, h, dpr_milli)) {
            return;
        }
        let place = popup_place(anchor, self.win.bounds, (w, h), self.win.ui_scale);
        fit.wish = Some((w, h, dpr_milli));
        fit.changed = Instant::now();
        let old = std::mem::replace(&mut fit.place, place);
        let slot = Slot::overlay(&tab);
        if place.rect != old.rect && fit.shown {
            self.web.set_view_bounds(&slot, place.rect);
        }
        if (place.zoom - old.zoom).abs() > 1e-9 {
            self.web.set_view_zoom(&slot, place.zoom);
            // Still waiting out of sight: the waiting box follows the zoom, so the page's viewport stays Chrome's
            // largest popup (800 x 600 CSS px) at the new zoom.
            if !fit.shown {
                self.web
                    .set_view_bounds(&slot, waiting_box(self.win.ui_scale, place.zoom));
            }
        }
        // The page lays out at its own scale: one unlike the window's (and the zoom) is worth a line.
        let raster = f64::from(dpr_milli) / 1000.0 / old.zoom.max(MIN_POPUP_ZOOM);
        let odd = (raster - f64::from(self.win.ui_scale)).abs() > 0.02;
        self.note_popup(format!(
            "size {w}x{h} css at {:.3} device px per css px{}: {},{} {}x{}, zoom {:.3}",
            f64::from(dpr_milli) / 1000.0,
            if odd {
                format!(" (window scale {})", self.win.ui_scale)
            } else {
                String::new()
            },
            place.rect.x,
            place.rect.y,
            place.rect.w,
            place.rect.h,
            place.zoom
        ));
    }

    /// Shows the popup once its size has settled (or it waited long enough). True when it showed now.
    pub(super) fn popup_tick(&mut self, now: Instant) -> bool {
        let (Some((tab, _, _)), Some(fit)) =
            (self.win.ext_popup.clone(), self.win.popup_fit.as_mut())
        else {
            return false;
        };
        if fit.shown {
            return false;
        }
        let waited = now.saturating_duration_since(fit.opened);
        if fit.window && !fit.loaded && waited >= EXT_WINDOW_WAIT {
            self.close_ext_popup("its page did not load");
            return true;
        }
        let why = match fit.wish {
            _ if fit.window && fit.loaded => "its page loaded",
            _ if fit.window => return false,
            Some(_) if fit.loaded && now.saturating_duration_since(fit.changed) >= POPUP_SETTLE => {
                "its size settled"
            }
            Some(_) if waited >= POPUP_SIZED_WAIT => "its page is slow to load",
            None if waited >= POPUP_WAIT => "its page said no size: the default",
            _ => return false,
        };
        fit.shown = true;
        let r = fit.place.rect;
        self.web.set_view_bounds(&Slot::overlay(&tab), r);
        // The view's corners are rounded as its frame's (the window draws the frame's border and shadow around it).
        let radius = f64::from(fb_win::popup_look::geometry(self.win.ui_scale).0);
        self.web.set_view_corners(&Slot::overlay(&tab), radius);
        self.win.popup_focus_due = self.win.popup.ready;
        self.note_popup(format!(
            "shown at {},{} {}x{} after {} ms ({why})",
            r.x,
            r.y,
            r.w,
            r.h,
            waited.as_millis()
        ));
        true
    }

    /// Notes an open, a close or a refusal of the toolbar popup: in the log, and in [Shell::popup_log].
    pub(super) fn note_popup(&mut self, what: String) {
        log::info!("extensions: the toolbar popup: {what}");
        if self.popup_log.len() >= POPUP_LOG {
            self.popup_log.remove(0);
        }
        self.popup_log.push(what);
    }

    /// The last opens and closes of the toolbar popup with their reasons, oldest first (the e2e reads it).
    pub fn popup_log(&self) -> &[String] {
        &self.popup_log
    }

    /// Escape while the window holds the keys (after a click on the button, the keys stay in the window): an open
    /// toolbar popup closes and the page takes the keys. Nothing when no popup is open.
    pub fn escape_popup(&mut self) -> Vec<UiAct> {
        if self.win.ext_popup.is_none() {
            return Vec::new();
        }
        self.close_ext_popup("Escape in the window");
        vec![UiAct::FocusPage]
    }

    /// Gives the open toolbar popup the keys.
    pub fn focus_popup(&mut self) {
        if let Some((tab, _, _)) = &self.win.ext_popup {
            let slot = Slot::overlay(tab);
            self.web.focus_view(&slot);
        }
    }

    /// The toolbar popup: its tab, entry and anchor.
    pub fn ext_popup(&self) -> Option<&(String, String, PhysRect)> {
        self.win.ext_popup.as_ref()
    }

    /// The probe tab loaded after the extension's answer: the popup opens, once, when it was asked for.
    pub(super) fn maybe_open_popup(&mut self) {
        let (Some(plan), Some(ext), Some(tab)) = (&self.ext, &self.ext_state.loaded, &self.ext_tab)
        else {
            return;
        };
        if !plan.open_popup
            || self.ext_state.popup_url.is_some()
            || self.ext_state.popup_error.is_some()
            || self.held_url.is_some()
        {
            return;
        }
        let Some(page) = plan.popup.as_deref() else {
            self.ext_state.popup_error = Some("the extension has no popup page".to_string());
            return;
        };
        let url = extension_url(&ext.id, page);
        let slot = Slot::overlay(tab);
        self.ext_state.popup_url = Some(url.clone());
        self.win.popup.url = url.clone();
        self.web
            .open_view(&slot, &url, popup_rect(self.win.bounds), true);
    }

    /// An event of the popup view. A key or a close may ask the window for something.
    pub(super) fn on_popup_event(&mut self, e: WebEvent) -> Vec<UiAct> {
        match e {
            WebEvent::Ready { .. } => {
                self.win.popup.ready = true;
                self.win.popup.failed = None;
                // A click on the button leaves the keys where they were (often the page): the popup takes them,
                // so Escape reaches its key hook and it can be typed in at once. A popup that does not show yet (its
                // size is not known) takes them when it shows.
                if self.win.ext_popup.is_some()
                    && self.win.popup_fit.as_ref().is_none_or(|f| f.shown)
                {
                    return vec![UiAct::FocusPopup];
                }
            }
            WebEvent::Failed { why, .. } | WebEvent::Gone { why, .. } => {
                log::warn!("the extension popup: {why}");
                if self.popup_waits() {
                    self.close_ext_popup("its view failed");
                    return Vec::new();
                }
                self.win.popup.ready = false;
                self.win.popup.failed = Some(why);
            }
            WebEvent::Url { url, .. } | WebEvent::SameDocument { url, .. } => {
                self.win.popup.url = url
            }
            WebEvent::Title { title, .. } => self.win.popup.title = title,
            // A window whose page the engine stopped (a web page asked for it) or that failed never shows. A later load
            // of the shown window is its own business.
            WebEvent::Loaded { ok: false, .. } if self.popup_waits() => {
                self.close_ext_popup("its page was not let through");
            }
            WebEvent::Loaded { ok, .. } => {
                if ok {
                    self.win.popup.loaded += 1;
                }
                // A failed load shows too (the page says why): the wait ends either way.
                if let Some(fit) = self.win.popup_fit.as_mut() {
                    fit.loaded = true;
                }
            }
            WebEvent::ContentSize {
                w, h, dpr_milli, ..
            } => self.popup_sized(w, h, dpr_milli),
            WebEvent::Refused { url, .. } => {
                log::warn!("the popup's navigation was refused");
                self.win.popup.failed = Some(format!("refused: {url}"));
            }
            // Escape in a toolbar popup closes it; a chord acts as from the page.
            WebEvent::Key { key, .. } => {
                if key.vk == fb_tabs::keymap::vk::ESCAPE && self.win.ext_popup.is_some() {
                    self.close_ext_popup("Escape in the popup");
                    return vec![UiAct::FocusPage];
                }
                return self.on_key(
                    &Key::new(page_vk(&key), key.ctrl, key.shift, key.alt),
                    key.repeat,
                );
            }
            // The popup's own `window.close()`.
            WebEvent::Note { note, .. } if note.kind() == fb_web::NoteKind::CloseIgnored => {
                if self.win.ext_popup.is_some() {
                    self.close_ext_popup("the popup's window.close()");
                    return vec![UiAct::FocusPage];
                }
            }
            // A link the popup opens in a new window becomes a tab beside its page.
            // It is in front, which closes a toolbar popup that had the keys: its page takes them once its view exists.
            WebEvent::NewTab { tab, url, .. } => {
                let id = self.new_tab_by_page(&url, tab);
                self.win.focus_when_ready = Some(id);
                return vec![UiAct::FocusPage];
            }
            // The host holds a download until it is answered: one from the popup is answered as the page's is.
            WebEvent::Download {
                tab, id, file, url, ..
            } => self.begin_download(id, &tab, &file, &url),
            _ => {}
        }
        Vec::new()
    }
}
