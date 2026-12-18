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
pub(crate) fn wire_winit_events(app: &AppWindow, placed: Option<WindowState>, e2e: bool) {
    use slint::winit_030::EventResult;
    use slint::winit_030::winit::event::WindowEvent;
    let mut reapply = Reapply::new(placed, Instant::now());
    app.window().on_winit_window_event(move |w, ev| {
        match ev {
            WindowEvent::RedrawRequested => {
                still_cover::frame_began();
                let slid = step_slide(false);
                if step_tabs() || slid {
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
                    with_ctl(Ctl::dl_popup_press_outside);
                    with_ctl(Ctl::close_menus);
                    if let WindowEvent::MouseInput {
                        button: slint::winit_030::winit::event::MouseButton::Left,
                        ..
                    } = ev
                    {
                        with_ctl(Ctl::pane_press);
                    }
                }
            }
            WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                // An owned pop-up does not move with its owner: the still's cover (PR 15) and the tooltip's window
                // (PR 23) would stay behind.
                with_ctl(|c| {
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
            WindowEvent::Focused(false) | WindowEvent::Occluded(true) => {
                // The window went behind another or out of sight: its tooltip's window must not stay on top.
                with_ctl(|c| {
                    if c.win.tip_window.is_some() {
                        c.hide_tip();
                    }
                });
            }
            WindowEvent::ThemeChanged(theme) => {
                // Windows' app mode changed: a window set to System follows it.
                let dark = *theme == slint::winit_030::winit::window::Theme::Dark;
                with_ctl(move |c| c.system_theme_changed(dark));
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                with_ctl(|c| {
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
pub(crate) fn wire_window(app: &AppWindow) {
    app.on_page_moved({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                let r = page_rect(&app);
                let scale = app.window().scale_factor();
                with_ctl(move |c| {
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
    wire_tabs(app);
    wire_records(app);
    wire_find_downloads(app);
    wire_shield(app);
    wire_extensions(app);
    toolbar_glue::wire_toolbar(app);
    foot_dock_glue::wire_dock(app);
    wire_settings(app);
    term_glue::wire_term(app);
    app.on_close_clicked(|| {
        with_ctl(Ctl::shut_down);
        if CTL.with(|c| c.borrow().is_none()) {
            quit::ask();
        }
    });
    app.window().on_close_requested(|| {
        with_ctl(Ctl::shut_down);
        if CTL.with(|c| c.borrow().is_none()) {
            quit::ask();
        }
        slint::CloseRequestResponse::HideWindow
    });
}

/// The sidebar, the address row, the menu, the tooltips and the keys.
fn wire_tabs(app: &AppWindow) {
    app.on_tab_pressed(|i, x, y| with_ctl(move |c| c.tab_press(row_index(i), x, y)));
    app.on_tab_moved(|x, y| with_ctl(move |c| c.tab_drag(x, y)));
    app.on_tab_released(|| with_ctl(Ctl::tab_release));
    app.on_tab_cancelled(|| with_ctl(Ctl::tab_cancel));
    app.on_gap_pressed(|i, x, y| with_ctl(move |c| c.gap_pressed(row_index(i), x, y)));
    app.on_gap_moved(|x, y| with_ctl(move |c| c.gap_moved(x, y)));
    app.on_gap_released(|| with_ctl(Ctl::gap_released));
    app.on_gap_cancelled(|| with_ctl(Ctl::gap_cancelled));
    app.on_gap_doubled(|i| with_ctl(move |c| c.gap_doubled(row_index(i))));
    app.on_tab_close(|i| {
        with_ctl(move |c| {
            c.hide_tip();
            let acts = c.shell.close_index(row_index(i));
            c.apply(acts);
        })
    });
    app.on_tab_menu(|i, x, y| with_ctl(move |c| c.open_menu(row_index(i), x, y)));
    app.on_new_tab(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.new_blank_tab();
            c.apply(acts);
        })
    });
    app.on_toggle_sidebar(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.shell.toggle_sidebar();
            c.sync();
        })
    });
    let go = |nav: Nav| move || with_ctl(move |c| c.nav_button(nav));
    app.on_back(go(Nav::Back));
    app.on_forward(go(Nav::Forward));
    app.on_reload(go(Nav::Reload));
    app.on_stop(go(Nav::Stop));
    app.on_submit(|text| {
        let text = text.to_string();
        with_ctl(move |c| c.submit(&text))
    });
    app.on_address_escape(|| {
        with_ctl(|c| {
            c.shell.address_reset();
            c.apply(vec![UiAct::FocusPage]);
        })
    });
    app.on_menu_picked(|i| {
        with_ctl(move |c| {
            if let Some(item) = MenuItem::of_index(i) {
                let acts = c.shell.menu_pick(item);
                c.apply(acts);
            }
        })
    });
    app.on_menu_dismissed(|| {
        with_ctl(|c| {
            c.shell.close_menu();
            c.sync();
        })
    });
    app.on_tip(|text, x, y, w, h| {
        let text = text.to_string();
        with_ctl(move |c| c.tip(text, (x, y, w, h)))
    });
    // The window's own keys: a chord is taken at once (the answer cannot wait) and acted on in turn.
    app.on_key({
        let weak = app.as_weak();
        move |text, ctrl, shift, alt, repeat| {
            // The settings page waits for the terminal's new key (PR 28) or the quick message key's: every key is its,
            // none acts.
            if weak.upgrade().is_some_and(|a| a.get_key_recording()) {
                let text = text.to_string();
                with_ctl(move |c| c.term_key_recorded(&text, ctrl, shift, alt));
                return true;
            }
            if weak.upgrade().is_some_and(|a| a.get_quick_key_recording()) {
                let text = text.to_string();
                with_ctl(move |c| c.quick_key_recorded(&text, ctrl, shift, alt));
                return true;
            }
            let Some(vk) = slint_vk(&text, ctrl) else {
                return false;
            };
            // Escape while a tab or a gap is held: the drag is cancelled.
            if vk == keymap::vk::ESCAPE && weak.upgrade().is_some_and(|a| a.get_drag_held()) {
                with_ctl(Ctl::drag_escape);
                return true;
            }
            // Escape while a toolbar popup is open (the keys stayed in the window after the button's click).
            if vk == keymap::vk::ESCAPE
                && !(ctrl || shift || alt)
                && weak.upgrade().is_some_and(|a| a.get_ext_popup_open())
            {
                with_ctl(|c| {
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
                if a.get_tool_menu_items().row_count() > 0 {
                    a.invoke_tool_menu_dismissed();
                    return true;
                }
                if a.get_bookmark_menu_items().row_count() > 0 {
                    a.invoke_bookmark_menu_dismissed();
                    return true;
                }
            }
            let key = Key::new(vk, ctrl, shift, alt);
            if !Shell::takes_key(&key) {
                return false;
            }
            // While the terminal holds the keys only Ctrl+` and Ctrl+, are the app's: Ctrl+L, Ctrl+R, Ctrl+W and the rest
            // are the shell's (the panel's own key handler gets them).
            if weak.upgrade().is_some_and(|a| a.get_term_focused())
                && !matches!(
                    keymap::chord_of(&key),
                    Some(keymap::Chord::Terminal | keymap::Chord::Settings)
                )
            {
                return false;
            }
            with_ctl(move |c| c.slint_key(vk, (ctrl, shift, alt), repeat));
            true
        }
    });
}

/// A key the quick bar's field did not take, from its own window: true when it is one of the app's chords, which then
/// acts as from the main window's widgets (its own key closes the bar; Ctrl+L, Ctrl+T and the rest close it and act).
pub(crate) fn window_chord(text: &str, ctrl: bool, shift: bool, alt: bool, repeat: bool) -> bool {
    let Some(vk) = slint_vk(text, ctrl) else {
        return false;
    };
    let key = Key::new(vk, ctrl, shift, alt);
    if !Shell::takes_key(&key) {
        return false;
    }
    with_ctl(move |c| c.slint_key(vk, (ctrl, shift, alt), repeat));
    true
}

/// The star, the suggestions, the history page and the bookmarks.
fn wire_records(app: &AppWindow) {
    app.on_typed(|text| {
        let text = text.to_string();
        with_ctl(move |c| {
            c.shell.address_typed(&text);
            c.sync();
        })
    });
    app.on_suggest_move(|d| {
        with_ctl(move |c| {
            c.shell.suggest_move(d);
            c.sync();
        })
    });
    app.on_suggest_picked(|i| {
        with_ctl(move |c| {
            let acts = c.shell.pick_suggestion(row_index(i));
            c.apply(acts);
        })
    });
    // The field lets the keys go (its own blur then closes the list) and the page takes them.
    app.on_suggest_dismissed(|| {
        with_ctl(|c| {
            c.shell.end_suggest();
            c.apply(vec![UiAct::FocusPage]);
        })
    });
    // The centered bar (PR 13).
    app.on_omni_submit(|text| {
        let text = text.to_string();
        with_ctl(move |c| c.omni_submit(&text))
    });
    let close = || {
        with_ctl(|c| {
            let acts = c.shell.close_omni(c.omni_fade());
            c.omni_closed(acts);
        })
    };
    app.on_omni_escape(close);
    app.on_omni_dismissed(close);
    app.on_omni_blurred(|| with_ctl(Ctl::omni_blurred));
    app.on_omni_picked(|i| {
        with_ctl(move |c| {
            let i = row_index(i);
            let acts = c.shell.pick_omni(i, c.omni_fade());
            c.omni_closed(acts);
        })
    });
    // The pill was clicked (it took the keys inside the window): the window takes them from the page's child window,
    // as Ctrl+L does, so typing and Escape reach the pill.
    app.on_address_gained(|| {
        with_ctl(|c| {
            if c.real_focus {
                // SAFETY: SetFocus on our own live window, from its own thread.
                unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(c.win.hwnd as *mut _);
                }
            }
        })
    });
    app.on_address_blurred(|| {
        with_ctl(|c| {
            c.shell.end_suggest();
            c.sync();
        })
    });
    app.on_star_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.shell.toggle_star();
            c.sync();
        })
    });
    app.on_history_search(|text| {
        let text = text.to_string();
        with_ctl(move |c| {
            c.shell.history_search(&text);
            c.sync();
        })
    });
    app.on_history_delete(|i| {
        with_ctl(move |c| {
            c.hide_tip();
            c.shell.history_delete(row_index(i));
            c.sync();
        })
    });
    app.on_history_open_row(|i| {
        with_ctl(move |c| {
            let acts = c.shell.history_open_row(row_index(i));
            c.apply(acts);
        })
    });
    app.on_history_clear(|| {
        with_ctl(|c| {
            c.shell.history_clear();
            c.sync();
        })
    });
    app.on_history_last_hour(|| {
        with_ctl(|c| {
            c.shell.history_delete_last(60);
            c.sync();
        })
    });
    app.on_history_last_day(|| {
        with_ctl(|c| {
            c.shell.history_delete_last(24 * 60);
            c.sync();
        })
    });
    app.on_history_close(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.close_history();
            c.apply(acts);
        })
    });
    app.on_bookmarks_close(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.close_bookmarks();
            c.apply(acts);
        })
    });
    app.on_bookmark_clicked(|i| {
        with_ctl(move |c| {
            c.hide_tip();
            let acts = c.shell.bookmark_click(row_index(i));
            c.apply(acts);
        })
    });
    app.on_bookmark_menu(|i, x, y| {
        with_ctl(move |c| {
            c.hide_tip();
            c.win.bookmark_menu_at = (x, y);
            c.shell.open_bookmark_menu(row_index(i));
            c.sync();
        })
    });
    app.on_bookmark_folder(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.shell.add_bookmark_folder();
            c.sync();
        })
    });
    app.on_bookmark_menu_picked(|i| {
        with_ctl(move |c| {
            let acts = c.shell.bookmark_menu_pick(row_index(i));
            c.apply(acts);
        })
    });
    app.on_bookmark_menu_dismissed(|| {
        with_ctl(|c| {
            c.shell.close_bookmark_menu();
            c.sync();
        })
    });
}

