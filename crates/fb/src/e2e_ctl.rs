//! The e2e driver: its commands and the state file, out of the controller in `main.rs`.

use super::*;

/// The e2e's view of where the window's parts sit (logical pixels, window coordinates), for the small-window layout
/// check (audit 2026-12-06, findings 20, 31, 32, 40, 41, 42 and 47 to 50).
fn layout_json(f: &LayoutFacts) -> serde_json::Value {
    let mut v = serde_json::json!({
        "side_right": f.side_right,
        "tab_list_h": f.tab_list_h,
        "tab_list_y": f.tab_list_y,
        "tab_rows_y": f.tab_rows_y,
        "new_tab_y": f.new_tab_y,
        "agents_y": f.agents_y,
        "agents_h": f.agents_h,
        "chats_y": f.chats_y,
        "chats_h": f.chats_h,
        "now_y": f.now_y,
        "now_h": f.now_h,
        "agents_scroll": f.agents_scroll,
        "foot_y": f.foot_y,
        "room_y": f.room_y,
        "room_h": f.room_h,
        "field_x": f.field_x,
        "field_w": f.field_w,
        "bar_folded": f.bar_folded,
        "tools_x": f.tools_x,
        "tools_in_side": f.tools_in_side,
        "tools_right": f.tools_right,
        "buttons_x": f.buttons_x,
        "pinned_shown": f.pinned_shown,
        "pinned": f.pinned,
        "find_next_right": f.find_next_right,
        "find_close_left": f.find_close_left,
        "page": [f.page_x, f.page_y, f.page_w, f.page_h],
        "head_close_right": f.head_close_right,
        "history_actions_right": f.history_actions_right,
        "history_list_h": f.history_list_h,
        "history_head_scrolls": f.history_head_scrolls,
        "omni_bottom": f.omni_bottom,
        "omni_scrolls": f.omni_scrolls,
        "card_y": f.card_y,
        "card_h": f.card_h,
        "card_scrolls": f.card_scrolls,
        "term_chips_right": f.term_chips_right,
        "term_close_x": f.term_close_x,
        "term_folded": f.term_folded,
    });
    // In two parts: one `json!` this long passes the macro's recursion limit.
    let more = serde_json::json!({
        "bar_reload": f.bar_reload,
        "find_close_right": f.find_close_right,
        "find_bar_right": f.find_bar_right,
        "history_scrolled": f.history_scrolled,
        "history_head_top": f.history_head_top,
        "history_gap": [f.history_gap_x, f.history_gap_y],
        "omni_view_top": f.omni_view_top,
        "omni_view_h": f.omni_view_h,
        "omni_scrolled": f.omni_scrolled,
        "dl_acts_right": f.dl_acts_right,
        "ext_info_right": f.ext_info_right,
        "ext_switch_right": f.ext_switch_right,
        "term": [f.term_x, f.term_y, f.term_w, f.term_h],
        "dock_chip": [f.dock_chip_x, f.dock_chip_y, f.dock_chip_w, f.dock_chip_h],
        "term_menu": [f.menu_x, f.menu_y, f.menu_w, f.menu_h],
        "term_menu_across": f.menu_across,
        "term_menu_item": [f.menu_item_w, f.menu_item_h],
        "badge": [f.badge_x, f.badge_y, f.badge_w, f.badge_h],
        "bookmark_menu": [f.bmenu_y, f.bmenu_h, f.bmenu_rows_h, f.bmenu_view_h],
        "suggest": [f.suggest_x, f.suggest_w],
    });
    if let (Some(a), Some(b)) = (v.as_object_mut(), more.as_object()) {
        a.extend(b.clone());
    }
    v
}

/// The e2e's view of the resize band (audit 2026-12-06, 4): its width, and whether a child window (the page's view)
/// covers the band's outer and inner pixel at the right edge, the bottom edge and the bottom-right corner. Windows asks
/// the window under the pointer, so a covered band does not resize. `page_center` says a child is found where the view
/// is, so a clear band is not a probe that finds nothing.
fn edges_facts(hwnd: isize, page: &fb_web::url::PhysRect, w: u32, h: u32) -> serde_json::Value {
    let (w, h) = (i32::try_from(w).unwrap_or(0), i32::try_from(h).unwrap_or(0));
    let band = resize_edges::window_band(hwnd).map_or(0, |b| b.x);
    let at = |x: i32, y: i32| resize_edges::child_at(hwnd, x, y);
    let covered: Vec<bool> = [
        (w - 1, h / 2),
        (w - band, h / 2),
        (w / 2, h - 1),
        (w / 2, h - band),
        (w - 1, h - 1),
    ]
    .into_iter()
    .map(|(x, y)| at(x, y))
    .collect();
    // The left and top edges too (review of PR 19, 9): the sidebar and the toolbar sit there today, but a view placed
    // at the window's edge would cover them the same way.
    let left_top: Vec<bool> = [
        (0, h / 2),
        ((band - 1).max(0), h / 2),
        (w / 2, 0),
        (w / 2, (band - 1).max(0)),
        (0, 0),
    ]
    .into_iter()
    .map(|(x, y)| at(x, y))
    .collect();
    serde_json::json!({
        "band": band,
        "covered": covered,
        "covered_left_top": left_top,
        "page_center": at(page.x + page.w / 2, page.y + page.h / 2),
    })
}

/// One key pressed and let go, through the window (e2e).
fn key_event(app: &AppWindow, text: slint::SharedString) {
    key_event_in(app.window(), text);
}

/// A key press and release through `w` (e2e).
fn key_event_in(w: &slint::Window, text: slint::SharedString) {
    use slint::platform::WindowEvent;
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

/// A key with its modifiers through `w` (e2e, PR 28): Ctrl, Shift and Alt go down as keys of their own (Slint keeps
/// the modifiers from them), then the key, then all come up in turn.
fn chord_in(w: &slint::Window, (ctrl, shift, alt, name): &(bool, bool, bool, String)) {
    use slint::platform::{Key, WindowEvent};
    let mods: Vec<slint::SharedString> = [
        (*ctrl, Key::Control),
        (*shift, Key::Shift),
        (*alt, Key::Alt),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, k)| slint::SharedString::from(k))
    .collect();
    let text: slint::SharedString = match name.as_str() {
        "esc" => Key::Escape.into(),
        "space" => " ".into(),
        "enter" => Key::Return.into(),
        "pgdn" => Key::PageDown.into(),
        "pgup" => Key::PageUp.into(),
        n if n.len() > 1 && n.starts_with('f') => {
            let keys = [
                Key::F1,
                Key::F2,
                Key::F3,
                Key::F4,
                Key::F5,
                Key::F6,
                Key::F7,
                Key::F8,
                Key::F9,
                Key::F10,
                Key::F11,
                Key::F12,
            ];
            let i = n[1..].parse::<usize>().unwrap_or(1).clamp(1, 12) - 1;
            keys[i].into()
        }
        // A letter with Shift comes as its capital, as the keyboard sends it.
        n if *shift => n.to_uppercase().into(),
        n => n.into(),
    };
    for m in &mods {
        w.dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
    }
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
    for m in mods.iter().rev() {
        w.dispatch_event(WindowEvent::KeyReleased { text: m.clone() });
    }
}

/// A left click, or the pointer resting, at a logical point of `w`, or the pointer out of it (e2e, PR 28).
fn pointer_in(w: &slint::Window, x: f32, y: f32, hover: bool, off: bool) {
    use slint::platform::{PointerEventButton, WindowEvent};
    if off {
        w.dispatch_event(WindowEvent::PointerExited);
        w.request_redraw();
        return;
    }
    let position = slint::LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    if !hover {
        w.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        w.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    }
    w.request_redraw();
}

/// Any window as Slint draws it, written as a PNG to `path` (e2e, PR 28): the file and its size.
pub(crate) fn window_snapshot(w: &slint::Window, path: &Path) -> serde_json::Value {
    let shot = match write_shot(w, path) {
        Ok(shot) => shot,
        Err(e) => return e,
    };
    serde_json::json!({
        "path": path.to_string_lossy(),
        "w": shot.width,
        "h": shot.height,
        "colours": png_image::colours(&shot, 4096),
    })
}

