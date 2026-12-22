//! The window's side of split view: the panes' boxes and the focused ring handed to Slint, the stills of the panes
//! put into one picture for the page area, and a click in a pane that has no view of its own.

use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::png_image::{self, Rgba};
use crate::shell::{InternalPage, SplitShown};
use crate::{AppWindow, Ctl, GapBox, PaneBox, Theme, glance_fade, with_win};
use fb_web::url::PhysRect;

/// What the page area's still is made from.
pub enum StillSrc {
    /// The one page's picture.
    One(Vec<u8>),
    /// A split: each pane's picture at its box in a `w` by `h` page area. Between them the picture is clear (the
    /// window shows through), with the ground's colour under it for the cover, which is opaque.
    Panes {
        w: u32,
        h: u32,
        ground: [u8; 3],
        parts: Vec<(PhysRect, Vec<u8>)>,
    },
}

impl StillSrc {
    /// The picture of at most `max` pixels. None when a PNG does not decode or the area is too large.
    pub fn decode(&self, max: u64) -> Option<Rgba> {
        match self {
            StillSrc::One(png) => png_image::decode_png(png, max),
            StillSrc::Panes {
                w,
                h,
                ground,
                parts,
            } => compose(*w, *h, *ground, parts, max),
        }
    }
}

fn compose(
    w: u32,
    h: u32,
    ground: [u8; 3],
    parts: &[(PhysRect, Vec<u8>)],
    max: u64,
) -> Option<Rgba> {
    let count = u64::from(w) * u64::from(h);
    if count == 0 || count > max {
        return None;
    }
    let mut pixels = [ground[0], ground[1], ground[2], 0].repeat(usize::try_from(count).ok()?);
    for (at, png) in parts {
        let img = png_image::decode_png(png, max)?;
        // A still of another size than its box (the area changed since) is cut or leaves the rest clear.
        let (x, y) = (u32::try_from(at.x).ok()?, u32::try_from(at.y).ok()?);
        let cols = img
            .width
            .min(u32::try_from(at.w).ok()?)
            .min(w.saturating_sub(x));
        let rows = img
            .height
            .min(u32::try_from(at.h).ok()?)
            .min(h.saturating_sub(y));
        for row in 0..rows {
            let from = (row * img.width) as usize * 4;
            let to = ((y + row) * w + x) as usize * 4;
            let n = cols as usize * 4;
            pixels
                .get_mut(to..to + n)?
                .copy_from_slice(img.pixels.get(from..from + n)?);
        }
    }
    Some(Rgba {
        width: w,
        height: h,
        pixels,
    })
}