/// The find bar's and the downloads list's callbacks. A list button names its row by the row's id (a new download
/// moves every row down, so a place could name another row by the time the click is handled).
fn wire_find_downloads(app: &AppWindow) {
    app.on_find_edited(|text| {
        let text = text.to_string();
        with_ctl(move |c| {
            c.shell.find_typed(&text);
            c.sync();
        });
    });
    app.on_find_next(|| {
        with_ctl(|c| {
            c.shell.find_step(true);
            c.sync();
        })
    });
    app.on_find_previous(|| {
        with_ctl(|c| {
            c.shell.find_step(false);
            c.sync();
        })
    });
    app.on_find_close(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.close_find();
            c.apply(acts);
        })
    });
    // The button opens the popup (Ctrl+J and the popup's foot row open the full list as a tab).
    app.on_downloads_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            c.dl_popup_click();
            c.sync();
        })
    });
    app.on_downloads_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_downloads();
            c.apply(acts);
        })
    });
    let control = |control: DownloadControl| {
        move |id: slint::SharedString| {
            with_ctl(move |c| {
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
    app.on_download_open(|id| {
        with_ctl(move |c| {
            let acts = row_id(&id).map_or(Vec::new(), |id| c.shell.download_open(id));
            c.apply(acts);
        })
    });
    app.on_download_show(|id| {
        with_ctl(move |c| {
            let acts = row_id(&id).map_or(Vec::new(), |id| c.shell.download_show(id));
            c.apply(acts);
        })
    });
    app.on_download_remove(|id| {
        with_ctl(move |c| {
            if let Some(id) = row_id(&id) {
                c.shell.download_remove(id);
            }
            c.sync();
        })
    });
}

/// The shield button's and page's callbacks.
fn wire_shield(app: &AppWindow) {
    app.on_shield_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_shield();
            c.apply(acts);
        })
    });
    app.on_shield_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_shield();
            c.apply(acts);
        })
    });
    app.on_shield_site_toggled(|| {
        with_ctl(|c| {
            let acts = c.shell.shield_switch(false);
            c.apply(acts);
        })
    });
    app.on_shield_all_toggled(|| {
        with_ctl(|c| {
            let acts = c.shell.shield_switch(true);
            c.apply(acts);
        })
    });
    app.on_shield_refresh(|| {
        with_ctl(|c| {
            c.shell.shield_refresh();
            c.sync();
        })
    });
    app.on_shield_open_slint(|| {
        with_ctl(|c| {
            let acts = c.shell.open_slint_site();
            c.apply(acts);
        })
    });
}

