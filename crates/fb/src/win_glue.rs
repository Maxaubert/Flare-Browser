//! Several windows (step 4 of the tab drag plan): making them, closing one, tearing a tab off into a new one, and
//! keeping what the app shares in step. The first window is `run`'s; the others are held here. A closed window's
//! views are closed (or moved away) before it is hidden, and it is let go a little later, outside every callback.

use super::*;

/// The other windows' strong handles, and the ones closed and not yet let go.
type Held = RefCell<BTreeMap<u32, AppWindow>>;

thread_local! {
    static WINDOWS: Held = const { RefCell::new(BTreeMap::new()) };
}

/// How long a closed window is kept (a view asked for in it may still be on its way).
const LET_GO_AFTER: Duration = Duration::from_secs(10);
/// Closes asked for within this are one ask: all of them at once ("Close all windows") quits with all saved.
const CLOSE_GATHER: Duration = Duration::from_millis(150);
/// How often, and how many times, a new window is looked at for its native window.
const HWND_POLL: Duration = Duration::from_millis(10);
const HWND_TRIES: u32 = 1000;

/// What a window is made for, run once it is there.
pub(crate) type Then = Box<dyn FnOnce(&mut Ctl, WinId)>;

/// Every window's handle but the first is dropped here (the quit, after the controller).
pub(crate) fn let_go_all() {
    let all = WINDOWS.with(|w| std::mem::take(&mut *w.borrow_mut()));
    drop(all);
}

/// A window's place as the saved session keeps it, from its normal bounds.
pub(crate) fn place_of(st: &WindowState) -> WindowPlace {
    WindowPlace {
        width: st.width,
        height: st.height,
        x: st.x,
        y: st.y,
        maximised: st.maximised,
        scale_pct: (st.scale * 100.0).round() as u32,
    }
}

/// A saved place that is still on a monitor, checked as `window.json`'s is.
fn checked(place: &WindowPlace) -> WindowState {
    let st = WindowState {
        width: place.width,
        height: place.height,
        x: place.x,
        y: place.y,
        maximised: place.maximised,
        scale: f64::from(place.scale_pct) / 100.0,
    };
    let text = fb_win::window_state::window_json(&st);
    let areas = fb_win::monitors::work_areas_at(st.scale);
    fb_win::window_state::parse_window_state(&text, &areas)
}

/// What a drag of a window's only tab does to the window.
#[derive(Debug, PartialEq, Eq)]
enum LoneMove {
    Stay,
    Place,
    Remaximise,
}

/// `other_screen`: the pointer let go on another screen than the window's (that screen's corner).
fn lone_move(maximised: bool, other_screen: Option<(i32, i32)>) -> LoneMove {
    match (maximised, other_screen) {
        (false, _) => LoneMove::Place,
        (true, Some(_)) => LoneMove::Remaximise,
        (true, None) => LoneMove::Stay,
    }
}

/// The closes asked for take every window there is. A window that went since it was asked does not count.
fn closes_all(asked: &std::collections::BTreeSet<WinId>, open: &[WinId]) -> bool {
    open.iter().all(|w| asked.contains(w))
}

impl Ctl {
    /// Makes the window `id` (already the shell's) at `place`, on the loop's next turns; `then` runs once it has
    /// its native window and its glue, selected.
    pub(crate) fn open_window(&mut self, id: WinId, place: Option<WindowPlace>, then: Then) {
        self.opening += 1;
        slint::Timer::single_shot(Duration::ZERO, move || make_window(id, place, then));
    }

    /// The window `id` could not be made.
    fn open_failed(&mut self, id: WinId) {
        if !self.handing.is_empty() {
            log::warn!("no window for the addresses from another program: they are dropped");
            self.handing.clear();
        }
        self.shell.drop_empty_window(id);
        self.opening_done();
    }

    /// A window that was being made is there, or could not be made: the closes that waited for it are done.
    fn opening_done(&mut self) {
        self.opening = self.opening.saturating_sub(1);
        if std::mem::take(&mut self.close_waits) {
            slint::Timer::single_shot(Duration::ZERO, || with_app(Ctl::close_asked));
        }
    }

