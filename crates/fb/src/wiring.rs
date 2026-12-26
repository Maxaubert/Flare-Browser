//! The window's placing and the callbacks the Slint window is wired with.

use super::*;

/// The saved window state, applied before the window shows: its size, and outside the e2e its place when
/// that is still on a monitor (`parse_window_state` drops a place no monitor shows). No file: the window's
/// own default size.
pub(crate) fn place_window(app: &AppWindow, profile: &Path, e2e: bool) -> Option<WindowState> {
    let file = profile.join(names::WINDOW_FILE);
    if !file.is_file() {
        if !e2e {
            centre_first_window(app);
        }
        return None;
    }
    let (st, _) = WindowStateStore::read_at(&file, monitors::work_areas_at);
    let w = app.window();
    w.set_size(slint::LogicalSize::new(st.width as f32, st.height as f32));
    if !e2e && let (Some(x), Some(y)) = (st.x, st.y) {
        w.set_position(slint::PhysicalPosition::new(x, y));
    }
    Some(st)
}

/// A first start has no `window.json`: the OS would cascade the default size from the screen's top left, which on a
/// short screen runs under the taskbar (the setup's Continue button was cut off). Fit the default size inside the
/// first monitor's work area and centre it.
fn centre_first_window(app: &AppWindow) {
    let Some(a) = monitors::work_areas().into_iter().next() else {
        return;
    };
    let w = app.window();
    // The window has no monitor yet (its scale reads 1.0), so ask Windows for the primary monitor's scale.
    // SAFETY: a plain query.
    let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() };
    let scale = if dpi >= 48 { dpi as f32 / 96.0 } else { 1.0 };
    let (dw, dh) = fb_win::window_state::DEFAULT_WINDOW;
    let lw = (dw as f32).min(a.width as f32 / scale * 0.92);
    let lh = (dh as f32).min(a.height as f32 / scale * 0.92);
    w.set_size(slint::LogicalSize::new(lw, lh));
    let pw = (lw * scale) as i32;
    let ph = (lh * scale) as i32;
    w.set_position(slint::PhysicalPosition::new(
        a.x + (a.width - pw) / 2,
        a.y + (a.height - ph) / 2,
    ));
}

/// How long after the window is made a scale change may still re-apply the saved bounds.
const REAPPLY_WINDOW: Duration = Duration::from_secs(3);

/// The saved bounds, re-applied ONCE on a scale change at startup (copied from Flare's `window.rs`): the
/// saved scale may differ from the monitor the window opens on. Later, a scale change means the person moved
/// the window to another monitor, and snapping it back to the saved spot would be wrong: so the chance ends
/// at the first key or click, or after [`REAPPLY_WINDOW`].
struct Reapply<T> {
    value: Option<T>,
    since: Instant,
}

impl<T> Reapply<T> {
    fn new(value: Option<T>, since: Instant) -> Self {
        Self { value, since }
    }

    fn user_acted(&mut self) {
        self.value = None;
    }

    fn take(&mut self, now: Instant) -> Option<T> {
        let v = self.value.take()?;
        (now.saturating_duration_since(self.since) <= REAPPLY_WINDOW).then_some(v)
    }
}