/// The pointer onto the window's point (x, y), logical pixels, resting there (e2e): it leaves the window first and
/// comes onto the point a moment later, so what is there sees it come (a click may have left it there). A hover's
/// `changed over` (a tooltip) runs at a frame: one is asked for each time, as a person's pointer does by drawing the
/// hover.
fn hover_at(app: &AppWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    app.window().request_redraw();
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(150), move || {
        if let Some(app) = weak.upgrade() {
            app.window()
                .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
            app.window().request_redraw();
        }
    });
}

/// A window as Slint draws it, written as a PNG to `path` (e2e): the picture, or the error's answer.
fn write_shot(w: &slint::Window, path: &Path) -> Result<png_image::Rgba, serde_json::Value> {
    let shot = match w.take_snapshot() {
        Ok(buf) => png_image::Rgba {
            width: buf.width(),
            height: buf.height(),
            pixels: buf.as_bytes().to_vec(),
        },
        Err(e) => return Err(serde_json::json!({ "error": format!("no snapshot: {e}") })),
    };
    let Some(bytes) = png_image::encode_png(&shot) else {
        return Err(serde_json::json!({ "error": "the snapshot did not encode" }));
    };
    if let Err(e) = std::fs::write(path, bytes) {
        return Err(serde_json::json!({ "error": format!("{}: {e}", path.display()) }));
    }
    Ok(shot)
}

/// A left click at a logical point of the window, through the window (e2e).
pub(crate) fn click_at(app: &AppWindow, x: f32, y: f32) {
    click_at_with(app, x, y, slint::platform::PointerEventButton::Left);
}

/// A click of `button` through the window at (x, y), logical (PR 30: a right click for the toolbar's menu).
fn click_at_with(app: &AppWindow, x: f32, y: f32, button: slint::platform::PointerEventButton) {
    click_in(app.window(), x, y, button);
}

/// A left click on the extension dialog's yes button or its Cancel. A dialog just opened makes its lines at the first
/// event or draw, and the card grows: the buttons are lower then, and a click at the place before that missed (GitHub,
/// 2026-12-31). So the pointer goes there first, as a person's does, until the button stays where it is.
pub(crate) fn click_dialog(app: &AppWindow, yes: bool) {
    let middle = || {
        let (x, y, w, h) = if yes {
            (
                app.get_ext_dialog_yes_x(),
                app.get_ext_dialog_yes_y(),
                app.get_ext_dialog_yes_w(),
                app.get_ext_dialog_yes_h(),
            )
        } else {
            (
                app.get_ext_dialog_no_x(),
                app.get_ext_dialog_no_y(),
                app.get_ext_dialog_no_w(),
                app.get_ext_dialog_no_h(),
            )
        };
        (app.get_ext_dialog_open() && w > 0.0).then_some((x + w / 2.0, y + h / 2.0))
    };
    let mut at = middle();
    for _ in 0..4 {
        let Some((x, y)) = at else { return };
        let position = slint::LogicalPosition::new(x, y);
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
        let now = middle();
        if now == at {
            break;
        }
        at = now;
    }
    if let Some((x, y)) = at {
        click_at(app, x, y);
    }
}

/// The same in any of the app's windows.
fn click_in(w: &slint::Window, x: f32, y: f32, button: slint::platform::PointerEventButton) {
    use slint::platform::WindowEvent;
    let position = slint::LogicalPosition::new(x, y);
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}

/// The window as Slint draws it, written as a PNG to `path` (an e2e command, PR 12). The answer: the file, the
/// size, how many colours the shot and its page area have (up to 4096), the page area's ink and hash, and the open
/// page's opacity when it was taken; or the error.
fn snapshot(app: &AppWindow, path: &Path) -> serde_json::Value {
    let shot = match write_shot(app.window(), path) {
        Ok(shot) => shot,
        Err(e) => return e,
    };
    // The page area alone (where the pages draw), in device pixels; its hash tells two shots of it apart.
    let r = page_rect(app);
    let page = png_image::crop(&shot, r.x, r.y, r.w, r.h);
    // The shield page's Slint badge (PR 21), in device pixels, while that page is open: the upper half of its box,
    // where `AboutSlint` draws its logo (12 px padding, then the image at least 48 px tall; the version text is
    // below). Its ink and colours say the logo is drawn (its SVG decoded by this build's renderer).
    let logo = app
        .get_shield_open()
        .then(|| {
            let f = app.get_layout_facts();
            let s = app.window().scale_factor();
            let px = |v: f32| (v * s).round() as i32;
            png_image::crop(
                &shot,
                px(f.badge_x),
                px(f.badge_y),
                px(f.badge_w),
                px(f.badge_h / 2.0),
            )
        })
        .flatten();
    // The faces' look check (`face-look`): how many pixels of each face's colour and of the Read all button's purples
    // the window drew (device pixels; the faces are SVGs, so this says the renderer drew them).
    let faces = app.get_face_look().then(|| {
        let count = |rgb, tol| png_image::count_near(&shot, rgb, tol);
        serde_json::json!({
            "green": count([0x6f, 0xd3, 0x91], 6),
            "blue": count([0x7f, 0xa6, 0xec], 6),
            "yellow": count([0xff, 0xdf, 0x4f], 6),
            // The sparkles fade in and out: lit most of their beat, over their green glow.
            "sparkle": count([0xf2, 0xff, 0xf6], 24),
            "edge": count([0x6f, 0x5a, 0xe0], 6),
            "fill": count([0x8f, 0x73, 0xff], 6),
        })
    });
    serde_json::json!({
        "faces": faces,
        "logo_ink": logo.as_ref().map_or(0, png_image::ink),
        "logo_colours": logo.as_ref().map_or(0, |b| png_image::colours(b, 4096)),
        "path": path.to_string_lossy(),
        "w": shot.width,
        "h": shot.height,
        "colours": png_image::colours(&shot, 4096),
        "page_colours": page.as_ref().map_or(0, |p| png_image::colours(p, 4096)),
        "page_ink": page.as_ref().map_or(0, png_image::ink),
        "page_hash": page.as_ref().map_or(0, |p| site_icons::bytes_hash(&p.pixels)),
        "page_opacity": app.get_page_opacity(),
    })
}

