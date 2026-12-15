//! The one place that sets the `Theme` global (look plan P1). Every window has globals of its own, so the main
//! window and each popup window get their colours from the same `Palette` through `apply_theme`.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use fb_theme::look::Palette;
use slint::{ComponentHandle, Global};

use crate::{Motion, Theme};

fn colour([r, g, b, a]: [u8; 4]) -> slint::Color {
    slint::Color::from_argb_u8(a, r, g, b)
}

/// Sets every token of `p` on one window's `Theme`.
pub(crate) fn set_all<C: ComponentHandle>(w: &C, p: &Palette)
where
    for<'a> Theme<'a>: Global<'a, C>,
{
    let t = w.global::<Theme>();
    macro_rules! set {
        ($($name:ident: $setter:ident = $dark:expr, $light:expr,)*) => {
            $(t.$setter(colour(p.$name));)*
        };
    }
    fb_theme::palette_tokens!(set);
}

type Apply = Box<dyn Fn(&Palette) -> bool>;

struct Windows {
    /// The palette in force (the target while a fade runs).
    palette: Palette,
    /// The palette the windows were given last (a step of a fade, else `palette`).
    shown: Palette,
    /// The windows' frames and the page engine take the dark side.
    dark: bool,
    /// One entry per live window: its identity and a function that applies a palette to it.
    list: Vec<(usize, Apply)>,
    /// The native handles whose DWM frame follows `dark` (the main window, the card, the terminal's window).
    frames: Vec<isize>,
}

thread_local! {
    static WINDOWS: RefCell<Windows> = RefCell::new(Windows {
        palette: Palette::dark(),
        shown: Palette::dark(),
        dark: true,
        list: Vec::new(),
        frames: Vec::new(),
    });
}

/// How long the theme change's cross-fade runs. Pick 1.3B has it 450 ms; the 150 ms cap (`Motion.d`) clamps it.
pub const FADE: Duration = Duration::from_millis(150);

thread_local! {
    static FADE_TIMER: slint::Timer = slint::Timer::default();
}

/// Gives every window `p` (a window that went is dropped), and records it as what they show.
fn push(p: &Palette) {
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        ws.shown = p.clone();
        ws.list.retain(|(_, f)| f(p));
    });
}

/// Sets the palette on every window that took part so far, and on each one that joins later, and turns the DWM
/// frames light or dark with it. This is the only way a palette reaches a window. `fade`: cross-fade the colours
/// over [`FADE`] (pick 1.3B) instead of jumping; Slint cannot animate a global's colours, so each step is a mix of
/// the old and new palette set in turn.
pub fn apply_theme(p: &Palette, dark: bool, fade: bool) {
    let from = WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        ws.palette = p.clone();
        ws.dark = dark;
        ws.frames
            .retain(|h| fb_win::dwm::set_immersive_dark(*h, dark));
        ws.shown.clone()
    });
    FADE_TIMER.with(slint::Timer::stop);
    if !fade || from == *p {
        push(p);
        return;
    }
    let (to, t0) = (p.clone(), Instant::now());
    let first = from.mix(p, 0.15);
    FADE_TIMER.with(|timer| {
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                let t = (t0.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0);
                // Ease out, like the lexicon's curve (.2, 0, 0, 1).
                let eased = 1.0 - (1.0 - t).powi(3);
                if t >= 1.0 {
                    FADE_TIMER.with(slint::Timer::stop);
                    push(&to);
                } else {
                    push(&from.mix(&to, eased));
                }
            },
        );
    });
    // The first step now, so the change shows in the frame it was asked in.
    push(&first);
}

/// Puts the native window `hwnd` on the DWM frame of the current look, and keeps it there on later changes. A handle
/// that stops working (its window closed) is dropped at the next change.
pub fn follow_frame(hwnd: isize) {
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        fb_win::dwm::set_immersive_dark(hwnd, ws.dark);
        if !ws.frames.contains(&hwnd) {
            ws.frames.push(hwnd);
        }
    });
}

/// Gives `w` the current palette (and Windows' motion setting from the main window) and keeps it in step with later
/// `apply_theme` calls. Calling it again for the same window is fine.
pub fn join<C: ComponentHandle + 'static>(w: &C, main: &crate::AppWindow)
where
    for<'a> Theme<'a>: Global<'a, C>,
    for<'a> Motion<'a>: Global<'a, C>,
{
    w.global::<Motion>()
        .set_reduce(main.global::<Motion>().get_reduce());
    let id = w.window() as *const slint::Window as usize;
    let weak = w.as_weak();
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        set_all(w, &ws.palette);
        if ws.list.iter().any(|(i, _)| *i == id) {
            return;
        }
        ws.list.push((id, applier(weak)));
    });
}