/// The window's one winit event hook. It sets the saved logical size (and outside the e2e the saved place) once
/// more when the window's scale changes at startup. `placed`: the saved state applied before the show, none when maximised or missing.
///
/// The same hook steps the sidebar's slide (PR 11) at each frame, as Flare's software path does: while it runs,
/// the next frame is asked for straight from the OS window, and each present paces it.
pub(crate) fn wire_winit_events(
    app: &AppWindow,
    placed: Option<WindowState>,
    e2e: bool,
    win: WinId,
) {
    use slint::winit_030::EventResult;
    use slint::winit_030::winit::event::WindowEvent;
    let mut reapply = Reapply::new(placed, Instant::now());
    let weak = app.as_weak();
    app.window().on_winit_window_event(move |w, ev| {
        // Told before Slint takes the keys from its focused item, so the address field's `blurred` finds it set.
        if let WindowEvent::Focused(has) = ev
            && let Some(app) = weak.upgrade()
        {
            app.set_keys_away(!*has);
        }
        match ev {
            WindowEvent::RedrawRequested => {
                still_cover::frame_began(win.0);
                let slid = step_slide(win, false);
                if step_tabs(win) || slid {
                    w.with_winit_window(|ww| ww.request_redraw());
                }
            }
            WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } => {
                reapply.user_acted();
                if let WindowEvent::MouseInput {
                    state: slint::winit_030::winit::event::ElementState::Pressed,
                    ..
                } = ev
                {
                    // A press on the window's own parts (sidebar, rows) closes the downloads list and an open menu;
                    // then it does what it does there (a right click on another item opens that item's menu).
                    with_win(win, Ctl::dl_popup_press_outside);
                    with_win(win, Ctl::close_menus);
                    if let WindowEvent::MouseInput {
                        button: slint::winit_030::winit::event::MouseButton::Left,
                        ..
                    } = ev
                    {
                        with_win(win, Ctl::pane_press);
                    }
                }
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                // An owned pop-up does not move with its owner: the still's cover (PR 15) and the tooltip's window
                // (PR 23) would stay behind.
                with_win(win, |c| {
                    if c.win.cover.is_some() {
                        c.end_cover("moved");
                        c.write_state();
                    }
                    c.end_tab_slide("moved");
                    // A menu does not move with its owner.
                    c.close_menus();
                    if c.win.tip_window.is_some() {
                        c.hide_tip();
                    }
                    // The corner card and the quick bar follow the page area.
                    c.place_card();
                    c.place_quick_window();
                });
            }
            WindowEvent::Focused(true) => {
                with_win(win, move |c| {
                    c.shell.set_front(win);
                    c.default_browser_focus();
                });
            }
            WindowEvent::Focused(false) | WindowEvent::Occluded(true) => {
                // The window went behind another or out of sight: its tooltip's window must not stay on top.
                with_win(win, |c| {
                    if c.win.tip_window.is_some() {
                        c.hide_tip();
                    }
                });
            }
            WindowEvent::ThemeChanged(theme) => {
                // Windows' app mode changed: a window set to System follows it.
                let dark = *theme == slint::winit_030::winit::window::Theme::Dark;
                with_win(win, move |c| c.system_theme_changed(dark));
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                with_win(win, |c| {
                    if c.win.tip_window.is_some() {
                        c.hide_tip();
                    }
                    // The quick bar's window (hidden or open) goes with the page area to its monitor.
                    c.place_quick_window();
                });
                // The icon sizes follow the monitor's DPI.
                if let Some(hwnd) = term_glue::hwnd_of_window(w) {
                    fb_win::window_icon::set(hwnd);
                }
                if let Some(st) = reapply.take(Instant::now())
                    && !w.is_maximized()
                    && !w.is_fullscreen()
                {
                    w.set_size(slint::LogicalSize::new(st.width as f32, st.height as f32));
                    if !e2e && let (Some(x), Some(y)) = (st.x, st.y) {
                        w.set_position(slint::PhysicalPosition::new(x, y));
                    }
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// The window's own buttons and its close.
pub(crate) fn wire_window(app: &AppWindow, win: WinId) {
    app.on_page_moved({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let r = page_rect(&app);
                let scale = app.window().scale_factor();
                with_win(win, move |c| {
                    c.shell.set_ui_scale(scale);
                    c.shell.place(r);
                    // The still's cover (PR 15) covers the old page area.
                    c.end_cover("moved");
                    c.write_state();
                });
            }
        }
    });
    app.on_minimize_clicked({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                app.window().set_minimized(true);
            }
        }
    });
    app.on_maximize_clicked({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let w = app.window();
                w.set_maximized(!w.is_maximized());
            }
        }
    });
    wire_tabs(app, win);
    wire_records(app, win);
    wire_find_downloads(app, win);
    wire_shield(app, win);
    wire_extensions(app, win);
    toolbar_glue::wire_toolbar(app, win);
    foot_dock_glue::wire_dock(app, win);
    rooms_glue::wire_rooms(app, win);
    agents_glue::wire_agents(app, win);
    wire_settings(app, win);
    term_glue::wire_term(app, win);
    app.on_close_clicked(move || {
        with_app(move |c| c.ask_close(win));
        if CTL.with(|c| c.borrow().is_none()) {
            quit::ask();
        }
    });
    app.window().on_close_requested(move || {
        // Beside other windows (one being made too) it stays up until its views are gone: hiding it would destroy the window they sit in.
        let others = win_now(win, |c| !c.parked.is_empty() || c.opening > 0) == Some(true);
        with_app(move |c| c.ask_close(win));
        if CTL.with(|c| c.borrow().is_none()) {
            quit::ask();
        }
        // It asks first about the downloads that end with it.
        let asks = win_now(win, |c| c.shell.close_asked()) == Some(true);
        if others || asks {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
}

/// The sidebar, the address row, the menu, the tooltips and the keys.
fn wire_tabs(app: &AppWindow, win: WinId) {
    app.on_tab_pressed(move |i, x, y| with_win(win, move |c| c.tab_press(row_index(i), x, y)));
    app.on_tab_moved(move |x, y| with_win(win, move |c| c.tab_drag(x, y)));
    app.on_tab_released(move || with_win(win, Ctl::tab_release));
    app.on_tab_cancelled(move || with_win(win, Ctl::tab_cancel));
    app.on_gap_pressed(move |i, x, y| with_win(win, move |c| c.gap_pressed(row_index(i), x, y)));
    app.on_gap_moved(move |x, y| with_win(win, move |c| c.gap_moved(x, y)));
    app.on_gap_released(move || with_win(win, Ctl::gap_released));
    app.on_gap_cancelled(move || with_win(win, Ctl::gap_cancelled));
    app.on_gap_doubled(move |i| with_win(win, move |c| c.gap_doubled(row_index(i))));
    app.on_tab_close(move |i| {
        with_win(win, move |c| {
            c.hide_tip();
            let acts = c.shell.close_index(row_index(i));
            c.apply(acts);
        })
    });
    app.on_tab_menu(move |i, x, y| with_win(win, move |c| c.open_menu(row_index(i), x, y)));
    app.on_new_tab(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.new_blank_tab();
            c.apply(acts);
        })
    });
    app.on_toggle_sidebar(move || {
        with_win(win, |c| {
            c.hide_tip();
            c.shell.toggle_sidebar();
            c.sync();
        })
    });
    let go = |nav: Nav| move || with_win(win, move |c| c.nav_button(nav));
    app.on_glance_dismiss(move || with_win(win, Ctl::glance_dismiss));
    app.on_glance_arrived(move || with_win(win, Ctl::glance_arrived));
    app.on_glance_left(move || with_win(win, Ctl::glance_left));
    app.on_glance_keep(move |split| with_win(win, move |c| c.glance_keep(split)));
    app.on_back(go(Nav::Back));
    app.on_forward(go(Nav::Forward));
    app.on_reload(go(Nav::Reload));
    app.on_stop(go(Nav::Stop));
    app.on_submit(move |text| {
        let text = text.to_string();
        with_win(win, move |c| c.submit(&text))
    });
    app.on_address_escape(move || {
        with_win(win, |c| {
            c.shell.address_reset();
            c.apply(vec![UiAct::FocusPage]);
        })
    });
    app.on_menu_picked(move |i| {
        with_win(win, move |c| {
            if let Some(item) = MenuItem::of_index(i) {
                let acts = c.shell.menu_pick(item);
                c.apply(acts);
            }
        })
    });
    app.on_menu_dismissed(move || {
        with_win(win, |c| {
            c.shell.close_menu();
            c.sync();
        })
    });
    app.on_tip(move |text, x, y, w, h| {
        let text = text.to_string();
        with_win(win, move |c| c.tip(text, (x, y, w, h)))
    });
    // The window's own keys: a chord is taken at once (the answer cannot wait) and acted on in turn.
    app.on_key({
        let weak = app.as_weak();
        move |text, ctrl, shift, alt, repeat| {
            // The settings page waits for the terminal's new key (PR 28) or the quick message key's: every key is its,
            // none acts.
            if weak.upgrade().is_some_and(|a| a.get_key_recording()) {
                let text = text.to_string();
                with_win(win, move |c| c.term_key_recorded(&text, ctrl, shift, alt));
                return true;
            }
            if weak.upgrade().is_some_and(|a| a.get_quick_key_recording()) {
                let text = text.to_string();
                with_win(win, move |c| c.quick_key_recorded(&text, ctrl, shift, alt));
                return true;
            }
            let Some(vk) = slint_vk(&text, ctrl) else {
                return false;
            };
            // Escape while a tab or a gap is held: the drag is cancelled.
            if vk == keymap::vk::ESCAPE && weak.upgrade().is_some_and(|a| a.get_drag_held()) {
                with_win(win, Ctl::drag_escape);
                return true;
            }
            // Escape while a toolbar popup is open (the keys stayed in the window after the button's click).
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && weak.upgrade().is_some_and(|a| a.get_ext_popup_open())
            {
                with_win(win, |c| {
                    let acts = c.shell.escape_popup();
                    c.apply(acts);
                });
                return true;
            }
            // Escape while the tab menu or a tool menu is open: it closes, as a press outside it does.
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && let Some(a) = weak.upgrade()
            {
                use slint::Model;
                if a.get_menu_open() {
                    a.invoke_menu_dismissed();
                    return true;
                }
                if a.get_site_menu_items().row_count() > 0 {
                    a.invoke_site_menu_dismissed();
                    return true;
                }
                if a.get_tool_menu_items().row_count() > 0 {
                    a.invoke_tool_menu_dismissed();
                    return true;
                }
                if a.get_bookmark_menu_items().row_count() > 0 {
                    a.invoke_bookmark_menu_dismissed();
                    return true;
                }
            }
            // Escape with the link popup up and the keys in the window: it closes.
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && let Some(a) = weak.upgrade()
                && a.get_glance_open()
                && !a.get_address_focused()
            {
                a.invoke_glance_dismiss();
                return true;
            }
            // Escape while an element of the page is picked: back to the quick message bar.
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && weak.upgrade().is_some_and(|a| a.get_picking())
            {
                with_win(win, Ctl::quick_pick_back);
                return true;
            }
            // The pick by the keys, unless a field or the terminal has them.
            if matches!(
                vk,
                keymap::vk::LEFT
                    | keymap::vk::RIGHT
                    | keymap::vk::UP
                    | keymap::vk::DOWN
                    | keymap::vk::PRIOR
                    | keymap::vk::NEXT
                    | keymap::vk::RETURN
            ) && !(ctrl || shift || alt)
                && weak.upgrade().is_some_and(|a| {
                    a.get_picking()
                        && !a.get_address_focused()
                        && !a.get_find_focused()
                        && !a.get_term_focused()
                })
            {
                with_win(win, move |c| c.quick_pick_key(vk, repeat));
                return true;
            }
            let key = Key::new(vk, ctrl, shift, alt);
            if !Shell::takes_key(&key) {
                return false;
            }
            // While the terminal holds the keys only Ctrl+`, Ctrl+, , F11 (the way out of full screen), Ctrl+Shift+A and the rooms' keys
            // are the app's:
            // Ctrl+L, Ctrl+R, Ctrl+W and the rest are the shell's (the panel's own key handler gets them).
            if weak.upgrade().is_some_and(|a| a.get_term_focused())
                && !matches!(
                    keymap::chord_of(&key),
                    Some(
                        keymap::Chord::Terminal
                            | keymap::Chord::Settings
                            | keymap::Chord::FullScreen
                            | keymap::Chord::AgentJump
                            | keymap::Chord::NextRoom
                            | keymap::Chord::PrevRoom
                    )
                )
            {
                return false;
            }
            with_win(win, move |c| c.slint_key(vk, (ctrl, shift, alt), repeat));
            true
        }
    });
}

