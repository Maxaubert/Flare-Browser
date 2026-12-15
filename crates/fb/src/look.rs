//! The one place that sets the `Theme` global (look plan P1). Every window has globals of its own, so the main
//! window and each popup window get their colours from the same `Palette` through `apply_theme`.

use std::cell::RefCell;

use fb_theme::look::Palette;
use slint::{ComponentHandle, Global};

use crate::{Motion, Theme};

fn colour([r, g, b, a]: [u8; 4]) -> slint::Color {
    slint::Color::from_argb_u8(a, r, g, b)
}

/// Sets every token of `p` on one window's `Theme`.
fn set_all<C: ComponentHandle>(w: &C, p: &Palette)
where
    for<'a> Theme<'a>: Global<'a, C>,
{
    let t = w.global::<Theme>();
    macro_rules! set {
        ($($name:ident: $setter:ident = $dark:expr,)*) => {
            $(t.$setter(colour(p.$name));)*
        };
    }
    fb_theme::palette_tokens!(set);
}

type Apply = Box<dyn Fn(&Palette) -> bool>;

struct Windows {
    palette: Palette,
    /// One entry per live window: its identity and a function that applies a palette to it.
    list: Vec<(usize, Apply)>,
}

thread_local! {
    static WINDOWS: RefCell<Windows> = RefCell::new(Windows { palette: Palette::dark(), list: Vec::new() });
}

/// Sets the palette on every window that took part so far, and on each one that joins later. This is the only
/// way a palette reaches a window.
pub fn apply_theme(p: &Palette) {
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        ws.palette = p.clone();
        ws.list.retain(|(_, f)| f(p));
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
        ws.list.push((
            id,
            Box::new(move |p| match weak.upgrade() {
                Some(w) => {
                    set_all(&w, p);
                    true
                }
                None => false,
            }),
        ));
    });
}

/// The main window: its first palette. Run once, before the window shows.
pub fn start(app: &crate::AppWindow) {
    WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        let id = app.window() as *const slint::Window as usize;
        let weak = app.as_weak();
        ws.list.push((
            id,
            Box::new(move |p| match weak.upgrade() {
                Some(w) => {
                    set_all(&w, p);
                    true
                }
                None => false,
            }),
        ));
    });
    apply_theme(&Palette::dark());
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
