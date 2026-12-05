//! The extensions' side of the shell (PR 9, spec section 12): the installed list, the extensions page, the
//! install prompt, the toolbar buttons and what the engine is to be told. No engine and no file work here: the
//! shell hands the engine what [`Extensions::take_engine_ops`] gives, and the glue hands the extensions' thread
//! what [`Extensions::take_jobs`] gives (staging, install, file removal, saving the list). Their answers come back
//! through `on_*`.
//!
//! - Start: the folder is swept (what the list does not hold goes), and once the first view exists the engine's own
//!   list is read ([`EngineOp::List`]) and brought in step with ours: a missing extension is added, a switch that
//!   differs is set, and one we do not know is removed (not in the probe's runs). Until that is done, the first
//!   tab waits on `about:blank` (the shell's hold), so no page loads with an extension the person turned off.
//! - Install: the page's field takes a Chrome Web Store link or id, or the path of a folder, `.crx` or `.zip`. The
//!   thread stages it ([`fb_ext::install`]); the prompt shows its name, version and permissions; a yes moves it in
//!   place and the engine adds it. A new version of an installed extension replaces it (the engine's copy is
//!   removed first, then the new folder added).
//! - Disable, enable, pin, remove, options: from the page's rows.
//! - The buttons: one per enabled, pinned extension with an `action`; a click opens its popup in the shell's
//!   overlay view under the button. Badge text and dynamic icons stay inside the engine (WebView2 has no API to
//!   read them), so the buttons show the manifest's icon and title only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fb_ext::install::Staged;
use fb_ext::{Entry, Registry};
use fb_web::{ExtChange, LoadedExtension};

/// What the engine is to be told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineOp {
    List,
    Add(PathBuf),
    Enable(String, bool),
    Remove(String),
}

/// What the extensions' thread is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtJob {
    /// Stage what the person typed (a store link or id, or a path).
    Stage(String),
    /// Move a staged extension into place.
    Commit(Box<Staged>),
    /// Drop a staged folder.
    Discard(PathBuf),
    /// Write the list.
    Save(Registry),
    /// Remove every file of an extension.
    RemoveFiles(String),
    /// Remove one old version's folder.
    RemoveVersion(String, String),
    /// Clear what the list does not hold (at start).
    Sweep(Vec<(String, String)>),
}

/// What the extensions' thread answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtDone {
    Staged(Result<Staged, String>),
    Committed(Result<(Staged, PathBuf), String>),
}

/// The start's bringing in step of the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    /// Not asked yet (no view).
    Waiting,
    /// The engine's list was asked for, or the calls it led to are under way (their number).
    Running(usize),
    Done,
}

/// One toolbar button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    /// The entry's id.
    pub id: String,
    pub title: String,
    /// The icon file (absolute), when the manifest names one.
    pub icon: Option<PathBuf>,
    pub has_popup: bool,
}

/// One row of the extensions page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub pinned: bool,
    pub has_action: bool,
    pub has_options: bool,
    /// The permissions and sites in one line.
    pub permissions: String,
    /// Where it came from, and whether it was signed.
    pub source: String,
    /// The engine has it (its id), or why not yet.
    pub engine_id: Option<String>,
}

/// The install prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    pub source: String,
    pub signed: bool,
    /// It replaces this installed version.
    pub replaces: Option<String>,
}

pub struct Extensions {
    root: PathBuf,
    reg: Registry,
    open: bool,
    /// What the page says under its field (a step under way, a done install, or an error), and whether it is an
    /// error.
    message: Option<(bool, String)>,
    busy: bool,
    staged: Option<Staged>,
    settle: Settle,
    /// The probe's runs keep extensions the list does not know (the probe adds its own).
    keep_unknown: bool,
    /// Folders asked of the engine and not answered yet, with the entry each is for.
    adding: BTreeMap<PathBuf, String>,
    /// Entries whose engine copy is being removed; with a folder to add once it is gone (a new version).
    removing: BTreeMap<String, Option<PathBuf>>,
    /// Engine ids of the start's removals of unknown extensions.
    stray: Vec<String>,
    engine_ops: Vec<EngineOp>,
    jobs: Vec<ExtJob>,
    /// Counts the changes the page and the buttons show.
    generation: u64,
    clock: fn() -> i64,
}