/// A key the quick bar's field did not take, from its own window: true when it is one of the app's chords, which then
/// acts as from the main window's widgets (its own key closes the bar; Ctrl+L, Ctrl+T and the rest close it and act).
pub(crate) fn window_chord(
    text: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
    repeat: bool,
    win: WinId,
) -> bool {
    let Some(vk) = slint_vk(text, ctrl) else {
        return false;
    };
    let key = Key::new(vk, ctrl, shift, alt);
    if !Shell::takes_key(&key) {
        return false;
    }
    with_win(win, move |c| c.slint_key(vk, (ctrl, shift, alt), repeat));
    true
}

/// The star, the suggestions, the history page and the bookmarks.
fn wire_records(app: &AppWindow, win: WinId) {
    app.on_typed(move |text| {
        let text = text.to_string();
        with_win(win, move |c| {
            c.shell.address_typed(&text);
            c.sync();
        })
    });
    app.on_suggest_move(move |d| {
        with_win(win, move |c| {
            c.shell.suggest_move(d);
            c.sync();
        })
    });
    app.on_suggest_picked(move |i| {
        with_win(win, move |c| {
            let acts = c.shell.pick_suggestion(row_index(i));
            c.apply(acts);
        })
    });
    // The field lets the keys go (its own blur then closes the list) and the page takes them.
    app.on_suggest_dismissed(move || {
        with_win(win, |c| {
            c.shell.end_suggest();
            c.apply(vec![UiAct::FocusPage]);
        })
    });
    // The centered bar (PR 13).
    app.on_omni_submit(move |text| {
        let text = text.to_string();
        with_win(win, move |c| c.omni_submit(&text))
    });
    let close = move || {
        with_win(win, |c| {
            let acts = c.shell.close_omni(c.omni_fade());
            c.omni_closed(acts);
        })
    };
    app.on_omni_escape(close);
    app.on_omni_dismissed(close);
    app.on_omni_blurred(move || with_win(win, Ctl::omni_blurred));
    app.on_omni_picked(move |i| {
        with_win(win, move |c| {
            let i = row_index(i);
            let acts = c.shell.pick_omni(i, c.omni_fade());
            c.omni_closed(acts);
        })
    });
    // The pill was clicked (it took the keys inside the window): the window takes them from the page's child window,
    // as Ctrl+L does, so typing and Escape reach the pill.
    app.on_address_gained(move || {
        with_win(win, |c| {
            if c.real_focus {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(c.win.hwnd as *mut _);
                }
            }
        })
    });
    app.on_address_blurred(move || {
        with_win(win, |c| {
            if let Some(app) = c.win.app.upgrade() {
                address_left(&app);
            }
            c.shell.end_suggest();
            c.sync();
        })
    });
    app.on_star_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            c.shell.toggle_star();
            c.sync();
        })
    });
    app.on_history_search(move |text| {
        let text = text.to_string();
        with_win(win, move |c| {
            c.shell.history_search(&text);
            c.sync();
        })
    });
    app.on_history_delete(move |i| {
        with_win(win, move |c| {
            c.hide_tip();
            c.shell.history_delete(row_index(i));
            c.sync();
        })
    });
    app.on_history_open_row(move |i| {
        with_win(win, move |c| {
            let acts = c.shell.history_open_row(row_index(i));
            c.apply(acts);
        })
    });
    app.on_history_clear(move || {
        with_win(win, |c| {
            c.shell.history_clear();
            c.sync();
        })
    });
    app.on_history_last_hour(move || {
        with_win(win, |c| {
            c.shell.history_delete_last(60);
            c.sync();
        })
    });
    app.on_history_last_day(move || {
        with_win(win, |c| {
            c.shell.history_delete_last(24 * 60);
            c.sync();
        })
    });
    app.on_history_close(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.close_history();
            c.apply(acts);
        })
    });
    app.on_bookmarks_close(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.close_bookmarks();
            c.apply(acts);
        })
    });
    app.on_bookmark_clicked(move |i| {
        with_win(win, move |c| {
            c.hide_tip();
            let acts = c.shell.bookmark_click(row_index(i));
            c.apply(acts);
        })
    });
    app.on_bookmark_menu(move |i, x, y| {
        with_win(win, move |c| {
            c.hide_tip();
            c.win.bookmark_menu_at = (x, y);
            c.shell.open_bookmark_menu(row_index(i));
            c.sync();
        })
    });
    app.on_bookmark_folder(move || {
        with_win(win, |c| {
            c.hide_tip();
            c.shell.add_bookmark_folder();
            c.sync();
        })
    });
    app.on_bookmark_menu_picked(move |i| {
        with_win(win, move |c| {
            let acts = c.shell.bookmark_menu_pick(row_index(i));
            c.apply(acts);
        })
    });
    app.on_bookmark_menu_dismissed(move || {
        with_win(win, |c| {
            c.shell.close_bookmark_menu();
            c.sync();
        })
    });
}