/// The settings page's callbacks (PR 24).
fn wire_settings(app: &AppWindow) {
    app.on_settings_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_settings();
            c.apply(acts);
        })
    });
    app.on_helper_actions_toggled(|| with_ctl(|c| c.toggle_helper_actions()));
    app.on_helper_glow_toggled(|| with_ctl(|c| c.toggle_helper_glow()));
    app.on_sun_theme_toggled(|| with_ctl(|c| c.toggle_sun_theme()));
    app.on_hide_forward_toggled(|| with_ctl(|c| c.toggle_hide_forward()));
    app.on_tab_slide_toggled(|| with_ctl(|c| c.toggle_tab_effect()));
    app.on_tab_colours_toggled(|| with_ctl(|c| c.toggle_tab_colours()));
    app.on_tab_colours_strength_picked(|i| with_ctl(move |c| c.pick_tab_colour_strength(i)));
    app.on_sun_place_picked(|i| with_ctl(move |c| c.set_sun_place(i)));
    // The title bar's cog (PR 28): the settings tab opens on the section it had, or comes to the front (2026-12-12).
    app.on_foot_history(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_history();
            c.apply(acts);
        })
    });
    app.on_foot_bookmarks(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_bookmarks();
            c.apply(acts);
        })
    });
    app.on_foot_downloads(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_downloads();
            c.apply(acts);
        })
    });
    // The permission drawer's answers and the chip's Stop (16A); the focus stays where it was.
    app.on_perm_choose(|i| {
        with_ctl(move |c| {
            c.shell.permission_choose(i);
            c.sync();
        })
    });
    app.on_perm_stop_clicked(|| {
        with_ctl(|c| {
            c.shell.permission_stop();
            c.sync();
        })
    });
    app.on_settings_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_settings();
            c.apply(acts);
        })
    });
    // The settings page's sections (PR 28): General and Terminal are the settings page's own; Extensions and Ad
    // blocking are the pages that had their own buttons, shown in the same frame.
    app.on_settings_section(|i| with_ctl(move |c| c.settings_section(i)));
    app.on_key_record(|on| with_ctl(move |c| c.term_key_record(on)));
    app.on_key_reset(|| with_ctl(|c| c.term_key_reset()));
    app.on_quick_key_record(|on| with_ctl(move |c| c.quick_key_record(on)));
    app.on_quick_key_reset(|| with_ctl(|c| c.quick_key_reset()));
    app.on_term_focus_changed(|| with_ctl(|c| c.quick_key_term_focus()));
    app.on_start_picked(|i| with_ctl(move |c| c.set_term_start(i)));
    app.on_appearance_picked(|i| with_ctl(move |c| c.set_appearance(i)));
    app.on_setup_finish(|| with_ctl(|c| c.setup_end()));
    app.on_setup_skip(|| with_ctl(|c| c.setup_end()));
    app.on_run_setup(|| with_ctl(|c| c.run_setup()));
    {
        // The pickers under the theme (look plan H2).
        let g = app.global::<Appear>();
        g.on_accent_picked(|i| with_ctl(move |c| c.set_accent_swatch(i)));
        g.on_accent_reset(|| with_ctl(|c| c.set_accent(None)));
        g.on_accent_hex_edited(|t| {
            let t = t.to_string();
            with_ctl(move |c| c.accent_text_edited(&t));
        });
        g.on_tint_picked(|i| with_ctl(move |c| c.set_tint(i)));
        g.on_tint_strength_edited(|v| with_ctl(move |c| c.set_tint_strength(v)));
        g.on_material_picked(|i| with_ctl(move |c| c.set_material(i)));
    }
    app.global::<Appear>()
        .on_dock_style_picked(|i| with_ctl(move |c| c.set_dock_style(i)));
    app.on_window_look_picked(|i| with_ctl(move |c| c.set_window_look(i)));
    app.on_search_backdrop_picked(|i| with_ctl(move |c| c.set_backdrop(false, i)));
    app.on_quick_backdrop_picked(|i| with_ctl(move |c| c.set_backdrop(true, i)));
    app.on_newtab_background_picked(|i| with_ctl(move |c| c.set_newtab_background(i)));
    app.on_newtab_choose(|| with_ctl(|c| c.newtab_choose()));
    app.on_newtab_motion_picked(|i| with_ctl(move |c| c.set_newtab_motion(i)));
    app.on_newtab_count_picked(|i| with_ctl(move |c| c.set_newtab_count(i)));
    app.on_newtab_unhide(|| with_ctl(|c| c.newtab_unhide()));
    app.on_newtab_customize(|| with_ctl(|c| c.ntp_settings_customize()));
    app.on_newtab_reset(|| with_ctl(|c| c.ntp_settings_reset()));
    app.on_newtab_forget_prices(|| with_ctl(|c| c.ntp_settings_forget_prices()));
    app.on_newtab_hide_shop(|| with_ctl(|c| c.ntp_settings_hide_shop()));
    app.on_newtab_hide_tile(|u, k| {
        let url = u.to_string();
        with_ctl(move |c| c.newtab_hide_tile(&url, k));
    });
    app.on_newtab_reorder_tile(|a, b| with_ctl(move |c| c.newtab_reorder_tile(a, b)));
    app.on_newtab_add_tile(|a| {
        let text = a.to_string();
        with_ctl(move |c| c.newtab_add_tile(&text));
    });
    app.on_newtab_open_tile(|u| {
        let url = u.to_string();
        with_ctl(move |c| c.newtab_open_tile(&url));
    });
    app.on_command_edited(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.set_term_custom(&t))
    });
    app.on_command_done(|t| {
        let t = t.to_string();
        with_ctl(move |c| c.term_custom_done(&t))
    });
    // The quick message bar's custom agent (`quick_picker.rs`).
    app.on_custom_edited(|f, t| {
        let (f, t) = (f.to_string(), t.to_string());
        with_ctl(move |c| c.set_custom_field(&f, &t))
    });
    app.on_custom_how_picked(|i| with_ctl(move |c| c.set_custom_how(i)));
}