    /// The new window has its native window: its glue joins the others.
    fn window_ready(
        &mut self,
        id: WinId,
        app: &AppWindow,
        hwnd: isize,
        place: Option<WindowPlace>,
    ) {
        startup::set_window_mode(hwnd, &self.args);
        fb_win::window_icon::set(hwnd);
        if self.theme.custom.material == fb_theme::custom::Material::Mica {
            fb_win::dwm::set_mica(hwnd, true);
        }
        let ui = WinUi::new(
            app,
            hwnd,
            &self.profile,
            self.e2e,
            Arc::clone(&self.win.window_store),
        );
        self.parked.insert(id, ui);
        if !self.select(id) {
            self.parked.remove(&id);
            self.open_failed(id);
            return;
        }
        let private = self.shell.private_window(id);
        self.agents.show_in(app, id, private);
        self.chat_list_in(app, private);
        self.shell.set_window_handle(hwnd);
        self.shell.set_ui_scale(app.window().scale_factor());
        self.shell.place(page_rect(app));
        quick_key_glue::install(hwnd);
        if !fb_win::keys_home::install(hwnd) {
            log::warn!(
                "the keys will not go back to the page: the window's listener could not be set"
            );
        }
        if let Some(p) = place {
            self.shell.set_window_place(id, p);
        }
        self.opening_done();
    }