/// The find bar's and the downloads list's callbacks. A list button names its row by the row's id (a new download
/// moves every row down, so a place could name another row by the time the click is handled).
fn wire_find_downloads(app: &AppWindow, win: WinId) {
    app.on_find_edited(move |text| {
        let text = text.to_string();
        with_win(win, move |c| {
            c.shell.find_typed(&text);
            c.sync();
        });
    });
    app.on_find_next(move || {
        with_win(win, |c| {
            c.shell.find_step(true);
            c.sync();
        })
    });
    app.on_find_previous(move || {
        with_win(win, |c| {
            c.shell.find_step(false);
            c.sync();
        })
    });
    app.on_find_close(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.close_find();
            c.apply(acts);
        })
    });
    // The button opens the popup (Ctrl+J and the popup's foot row open the full list as a tab).
    app.on_downloads_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            c.dl_popup_click();
            c.sync();
        })
    });
    app.on_downloads_close(move || {
        with_win(win, |c| {
            let acts = c.shell.close_downloads();
            c.apply(acts);
        })
    });
    let control = |control: DownloadControl| {
        move |id: slint::SharedString| {
            with_win(win, move |c| {
                if let Some(id) = row_id(&id) {
                    c.shell.download_control(id, control);
                }
                c.sync();
            })
        }
    };
    app.on_download_pause(control(DownloadControl::Pause));
    app.on_download_resume(control(DownloadControl::Resume));
    app.on_download_cancel(control(DownloadControl::Cancel));
    app.on_download_open(move |id| {
        with_win(win, move |c| {
            let acts = row_id(&id).map_or(Vec::new(), |id| c.shell.download_open(id));
            c.apply(acts);
        })
    });
    app.on_download_show(move |id| {
        with_win(win, move |c| {
            let acts = row_id(&id).map_or(Vec::new(), |id| c.shell.download_show(id));
            c.apply(acts);
        })
    });
    app.on_download_remove(move |id| {
        with_win(win, move |c| {
            if let Some(id) = row_id(&id) {
                c.shell.download_remove(id);
            }
            c.sync();
        })
    });
}

