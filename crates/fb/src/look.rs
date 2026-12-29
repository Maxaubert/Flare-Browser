//! The one place that sets the `Theme` global (look plan P1). Every window has globals of its own, so the main
//! window and each popup window get their colours from the same `Palette` through `apply_theme`.

use std::cell::RefCell;
use std::time::Duration;

use fb_theme::custom::{contrast, luminance};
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
    let rgb = |c: slint::Color| [c.red(), c.green(), c.blue()];
    let light = luminance(rgb(colour(p.side))) > 0.2;
    t.set_light(light);
    if t.get_private() {
        // The violet takes contrast from the quiet text and the glyphs on the frame.
        let grounds = [p.side, p.title].map(|c| rgb(t.invoke_frame(colour(c))));
        let text = rgb(colour(p.text));
        let ink = |c| readable(rgb(colour(c)), text, &grounds);
        let set = |[r, g, b]: [u8; 3]| slint::Color::from_rgb_u8(r, g, b);
        t.set_dim(set(ink(p.dim)));
        t.set_icon(set(ink(p.icon)));
    }
}

/// `c`, or the first step from it towards `text` that reads on every one of `grounds` (4.5:1, for small text).
fn readable(c: [u8; 3], text: [u8; 3], grounds: &[[u8; 3]]) -> [u8; 3] {
    let step = |i: u16| {
        let one = |k: usize| ((u16::from(c[k]) * (20 - i) + u16::from(text[k]) * i) / 20) as u8;
        [one(0), one(1), one(2)]
    };
    let reads = |c: &[u8; 3]| grounds.iter().all(|g| contrast(*c, *g) >= 4.5);
    (0..=20).map(step).find(reads).unwrap_or(text)
}

/// The window is a private one (`on`) from now on, or a normal one: its frame and the inks on it.
pub(crate) fn set_private(app: &crate::AppWindow, on: bool) {
    app.set_private_window(on);
    let t = app.global::<Theme>();
    if t.get_private() != on {
        t.set_private(on);
        set_all(app, &WINDOWS.with(|ws| ws.borrow().shown.clone()));
    }
}

/// Applies a palette to one window; the flag is true for the palette a change ends on, false for a step of a fade.
type Apply = Box<dyn Fn(&Palette, bool) -> bool>;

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

/// The cross-fade is three palettes, not one per frame: every palette repaints the whole window (every colour
/// changes), so a step per 16 ms frame cost up to nine full repaints (H2 measured it in `theme_perf.rs`).
pub const STEPS: u32 = 3;

thread_local! {
    /// How many palettes were given to the windows (a fade step counts one): the cost test counts them.
    static PUSHES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static FADE_TIMER: slint::Timer = slint::Timer::default();
}

/// The number of palettes given to the windows so far (for the cost test).
#[cfg(test)]
pub(crate) fn pushes() -> u32 {
    PUSHES.with(std::cell::Cell::get)
}

/// Gives every window `p` (a window that went is dropped), and records it as what they show.
fn push(p: &Palette, last: bool) {
    PUSHES.with(|n| n.set(n.get() + 1));
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        ws.shown = p.clone();
        ws.list.retain(|(_, f)| f(p, last));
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
        push(p, true);
        return;
    }
    // Ease out, like the lexicon's curve (.2, 0, 0, 1), sampled at STEPS places.
    let at = |k: u32| 1.0 - (1.0 - k as f32 / STEPS as f32).powi(3);
    let (to, step) = (p.clone(), std::cell::Cell::new(1u32));
    let first = from.mix(p, at(1));
    FADE_TIMER.with(|timer| {
        timer.start(slint::TimerMode::Repeated, FADE / STEPS, move || {
            let k = step.get() + 1;
            step.set(k);
            if k >= STEPS {
                FADE_TIMER.with(slint::Timer::stop);
                push(&to, true);
            } else {
                push(&from.mix(&to, at(k)), false);
            }
        });
    });
    // The first step now, so the change shows in the frame it was asked in.
    push(&first, false);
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
    Box::new(move |p, last| match weak.upgrade() {
        Some(w) => {
            // A window nobody sees takes the palette a change ends on, not its steps (no repaint to pay for).
            if last || w.window().is_visible() {
                set_all(&w, p);
            }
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
            ("tile_icons", include_str!("../ui/tile_icons.slint")),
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