    /// Brings a window forward (a normal run only) and notes it as the one used last.
    pub(crate) fn front_window(&mut self, id: WinId) {
        if !self.select(id) {
            return;
        }
        self.shell.set_front(id);
        if self.real_focus {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
            };
            // SAFETY: plain calls on our own live window, from its own thread.
            unsafe {
                if IsIconic(self.win.hwnd as *mut _) != 0 {
                    ShowWindow(self.win.hwnd as *mut _, SW_RESTORE);
                }
                SetForegroundWindow(self.win.hwnd as *mut _);
            }
        }
    }

    /// The tab `tab` goes to a window of its own: from the menu, or dragged outside (`at`: where the pointer let go,
    /// screen pixels). The only tab of a window takes its window along instead.
    pub(crate) fn tear_off(&mut self, tab: &str, at: Option<(i32, i32)>) {
        let Some(from) = self.shell.window_of(tab) else {
            return;
        };
        if self.ending || self.crash_pending() || !self.select(from) {
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let scale = app.window().scale_factor();
        // The tab row ends up under the pointer, about where it was taken.
        let corner = at.map(|(x, y)| (x - (100.0 * scale) as i32, y - (20.0 * scale) as i32));
        // The tabs of every room: with others in the window the only one of this room goes alone.
        if self.shell.tabs().all_tabs().count() < 2 {
            if let (Some((x, y)), Some(at), false) = (corner, at, self.e2e) {
                let w = app.window();
                let other = fb_win::monitors::other_screen(self.win.hwnd, at);
                match lone_move(w.is_maximized(), other) {
                    LoneMove::Stay => {}
                    LoneMove::Place => w.set_position(slint::PhysicalPosition::new(x, y)),
                    // A maximised window goes to the other screen whole: down, over, and up again there.
                    LoneMove::Remaximise => {
                        let (left, top) = other.unwrap_or((x, y));
                        w.set_maximized(false);
                        w.set_position(slint::PhysicalPosition::new(left, top));
                        w.set_maximized(true);
                    }
                }
            }
            return;
        }
        // A private tab's own window is private too.
        let Some(id) = self.shell.new_window(self.shell.private()) else {
            log::warn!("no more windows");
            return;
        };
        let place = self.place_like(&app, corner);
        let tab = tab.to_string();
        self.open_window(id, Some(place), Box::new(move |c, id| c.take_tab(&tab, id)));
    }

    /// The selected window's normal size, for a new one at `corner` (None: where Windows puts it).
    fn place_like(&self, app: &AppWindow, corner: Option<(i32, i32)>) -> WindowPlace {
        let scale = app.window().scale_factor();
        let size = app.window().size();
        let (width, height) = self.win.normal.state(false).map_or(
            (
                (size.width as f32 / scale) as i32,
                (size.height as f32 / scale) as i32,
            ),
            |s| (s.width, s.height),
        );
        WindowPlace {
            width,
            height,
            x: corner.map(|c| c.0),
            y: corner.map(|c| c.1),
            maximised: false,
            scale_pct: (scale * 100.0).round() as u32,
        }
    }

    /// Ctrl+Shift+N: a private window with one blank tab, in front.
    pub(crate) fn open_private_window(&mut self) {
        if self.ending || self.crash_pending() {
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let Some(id) = self.shell.new_window(true) else {
            log::warn!("no more windows");
            self.shell.say(shell::Said::WindowLimit);
            self.sync();
            return;
        };
        let place = self.place_like(&app, None);
        self.open_window(
            id,
            Some(place),
            Box::new(|c, id| {
                c.front_window(id);
                let acts = c.shell.open_private_tab();
                c.apply(acts);
            }),
        );
    }

    /// Only private windows are open, and an address (or a second start) came from another program: a normal window,
    /// with the tabs of the one closed last, and the addresses that wait.
    pub(crate) fn open_normal_window(&mut self) {
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let Some(id) = self.shell.new_window(false) else {
            log::warn!("no more windows");
            return;
        };
        // The closed one's own place: this is that window again.
        let place = (self.shell.held_place()).unwrap_or_else(|| self.place_like(&app, None));
        self.open_window(
            id,
            Some(place),
            Box::new(move |c, id| {
                c.front_window(id);
                if let (Some(saved), Some(app)) = (c.shell.take_held(id), c.win.app.upgrade()) {
                    c.shell.restore_window(&saved, page_rect(&app));
                }
                c.open_handed();
                if c.shell.active().is_none() {
                    let acts = c.shell.new_blank_tab();
                    c.apply(acts);
                }
                c.sync();
            }),
        );
    }

    /// The new window `id` is there: the tab moves in, the window it leaves goes when that was its last.
    fn take_tab(&mut self, tab: &str, id: WinId) {
        let from = self.shell.window_of(tab);
        if from.is_none() || !self.shell.move_tab(tab, id) {
            log::warn!("the tab could not move to the new window");
            self.close_window_now(id);
            return;
        }
        self.front_window(id);
        self.sync();
        if let Some(from) = from
            && self.select(from)
        {
            self.shell.refill();
            if self.shell.active().is_none() {
                self.close_window_now(from);
            } else {
                self.sync();
            }
        }
        if self.select(id) {
            // The move gives no focus event: the page gets the keys by hand.
            if self.real_focus {
                self.shell.focus_page();
            }
            self.sync();
        }
    }

    /// A tab let go over the selected window comes into it; the window it leaves goes when that was its last.
    pub(crate) fn accept_tab(&mut self, tab: &str, landing: shell::Landing) {
        let id = self.win_id;
        let from = self.shell.window_of(tab);
        if self.ending || self.crash_pending() || from == Some(id) {
            return;
        }
        let acts = self.shell.land(tab, landing);
        self.front_window(id);
        self.apply(acts);
        if let Some(from) = from
            && self.select(from)
        {
            self.shell.refill();
            if self.shell.active().is_none() {
                self.close_window_now(from);
            } else {
                self.sync();
            }
        }
        if self.select(id) {
            // The move gives no focus event: the page gets the keys by hand.
            if self.real_focus {
                self.shell.focus_page();
            }
            self.sync();
        }
    }

    /// The window `id`'s close was asked for (its button, Alt+F4, its last tab).
    pub(crate) fn ask_close(&mut self, id: WinId) {
        if !self.ending && self.select(id) && self.shell.ask_private_close(&self.closing) {
            // It may be behind, or minimised (closed from the taskbar).
            self.front_window(id);
            // The card's words first: no caller of this syncs the window.
            self.sync();
            self.apply(vec![UiAct::FocusDialog]);
            return;
        }
        if self.parked.is_empty() && self.opening == 0 {
            self.shut_down_last();
            return;
        }
        if self.closing.is_empty() {
            slint::Timer::single_shot(CLOSE_GATHER, || with_app(Ctl::close_asked));
        }
        self.closing.insert(id);
    }

    fn close_asked(&mut self) {
        if self.ending {
            return;
        }
        let asked = std::mem::take(&mut self.closing);
        let mut open: Vec<WinId> = self.parked.keys().copied().collect();
        open.push(self.win_id);
        if closes_all(&asked, &open) {
            if self.opening > 0 {
                // One more is being made, and may have an address of another program: these close beside it.
                self.closing = asked;
                self.close_waits = true;
                return;
            }
            self.shut_down_last();
            return;
        }
        for id in asked {
            self.close_window_now(id);
        }
    }

    /// Closes the window `id` while others stay: its tabs join the closed list.
    pub(crate) fn close_window_now(&mut self, id: WinId) {
        if self.ending || self.parked.is_empty() || !self.select(id) {
            return;
        }
        // The restore card goes with its window: as "Start fresh".
        if id == MAIN_WINDOW && self.crash_pending() {
            self.crash_fresh();
        }
        self.hide_tip();
        self.end_cover("closed");
        self.end_tab_slide("closed");
        self.close_menus();
        let panel = self.win.term.panel.as_ref();
        let terms: Vec<u64> = panel
            .map(|p| p.tabs.iter().map(|t| t.id).collect())
            .unwrap_or_default();
        self.close_window_terminal();
        self.chat_leaves(id);
        self.chat_asks_again();
        fb_win::front_key::unregister(self.win.hwnd);
        // The views go (or are gone, moved away) before their window.
        if !self.shell.close_window(id) {
            return;
        }
        let next = self.shell.selected();
        let Some(ui) = self.parked.remove(&next) else {
            log::error!("a window without its glue: {next:?}");
            return;
        };
        let gone = std::mem::replace(&mut self.win, ui);
        self.win_id = next;
        let app = gone.app.upgrade();
        let closed_hwnd = gone.hwnd;
        // Its overlay windows are owned by it: they go first.
        set_window_owner(0);
        drop(gone);
        if let Some(app) = app {
            let _ = app.hide();
        }
        // Hiding a window leaves what it owns on the screen (a card, the search bar and its dim).
        fb_win::owned::hide_owned(closed_hwnd);
        // Its agents leave the others' lists, and what they asked goes from the others' cards.
        for t in terms {
            self.drop_blocking(t);
        }
        self.sync_agents(true);
        if id != MAIN_WINDOW {
            slint::Timer::single_shot(LET_GO_AFTER, move || {
                let held = WINDOWS.with(|w| w.borrow_mut().remove(&id.0));
                drop(held);
            });
        }
        self.sync();
    }

    /// The e2e's window, selected: the one it named last, else the oldest there is.
    pub(crate) fn select_e2e_window(&mut self) {
        if !self.select(self.e2e_window) {
            let oldest = self.parked.keys().copied().chain([self.win_id]).min();
            if let Some(id) = oldest
                && self.select(id)
                // One the shell knows is still being opened: it is selected as soon as it is there.
                && !self.shell.windows().contains(&self.e2e_window)
            {
                self.e2e_window = id;
            }
        }
    }

    /// Runs `f` on every window, each selected in turn, then goes back.
    pub(crate) fn each_window(&mut self, mut f: impl FnMut(&mut Ctl)) {
        let back = self.win_id;
        let mut ids: Vec<WinId> = self.parked.keys().copied().collect();
        ids.push(back);
        ids.sort();
        for id in ids {
            if self.select(id) {
                f(self);
            }
        }
        self.select(back);
    }

    /// The other windows show what changed, a moment later (the settings, the records, the downloads).
    pub(crate) fn sync_others_soon(&mut self) {
        if self.parked.is_empty() || self.syncing_all || !OTHERS_OWED.ask() {
            return;
        }
        slint::Timer::single_shot(SYNC_SOON, || {
            with_app(|c| {
                if !OTHERS_OWED.take() {
                    return;
                }
                c.syncing_all = true;
                c.each_window(Ctl::sync);
                c.syncing_all = false;
            });
        });
    }

    /// A setting was saved: the other windows take what each keeps its own copy of.
    pub(crate) fn prefs_changed(&mut self) {
        if self.parked.is_empty() || self.ending {
            return;
        }
        let file = self.profile.join(names::SETTINGS_FILE);
        let mica = self.theme.custom.material == fb_theme::custom::Material::Mica;
        let from = self.win_id;
        self.each_window(|c| {
            if mica != c.win.mica {
                c.win.mica = mica;
                fb_win::dwm::set_mica(c.win.hwnd, mica);
            }
            if c.win_id == from {
                return;
            }
            c.win.toolbar.pins = toolbar::read(&file);
            c.win.dock.list = foot_dock::read(&file);
            c.win.backdrop.prefs = backdrop_prefs::read(&file);
            c.win.newtab.prefs = newtab_prefs::read(&file);
            c.win.newtab.prefs_gen += 1;
            c.win.window_look.look = window_look::read(&file);
            c.win.window_look.hide_forward = window_look::read_hide_forward(&file);
            c.win.term.prefs = term_prefs::read_noting(&file).0;
        });
        self.sync_others_soon();
    }
}

/// Makes the Slint window of the shell's window `id` and waits for its native window.
fn make_window(id: WinId, place: Option<WindowPlace>, then: Then) {
    with_app(move |c| {
        // A browser window has no owner (it has its own taskbar button).
        set_window_owner(0);
        let app = match AppWindow::new() {
            Ok(a) => a,
            Err(e) => {
                log::warn!("a new window: {e}");
                c.open_failed(id);
                return;
            }
        };
        app.global::<Motion>()
            .set_reduce(!c.e2e && animations_off());
        app.global::<SettingsFind>()
            .on_hit(|text, query| settings_find::hit(&text, &query));
        look::start(&app, &c.theme.look());
        if let Some(src) = c.win.app.upgrade() {
            app.set_ext_store_on(src.get_ext_store_on());
            app.set_shield_credits(src.get_shield_credits());
            app.set_shield_notice(src.get_shield_notice());
            app.set_shield_about(src.get_shield_about());
        }
        let st = place.as_ref().map(checked);
        if let Some(st) = &st {
            let w = app.window();
            w.set_size(slint::LogicalSize::new(st.width as f32, st.height as f32));
            if !c.e2e
                && let (Some(x), Some(y)) = (st.x, st.y)
            {
                w.set_position(slint::PhysicalPosition::new(x, y));
            }
        }
        wire_winit_events(&app, st.clone().filter(|w| !w.maximised), c.e2e, id);
        if let Err(e) = app.show() {
            log::warn!("a new window could not show: {e}");
            c.open_failed(id);
            return;
        }
        if !c.e2e && st.is_some_and(|w| w.maximised) {
            app.window().set_maximized(true);
        }
        wire_window(&app, id);
        app.set_prompts_box(c.prompts.shown().into());
        let weak = app.as_weak();
        WINDOWS.with(|w| w.borrow_mut().insert(id.0, app));
        await_hwnd(weak, id, place, then, 0);
    });
}

fn await_hwnd(
    weak: slint::Weak<AppWindow>,
    id: WinId,
    place: Option<WindowPlace>,
    then: Then,
    tries: u32,
) {
    slint::Timer::single_shot(HWND_POLL, move || {
        let Some(app) = weak.upgrade() else { return };
        let hwnd = hwnd_of(&app);
        if hwnd.is_none() && tries < HWND_TRIES {
            await_hwnd(weak, id, place, then, tries + 1);
            return;
        }
        with_app(move |c| match hwnd {
            Some(hwnd) => {
                c.window_ready(id, &app, hwnd, place);
                if c.win_id == id {
                    then(c, id);
                    if c.select(id) {
                        c.sync();
                    }
                }
            }
            None => c.open_failed(id),
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maximised_window_moves_only_to_another_screen() {
        assert_eq!(lone_move(false, None), LoneMove::Place);
        assert_eq!(lone_move(false, Some((0, 0))), LoneMove::Place);
        assert_eq!(lone_move(true, None), LoneMove::Stay);
        assert_eq!(lone_move(true, Some((1920, 0))), LoneMove::Remaximise);
    }

    #[test]
    fn a_close_of_a_window_that_is_gone_does_not_quit_the_others() {
        let set = |ids: &[u32]| ids.iter().map(|&i| WinId(i)).collect();
        let open = [WinId(2)];
        assert!(!closes_all(&set(&[1]), &open), "window 1 went meanwhile");
        assert!(closes_all(&set(&[1, 2]), &open));
        assert!(!closes_all(&set(&[1]), &[WinId(1), WinId(2)]));
    }
}