/// The shield button's and page's callbacks.
fn wire_shield(app: &AppWindow, win: WinId) {
    app.on_shield_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.toggle_shield();
            c.apply(acts);
        })
    });
    app.on_shield_close(move || {
        with_win(win, |c| {
            let acts = c.shell.close_shield();
            c.apply(acts);
        })
    });
    app.on_shield_site_toggled(move || {
        with_win(win, |c| {
            let acts = c.shell.shield_switch(false);
            c.apply(acts);
        })
    });
    app.on_shield_all_toggled(move || {
        with_win(win, |c| {
            let acts = c.shell.shield_switch(true);
            c.apply(acts);
        })
    });
    app.global::<ClearData>().on_act(move |op, i| {
        with_win(win, move |c| {
            if c.shell.clear_act(&op, row_index(i)) {
                c.forget_pictures();
            }
            c.sync();
        })
    });
    app.global::<ClearData>().on_open(move || {
        with_win(win, |c| {
            let acts = c.shell.open_clear();
            c.apply(acts);
        })
    });
    app.on_shield_refresh(move || {
        with_win(win, |c| {
            c.shell.shield_refresh();
            c.sync();
        })
    });
    app.on_shield_open_slint(move || {
        with_win(win, |c| {
            let acts = c.shell.open_slint_site();
            c.apply(acts);
        })
    });
}