fn pane_box(r: PhysRect) -> PaneBox {
    PaneBox {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

impl Ctl {
    /// The still to draw over the page area now (None: there is none).
    pub(crate) fn still_src(&self) -> Option<StillSrc> {
        let png = self.shell.still().0?;
        let parts = self.shell.still_parts();
        if parts.is_empty() {
            return Some(StillSrc::One(png.to_vec()));
        }
        let area = self.shell.bounds();
        let side = self.tint_ground.side;
        Some(StillSrc::Panes {
            w: u32::try_from(area.w).ok()?,
            h: u32::try_from(area.h).ok()?,
            ground: [side.0, side.1, side.2],
            parts: parts.into_iter().map(|(r, p)| (r, p.to_vec())).collect(),
        })
    }

    /// Hands the split to the window: the ring, the panes' grounds and each browser page's box.
    pub(crate) fn show_split(&self, app: &AppWindow, split: Option<&SplitShown>) {
        app.global::<Theme>().set_light(!self.tint_ground.dark);
        let none = PaneBox::default();
        let mut history = none.clone();
        let mut bookmarks = none.clone();
        let mut downloads = none.clone();
        let mut settings = none.clone();
        let mut newtab = none.clone();
        let mut ring = none.clone();
        let mut panes = Vec::new();
        if let Some(s) = split {
            ring = pane_box(s.focused);
            if s.blank_focused {
                newtab = ring.clone();
            }
            for (_, r, page) in &s.panes {
                panes.push(pane_box(*r));
                match page {
                    Some(InternalPage::History) => history = pane_box(*r),
                    Some(InternalPage::Bookmarks) => bookmarks = pane_box(*r),
                    Some(InternalPage::Downloads) => downloads = pane_box(*r),
                    Some(
                        InternalPage::Settings | InternalPage::Extensions | InternalPage::Shield,
                    ) => settings = pane_box(*r),
                    Some(InternalPage::Setup) | None => {}
                }
            }
        }
        let gaps: Vec<GapBox> = split
            .map(|s| {
                s.gaps
                    .iter()
                    .map(|(r, row)| GapBox {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                        row: *row,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let held = app.get_pane_gaps();
        // Set in place: a held gap's area must stay the one that was pressed.
        if slint::Model::row_count(&held) == gaps.len() {
            for (i, g) in gaps.into_iter().enumerate() {
                if slint::Model::row_data(&held, i).as_ref() != Some(&g) {
                    slint::Model::set_row_data(&held, i, g);
                }
            }
        } else {
            app.set_pane_gaps(slint::ModelRc::from(Rc::new(slint::VecModel::from(gaps))));
        }
        app.set_panes_on(split.is_some());
        app.set_pane_ring(ring);
        app.set_pane_history(history);
        app.set_pane_bookmarks(bookmarks);
        app.set_pane_downloads(downloads);
        app.set_pane_settings(settings);
        app.set_pane_newtab(newtab);
        let model = app.get_pane_grounds();
        let same = slint::Model::row_count(&model) == panes.len()
            && panes
                .iter()
                .enumerate()
                .all(|(i, p)| slint::Model::row_data(&model, i).as_ref() == Some(p));
        if !same {
            app.set_pane_grounds(slint::ModelRc::from(Rc::new(slint::VecModel::from(panes))));
        }
    }

    /// A click beside the link popup, its Close, or Escape: the close animation, or at once where nothing of the
    /// popup is drawn yet.
    pub(crate) fn glance_dismiss(&mut self) {
        if self.shell.glance_shown().is_some_and(|g| !g.leaving) {
            self.fade_glance();
            self.shell.leave_glance();
        } else if self.shell.glance_shown().is_some() {
            // On its way out already.
            return;
        } else {
            let acts = self.shell.close_glance();
            self.apply(acts);
        }
        self.sync();
    }

    /// The card has grown: its view shows over it.
    pub(crate) fn glance_arrived(&mut self) {
        self.shell.glance_arrived();
        self.sync();
        self.write_state();
    }

    /// The link popup's way in begins once the page's still is drawn and its cover is gone, not unseen under them.
    pub(crate) fn glance_begins(&mut self, app: &AppWindow) {
        let up = self.win.cover.is_none();
        // Only once the window was told of it: a card moved in over a popup it does not draw would end at nothing.
        let shown =
            (self.shell.glance_shown()).filter(|g| up && !g.leaving && app.get_glance_open());
        let id = self.shell.glance().map(|(id, _)| id.to_string());
        if id.is_none() {
            self.win.glance_in = None;
        }
        if shown.is_some() && self.win.glance_in != id {
            self.win.glance_in = id;
            let still = !self.e2e && crate::glow::reduced_motion();
            self.win.glance_fade =
                self.shell
                    .glance_view()
                    .filter(|_| !still)
                    .and_then(|(c, _)| {
                        let ground = app.global::<Theme>().get_ground();
                        let radius = (10.0 * app.window().scale_factor()).round() as i32;
                        glance_fade::Fade::grow(
                            self.win.hwnd,
                            (c.x, c.y, c.w, c.h),
                            [ground.red(), ground.green(), ground.blue()],
                            radius,
                        )
                    });
            app.set_glance_pictured(self.win.glance_fade.is_some());
            self.start_glance_steps();
        }
        app.set_glance_uncovered(up);
    }

    fn start_glance_steps(&mut self) {
        if self.win.glance_fade.is_none() {
            return;
        }
        let win = self.win_id;
        self.win.glance_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(8),
            move || with_win(win, Ctl::glance_fade_step),
        );
    }

    /// The card with its page starts to fade as a picture, over the view that is about to hide.
    fn fade_glance(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        self.win.glance_fade = None;
        let still = !self.e2e && crate::glow::reduced_motion();
        if let Some((card, true)) = self.shell.glance_view()
            && !still
        {
            let _span = crate::diag::span("glance-shot");
            let at = (card.x, card.y, card.w, card.h);
            self.win.glance_fade = glance_fade::shot(self.win.hwnd, at)
                .and_then(|px| glance_fade::Fade::start(self.win.hwnd, at, &px));
            log::debug!(target: crate::diag::TARGET, "link popup leaves as a picture: {}", self.win.glance_fade.is_some());
        }
        app.set_glance_pictured(self.win.glance_fade.is_some());
        self.start_glance_steps();
    }

    fn glance_fade_step(&mut self) {
        if !self
            .win
            .glance_fade
            .as_ref()
            .is_some_and(glance_fade::Fade::step)
        {
            self.win.glance_fade = None;
            self.win.glance_timer.stop();
        }
    }

    /// The close animation ran out.
    pub(crate) fn glance_left(&mut self) {
        self.win.glance_fade = None;
        let acts = self.shell.close_glance();
        self.apply(acts);
        self.sync();
    }

    /// "Open as tab", or "Open in split".
    pub(crate) fn glance_keep(&mut self, split: bool) {
        self.win.glance_fade = None;
        let acts = self.shell.keep_glance(split);
        self.apply(acts);
        self.sync();
    }

    /// A left press on the main window: in a split, a pane with no view of its own takes the focus by it.
    pub(crate) fn pane_press(&mut self) {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: plain queries of the pointer, on our own window.
        let ok = unsafe {
            GetCursorPos(&raw mut p) != 0 && ScreenToClient(self.win.hwnd as HWND, &raw mut p) != 0
        };
        if ok {
            self.pane_press_at(p.x, p.y);
        }
    }

    /// [`Ctl::pane_press`] at a point (window client pixels; the e2e's way in).
    pub(crate) fn pane_press_at(&mut self, x: i32, y: i32) {
        // An overlay over the page area takes the click itself.
        if self.shell.phase() != fb_web::url::Phase::Live {
            return;
        }
        let acts = self.shell.split_click(x, y);
        if acts.is_empty() {
            return;
        }
        self.apply(acts);
        self.sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_of_two_panes_is_clear_between_them() {
        let png = |w, h, rgb: [u8; 3]| {
            let pixels = [rgb[0], rgb[1], rgb[2], 255].repeat(w as usize * h as usize);
            png_image::encode_png(&Rgba {
                width: w,
                height: h,
                pixels,
            })
            .expect("a png")
        };
        let at = |x| PhysRect {
            x,
            y: 0,
            w: 2,
            h: 2,
        };
        let src = StillSrc::Panes {
            w: 5,
            h: 2,
            ground: [9, 9, 9],
            parts: vec![(at(0), png(2, 2, [1, 2, 3])), (at(3), png(2, 2, [4, 5, 6]))],
        };
        let img = src.decode(100).expect("a picture");
        assert_eq!(img.pixels[0..4], [1, 2, 3, 255]);
        assert_eq!(img.pixels[8..12], [9, 9, 9, 0]);
        assert_eq!(img.pixels[12..16], [4, 5, 6, 255]);
        assert!(src.decode(4).is_none(), "over the cap");
    }
}