impl Ctl {
    pub(crate) fn write_state(&self) {
        let Some(hook) = &self.hook else { return };
        // The state is one window's: another's turn writes nothing (the e2e's is synced after it).
        let there = self.e2e_window == self.win_id || self.parked.contains_key(&self.e2e_window);
        if there && self.e2e_window != self.win_id {
            return;
        }
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        let r = window_park::report(self.win.hwnd);
        // Under `--e2e-focus` the window may be focusable and in front, but only on a hidden desktop: the one
        // thing that keeps it off the person's screen is checked instead.
        let problems = if self.real_focus {
            if !window_park::on_test_desktop() {
                vec!["--e2e-focus off the e2e's hidden desktop".to_string()]
            } else {
                Vec::new()
            }
        } else {
            r.problems()
        };
        let park = e2e::Park {
            rect: r.rect,
            ex_style: r.ex_style,
            foreground: r.foreground,
            problems,
        };
        let size = app.window().size();
        let ui = e2e::UiFacts {
            popup_frame: self
                .win
                .popup_frame
                .as_ref()
                .map_or(serde_json::Value::Null, |f| {
                    f.facts(self.win.hwnd, self.shell.popup_view_region())
                }),
            address: app.get_draft().to_string(),
            address_focused: app.get_address_focused(),
            page_rect: (
                app.get_page_x(),
                app.get_page_y(),
                app.get_page_w(),
                app.get_page_h(),
            ),
            edges: edges_facts(self.win.hwnd, &page_rect(&app), size.width, size.height),
            app_job: match APP_JOB.load(std::sync::atomic::Ordering::Relaxed) {
                0 => serde_json::Value::Null,
                raw => serde_json::json!(fb_win::job::pids_of(raw).unwrap_or_default()),
            },
            sidebar_w: app.get_sidebar_w(),
            window: (
                i32::try_from(size.width).unwrap_or(-1),
                i32::try_from(size.height).unwrap_or(-1),
            ),
            scale: app.window().scale_factor(),
            menu_shown: app.get_menu_open(),
            still_shown: app.get_show_still(),
            still_picture: app.get_has_still(),
            find_shown: app.get_find_open(),
            find_focused: app.get_find_focused(),
            find_text: app.get_find_query().to_string(),
            downloads_shown: app.get_downloads_open(),
            downloads_focused: app.get_downloads_focused(),
            shield_shown: app.get_shield_open(),
            shield_focused: app.get_shield_focused(),
            shield_count: app.get_shield_count(),
            shield_lists: app.get_shield_lists().to_string(),
            shield_about: app.get_shield_about().to_string(),
            extensions_shown: app.get_extensions_open(),
            extensions_focused: app.get_extensions_focused(),
            settings_shown: app.get_settings_open(),
            settings_focused: app.get_settings_focused(),
            ext_row: (app.get_ext_row_x(), app.get_ext_row_y()),
            sidebar_sliding: app.get_side_sliding(),
            sidebar_now: app.get_side_w_now(),
            sidebar_steps: (
                self.win.slide_steps.frames,
                self.win.slide_steps.ticks,
                self.win.slide_steps.between,
            ),
            sidebar_timer: self.win.slide_timer.running(),
            tools: (
                app.get_tools_ext_x(),
                app.get_tools_right(),
                app.get_window_buttons_x(),
            ),
            tool_row: (app.get_ext_row_x(), app.get_ext_row_y(), app.get_field_x()),
            tip_box: self.win.tip_want.as_ref().map(|w| [w.1, w.2, w.3, w.4]),
            dialog_drawn: app.get_ext_dialog_open(),
            dialog_focused: app.get_ext_dialog_has_focus(),
            dialog_yes: [
                app.get_ext_dialog_yes_x(),
                app.get_ext_dialog_yes_y(),
                app.get_ext_dialog_yes_w(),
                app.get_ext_dialog_yes_h(),
            ],
            dialog_no: [
                app.get_ext_dialog_no_x(),
                app.get_ext_dialog_no_y(),
                app.get_ext_dialog_no_w(),
                app.get_ext_dialog_no_h(),
            ],
            bubble_drawn: !app.get_ext_bubble().is_empty(),
            bar_right: app.get_bar_right(),
            tip: (
                self.tip_text_shown(&app).is_some(),
                self.win.tip_want.as_ref().map(|w| w.0.clone()),
            ),
            tip_window: self
                .win
                .tip_window
                .as_ref()
                .map_or(serde_json::Value::Null, |t| t.facts(self.win.hwnd)),
            tip_over_page: self.win.tip_window.as_ref().is_some_and(|t| {
                let p = page_rect(&app);
                let r = t.rect;
                let f = |v: i32| v as f32;
                overlaps(
                    (f(r.0), f(r.1), f(r.2), f(r.3)),
                    (f(p.x), f(p.y), f(p.w), f(p.h)),
                )
            }),
            click_guard: self
                .win
                .click_guard
                .as_ref()
                .map_or(serde_json::Value::Null, |g| g.facts(self.win.hwnd)),
            glow: self.glow_facts(),
            ext_get_btn: [
                app.get_ext_get_x(),
                app.get_ext_get_y(),
                app.get_ext_get_w(),
                app.get_ext_get_h(),
            ],
            layout: layout_json(&app.get_layout_facts()),
            cmd_done: self.cmd_done,
        };
        let mut state = e2e::shell_json(self.win.hwnd, &self.shell, &park, &ui);
        state["launched"] = serde_json::json!(self.launched);
        state["omni"]["window"] = self.omni_window_json();
        // The toolbar field as typed in: its text and the selection (the autofilled rest is selected).
        state["field"] = serde_json::json!({
            "text": app.get_draft().to_string(),
            "selection": [app.get_draft_anchor(), app.get_draft_cursor()],
            "offered": self.win.shown.fill,
            "offered_gen": self.win.shown.fill_gen,
            "applied_gen": app.get_fill_gen(),
        });
        state["dl_popup"] = self.dl_popup_json();
        // Site permissions: the drawer's question, the address field's icons (their place) and an icon's menu.
        {
            use slint::Model;
            let (n, last) = self.shell.last_permission_answer();
            state["perm"] = serde_json::json!({
                "drawer": app.get_perm_open(),
                "text": app.get_perm_text().to_string(),
                "x": app.get_perm_x(),
                "w": app.get_perm_w(),
                "icons": app.get_perm_icons().iter().map(|i| serde_json::json!({
                    "kind": i.kind, "tone": i.tone, "tip": i.tip.to_string(),
                })).collect::<Vec<_>>(),
                "menu": self.site_menu_json(),
                "lock": [app.get_lock_x(), app.get_lock_w()],
                // What the app last told the engine: how many so far, the kind and yes or no.
                "answered": [n, last.map(|(k, _)| k.word()), last.map(|(_, a)| a)],
            });
        }
        {
            let c = app.global::<ClearData>();
            state["clear"] = serde_json::json!({
                "range": c.get_range(),
                "picks": [c.get_history(), c.get_cookies(), c.get_cache(), c.get_downloads()],
                "confirm": c.get_confirm(),
                "note": c.get_note().to_string(),
                // The group's top in the page's view (0 or less than the view: it shows).
                "top": app.get_shield_clear_top(),
            });
        }
        state["zoom"] = serde_json::json!({
            "default": self.shell.default_zoom(),
            "chip": app.get_zoom().to_string(),
            "x": app.get_zoom_x(),
            "w": app.get_zoom_w(),
        });
        state["local"] = self.local_json(&app);
        state["drag"] = self.drag_json();
        // The old keys, from the bar's window (the e2e's scenarios read them).
        let ow = state["omni"]["window"].clone();
        state["omni"]["drawn"] = ow["shown"].clone();
        // Focused once it is also on the screen (its keys go to it only then).
        state["omni"]["focused"] = serde_json::json!(ow["focused"] == true && ow["shown"] == true);
        state["omni"]["text"] = ow["text"].clone();
        state["omni"]["shown"] = ow["t"].clone();
        state["omni"]["box"] = ow["box"].clone();
        // Window coordinates of the main window (the bar's own are from its top).
        let top = ow["box"][1].as_f64().unwrap_or(0.0);
        let at_top = |k: &str| serde_json::json!(top + ow[k].as_f64().unwrap_or(0.0));
        state["omni"]["rows_y"] = at_top("rows_y");
        state["layout"]["omni_bottom"] = at_top("list_bottom");
        state["layout"]["omni_scrolls"] = ow["list_scrolls"].clone();
        state["layout"]["omni_view_top"] = at_top("view_top");
        state["layout"]["omni_view_h"] = ow["view_h"].clone();
        state["layout"]["omni_scrolled"] = ow["scrolled"].clone();
        state["snapshot"] = self.snapshot.clone();
        // The still's covers (PR 15): when each showed and went (wall clock ms), why it went, ms from its show until
        // the view was seen hidden, and whether the view was seen shown at the show; a still with no cover is a
        // line "no-cover: <why>".
        state["covers"] = serde_json::json!(self.win.cover_log);
        // The link popup: its view, card and page, and what the window draws of it.
        state["glance"] = match (self.shell.glance(), self.shell.glance_view()) {
            (Some((id, owner)), Some((card, visible))) => {
                let probe = self.shell.view_probe(id);
                let page = self.shell.page_of(id);
                serde_json::json!({
                    "id": id,
                    "owner": owner,
                    "card": [card.x, card.y, card.w, card.h],
                    "visible": visible,
                    "view_visible": probe.as_ref().is_some_and(|p| p.visible),
                    "bounds": probe.map(|p| [p.bounds.x, p.bounds.y, p.bounds.w, p.bounds.h]),
                    "url": page.map(|p| p.url.clone()),
                    "title": page.map(|p| p.title.clone()),
                    "loaded": page.map(|p| p.loaded),
                    "drawn": app.get_glance_open(),
                    "can_split": app.get_glance_can_split(),
                })
            }
            _ => serde_json::Value::Null,
        };
        state["cover_up"] = serde_json::json!(self.win.cover.is_some());
        // The marks the pages draw (PR 12): how many rows show a site's or an extension's own icon.
        let with_icon = |n: usize, has: &dyn Fn(usize) -> bool| (0..n).filter(|&i| has(i)).count();
        state["marks"] = serde_json::json!({
            "site_icons": self.site_icons.len(),
            "saved_icons": self.saved_icons.len(),
            "muted": self.shell.muted_tabs(),
            "history_rows": self.win.history_model.row_count(),
            "download_rows": self.win.download_model.row_count(),
            "ext_rows": self.win.ext_model.row_count(),
            "history_icons": with_icon(self.win.history_model.row_count(), &|i| {
                self.win.history_model.row_data(i).is_some_and(|r| r.has_icon)
            }),
            "bookmark_icons": with_icon(self.win.bookmark_model.row_count(), &|i| {
                self.win.bookmark_model.row_data(i).is_some_and(|r| r.has_icon)
            }),
            "ext_icons": with_icon(self.win.ext_model.row_count(), &|i| {
                self.win.ext_model.row_data(i).is_some_and(|r| r.has_icon)
            }),
        });
        state["term"] = self.term_json(&app);
        // PR 28: the settings frame's section, the terminal's key and start, the cog's and the nav's boxes.
        state["settings"]["prompts"] = self.prompts.json();
        state["settings"]["any"] = serde_json::json!(app.get_settings_any());
        state["settings"]["section"] = serde_json::json!(app.get_settings_current());
        state["settings"]["sub"] = serde_json::json!(app.get_settings_sub());
        state["settings"]["across"] = serde_json::json!(app.get_settings_across());
        state["settings"]["nav_item"] = serde_json::json!([
            app.get_nav_item_x(),
            app.get_nav_item_y(),
            app.get_nav_item_w(),
            app.get_nav_item_h()
        ]);
        state["settings"]["nav_step"] =
            serde_json::json!([app.get_nav_step_x(), app.get_nav_step_y()]);
        state["settings"]["key_change"] = serde_json::json!([
            app.get_key_change_x(),
            app.get_key_change_y(),
            app.get_key_change_w(),
            app.get_key_change_h()
        ]);
        state["settings"]["term_key"] = serde_json::json!(app.get_term_key_label().to_string());
        state["settings"]["term_key_default"] = serde_json::json!(app.get_term_key_default());
        state["settings"]["recording"] = serde_json::json!(app.get_key_recording());
        state["settings"]["key_note"] = serde_json::json!(app.get_key_note().to_string());
        state["settings"]["key_note_error"] = serde_json::json!(app.get_key_note_error());
        state["settings"]["default_browser"] = self.default_browser_json(&app);
        state["settings"]["quick_key"] = self.quick_key_json(&app);
        state["settings"]["start"] = serde_json::json!({
            "custom": app.get_start_custom(),
            "address": app.get_start_address().to_string(),
            "error": app.get_start_error().to_string(),
            "icon": app.get_start_icon(),
            "links": app.get_start_links(),
            "icon_box": [app.get_start_icon_x(), app.get_start_icon_y(), app.get_start_icon_w(), app.get_start_icon_h()],
            "mode_box": [app.get_start_mode_x(), app.get_start_mode_y(), app.get_start_mode_w(), app.get_start_mode_h()],
            "field_box": [app.get_start_field_x(), app.get_start_field_y(), app.get_start_field_w(), app.get_start_field_h()],
        });
        state["keys_class"] = serde_json::json!(fb_win::page_key::focused_class());
        // Which of the app's windows has the keys: the classes of them all are the same.
        // SAFETY: only reads this thread's focus.
        let focus = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() } as isize;
        state["keys_in_main"] = serde_json::json!(focus == self.win.hwnd);
        // The Backgrounds card as the page shows it, and the blurred stills made.
        state["settings"]["backdrop"] = serde_json::json!({
            "search": app.get_search_backdrop(),
            "quick": app.get_quick_backdrop(),
            "note": app.get_backdrop_note().to_string(),
        });
        state["crash"] =
            serde_json::json!({ "open": app.get_crash_open(), "window": self.crash_win_json() });
        state["newtab"] = serde_json::json!({
            "open": app.get_newtab_open(),
            "background": app.get_newtab_background(),
            "tiles": app.get_newtab_tiles().row_count(),
            "has_picture": app.get_newtab_has_picture(),
            "web": self.shell.ntp_in_use(),
            "web_dialog_requests": self.ntp.dialog_requests,
            "art": self.win.newtab.art_state().0,
            "still": self.win.newtab.prefs.still,
            "count": self.win.newtab.prefs.count,
            "hidden": self.win.newtab.prefs.hidden,
            "added": self.win.newtab.prefs.added,
            "adding": app.get_newtab_adding(),
            "dialog_requests": self.win.newtab.dialog_requests,
            "note": self.win.newtab.note.clone().unwrap_or_default(),
        });
        let look = self.theme.look();
        state["settings"]["appearance"] = serde_json::json!({
            "choice": self.theme.appearance.word(),
            "index": app.get_appearance(),
            "dark": look.dark,
            "system_dark": self.theme.system_dark,
            "sun": self.theme.sun,
            "sun_dark": self.theme.sun_dark,
            "note": app.get_appearance_note().to_string(),
        });
        state["standby"] = serde_json::json!(self.standby.is_some());
        // SAFETY: a plain question about our own window.
        state["window_visible"] = serde_json::json!(
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(
                    self.win.hwnd as *mut _,
                )
            } != 0
        );
        state["settings"]["stay_ready"] = serde_json::json!(self.stay_ready);
        state["settings"]["tab_switch_effect"] = serde_json::json!({
            "on": self.tab_effect,
            "running": self.win.tab_slide.is_some(),
            "last": self.win.tab_slide_last,
        });
        state["settings"]["window_look"] = serde_json::json!({
            "choice": self.win.window_look.look.word(),
            "index": app.get_window_look(),
        });
        state["still_blur"] = serde_json::json!({
            "made": self.win.backdrop.made,
            "wanted": self.still_wants_blur(),
        });
        state["face_look"] = serde_json::json!(app.get_face_look());
        // The quick message bar and its sends (docs/quick-message.md).
        state["quick"] = self.quick_json(&app);
        state["quick"]["picker"] = self.picker_json();
        state["quick"]["dot"] = self.quick_dot_json();
        state["card"] = self.card_json();
        state["agents"] = self.agents_json();
        state["chat"] = self.chat.facts();
        state["agent_front"] = serde_json::json!(app.get_agent_front().as_str());
        state["media"] = self.shell.media_json();
        if !state["media"]["card"].is_null() {
            state["media"]["card"]["icon"] = app.get_now_card().has_icon.into();
        }
        state["terminals"] = self.plain_json();
        // The keys the page engine's accelerator hook heard (and whether the app took each), and the e2e's typed keys.
        state["page_keys"] = serde_json::json!({
            "heard": fb_web::host::heard_keys().iter().map(|(k, taken)| serde_json::json!({
                "vk": k.vk, "ctrl": k.ctrl, "shift": k.shift, "alt": k.alt, "taken": taken,
            })).collect::<Vec<_>>(),
            "typed": self.os_keys,
        });
        // PR 30: the toolbar's pins, its menu and the Toolbar section's rows and boxes.
        state["toolbar"]["pins"] = self.toolbar_json(&app);
        state["toolbar"]["dock"] = self.dock_json(&app);
        state["toolbar"]["cog"] = serde_json::json!([
            app.get_cog_x(),
            app.get_cog_y(),
            app.get_cog_w(),
            app.get_cog_h()
        ]);
        let mut state = state;
        state["full"] = self.page_full_json(&app);
        state["window"] = self.win_id.0.into();
        state["windows"] = self.shell.windows_json();
        state["rooms"] = self.shell.rooms_json();
        state["tiles"] = self.tiles_json(&app);
        state["tool_menu"] = (self.shell.tool_menu())
            .map(|t| {
                (crate::toolbar::menu(t).into_iter())
                    .map(|(_, w)| w)
                    .collect::<Vec<_>>()
            })
            .into();
        hook.write(&state);
    }

    /// One of the e2e runner's commands, through the same paths as the person's keys and clicks.
    pub(crate) fn run_cmd(&mut self, id: u64, cmd: e2e::Cmd) {
        use e2e::Cmd;
        let Some(app) = self.win.app.upgrade() else {
            return;
        };
        match cmd {
            Cmd::Key { key, repeat } => {
                let acts = self.shell.on_key(&key, repeat);
                self.apply(acts);
            }
            Cmd::CtrlUp => {
                let acts = self.shell.ctrl_released();
                self.apply(acts);
            }
            Cmd::Address(text) => {
                // The field takes the keys, then Enter submits the text (the same path as the field's own).
                self.apply(vec![UiAct::FocusAddress]);
                self.submit(&text);
            }
            Cmd::Pick(i) => {
                let top = f64::from(self.list_top(&app));
                let y = top + f64::from(ROW_PITCH) * i as f64 + 10.0;
                let acts = self.shell.drag_press(i, y, top);
                self.shell.drag_release();
                self.apply(acts);
            }
            Cmd::Close(i) => {
                let acts = self.shell.close_index(i);
                self.apply(acts);
            }
            Cmd::PaneFocus(tab) => {
                let acts = self
                    .shell
                    .on_event(fb_web::WebEvent::Focus { tab, has: true });
                self.apply(acts);
            }
            Cmd::PaneClick(x, y) => self.pane_press_at(x, y),
            Cmd::DragStart(i) => {
                let scale = app.window().scale_factor().max(0.1);
                let x = app.get_sidebar_w() as f32 / scale / 2.0;
                let y = self.list_top(&app) + ROW_PITCH * i as f32 + 15.0;
                self.tab_press(i, x, y);
            }
            Cmd::DragTo(x, y, None) => self.tab_drag_at(x, y),
            Cmd::DragTo(x, y, Some(i)) => self.tab_drag_into(i, x, y),
            Cmd::DragDrop => self.tab_release(),
            Cmd::DragCancel => self.tab_cancel(),
            Cmd::GapDrag { gap, dx, dy } => {
                if let Some((r, _)) = self
                    .shell
                    .split_shown()
                    .and_then(|s| s.gaps.get(gap).copied())
                {
                    let area = self.shell.bounds();
                    let (x, y) = (area.x + r.x + r.w / 2, area.y + r.y + r.h / 2);
                    let scale = app.window().scale_factor().max(0.1);
                    self.gap_pressed(gap, x as f32 / scale, y as f32 / scale);
                    self.gap_moved_at(x + dx, y + dy);
                    self.gap_released();
                }
            }
            Cmd::GapDouble(i) => self.gap_doubled(i),
            Cmd::NewTab => {
                let acts = self.shell.new_blank_tab();
                self.apply(acts);
            }
            Cmd::Menu(i) => {
                let top = self.list_top(&app);
                let x = app.get_sidebar_w() as f32 / app.window().scale_factor() - 30.0;
                self.open_menu(i, x, top + ROW_PITCH * i as f32 + 15.0);
            }
            Cmd::MenuPick(item) => {
                if let Some(item) = MenuItem::of_index(item) {
                    let acts = self.shell.menu_pick(item);
                    self.apply(acts);
                }
            }
            Cmd::MenuClose => self.shell.close_menu(),
            Cmd::WorkTab(tab, on) => self.shell.work_tab(&tab, on),
            Cmd::Sidebar => self.shell.toggle_sidebar(),
            Cmd::Resize(w, h) => app.window().set_size(slint::PhysicalSize::new(w, h)),
            Cmd::Drag { from, to } => {
                let top = f64::from(self.list_top(&app));
                let p = f64::from(ROW_PITCH);
                let start = top + p * from as f64 + 10.0;
                // The leading edge passes the middle of the row before the slot (down) or of the slot's row (up).
                let dx = if to > from {
                    (to as f64 - 1.0 - from as f64) * p + 1.0
                } else {
                    (to as f64 - from as f64) * p + p / 2.0 - 1.0
                };
                let acts = self.shell.drag_press(from, start, top);
                for k in 1..=4 {
                    self.shell.drag_move(start + dx * f64::from(k) / 4.0);
                }
                self.shell.drag_release();
                self.apply(acts);
            }
            Cmd::Cdp {
                method,
                params,
                tab,
            } => self.shell.run_cdp(tab.as_deref(), id, &method, &params),
            Cmd::Type(text) => {
                // The field takes the keys, then the text is typed into it (the same path as the field's own
                // edit: its text, then the handler).
                self.apply(vec![UiAct::FocusAddress]);
                app.invoke_type_address(text.as_str().into());
                self.shell.address_typed(&text);
            }
            Cmd::SuggestMove(d) => self.shell.suggest_move(d),
            Cmd::SuggestPick(i) => {
                let acts = self.shell.pick_suggestion(i);
                self.apply(acts);
            }
            Cmd::Star => {
                self.shell.toggle_star();
            }
            Cmd::HistorySearch(text) => {
                app.set_history_query(text.as_str().into());
                self.shell.history_search(&text);
            }
            Cmd::HistoryDelete(i) => self.shell.history_delete(i),
            Cmd::HistoryLast(minutes) => self.shell.history_delete_last(minutes),
            Cmd::HistoryClear => self.shell.history_clear(),
            Cmd::HistoryOpen(i) => {
                let acts = self.shell.history_open_row(i);
                self.apply(acts);
            }
            Cmd::HistoryClose => {
                let acts = self.shell.close_history();
                self.apply(acts);
            }
            Cmd::BookmarkClick(i) => {
                let acts = self.shell.bookmark_click(i);
                self.apply(acts);
            }
            Cmd::BookmarkFolder => self.shell.add_bookmark_folder(),
            Cmd::BookmarkMenu(i) => {
                self.win.bookmark_menu_at = (40.0, 200.0);
                self.shell.open_bookmark_menu(i);
            }
            Cmd::BookmarkMenuPick(i) => {
                let acts = self.shell.bookmark_menu_pick(i);
                self.apply(acts);
            }
            // Real input through the window: Slint routes it to the element that holds the keys or is under the
            // point, so the `.slint` bindings and their callbacks run as for the person (nothing reaches the
            // system's input: the window stays parked and unfocused).
            Cmd::Keys(text) => {
                self.apply(vec![UiAct::FocusAddress]);
                for c in text.chars() {
                    key_event(&app, slint::SharedString::from(c.to_string()));
                }
            }
            Cmd::TypeHere(text) => {
                // Into the window that holds the keys: the quick bar's while it is open, the detached terminal's while
                // it is out.
                let target = match (self.keys_window(), self.win.term.window.as_ref()) {
                    (Some(q), _) => q,
                    (None, Some(w)) => w.window(),
                    (None, None) => app.window(),
                };
                for c in text.chars() {
                    key_event_in(target, slint::SharedString::from(c.to_string()));
                }
            }
            Cmd::Press(name) => {
                use slint::platform::Key;
                let k = match name.as_str() {
                    "down" => Key::DownArrow,
                    "up" => Key::UpArrow,
                    "home" => Key::Home,
                    "end" => Key::End,
                    "page-up" => Key::PageUp,
                    "page-down" => Key::PageDown,
                    "enter" => Key::Return,
                    "backspace" => Key::Backspace,
                    "f11" => Key::F11,
                    _ => Key::Escape,
                };
                let target = match (self.keys_window(), self.win.term.window.as_ref()) {
                    (Some(q), _) => q,
                    (None, Some(w)) => w.window(),
                    (None, None) => app.window(),
                };
                key_event_in(target, slint::SharedString::from(k));
            }
            Cmd::ClickSuggestion(i) => {
                // The centered bar's rows while it is open (in its own window), else the toolbar field's list.
                if let Some(w) = self
                    .win
                    .owin
                    .window
                    .as_ref()
                    .filter(|_| self.win.owin.shown)
                {
                    // A row sits under the section labels above it (the empty field's list).
                    let lead = self.win.shown.suggestions.get(i).map_or(0, |r| r.lead);
                    let (x, y) = (
                        60.0,
                        w.get_rows_y()
                            + omni_window::ROW_H * i as f32
                            + w.get_head_h() * lead as f32
                            + omni_window::ROW_H / 2.0,
                    );
                    let position = slint::LogicalPosition::new(x, y);
                    let button = slint::platform::PointerEventButton::Left;
                    use slint::platform::WindowEvent;
                    w.window()
                        .dispatch_event(WindowEvent::PointerMoved { position });
                    w.window()
                        .dispatch_event(WindowEvent::PointerPressed { position, button });
                    w.window()
                        .dispatch_event(WindowEvent::PointerReleased { position, button });
                } else {
                    click_at(
                        &app,
                        app.get_suggest_x() + 40.0,
                        app.get_suggest_y() + 4.0 + 34.0 * i as f32 + 17.0,
                    );
                }
            }
            Cmd::ClickAddress => {
                // A click on the toolbar field takes the keys from the bar's window: the bar closes, as the window's
                // own loss of the keys does for a real click (the e2e's windows never get the system's focus).
                if self.shell.omni() == shell::Omni::Open {
                    self.omni_blurred();
                }
                click_at(
                    &app,
                    app.get_field_x() + app.get_field_w().min(200.0) / 2.0,
                    18.0,
                );
            }
            Cmd::Find(text) => {
                // The bar opens and its field takes the keys, then the text is typed into it (the same path as
                // the field's own edit: its text, then the handler).
                let acts = self.shell.open_find();
                self.apply(acts);
                app.set_find_query(text.as_str().into());
                self.shell.find_typed(&text);
            }
            Cmd::FindNext => self.shell.find_step(true),
            Cmd::FindPrevious => self.shell.find_step(false),
            Cmd::FindClose => {
                let acts = self.shell.close_find();
                self.apply(acts);
            }
            Cmd::DownloadsButton => {
                self.dl_popup_click();
                self.sync();
            }
            Cmd::DownloadsPopupAll => self.dl_popup_all(),
            Cmd::Downloads => {
                let acts = self.shell.toggle_downloads();
                self.apply(acts);
            }
            // The runner names a row by its place now; the list's buttons name it by id, as the window's do.
            Cmd::DownloadPause(i) => {
                let id = self.download_id(i);
                self.shell.download_control(id, DownloadControl::Pause);
            }
            Cmd::DownloadResume(i) => {
                let id = self.download_id(i);
                self.shell.download_control(id, DownloadControl::Resume);
            }
            Cmd::DownloadCancel(i) => {
                let id = self.download_id(i);
                self.shell.download_control(id, DownloadControl::Cancel);
            }
            Cmd::DownloadOpen(i) => {
                let acts = self.shell.download_open(self.download_id(i));
                self.apply(acts);
            }
            Cmd::DownloadShow(i) => {
                let acts = self.shell.download_show(self.download_id(i));
                self.apply(acts);
            }
            Cmd::DownloadRemove(i) => {
                let id = self.download_id(i);
                self.shell.download_remove(id);
            }
            Cmd::Shield => {
                let acts = self.shell.toggle_shield();
                self.apply(acts);
            }
            Cmd::ShieldSite => {
                let acts = self.shell.shield_switch(false);
                self.apply(acts);
            }
            Cmd::ShieldAll => {
                let acts = self.shell.shield_switch(true);
                self.apply(acts);
            }
            Cmd::ShieldClose => {
                let acts = self.shell.close_shield();
                self.apply(acts);
            }
            Cmd::ShieldScrollEnd => app.invoke_shield_scroll_to_end(),
            Cmd::Settings => {
                let acts = self.shell.toggle_settings();
                self.apply(acts);
            }
            Cmd::SettingsActions => self.toggle_helper_actions(),
            Cmd::SettingsGlow => self.toggle_helper_glow(),
            Cmd::GlowShot {
                path,
                level,
                pointer,
            } => {
                let scale = app.window().scale_factor();
                let pointer = pointer.map(|(x, y)| (f64::from(x), f64::from(y)));
                self.helper_glow_shot(&path, f64::from(level) / 100.0, pointer, scale);
            }
            Cmd::SettingsClose => {
                let acts = self.shell.close_settings();
                self.apply(acts);
            }
            Cmd::TermDock(i) => self.term_dock(i),
            Cmd::TermNewTab => self.term_new_tab(),
            Cmd::AgentClick { term } => self.agent_clicked(term),
            Cmd::Media(i) => self.media_action(i),
            Cmd::TermButton => app.invoke_terminal_clicked(),
            Cmd::TermCloseTab(i) => self.term_close_tab(i),
            Cmd::TermPickTab(i) => self.term_pick_tab(i),
            Cmd::TermHide => self.toggle_terminal(),
            Cmd::TermFocus => self.focus_terminal(),
            Cmd::TermPointer {
                kind,
                button,
                x,
                y,
                mods,
            } => {
                self.term_pointer(kind, button, x as f32, y as f32, mods);
            }
            Cmd::TermBody(events) => self.term_body_events(events),
            Cmd::TermCloseClick { stay } => self.term_close_click(stay),
            Cmd::TermCloseHover(on) => self.term_close_hover(on),
            Cmd::TermFind(text) => {
                self.term_find(&text, None);
            }
            Cmd::TermWheel { dy, x, y, mods } => {
                self.term_wheel(dy as f32, x as f32, y as f32, mods)
            }
            Cmd::TermKey {
                text,
                ctrl,
                shift,
                alt,
            } => {
                self.term_key(&text, ctrl, shift, alt);
            }
            Cmd::FocusWindow(i) => {
                if let Some(&id) = self.shell.windows().get(i) {
                    self.e2e_window = id;
                    self.shell.set_front(id);
                    self.select(id);
                }
            }
            Cmd::HandOff(urls, close) => {
                for url in urls {
                    self.handed_off(Some(url));
                }
                if close && let Some(hwnd) = hwnd_of(&app) {
                    fb_win::loop_window::post_close(hwnd);
                }
            }
            Cmd::CloseWindow => {
                if let Some(hwnd) = hwnd_of(&app) {
                    fb_win::loop_window::post_close(hwnd);
                }
            }
            Cmd::BackupNow => {
                self.backup_daily();
                self.db.flush(std::time::Duration::from_secs(10));
            }
            Cmd::OpenProfile => self.open_profile_folder(),
            Cmd::DefaultState(status, failed) => {
                self.set_default_browser(status);
                self.set_default_failed(failed);
            }
            Cmd::RoomNew => self.add_room(),
            Cmd::RoomMenu => {
                let f = app.get_layout_facts();
                self.open_rooms_menu(6.0, f.room_y + 2.0, f.side_right - 12.0, 30.0);
            }
            Cmd::ToolPick(i) => self.tool_menu_picked(i),
            Cmd::RoomName(k, name) => {
                self.shell.rename_room(k, &name);
            }
            Cmd::RoomColour(k, colour) => self.shell.set_room_colour(k, colour),
            Cmd::RoomRemove(k) => self.shell.remove_room(k),
            Cmd::RoomClose(k) => self.close_room(k),
            Cmd::TileOpen(i) => {
                if let Some(t) = self.tile_id(i) {
                    self.tile_open(&t);
                }
            }
            Cmd::TileCarry(i, to) => self.tile_carry_e2e(&app, i, Some(to)),
            Cmd::TileOut(i) => self.tile_carry_e2e(&app, i, None),
            Cmd::TilesToggle => self.toggle_tiles(),
            Cmd::TileIcon(act, with) => self.icon_pick_e2e(&act, &with),
            Cmd::CloseAllWindows => fb_win::loop_window::post_close_to_all(),
            Cmd::StayReady => self.toggle_stay_ready(),
            Cmd::QuitForReal => self.quit_for_real(),
            Cmd::LoseLoopWindow => fb_win::loop_window::destroy(),
            Cmd::TermCloseWindow => {
                // The same path as the detached window's own X.
                if let Some(w) = self.win.term.window.as_ref() {
                    w.window()
                        .dispatch_event(slint::platform::WindowEvent::CloseRequested);
                }
            }
            Cmd::Extensions => {
                let acts = self.shell.toggle_extensions();
                self.apply(acts);
            }
            Cmd::ExtClose => {
                let acts = self.shell.close_extensions();
                self.apply(acts);
            }
            // The page's field: its text, then its Install. The page's callbacks would run the same shell call,
            // but from inside this command they are put off to a later turn of the loop (the window's state is
            // borrowed here), so the state the runner reads as this command's could still be the one before it:
            // the shell is called here directly, and the command is done only once the call has run.
            Cmd::ExtInstall(text) => {
                app.set_ext_field(text.as_str().into());
                let acts = self.shell.ext_install(&text);
                self.apply(acts);
            }
            Cmd::ExtConfirm(yes) => {
                let acts = self.shell.ext_dialog(yes);
                self.apply(acts);
            }
            Cmd::ExtToggle(i) => self.shell.ext_toggle(i),
            Cmd::ExtPin(i) => self.shell.ext_pin(i),
            Cmd::ExtRemove(i) => self.shell.ext_remove(i),
            Cmd::ExtOptions(i) => {
                let acts = self.shell.ext_options(i);
                self.apply(acts);
            }
            // A left click through the window at the middle of the button's box, where the bar or the page draws
            // it, so its TouchArea and callback run as for the person's click. A button that is hidden or has no
            // width gets no click (the runner then sees nothing happen).
            Cmd::DialogClick(yes) => {
                click_dialog(&app, yes);
            }
            Cmd::ExtGet => {
                let (w, h) = (app.get_ext_get_w(), app.get_ext_get_h());
                if w > 0.0 {
                    click_at(
                        &app,
                        app.get_ext_get_x() + w / 2.0,
                        app.get_ext_get_y() + h / 2.0,
                    );
                }
            }
            Cmd::DialogDetails => {
                if app.get_ext_dialog_open() {
                    app.invoke_ext_dialog_toggle_details();
                }
            }
            Cmd::ClickAt { x, y, stay, right } => {
                // An open menu is a window of its own: a click on it goes to it, one beside it closes it first.
                if let Some((menu, mx, my)) = self.menu_click_e2e(x as f32, y as f32) {
                    click_in(
                        menu.window(),
                        mx,
                        my,
                        slint::platform::PointerEventButton::Left,
                    );
                } else if right {
                    click_at_with(
                        &app,
                        x as f32,
                        y as f32,
                        slint::platform::PointerEventButton::Right,
                    );
                } else {
                    click_at(&app, x as f32, y as f32);
                }
                if !stay {
                    app.window()
                        .dispatch_event(slint::platform::WindowEvent::PointerExited);
                }
            }
            Cmd::WheelAt { x, y, dy } => {
                use slint::platform::WindowEvent;
                let position = slint::LogicalPosition::new(x as f32, y as f32);
                let w = app.window();
                w.dispatch_event(WindowEvent::PointerMoved { position });
                w.dispatch_event(WindowEvent::PointerScrolled {
                    position,
                    delta_x: 0.0,
                    delta_y: dy as f32,
                });
                w.dispatch_event(WindowEvent::PointerExited);
            }
            Cmd::Snapshot(path) => self.snapshot = snapshot(&app, Path::new(&path)),
            Cmd::PermChoose(button) => self.shell.permission_choose(button),
            Cmd::MenuShot(path) => {
                if let Some(w) = self.menu_window() {
                    let _ = write_shot(w.window(), Path::new(&path));
                }
            }
            Cmd::DownloadsPopupShot(path) => {
                if let Some(w) = self.win.dpop.window.as_ref() {
                    let _ = write_shot(w.window(), Path::new(&path));
                }
            }
            Cmd::TermKeyReset => self.term_key_reset(),
            Cmd::QuickKeyReset => self.quick_key_reset(),
            Cmd::QuickClickOutside => self.quick_click_outside_e2e(),
            Cmd::QuickAgent { agent, command } => {
                if let Some(a) = quick_agent::Agent::from_word(&agent) {
                    self.win.picker.e2e_cmds.insert(a, command);
                }
            }
            Cmd::QuickClick { what, n } => self.quick_click_e2e(&what, n),
            Cmd::QuickPrompts(text) => {
                self.prompts_edited(&text);
                self.flush_prompts();
                self.sync_prompts_page(true);
            }
            Cmd::GuardClick { x, y } => match self.win.click_guard.as_ref() {
                Some(g) => g.click_e2e(x as f32 / 1000.0, y as f32 / 1000.0),
                None => log::warn!("e2e: no click guard to click"),
            },
            Cmd::PickAt { x, y, click, wheel } => {
                let (x, y) = (x as f32 / 1000.0, y as f32 / 1000.0);
                self.pick_at_e2e(x, y, click, wheel as f32);
            }
            Cmd::FrontKey => {
                if !self.post_quick_key() {
                    log::warn!("e2e: the quick message key's message could not be posted");
                }
            }
            Cmd::TermStart { command, hidden } => self.term_start_e2e(&command, hidden),
            Cmd::Backdrop { quick, index } => self.set_backdrop(quick, index),
            Cmd::Card { method, params } => {
                let chat = params["term"]
                    .as_u64()
                    .is_some_and(crate::chat_quick::is_chat);
                let done = match method.as_str() {
                    // A chat's, through the helper's own path.
                    "card" | "page" if chat => {
                        let (tx, answer) = std::sync::mpsc::channel();
                        self.helper_request(&method, &params, tx);
                        self.helper.e2e_answer = answer.try_recv().ok();
                        Ok(())
                    }
                    "card" => self.in_sender(&params, |c| {
                        let tab = c.sender_tab(&params);
                        c.helper_card(tab, &params)
                    }),
                    "question" => self.in_sender(&params, |c| {
                        let tab = c.sender_tab(&params);
                        c.helper_question(tab, &params)
                    }),
                    "notice" => {
                        self.in_sender(&params, |c| {
                            let tab = c.sender_tab(&params);
                            c.helper_notice(tab, &params);
                        });
                        Ok(())
                    }
                    // A browser action of Claude's, or a quiet request, through the helper's own path (the glow, the
                    // send dot).
                    m @ ("tabs" | "page_text" | "hello" | "page" | "turn" | "navigate"
                    | "open_tab" | "switch_tab" | "close_tab" | "screenshot" | "snapshot"
                    | "click" | "type" | "press" | "scroll" | "wait") => {
                        let (tx, answer) = std::sync::mpsc::channel();
                        // The request may write the state: not with the last one's answer.
                        self.helper.e2e_answer = None;
                        self.helper_request(m, &params, tx);
                        self.helper.e2e_answer = answer.try_recv().ok();
                        // A page's answer comes later.
                        self.helper.e2e_waits = Some(answer);
                        Ok(())
                    }
                    _ => {
                        self.in_sender(&params, |c| {
                            if let Some(tab) = c.sender_tab(&params) {
                                c.quick_turn_stop(tab, &params);
                            }
                        });
                        Ok(())
                    }
                };
                if let Err(e) = done {
                    log::warn!("e2e card: {e}");
                }
            }
            Cmd::CardPress { what, n, text } => self.card_press(&what, n, &text),
            Cmd::CardSnapshot(path) => self.snapshot = self.card_snapshot(Path::new(&path)),
            Cmd::QuickSnapshot { path, seen, at } => {
                self.snapshot = self.quick_snapshot_at(
                    Path::new(&path),
                    seen.as_deref().map(Path::new),
                    at.map(|a| a as f32 / 1000.0),
                );
            }
            Cmd::QuickBlend(b) => {
                use crate::quick_glow::Blend;
                self.win.qwin.tone.force_blend(match b.as_deref() {
                    Some("linear") => Some(Blend::Linear),
                    Some("srgb") => Some(Blend::Srgb),
                    _ => None,
                });
                if self.win.qwin.shown {
                    self.present_quick();
                }
            }
            Cmd::QuickDotWait(ms) => self.win.qdot.dot.wait = Duration::from_millis(ms),
            Cmd::MotionReduce(on) => app.global::<Motion>().set_reduce(on),
            Cmd::FaceLook(on) => {
                app.set_face_look(on);
                self.sync();
            }
            Cmd::DetachedSnapshot(path) => {
                self.snapshot = match self.win.term.window.as_ref() {
                    Some(w) => window_snapshot(w.window(), Path::new(&path)),
                    None => serde_json::json!({ "error": "no detached window" }),
                };
            }
            Cmd::Chord { key, detached } => {
                // The quick bar's window has the keys while it is open: its own key closes it from there.
                let target = match (detached, self.win.term.window.as_ref(), self.keys_window()) {
                    (true, Some(w), _) => w.window(),
                    (_, _, Some(q)) => q,
                    _ => app.window(),
                };
                if let Some(parts) = e2e::chord_parts(&key) {
                    chord_in(target, &parts);
                }
            }
            Cmd::DetachedPointer { x, y, hover, off } => {
                if let Some(w) = self.win.term.window.as_ref() {
                    pointer_in(w.window(), x as f32, y as f32, hover, off);
                }
            }
            Cmd::SlideHold(ms) => self.hold_slide(ms.map(f64::from)),
            Cmd::SidebarAt(ms) => {
                self.shell.toggle_sidebar();
                self.sync();
                self.hold_slide(Some(f64::from(ms)));
            }
            // A left click through the window on the extension button at place `i` (where the bar draws it), so its
            // TouchArea and callback run as for the person's click.
            Cmd::ExtAction(i) => {
                let x = app.get_ext_row_x() + 28.0 * i as f32 + 13.0;
                let y = app.get_ext_row_y() + 13.0;
                click_at(&app, x, y);
            }
            // What the buttons' callbacks do (this runs inside the window's own handler, so it cannot invoke them).
            Cmd::NavButton(back) => self.nav_button(if back { Nav::Back } else { Nav::Forward }),
            Cmd::ExtHover(i) => {
                let x = app.get_ext_row_x() + 28.0 * i as f32 + 13.0;
                let y = app.get_ext_row_y() + 13.0;
                hover_at(&app, x, y);
            }
            Cmd::HoverAt { x, y } => hover_at(&app, x as f32, y as f32),
            Cmd::StillHold(ms) => self.shell.hold_stills(ms),
            // A key in the popup view, through the same handler as the engine's key hook (the view is a child
            // window the e2e never types into).
            Cmd::PopupKey(key) => {
                let k = fb_web::KeyPress {
                    vk: key.vk,
                    scan: 0,
                    extended: false,
                    ctrl: key.ctrl,
                    shift: key.shift,
                    alt: key.alt,
                    down: true,
                    repeat: false,
                    overlay: true,
                };
                if Shell::takes_key(&key) || Shell::popup_takes(&k) {
                    let tab = self
                        .shell
                        .ext_popup()
                        .map(|(t, _, _)| t.clone())
                        .unwrap_or_default();
                    let acts = self.shell.on_event(fb_web::addressed(
                        &fb_web::Slot::overlay(&tab),
                        WebEvent::Key { tab, key: k },
                    ));
                    // As in `on_event`: an engine answer the event brought reaches the helper's waiting request.
                    self.helper_drain();
                    self.apply(acts);
                }
            }
            // A typed key as Windows delivers it, to the window that has the keys: only where the window takes the
            // keys for real (`--e2e-focus` on the hidden desktop). Its key up comes 150 ms later.
            Cmd::OsWheel(up) => {
                if self.real_focus {
                    const CTRL: u32 = 0x11;
                    let p = fb_win::page_key::press(CTRL, true, false, false);
                    fb_win::page_key::wheel(&p, up);
                    slint::Timer::single_shot(Duration::from_millis(150), move || {
                        fb_win::page_key::release(&p);
                    });
                }
            }
            Cmd::OsAway(on) => {
                if self.real_focus {
                    fb_win::window_park::other_in_front(self.win.hwnd, on);
                }
            }
            Cmd::OsKey(key) => {
                if self.real_focus {
                    let p = fb_win::page_key::press(key.vk, key.ctrl, key.shift, key.alt);
                    self.os_keys.push(serde_json::json!({
                        "key": keymap::key_name(&key).unwrap_or_default(),
                        "hwnd": p.hwnd,
                        "class": p.class.clone(),
                    }));
                    slint::Timer::single_shot(Duration::from_millis(150), move || {
                        fb_win::page_key::release(&p);
                    });
                }
            }
            Cmd::ClickPage if self.shell.omni() == shell::Omni::Open => {
                // The centered bar is a window of its own over the page, with a dim window that takes the click.
                self.omni_close_outside();
            }
            Cmd::ClickPage if self.shell.quick() == shell::Omni::Open => {
                // The quick bar is a window of its own over the page: a click on the page reaches the page's view (a
                // child window the e2e never clicks into), so the handler a real click outside runs is called.
                self.quick_close_outside();
            }
            // The chip in the address field, and a choice of Settings' "Page zoom".
            Cmd::Chat(what, path) => match what.as_str() {
                "button" => app.invoke_chat_clicked(),
                "switch" => app.invoke_chat_switched(),
                "row" => app.invoke_chat_row(path.into()),
                "drop" => app.invoke_chat_drop(path.into()),
                "all" => app.invoke_chats_all(),
                "speech" => self.chat.mic.stand_in = Some(path.into()),
                "sweep" => {
                    self.chat_find();
                    self.chat_sweep();
                }
                _ => {
                    let agent = crate::quick_agent::Agent::from_word(&what).unwrap_or_default();
                    self.chat.stand_ins.insert(agent, path.into());
                    // What an earlier run still owes can go now.
                    self.chat_find();
                }
            },
            Cmd::ZoomChip => {
                let (x, w) = (app.get_zoom_x(), app.get_zoom_w());
                click_at(&app, x + w / 2.0, 18.0);
            }
            Cmd::IssuesSend => {
                let (x, w) = (app.get_issues_x(), app.get_issues_w());
                click_at(&app, x + w / 2.0, 18.0);
            }
            Cmd::TermOffer(open) => {
                let (x, y) = (app.get_term_offer_x(), app.get_term_offer_y());
                let (w, h) = (app.get_term_offer_w(), app.get_term_offer_h());
                // The x is the last 22 px of it.
                let at = if open { x + 20.0 } else { x + w - 11.0 };
                click_at(&app, at, y + h / 2.0);
            }
            Cmd::FullEdge(on) => self.full_edge(on),
            Cmd::FullBannerClick => self.full_banner_click(),
            Cmd::Clear(op, i) => app.global::<ClearData>().invoke_act(op.into(), i as i32),
            Cmd::ZoomDefault(i) => app
                .global::<SettingsSections>()
                .invoke_zoom_picked(i as i32),
            // An untouched new tab: the click a person's would be (the view itself takes no click here).
            Cmd::ClickPage
                if self
                    .shell
                    .active()
                    .is_some_and(|a| self.shell.is_untouched(a))
                    && self.win.shown.suggestions.is_empty() =>
            {
                self.apply(vec![UiAct::FocusPage]);
            }
            Cmd::ClickPage => {
                let r = page_rect(&app);
                let scale = app.window().scale_factor();
                let x = (r.x as f32 + r.w as f32 / 2.0) / scale;
                let y = (r.y as f32 + r.h as f32 / 2.0) / scale;
                click_at(&app, x, y);
            }
        }
        // The runner reads `settings.json` as soon as the command is answered.
        settings_writer::flush_within(settings_writer::CLOSE_WITHIN);
        self.cmd_done = id;
        self.sync();
    }

    /// The list's id of the row at place `i` (-1, no row, when there is none).
    fn download_id(&self, i: usize) -> i64 {
        self.shell
            .downloads()
            .items_for(self.shell.downloads_here())
            .nth(i)
            .map_or(-1, |item| item.id)
    }
}
