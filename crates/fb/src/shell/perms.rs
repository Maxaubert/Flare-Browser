//! Permission questions and screen capture.

use super::*;

impl Shell {
    // ---- site permissions (look pick 16A) ----

    /// The permission answers decided so far go to the engine.
    pub(super) fn flush_perms(&mut self) {
        for (id, allow) in self.perms.take_answers() {
            self.web.answer_permission(id, allow);
        }
    }

    /// The drawer's button (0 Allow once, 1 Allow always, 2 Block) for the question of the tab in front.
    pub fn permission_choose(&mut self, button: i32) {
        let (Some(choice), Some(tab)) = (
            Choice::from_index(button),
            self.perm_tab().map(String::from),
        ) else {
            return;
        };
        if let Some(id) = self.perms.front_request(&tab).map(|r| r.id) {
            // Clickjacking guard: the drawer must have shown this very question for `perm_guard`.
            if !self.perm_guard.is_zero() {
                match self.perm_shown.get() {
                    Some((shown, since)) if shown == id && since.elapsed() >= self.perm_guard => {}
                    _ => return,
                }
            }
            self.perms.choose(id, choice);
            self.flush_perms();
        }
    }

    /// The tab whose question the drawer shows: the focused pane's first, else another visible pane's.
    pub(super) fn perm_tab(&self) -> Option<&str> {
        if let Some(g) = &self.win.glance {
            return Some(g.tab.as_str());
        }
        let active = self.active()?;
        if self.perms.front_request(active).is_some() || !self.front_in_split() {
            return Some(active);
        }
        self.win
            .tabs
            .tabs()
            .iter()
            .map(|t| t.id.as_str())
            .find(|id| self.is_visible(id) && self.perms.front_request(id).is_some())
            .or(Some(active))
    }

    /// Notes which question the drawer shows now (called as the view is built): a new question starts the clock.
    pub(super) fn note_perm_shown(&self, open: bool) {
        let front = if open {
            self.perm_tab()
                .and_then(|t| self.perms.front_request(t))
                .map(|r| r.id)
        } else {
            None
        };
        match (front, self.perm_shown.get()) {
            (None, _) => self.perm_shown.set(None),
            (Some(id), Some((seen, _))) if seen == id => {}
            (Some(id), _) => self.perm_shown.set(Some((id, Instant::now()))),
        }
    }

    /// Sets where "in use" comes from (the registry one in normal runs).
    pub fn set_capture_source(&mut self, source: Box<dyn fb_win::capture_use::CaptureSource>) {
        self.capture = source;
        self.capture_at = None;
    }