impl Extensions {
    /// The list in `root` (`<profile>\extensions`), as read at start; the sweep is asked for.
    pub fn new(root: PathBuf, reg: Registry, clock: fn() -> i64) -> Self {
        let keep = reg
            .entries
            .iter()
            .map(|e| (e.id.clone(), e.version.clone()))
            .collect();
        Self {
            root,
            reg,
            open: false,
            message: None,
            busy: false,
            staged: None,
            settle: Settle::Waiting,
            keep_unknown: false,
            adding: BTreeMap::new(),
            removing: BTreeMap::new(),
            stray: Vec::new(),
            engine_ops: Vec::new(),
            jobs: vec![ExtJob::Sweep(keep)],
            generation: 1,
            clock,
        }
    }

    /// No list and no folder (a run whose extensions folder could not be named).
    pub fn none() -> Self {
        let mut me = Self::new(PathBuf::new(), Registry::default(), crate::library::now_ms);
        me.jobs.clear();
        me.settle = Settle::Done;
        me
    }

    /// The probe's runs: extensions the list does not know are kept, and nothing waits.
    pub fn keep_unknown(&mut self) {
        self.keep_unknown = true;
    }

    /// The list could not be read whole (set aside, or entries dropped): what the engine has and the folders hold
    /// are kept this run (no removal of unknown extensions, no sweep), so a damaged list never deletes anything.
    pub fn list_damaged(&mut self) {
        self.keep_unknown = true;
        self.jobs.retain(|j| !matches!(j, ExtJob::Sweep(_)));
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn registry(&self) -> &Registry {
        &self.reg
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn changed(&mut self) {
        self.generation += 1;
    }

    fn save(&mut self) {
        self.jobs.push(ExtJob::Save(self.reg.clone()));
        self.changed();
    }

    fn say(&mut self, error: bool, text: impl Into<String>) {
        let text = text.into();
        if error {
            log::warn!("extensions: {text}");
        } else {
            log::info!("extensions: {text}");
        }
        self.message = Some((error, text));
        self.changed();
    }

    pub fn take_engine_ops(&mut self) -> Vec<EngineOp> {
        std::mem::take(&mut self.engine_ops)
    }

    pub fn take_jobs(&mut self) -> Vec<ExtJob> {
        std::mem::take(&mut self.jobs)
    }

    // ---- the start ----

    /// The first tab must wait for the engine to be brought in step (there is something to bring).
    pub fn must_hold(&self) -> bool {
        !self.keep_unknown && self.settle == Settle::Waiting && !self.reg.entries.is_empty()
    }

    pub fn settle(&self) -> Settle {
        self.settle
    }

    /// A view exists: the engine's list is asked for, once.
    pub fn engine_ready(&mut self) {
        if self.settle == Settle::Waiting {
            self.settle = Settle::Running(1);
            self.engine_ops.push(EngineOp::List);
        }
    }

    /// One of the start's calls was answered. True when the start is done now.
    fn settled_one(&mut self) -> bool {
        if let Settle::Running(n) = self.settle {
            if n <= 1 {
                self.settle = Settle::Done;
                return true;
            }
            self.settle = Settle::Running(n - 1);
        }
        false
    }

    /// The start gives up waiting (the engine did not answer in time).
    pub fn give_up(&mut self) {
        if self.settle != Settle::Done {
            self.settle = Settle::Done;
            self.say(
                true,
                "the browser engine did not answer about the extensions in time",
            );
        }
    }

    /// The engine's list: what differs from ours is set right. True when the start is done now.
    pub fn on_list(&mut self, list: Result<Vec<LoadedExtension>, String>) -> bool {
        let list = match list {
            Ok(l) => l,
            Err(why) => {
                self.say(
                    true,
                    format!("the browser engine's list could not be read: {why}"),
                );
                return self.settled_one();
            }
        };
        let mut calls = 0usize;
        let root = self.root.clone();
        for e in &self.reg.entries {
            let theirs = e
                .engine_id
                .as_deref()
                .and_then(|id| list.iter().find(|l| l.id == id));
            match theirs {
                Some(l) if l.enabled != e.enabled => {
                    self.engine_ops
                        .push(EngineOp::Enable(l.id.clone(), e.enabled));
                    calls += 1;
                }
                Some(_) => {}
                None => {
                    let folder = e.folder(&root);
                    self.adding.insert(folder.clone(), e.id.clone());
                    self.engine_ops.push(EngineOp::Add(folder));
                    calls += 1;
                }
            }
        }
        if !self.keep_unknown {
            for l in &list {
                if self.reg.by_engine(&l.id).is_none() {
                    log::info!("extensions: the engine had one the list does not know: removed");
                    self.stray.push(l.id.clone());
                    self.engine_ops.push(EngineOp::Remove(l.id.clone()));
                    calls += 1;
                }
            }
        }
        if let Settle::Running(n) = self.settle {
            self.settle = Settle::Running(n + calls);
        }
        self.changed();
        self.settled_one()
    }

    /// The engine answered an add. False when the folder is not one of ours (the probe's). The bool in the answer
    /// is whether the start is done now.
    pub fn on_added(
        &mut self,
        folder: &str,
        result: &Result<LoadedExtension, String>,
    ) -> Option<bool> {
        let id = self.adding.remove(Path::new(folder))?;
        let mut more = 0usize;
        match result {
            Ok(ext) => {
                let mut disable = None;
                if let Some(e) = self.reg.get_mut(&id) {
                    e.engine_id = Some(ext.id.clone());
                    // The engine fills in a `__MSG_` name from the extension's locales.
                    if !ext.name.is_empty() {
                        e.name = ext.name.clone();
                    }
                    if !e.enabled && ext.enabled {
                        disable = Some(ext.id.clone());
                    }
                }
                if let Some(eid) = disable {
                    self.engine_ops.push(EngineOp::Enable(eid, false));
                    more = 1;
                }
                let name = self
                    .reg
                    .get(&id)
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                if self.busy {
                    self.busy = false;
                    self.say(false, format!("{name} was installed."));
                }
                self.save();
            }
            Err(why) => {
                let name = self
                    .reg
                    .get(&id)
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                self.busy = false;
                self.say(true, format!("{name} could not be loaded: {why}"));
            }
        }
        if let Settle::Running(n) = self.settle {
            self.settle = Settle::Running(n + more);
        }
        Some(self.settled_one())
    }

    /// The engine answered an enable or a remove. The answer is whether the start is done now.
    pub fn on_changed(
        &mut self,
        engine_id: &str,
        change: ExtChange,
        result: Result<(), String>,
    ) -> bool {
        if let Some(i) = self.stray.iter().position(|s| s == engine_id) {
            self.stray.remove(i);
            if let Err(why) = result {
                log::warn!("extensions: an unknown one could not be removed: {why}");
            }
            return self.settled_one();
        }
        let id = self.reg.by_engine(engine_id).map(|e| e.id.clone());
        match (change, id) {
            (ExtChange::Enabled(on), Some(id)) => match result {
                Ok(()) => {
                    if let Some(e) = self.reg.get_mut(&id) {
                        e.enabled = on;
                    }
                    self.save();
                }
                Err(why) => self.say(true, format!("the switch failed: {why}")),
            },
            (ExtChange::Removed, Some(id)) => {
                if let Err(why) = &result {
                    log::warn!("extensions: the engine's remove: {why}");
                }
                match self.removing.remove(&id) {
                    // A new version: its folder is added now that the old copy is gone.
                    Some(Some(folder)) => {
                        if let Some(e) = self.reg.get_mut(&id) {
                            e.engine_id = None;
                        }
                        self.adding.insert(folder.clone(), id);
                        self.engine_ops.push(EngineOp::Add(folder));
                    }
                    // The person removed it: the list forgets it and its files go.
                    Some(None) | None => {
                        if let Some(e) = self.reg.remove(&id) {
                            self.say(false, format!("{} was removed.", e.name));
                        }
                        self.jobs.push(ExtJob::RemoveFiles(id));
                        self.save();
                    }
                }
            }
            (_, None) => {}
        }
        self.settled_one()
    }

    // ---- the page ----

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        if self.open != open {
            self.open = open;
            self.changed();
        }
    }

    pub fn message(&self) -> Option<&(bool, String)> {
        self.message.as_ref()
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// The page's install field: a store link or id, or a path. Nothing while another install is under way.
    pub fn install(&mut self, text: &str) {
        let text = text.trim().trim_matches('"').trim();
        if self.busy || self.staged.is_some() {
            return;
        }
        if text.is_empty() {
            self.say(
                true,
                "Type a Chrome Web Store link or id, or the path of a folder, .crx or .zip file.",
            );
            return;
        }
        self.busy = true;
        self.say(false, "Getting the extension ready...");
        self.jobs.push(ExtJob::Stage(text.to_string()));
    }

    /// The thread staged (or could not stage) an extension: the prompt shows it.
    pub fn on_done(&mut self, done: ExtDone) {
        match done {
            ExtDone::Staged(Ok(s)) => {
                self.busy = false;
                self.message = None;
                self.staged = Some(s);
                self.changed();
            }
            ExtDone::Staged(Err(why)) | ExtDone::Committed(Err(why)) => {
                self.busy = false;
                self.say(true, format!("Not installed: {why}"));
            }
            ExtDone::Committed(Ok((s, folder))) => self.committed(&s, folder),
        }
    }

    /// The prompt's extension, when one waits for a yes.
    pub fn prompt(&self) -> Option<Prompt> {
        let s = self.staged.as_ref()?;
        let m = &s.manifest;
        let mut permissions = m.permissions.clone();
        permissions.extend(
            m.host_permissions
                .iter()
                .map(|h| format!("site access: {h}")),
        );
        for cs in &m.content_scripts {
            for p in &cs.matches {
                let line = format!("runs on: {p}");
                if !permissions.contains(&line) {
                    permissions.push(line);
                }
            }
        }
        Some(Prompt {
            name: m.name.clone(),
            version: m.version.clone(),
            permissions,
            source: s.source.label(),
            signed: s.signed,
            replaces: self.reg.get(&s.id).map(|e| e.version.clone()),
        })
    }

    /// The prompt's Add.
    pub fn confirm(&mut self) {
        if let Some(s) = self.staged.take() {
            self.busy = true;
            self.say(false, format!("Installing {}...", s.manifest.name));
            self.jobs.push(ExtJob::Commit(Box::new(s)));
        }
    }

    /// The prompt's Cancel.
    pub fn cancel(&mut self) {
        if let Some(s) = self.staged.take() {
            self.jobs.push(ExtJob::Discard(s.folder));
            self.message = None;
            self.changed();
        }
    }

    /// The staged extension is in place: the list holds it and the engine is to add it (after the old copy goes,
    /// for a new version).
    fn committed(&mut self, s: &Staged, folder: PathBuf) {
        let m = &s.manifest;
        let entry = Entry {
            id: s.id.clone(),
            engine_id: None,
            name: m.name.clone(),
            version: m.version.clone(),
            enabled: true,
            pinned: m.action.is_some(),
            source: s.source.clone(),
            signed: s.signed,
            installed_ms: (self.clock)(),
            permissions: m.permissions.clone(),
            host_permissions: m.host_permissions.clone(),
            popup: m.popup().map(str::to_string),
            title: m.action_title().to_string(),
            icon: m.action_icon(32),
            options_page: m.options_page.clone(),
        };
        let old = self.reg.put(entry);
        match old {
            Some(old) => {
                if old.version != m.version {
                    self.jobs
                        .push(ExtJob::RemoveVersion(old.id.clone(), old.version.clone()));
                }
                match old.engine_id {
                    Some(eid) => {
                        if let Some(e) = self.reg.get_mut(&s.id) {
                            e.engine_id = Some(eid.clone());
                        }
                        self.removing.insert(s.id.clone(), Some(folder));
                        self.engine_ops.push(EngineOp::Remove(eid));
                    }
                    None => {
                        self.adding.insert(folder.clone(), s.id.clone());
                        self.engine_ops.push(EngineOp::Add(folder));
                    }
                }
            }
            None => {
                self.adding.insert(folder.clone(), s.id.clone());
                self.engine_ops.push(EngineOp::Add(folder));
            }
        }
        self.save();
    }

    /// A row's switch: on or off.
    pub fn toggle(&mut self, id: &str) {
        let Some(e) = self.reg.get(id) else { return };
        let (on, eid) = (!e.enabled, e.engine_id.clone());
        match eid {
            Some(eid) => self.engine_ops.push(EngineOp::Enable(eid, on)),
            None => {
                if let Some(e) = self.reg.get_mut(id) {
                    e.enabled = on;
                }
                if on {
                    let folder = self.reg.get(id).map(|e| e.folder(&self.root));
                    if let Some(folder) = folder {
                        self.adding.insert(folder.clone(), id.to_string());
                        self.engine_ops.push(EngineOp::Add(folder));
                    }
                }
                self.save();
            }
        }
    }

    /// A row's pin: the button shows in the address bar, or not.
    pub fn toggle_pin(&mut self, id: &str) {
        if let Some(e) = self.reg.get_mut(id) {
            e.pinned = !e.pinned;
            self.save();
        }
    }

    /// A row's Remove: the engine's copy goes first, then the list's entry and the files.
    pub fn remove(&mut self, id: &str) {
        let Some(e) = self.reg.get(id) else { return };
        match e.engine_id.clone() {
            Some(eid) => {
                self.removing.insert(id.to_string(), None);
                self.engine_ops.push(EngineOp::Remove(eid));
            }
            None => {
                if let Some(e) = self.reg.remove(id) {
                    self.say(false, format!("{} was removed.", e.name));
                }
                self.jobs.push(ExtJob::RemoveFiles(id.to_string()));
                self.save();
            }
        }
    }

    /// The page of an extension the engine has: `chrome-extension://<engine id>/<page>`.
    pub fn page_url(&self, id: &str, page: &str) -> Option<String> {
        let e = self.reg.get(id)?;
        let eid = e.engine_id.as_deref().filter(|_| e.enabled)?;
        Some(crate::shell::extension_url(eid, page))
    }

    /// A row's Options: the options page's address.
    pub fn options_url(&self, id: &str) -> Option<String> {
        let page = self.reg.get(id)?.options_page.clone()?;
        self.page_url(id, &page)
    }

    /// The page's rows.
    pub fn rows(&self) -> Vec<Row> {
        self.reg
            .entries
            .iter()
            .map(|e| {
                let mut perms = e.permissions.clone();
                perms.extend(e.host_permissions.iter().cloned());
                Row {
                    id: e.id.clone(),
                    name: e.name.clone(),
                    version: e.version.clone(),
                    enabled: e.enabled,
                    pinned: e.pinned,
                    has_action: e.popup.is_some() || !e.title.is_empty(),
                    has_options: e.options_page.is_some(),
                    permissions: if perms.is_empty() {
                        "No permissions".to_string()
                    } else {
                        perms.join(", ")
                    },
                    source: format!(
                        "From {}{}",
                        e.source.label(),
                        if e.signed {
                            ", signature checked"
                        } else {
                            ", unsigned"
                        }
                    ),
                    engine_id: e.engine_id.clone(),
                }
            })
            .collect()
    }

    /// The address bar's buttons: the enabled, pinned extensions the engine has, with an action.
    pub fn buttons(&self) -> Vec<Button> {
        self.reg
            .entries
            .iter()
            .filter(|e| e.enabled && e.pinned && e.engine_id.is_some())
            .filter(|e| e.popup.is_some() || !e.title.is_empty())
            .map(|e| Button {
                id: e.id.clone(),
                title: e.title.clone(),
                icon: e
                    .icon
                    .as_deref()
                    .map(|p| e.folder(&self.root).join(p.trim_start_matches('/'))),
                has_popup: e.popup.is_some(),
            })
            .collect()
    }

    /// The popup page of the button `id`.
    pub fn popup_url(&self, id: &str) -> Option<String> {
        let page = self.reg.get(id)?.popup.clone()?;
        self.page_url(id, &page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fb_ext::Manifest;
    use fb_ext::registry::Source;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const EA: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

    fn clock() -> i64 {
        7
    }

    fn staged(id: &str, version: &str) -> Staged {
        Staged {
            folder: PathBuf::from(format!(r"C:\p\extensions\.staging\{version}")),
            manifest: Manifest::parse(&format!(
                r#"{{"manifest_version":3,"name":"Probe","version":"{version}",
                    "permissions":["storage"],"host_permissions":["<all_urls>"],
                    "content_scripts":[{{"matches":["http://*/*"],"js":["c.js"]}}],
                    "action":{{"default_popup":"popup.html","default_title":"Probe button"}},
                    "options_ui":{{"page":"options.html"}}}}"#
            ))
            .unwrap(),
            id: id.into(),
            signed: true,
            source: Source::Store { id: id.into() },
        }
    }

    fn loaded(id: &str, enabled: bool) -> LoadedExtension {
        LoadedExtension {
            id: id.into(),
            name: "Probe".into(),
            enabled,
        }
    }

    fn installed() -> Extensions {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.engine_ready();
        assert!(!x.on_list(Ok(Vec::new())) || x.settle() == Settle::Done);
        x.take_engine_ops();
        x.install("eimadpbcbfnmbkopoojfekhnkhdbieeh");
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        x.confirm();
        x.on_done(ExtDone::Committed(Ok((
            staged(A, "1.0"),
            PathBuf::from(format!(r"C:\p\extensions\{A}\1.0")),
        ))));
        let folder = format!(r"C:\p\extensions\{A}\1.0");
        assert_eq!(
            x.take_engine_ops(),
            vec![EngineOp::Add(folder.clone().into())]
        );
        x.on_added(&folder, &Ok(loaded(EA, true))).unwrap();
        x.take_jobs();
        x
    }

    #[test]
    fn an_install_stages_prompts_commits_and_adds() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        assert_eq!(x.take_jobs(), vec![ExtJob::Sweep(Vec::new())]);
        x.install("  ");
        assert!(x.message().unwrap().0);
        x.install("\"C:\\x\\ext\"");
        assert_eq!(x.take_jobs(), vec![ExtJob::Stage(r"C:\x\ext".into())]);
        assert!(x.busy());
        // A second install while one runs does nothing.
        x.install("other");
        assert!(x.take_jobs().is_empty());
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        let p = x.prompt().unwrap();
        assert_eq!((p.name.as_str(), p.version.as_str()), ("Probe", "1.0"));
        assert_eq!(
            p.permissions,
            ["storage", "site access: <all_urls>", "runs on: http://*/*"]
        );
        assert!(p.signed && p.replaces.is_none());
        x.confirm();
        assert!(matches!(&x.take_jobs()[..], [ExtJob::Commit(s)] if s.id == A));
        let folder = PathBuf::from(format!(r"C:\p\extensions\{A}\1.0"));
        x.on_done(ExtDone::Committed(Ok((staged(A, "1.0"), folder.clone()))));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Add(folder.clone())]);
        let e = x.registry().get(A).unwrap();
        assert!(e.enabled && e.pinned && e.engine_id.is_none());
        assert_eq!(e.title, "Probe button");
        // Not a button before the engine has it.
        assert!(x.buttons().is_empty());
        x.on_added(folder.to_str().unwrap(), &Ok(loaded(EA, true)));
        assert_eq!(x.registry().get(A).unwrap().engine_id.as_deref(), Some(EA));
        assert_eq!(x.buttons().len(), 1);
        assert_eq!(
            x.popup_url(A).as_deref(),
            Some(format!("chrome-extension://{EA}/popup.html").as_str())
        );
        assert_eq!(
            x.options_url(A).as_deref(),
            Some(format!("chrome-extension://{EA}/options.html").as_str())
        );
        assert!(!x.message().unwrap().0);
        assert!(matches!(x.take_jobs().last(), Some(ExtJob::Save(_))));
        // A folder that is not ours is the probe's.
        assert!(x.on_added(r"C:\other", &Ok(loaded(EA, true))).is_none());
    }

    #[test]
    fn a_cancelled_prompt_drops_the_staged_folder() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.take_jobs();
        x.install("x");
        x.take_jobs();
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        x.cancel();
        assert_eq!(
            x.take_jobs(),
            vec![ExtJob::Discard(PathBuf::from(
                r"C:\p\extensions\.staging\1.0"
            ))]
        );
        assert!(x.prompt().is_none() && x.registry().entries.is_empty());
        x.install("y");
        x.take_jobs();
        x.on_done(ExtDone::Staged(Err("bad".into())));
        assert_eq!(
            x.message().unwrap(),
            &(true, "Not installed: bad".to_string())
        );
    }

    #[test]
    fn disable_enable_pin_and_remove_go_through_the_engine() {
        let mut x = installed();
        x.toggle(A);
        assert_eq!(
            x.take_engine_ops(),
            vec![EngineOp::Enable(EA.into(), false)]
        );
        assert!(x.registry().get(A).unwrap().enabled);
        x.on_changed(EA, ExtChange::Enabled(false), Ok(()));
        assert!(!x.registry().get(A).unwrap().enabled);
        assert!(x.buttons().is_empty() && x.popup_url(A).is_none());
        x.toggle(A);
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Enable(EA.into(), true)]);
        x.on_changed(EA, ExtChange::Enabled(true), Ok(()));
        x.toggle_pin(A);
        assert!(x.buttons().is_empty());
        x.toggle_pin(A);
        assert_eq!(x.buttons().len(), 1);
        x.remove(A);
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Remove(EA.into())]);
        x.take_jobs();
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        assert!(x.registry().entries.is_empty());
        let jobs = x.take_jobs();
        assert!(jobs.contains(&ExtJob::RemoveFiles(A.into())));
    }

    #[test]
    fn a_new_version_removes_the_old_copy_then_adds_and_keeps_the_switch() {
        let mut x = installed();
        x.toggle_pin(A);
        x.install("again");
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.1"))));
        assert_eq!(x.prompt().unwrap().replaces.as_deref(), Some("1.0"));
        x.confirm();
        x.take_jobs();
        let folder = PathBuf::from(format!(r"C:\p\extensions\{A}\1.1"));
        x.on_done(ExtDone::Committed(Ok((staged(A, "1.1"), folder.clone()))));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Remove(EA.into())]);
        assert!(
            x.take_jobs()
                .contains(&ExtJob::RemoveVersion(A.into(), "1.0".into()))
        );
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Add(folder.clone())]);
        assert_eq!(x.registry().entries.len(), 1);
        x.on_added(folder.to_str().unwrap(), &Ok(loaded(EA, true)));
        let e = x.registry().get(A).unwrap();
        assert_eq!(e.version, "1.1");
        assert!(!e.pinned);
    }

    #[test]
    fn the_start_brings_the_engine_in_step() {
        let mut reg = Registry::default();
        let mut on = installed().registry().get(A).unwrap().clone();
        on.enabled = false;
        reg.put(on);
        let b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let mut missing = reg.get(A).unwrap().clone();
        missing.id = b.into();
        missing.engine_id = Some("ffffffffffffffffffffffffffffffff".into());
        missing.enabled = true;
        reg.put(missing);
        let mut x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, clock);
        assert!(x.must_hold());
        x.engine_ready();
        assert_eq!(x.take_engine_ops(), vec![EngineOp::List]);
        let stray = "pppppppppppppppppppppppppppppppp";
        // The engine has A on (it should be off), not B, and one we do not know.
        assert!(!x.on_list(Ok(vec![loaded(EA, true), loaded(stray, true)])));
        let ops = x.take_engine_ops();
        assert_eq!(
            ops,
            vec![
                EngineOp::Enable(EA.into(), false),
                EngineOp::Add(PathBuf::from(format!(r"C:\p\extensions\{b}\1.0"))),
                EngineOp::Remove(stray.into()),
            ]
        );
        assert!(!x.on_changed(EA, ExtChange::Enabled(false), Ok(())));
        assert!(!x.on_changed(stray, ExtChange::Removed, Ok(())));
        let done = x
            .on_added(
                &format!(r"C:\p\extensions\{b}\1.0"),
                &Ok(loaded("gggggggggggggggggggggggggggggggg", true)),
            )
            .unwrap();
        assert!(done);
        assert_eq!(x.settle(), Settle::Done);
        assert!(!x.must_hold());
        // A disabled entry the engine adds anew is switched off again.
        let mut reg = Registry::default();
        let mut off = installed().registry().get(A).unwrap().clone();
        off.enabled = false;
        reg.put(off);
        let mut x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, clock);
        x.engine_ready();
        x.on_list(Ok(Vec::new()));
        let add = x.take_engine_ops();
        let Some(EngineOp::Add(folder)) = add.last() else {
            panic!("{add:?}")
        };
        assert_eq!(
            x.on_added(folder.to_str().unwrap(), &Ok(loaded(EA, true))),
            Some(false)
        );
        assert_eq!(
            x.take_engine_ops(),
            vec![EngineOp::Enable(EA.into(), false)]
        );
        assert!(x.on_changed(EA, ExtChange::Enabled(false), Ok(())));
    }

    #[test]
    fn the_probe_keeps_what_it_added() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.keep_unknown();
        assert!(!x.must_hold());
        x.engine_ready();
        x.take_engine_ops();
        assert!(x.on_list(Ok(vec![loaded(EA, true)])));
        assert!(x.take_engine_ops().is_empty());
    }

    #[test]
    fn a_damaged_list_removes_nothing_and_sweeps_nothing() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.list_damaged();
        assert!(x.take_jobs().is_empty());
        x.engine_ready();
        x.take_engine_ops();
        x.on_list(Ok(vec![loaded(EA, true)]));
        assert!(
            !x.take_engine_ops()
                .iter()
                .any(|op| matches!(op, EngineOp::Remove(_)))
        );
    }
}