fn applier<C: ComponentHandle + 'static>(weak: slint::Weak<C>) -> Apply
where
    for<'a> Theme<'a>: Global<'a, C>,
{
    Box::new(move |p| match weak.upgrade() {
        Some(w) => {
            set_all(&w, p);
            true
        }
        None => false,
    })
}

/// The main window: it joins the registry with the look the settings give. Run once, before the window shows.
pub fn start(app: &crate::AppWindow, look: &fb_theme::look::Look) {
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        let id = app.window() as *const slint::Window as usize;
        ws.list.push((id, applier(app.as_weak())));
    });
    apply_theme(&look.palette, look.dark, false);
}

#[cfg(test)]
mod tests {
    use fb_theme::look::Palette;

    /// `theme.slint`'s defaults are the dark palette: the same names and the same values, so a window nobody
    /// touched looks as before.
    #[test]
    fn theme_slint_defaults_are_the_dark_palette() {
        let src = include_str!("../ui/theme.slint");
        let mut seen = std::collections::HashMap::new();
        for line in src.lines() {
            let l = line.trim();
            let Some(rest) = l
                .strip_prefix("in property <color> ")
                .or_else(|| l.strip_prefix("out property <color> "))
            else {
                continue;
            };
            let (name, val) = rest.split_once(':').unwrap();
            let hex = val.trim().trim_end_matches(';').trim_start_matches('#');
            let mut v: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            if v.len() == 3 {
                v.push(0xff);
            }
            seen.insert(name.trim().to_string(), v);
        }
        let dark = Palette::dark().tokens();
        assert_eq!(
            seen.len(),
            dark.len(),
            "theme.slint and Palette differ in size"
        );
        for (name, c) in dark {
            assert_eq!(seen.get(&name), Some(&c.to_vec()), "token {name}");
        }
    }

    /// No window draws a literal colour any more: every colour is a `Theme` token. The exceptions are the agent
    /// glow's brand gradient (`left`/`right` and the stop rows, the same in every look, like the SVG rings) and
    /// the one-bit repaint trick in `app.slint`.
    #[test]
    fn slint_files_have_no_literal_colours() {
        let files = [
            ("app", include_str!("../ui/app.slint")),
            ("bar", include_str!("../ui/bar.slint")),
            ("card", include_str!("../ui/card.slint")),
            ("downloads", include_str!("../ui/downloads.slint")),
            (
                "downloads_popup",
                include_str!("../ui/downloads_popup.slint"),
            ),
            ("ext_dialog", include_str!("../ui/ext_dialog.slint")),
            ("extensions", include_str!("../ui/extensions.slint")),
            ("faces", include_str!("../ui/faces.slint")),
            ("find", include_str!("../ui/find.slint")),
            ("glyphs", include_str!("../ui/glyphs.slint")),
            ("library", include_str!("../ui/library.slint")),
            ("menus", include_str!("../ui/menus.slint")),
            ("omni", include_str!("../ui/omni.slint")),
            ("page", include_str!("../ui/page.slint")),
            ("quick", include_str!("../ui/quick.slint")),
            ("scrollbar", include_str!("../ui/scrollbar.slint")),
            ("settings", include_str!("../ui/settings.slint")),
            ("shield", include_str!("../ui/shield.slint")),
            ("sidebar", include_str!("../ui/sidebar.slint")),
            ("term", include_str!("../ui/term.slint")),
            ("tip", include_str!("../ui/tip.slint")),
        ];
        for (name, src) in files {
            for (n, line) in src.lines().enumerate() {
                let allowed = line.contains("{ from: ")
                    || line.contains("property <color> left:")
                    || line.contains("property <color> right:")
                    || line.contains("#00000000 : #00000001");
                let literal = line
                    .split("//")
                    .next()
                    .unwrap()
                    .split('#')
                    .skip(1)
                    .any(|t| t.chars().take_while(|c| c.is_ascii_hexdigit()).count() >= 6);
                assert!(!literal || allowed, "{name}.slint:{}: {line}", n + 1);
            }
        }
    }
}