/// The settings page's callbacks (PR 24).
fn wire_settings(app: &AppWindow, win: WinId) {
    app.on_settings_close(move || {
        with_win(win, |c| {
            let acts = c.shell.close_settings();
            c.apply(acts);
        })
    });
    app.on_helper_actions_toggled(move || with_win(win, |c| c.toggle_helper_actions()));
    app.on_helper_glow_toggled(move || with_win(win, |c| c.toggle_helper_glow()));
    app.on_sun_theme_toggled(move || with_win(win, |c| c.toggle_sun_theme()));
    app.on_hide_forward_toggled(move || with_win(win, |c| c.toggle_hide_forward()));
    app.on_tab_slide_toggled(move || with_win(win, |c| c.toggle_tab_effect()));
    app.on_tab_colours_toggled(move || with_win(win, |c| c.toggle_tab_colours()));
    app.on_tab_colours_strength_picked(move |i| {
        with_win(win, move |c| c.pick_tab_colour_strength(i))
    });
    app.on_sun_place_picked(move |i| with_win(win, move |c| c.set_sun_place(i)));
    // The title bar's cog (PR 28): the settings tab opens on the section it had, or comes to the front (2026-12-12).
    app.on_foot_history(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.toggle_history();
            c.apply(acts);
        })
    });
    app.on_foot_bookmarks(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.toggle_bookmarks();
            c.apply(acts);
        })
    });
    app.on_media(move |i| with_win(win, move |c| c.media_action(i)));
    app.on_foot_downloads(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.toggle_downloads();
            c.apply(acts);
        })
    });
    // The permission drawer's answers and the chip's Stop (16A); the focus stays where it was.
    app.on_perm_choose(move |i| {
        with_win(win, move |c| {
            c.shell.permission_choose(i);
            c.sync();
        })
    });
    app.on_zoom_reset(move || {
        with_win(win, |c| {
            c.shell.zoom_reset();
            c.sync();
        })
    });
    app.global::<SettingsSections>().on_zoom_picked(move |i| {
        with_win(win, move |c| {
            if let Some(&percent) = site_zoom::CHOICES.get(row_index(i)) {
                c.shell.set_default_zoom(percent);
                c.sync();
            }
        })
    });
    app.on_perm_icon(move |i, x, y, w, h| {
        with_win(win, move |c| {
            c.hide_tip();
            // Under the icon, its right end at the icon's (the menu is 208 px wide).
            c.win.site_menu_at = ((x + w - 208.0).max(4.0), y + h + 4.0);
            c.shell.open_site_menu(row_index(i));
            c.sync();
        });
    });
    app.on_site_card(move |x, y, h| {
        with_win(win, move |c| {
            c.hide_tip();
            c.win.site_menu_at = (x, y + h + 4.0);
            c.shell.open_site_card();
            c.sync();
        });
    });
    app.on_site_menu_picked(move |i| {
        with_win(win, move |c| {
            c.shell.site_menu_pick(row_index(i));
            c.sync();
        });
    });
    app.on_site_menu_dismissed(move || {
        with_win(win, |c| {
            c.shell.close_site_menu();
            c.sync();
        });
    });
    app.on_settings_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.toggle_settings();
            c.apply(acts);
        })
    });
    // The settings page's sections (PR 28): General and Terminal are the settings page's own; Extensions and Ad
    // blocking are the pages that had their own buttons, shown in the same frame.
    app.on_settings_section(move |i| with_win(win, move |c| c.settings_section(i)));
    app.on_key_record(move |on| with_win(win, move |c| c.term_key_record(on)));
    app.on_key_reset(move || with_win(win, |c| c.term_key_reset()));
    app.on_quick_key_record(move |on| with_win(win, move |c| c.quick_key_record(on)));
    app.on_quick_key_reset(move || with_win(win, |c| c.quick_key_reset()));
    app.on_term_focus_changed(move || with_win(win, |c| c.quick_key_term_focus()));
    app.on_start_picked(move |i| with_win(win, move |c| c.set_term_start(i)));
    app.on_appearance_picked(move |i| with_win(win, move |c| c.set_appearance(i)));
    app.on_setup_finish(move || with_win(win, |c| c.setup_end()));
    app.on_setup_skip(move || with_win(win, |c| c.setup_end()));
    app.on_run_setup(move || with_win(win, |c| c.run_setup()));
    {
        // The pickers under the theme (look plan H2).
        let g = app.global::<Appear>();
        g.on_accent_picked(move |i| with_win(win, move |c| c.set_accent_swatch(i)));
        g.on_accent_reset(move || with_win(win, |c| c.set_accent(None)));
        g.on_accent_hex_edited(move |t| {
            let t = t.to_string();
            with_win(win, move |c| c.accent_text_edited(&t));
        });
        g.on_tint_picked(move |i| with_win(win, move |c| c.set_tint(i)));
        g.on_tint_strength_edited(move |v| with_win(win, move |c| c.set_tint_strength(v)));
        g.on_material_picked(move |i| with_win(win, move |c| c.set_material(i)));
    }
    app.global::<Appear>()
        .on_dock_style_picked(move |i| with_win(win, move |c| c.set_dock_style(i)));
    app.on_window_look_picked(move |i| with_win(win, move |c| c.set_window_look(i)));
    app.on_search_backdrop_picked(move |i| with_win(win, move |c| c.set_backdrop(false, i)));
    app.on_quick_backdrop_picked(move |i| with_win(win, move |c| c.set_backdrop(true, i)));
    app.on_newtab_background_picked(move |i| with_win(win, move |c| c.set_newtab_background(i)));
    app.on_newtab_choose(move || with_win(win, |c| c.newtab_choose()));
    app.on_newtab_count_picked(move |i| with_win(win, move |c| c.set_newtab_count(i)));
    app.global::<DefaultBrowser>()
        .on_stay_toggled(move || with_win(win, |c| c.toggle_stay_ready()));
    app.global::<DefaultBrowser>()
        .on_quit(move || with_win(win, |c| c.quit_for_real()));
    app.global::<DefaultBrowser>()
        .on_open(move || with_win(win, |c| c.open_default_settings()));
    app.global::<DefaultBrowser>()
        .on_open_profile(move || with_win(win, |c| c.open_profile_folder()));
    app.on_start_mode_picked(move |i| with_win(win, move |c| c.set_start_mode(i)));
    app.on_start_icon_picked(move |i| with_win(win, move |c| c.set_start_icon(i)));
    app.on_start_links_toggled(move || with_win(win, |c| c.toggle_start_links()));
    app.on_start_address_edited(move |_| with_win(win, |c| c.set_start_address()));
    app.on_newtab_unhide(move || with_win(win, |c| c.newtab_unhide()));
    app.on_newtab_customize(move || with_win(win, |c| c.ntp_settings_customize()));
    app.on_newtab_reset(move || with_win(win, |c| c.ntp_settings_reset()));
    app.on_newtab_forget_prices(move || with_win(win, |c| c.ntp_settings_forget_prices()));
    app.on_newtab_hide_shop(move || with_win(win, |c| c.ntp_settings_hide_shop()));
    app.on_newtab_hide_tile(move |u, k| {
        let url = u.to_string();
        with_win(win, move |c| c.newtab_hide_tile(&url, k));
    });
    app.on_newtab_reorder_tile(move |a, b| with_win(win, move |c| c.newtab_reorder_tile(a, b)));
    app.on_newtab_add_tile(move |a| {
        let text = a.to_string();
        with_win(win, move |c| c.newtab_add_tile(&text));
    });
    app.on_newtab_open_tile(move |u| {
        let url = u.to_string();
        with_win(win, move |c| c.newtab_open_tile(&url));
    });
    app.on_command_edited(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.set_term_custom(&t))
    });
    app.on_command_done(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.term_custom_done(&t))
    });
    // The quick message bar's custom agent (`quick_picker.rs`).
    app.on_custom_edited(move |f, t| {
        let (f, t) = (f.to_string(), t.to_string());
        with_win(win, move |c| c.set_custom_field(&f, &t))
    });
    app.on_custom_how_picked(move |i| with_win(win, move |c| c.set_custom_how(i)));
    // Its saved prompts, and an element picked on the page (`quick_prompts.rs`, `quick_attach.rs`).
    app.on_prompts_edited(move |t| {
        let t = t.to_string();
        with_win(win, move |c| c.prompts_edited(&t))
    });
    app.on_pick_moved(move |x, y, click| with_win(win, move |c| c.quick_pick_at(x, y, click)));
    app.on_pick_left(move || with_win(win, Ctl::quick_pick_left));
    app.on_pick_scrolled(move |dx, dy| with_win(win, move |c| c.quick_pick_wheel(dx, dy)));
}