/// The extensions button's, page's and buttons' callbacks.
fn wire_extensions(app: &AppWindow) {
    app.on_extensions_clicked(|| {
        with_ctl(|c| {
            c.hide_tip();
            let acts = c.shell.toggle_extensions();
            c.apply(acts);
        })
    });
    app.on_extensions_close(|| {
        with_ctl(|c| {
            let acts = c.shell.close_extensions();
            c.apply(acts);
        })
    });
    app.on_ext_install(|text| {
        with_ctl(move |c| {
            let acts = c.shell.ext_install(&text);
            c.apply(acts);
        })
    });
    app.on_ext_get(|| {
        with_ctl(|c| {
            let acts = c.shell.ext_get();
            c.apply(acts);
        })
    });
    app.on_ext_dialog_answer(|yes| {
        with_ctl(move |c| {
            c.hide_tip();
            let acts = c.shell.ext_dialog(yes);
            c.apply(acts);
        })
    });
    app.on_ext_bubble_dismissed(|| {
        with_ctl(|c| {
            c.shell.dismiss_bubble();
            c.sync();
        })
    });
    app.on_ext_toggle(|i| {
        with_ctl(move |c| {
            c.shell.ext_toggle(row_index(i));
            c.sync();
        })
    });
    app.on_ext_pin(|i| {
        with_ctl(move |c| {
            c.shell.ext_pin(row_index(i));
            c.sync();
        })
    });
    app.on_ext_remove(|i| {
        with_ctl(move |c| {
            c.shell.ext_remove(row_index(i));
            c.sync();
        })
    });
    app.on_ext_options(|i| {
        with_ctl(move |c| {
            let acts = c.shell.ext_options(row_index(i));
            c.apply(acts);
        })
    });
    app.on_ext_action(|i, x, y, w, h| with_ctl(move |c| c.ext_action(row_index(i), x, y, w, h)));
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