    /// Reads Windows' answer once a second, only while a tab holds a camera or microphone grant; with none held
    /// nothing is read and the sign is off. True when the chip changed.
    pub(super) fn capture_tick(&mut self, now: Instant) -> bool {
        use fb_win::capture_use::Device;
        if !self.perms.holds_live() {
            self.capture_at = None;
            return self.perms.set_open_now(false, false);
        }
        if self
            .capture_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1))
        {
            return false;
        }
        self.capture_at = Some(now);
        let camera = self.capture.in_use(Device::Camera);
        let mic = self.capture.in_use(Device::Microphone);
        self.perms.set_open_now(camera, mic)
    }

    // ---- the address field's icons and their menu ----

    /// The e2e's look at the last settled question.
    pub fn last_permission_answer(&self) -> (u32, Option<(fb_web::PermissionKind, bool)>) {
        self.perms.last_answer()
    }

    /// The page of `tab` is now at `url` (None: its process ended): the icon menu of another site is gone for good,
    /// not only hidden until the page comes back.
    pub(super) fn site_menu_moved(&mut self, tab: &str, url: Option<&str>) {
        let origin = url.and_then(fb_web::walls::origin_of);
        if self.shown_tab() == Some(tab)
            && self
                .win
                .site_menu
                .as_ref()
                .is_some_and(|p| Some(&p.origin) != origin.as_ref())
        {
            self.close_site_menu();
        }
    }

    /// The origin of the page the person looks at (a link popup's, else the front tab's; None: not a web page): of the document that runs (its committed address), not
    /// of one still on its way, whose address the field already shows.
    pub(super) fn front_origin(&self) -> Option<String> {
        if self.internal_page().is_some() {
            return None;
        }
        let page = self.pages.get(self.shown_tab()?)?;
        let url = if page.committed.is_empty() {
            &page.url
        } else {
            &page.committed
        };
        fb_web::walls::origin_of(url)
    }

    /// The icons in the address field: the front page's site's.
    pub(super) fn site_permissions(&self) -> Vec<SiteItem> {
        match (self.shown_tab(), self.front_origin()) {
            (Some(tab), Some(origin)) => self.perms.site(tab, &origin),
            _ => Vec::new(),
        }
    }

    /// A click on the address field's icon at `index`: its menu, over the live page.
    pub fn open_site_menu(&mut self, index: usize) {
        let (Some(origin), Some(item)) = (
            self.front_origin(),
            self.site_permissions().get(index).copied(),
        ) else {
            return;
        };
        self.close_menu();
        self.close_bookmark_menu();
        self.end_suggest();
        self.menu_opens();
        self.win.site_menu = Some(SitePanel::new(origin, SiteStep::Permission(item.kind)));
        self.follow_overlay(Instant::now());
    }

    /// The open icon menu's rows and their marks, while the page in front is still that site's.
    pub(super) fn site_menu(&self) -> Option<SiteMenu> {
        let panel = self.win.site_menu.as_ref()?;
        if self.front_origin().as_ref() != Some(&panel.origin) {
            return None;
        }
        let SiteStep::Permission(kind) = panel.step else {
            return Some(self.site_card_menu(panel));
        };
        // Forgotten meanwhile: the menu has nothing to say.
        let item = self
            .site_permissions()
            .into_iter()
            .find(|i| i.kind == kind)?;
        let mark = |on: bool| if on { "check" } else { "" };
        let note = if item.granted {
            "Block or Ask reloads page"
        } else {
            "Reload if it does not retry"
        };
        let mut menu = SiteMenu {
            items: vec![
                item.label(),
                "Allow".into(),
                "Block".into(),
                "Ask next time".into(),
                note.into(),
            ],
            glyphs: vec![
                "head",
                mark(item.saved == Some(true)),
                mark(item.saved == Some(false)),
                mark(item.saved.is_none()),
                "note",
            ],
            wide: false,
        };
        if self.win.private {
            menu.items.push("For this private tab only".into());
            menu.glyphs.push("note");
        }
        Some(menu)
    }

    /// The icon menu closes with no pick.
    pub fn close_site_menu(&mut self) {
        if self.win.site_menu.take().is_some() {
            self.follow_overlay(Instant::now());
        }
    }

    /// A row of the icon menu (1 Allow, 2 Block, 3 Ask next time), or of the site card. A tab that loses a grant is loaded
    /// again.
    pub fn site_menu_pick(&mut self, row: usize) {
        if (self.win.site_menu.as_ref()).is_some_and(|p| !matches!(p.step, SiteStep::Permission(_)))
        {
            return self.site_card_pick(row);
        }
        let setting = match row {
            1 => Setting::Allow,
            2 => Setting::Block,
            3 => Setting::Ask,
            _ => return,
        };
        // Only for the site the menu was opened on and still names.
        let open = self.site_menu().and(self.win.site_menu.clone());
        self.close_site_menu();
        let Some(SitePanel {
            origin,
            step: SiteStep::Permission(kind),
            ..
        }) = open
        else {
            return;
        };
        let reload = if self.win.private {
            let tab = self.shown_tab().unwrap_or_default().to_string();
            let lost = self.perms.set_in_tab(&tab, &origin, kind, setting);
            if lost { vec![tab] } else { Vec::new() }
        } else {
            self.perms.set(&origin, kind, setting)
        };
        for tab in reload {
            if self.has_view(&tab) {
                self.web.go(&tab, Nav::Reload);
            }
        }
        self.flush_perms();
    }
}