/// The extensions button's, page's and buttons' callbacks.
fn wire_extensions(app: &AppWindow, win: WinId) {
    app.on_extensions_clicked(move || {
        with_win(win, |c| {
            c.hide_tip();
            let acts = c.shell.toggle_extensions();
            c.apply(acts);
        })
    });
    app.on_extensions_close(move || {
        with_win(win, |c| {
            let acts = c.shell.close_extensions();
            c.apply(acts);
        })
    });
    app.on_ext_install(move |text| {
        with_win(win, move |c| {
            let acts = c.shell.ext_install(&text);
            c.apply(acts);
        })
    });
    app.on_ext_get(move || {
        with_win(win, |c| {
            let acts = c.shell.ext_get();
            c.apply(acts);
        })
    });
    app.on_ext_dialog_answer(move |yes| {
        with_win(win, move |c| {
            c.hide_tip();
            let acts = c.shell.ext_dialog(yes);
            c.apply(acts);
        })
    });
    app.on_ext_bubble_dismissed(move || {
        with_win(win, |c| {
            c.shell.dismiss_bubble();
            c.sync();
        })
    });
    app.on_ext_toggle(move |i| {
        with_win(win, move |c| {
            c.shell.ext_toggle(row_index(i));
            c.sync();
        })
    });
    app.on_ext_pin(move |i| {
        with_win(win, move |c| {
            c.shell.ext_pin(row_index(i));
            c.sync();
        })
    });
    app.on_ext_remove(move |i| {
        with_win(win, move |c| {
            c.shell.ext_remove(row_index(i));
            c.sync();
        })
    });
    app.on_ext_options(move |i| {
        with_win(win, move |c| {
            let acts = c.shell.ext_options(row_index(i));
            c.apply(acts);
        })
    });
    app.on_ext_action(move |i, x, y, w, h| {
        with_win(win, move |c| c.ext_action(row_index(i), x, y, w, h))
    });
}

/// A downloads row's id as the list hands it back (its text: a Slint int is too small for it).
pub(crate) fn row_id(text: &str) -> Option<i64> {
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_bounds_are_reapplied_only_at_startup() {
        let t0 = Instant::now();
        let mut r = Reapply::new(Some(5), t0);
        // A user action ends the startup window: a later monitor move must not snap back.
        r.user_acted();
        assert_eq!(r.take(t0), None);
        let mut r = Reapply::new(Some(5), t0);
        assert_eq!(r.take(t0 + REAPPLY_WINDOW + Duration::from_millis(1)), None);
        let mut r = Reapply::new(Some(5), t0);
        assert_eq!(r.take(t0 + Duration::from_millis(100)), Some(5));
        assert_eq!(r.take(t0 + Duration::from_millis(200)), None);
    }
}
