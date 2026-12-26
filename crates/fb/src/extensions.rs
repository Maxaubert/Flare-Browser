//! The extensions' side of the shell (PR 9, spec section 12): the installed list, the extensions page, the
//! install prompt, the toolbar buttons and what the engine is to be told. No engine and no file work here: the
//! shell hands the engine what [`Extensions::take_engine_ops`] gives, and the glue hands the extensions' thread
//! what [`Extensions::take_jobs`] gives (staging, install, file removal, saving the list). Their answers come back
//! through `on_*`.
//!
//! - Start: the folder is swept (what the list does not hold goes), and once the first view exists the engine's own
//!   list is read ([`EngineOp::List`]) and brought in step with ours: a missing extension is added, a switch that
//!   differs is set, and one we do not know is removed (not in the probe's runs; only once the start's adds have
//!   answered, since an add of a folder the engine already has answers with the id it has). Until that is done,
//!   the first tab waits on `about:blank` (the shell's hold), so the first page never loads with an extension the
//!   person turned off. Only the first view is held: a tab opened or switched to during the settle (at most 10 s)
//!   loads at once. Only the start's own calls end the settle; answers to the person's calls meanwhile do not.
//! - Install: the page's field takes a Chrome Web Store link or id, or the path of a folder, `.crx` or `.zip` (store
//!   installs are on in a normal run, Max's yes 2026-12-05; an e2e run has only its local store, or none). The
//!   store's own button on a detail page installs that page's id the same way (PR 14, `crate::store_page`). The
//!   thread stages it ([`fb_ext::install`]); one dialog at a time asks (its name from `_locales`, Chrome's grouped
//!   warnings, a Details list); a yes moves it in place and the engine adds it; the same store version is not asked
//!   again. A new version of an installed extension replaces it (the engine's copy is
//!   removed first, then the new folder added).
//! - Disable, enable, pin, remove, options: from the page's rows.
//! - The buttons: one per enabled, pinned extension with an `action`; a click opens its popup in the shell's
//!   overlay view under the button. Badge text and dynamic icons stay inside the engine (WebView2 has no API to
//!   read them), so the buttons show the manifest's icon and title only.

use std::collections::{BTreeMap, BTreeSet};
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

/// One of the start's own calls to the engine, until it is answered. Answers to other calls (a switch or an
/// install the person made meanwhile) do not end the start.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum StartOp {
    List,
    Add(PathBuf),
    Enable(String),
    Remove(String),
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
    /// The permissions and sites in one line, as the row shows it ("Can use: ...", or that it asks for none).
    pub permissions: String,
    /// Where it came from, and whether it was signed.
    pub source: String,
    /// The engine has it (its id), or why not yet.
    pub engine_id: Option<String>,
    /// Its icon file (absolute), when the manifest names one (PR 12: the page shows it).
    pub icon: Option<PathBuf>,
}

/// The install prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    /// The extension's id (the folder's).
    pub id: String,
    /// Its name, `__MSG_` placeholders filled in from its `_locales` (PR 14).
    pub name: String,
    pub version: String,
    /// What it may do, in Chrome's words, grouped and with no line twice ([`fb_ext::warnings`], PR 14).
    pub warnings: Vec<String>,
    /// The raw list behind the dialog's "Details": the API permissions, then the sites and the pages it runs on.
    pub permissions: Vec<String>,
    pub source: String,
    pub signed: bool,
    /// What the signature check proved, in words ([`signing`]).
    pub signing: String,
    /// It replaces this installed version.
    pub replaces: Option<String>,
    /// Its icon file in the staged folder (the manifest's, about 48 px), when it names one.
    pub icon: Option<PathBuf>,
}

/// What the extensions' dialog over the page asks (PR 14): an install, or a remove from the store's page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asking {
    /// An install: getting the extension ready until its prompt can show.
    Install,
    /// The removal of the installed extension of this id.
    Remove(String),
}

/// What the dialog shows now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogView {
    /// The extension is being fetched and checked.
    Getting,
    /// "Add <name>?" with what it may do.
    Prompt(Prompt),
    /// "Remove <name>?".
    Remove {
        id: String,
        name: String,
        icon: Option<PathBuf>,
    },
    /// The install could not go on: why (the dialog's only button closes it).
    Failed(String),
    /// Not an extension's: the last private window is asked to close with these files under way.
    EndDownloads(Vec<String>),
}

/// The longest file name the question names whole; of a longer one the middle goes.
const FILE_NAME_MAX: usize = 40;

/// What the dialog says about the downloads a close would end.
pub fn end_downloads_text(files: &[String]) -> String {
    if let [file] = files {
        let letters: Vec<char> = file.chars().collect();
        let half = FILE_NAME_MAX / 2;
        let name = if letters.len() > FILE_NAME_MAX {
            let part = |l: &[char]| l.iter().collect::<String>();
            format!(
                "{}\u{2026}{}",
                part(&letters[..half]),
                part(&letters[letters.len() - half + 1..])
            )
        } else {
            file.clone()
        };
        format!(
            "\"{name}\" is still coming in. It ends with the last private window and will not be complete."
        )
    } else {
        format!(
            "{} files are still coming in. They end with the last private window and will not be complete.",
            files.len()
        )
    }
}

/// An extension just installed, for the toolbar's bubble (PR 14).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub id: String,
    pub name: String,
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
    /// Entries whose engine copy is being removed: for a new version, the folder to add once it is gone and the
    /// old version whose folder then goes.
    removing: BTreeMap<String, Option<(PathBuf, Option<String>)>>,
    /// New versions added over the engine's copy of the same id (its saved data stays): the folder asked for,
    /// with the old entry: its version's folder goes once the engine has the new one, and it is put back if the
    /// engine refuses the new one.
    replacing: BTreeMap<PathBuf, Entry>,
    /// Engine ids of the start's removals of unknown extensions.
    stray: Vec<String>,
    /// The start's calls not answered yet.
    start_ops: BTreeSet<StartOp>,
    /// The engine's ids at the start, held until the start's adds are answered: only then is it known which of
    /// them are ours (an add of a folder the engine already had answers with the id it has).
    engine_had: Option<Vec<String>>,
    engine_ops: Vec<EngineOp>,
    jobs: Vec<ExtJob>,
    /// Counts the changes the page and the buttons show.
    generation: u64,
    clock: fn() -> i64,
    /// The dialog over the page (PR 14).
    asking: Option<Asking>,
    /// Why the dialog's install could not go on, shown until it is closed.
    dialog_error: Option<String>,
    /// The install being staged was cancelled: its answer is dropped.
    stage_dropped: bool,
    /// A staging is under way (its `Staged` answer has not come). `busy` also covers the commit and the engine's
    /// add, so a cancel drops a stage only while this is on.
    staging: bool,
    /// The folder the person's install asked the engine to add: only its answer ends the install and raises the
    /// bubble (a row switched on meanwhile does not).
    installing: Option<PathBuf>,
    /// How many stagings were asked for (the e2e: repeated clicks ask once).
    stages: u64,
    /// The last install that ended in the engine, for the bubble (taken once).
    added: Option<Added>,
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
            replacing: BTreeMap::new(),
            stray: Vec::new(),
            start_ops: BTreeSet::new(),
            engine_had: None,
            engine_ops: Vec::new(),
            jobs: vec![ExtJob::Sweep(keep)],
            generation: 1,
            clock,
            asking: None,
            dialog_error: None,
            stage_dropped: false,
            staging: false,
            installing: None,
            stages: 0,
            added: None,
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

    /// The list could not be read whole (missing or set aside and rebuilt from the folders, or entries dropped):
    /// what the engine has and the folders hold are kept this run (no removal of unknown extensions, no sweep), so
    /// a damaged list never deletes anything. The list as read is written at once, so the next start has a whole
    /// one.
    pub fn list_damaged(&mut self) {
        self.keep_unknown = true;
        self.jobs.retain(|j| !matches!(j, ExtJob::Sweep(_)));
        self.jobs.push(ExtJob::Save(self.reg.clone()));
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
            self.start_ops.insert(StartOp::List);
            self.settle = Settle::Running(1);
            self.engine_ops.push(EngineOp::List);
        }
    }

    /// One of the start's calls was answered (nothing when `op` is not one of them). True when the start is done
    /// now.
    fn start_answered(&mut self, op: &StartOp) -> bool {
        let Settle::Running(_) = self.settle else {
            return false;
        };
        self.start_ops.remove(op);
        // The engine's unknown extensions are removed once every add of the start has answered.
        if self.engine_had.is_some() && !self.start_ops.iter().any(|o| matches!(o, StartOp::Add(_)))
        {
            let had = self.engine_had.take().unwrap_or_default();
            for id in had {
                if self.reg.by_engine(&id).is_none() && !self.stray.contains(&id) {
                    log::info!("extensions: the engine had one the list does not know: removed");
                    self.stray.push(id.clone());
                    self.start_ops.insert(StartOp::Remove(id.clone()));
                    self.engine_ops.push(EngineOp::Remove(id));
                }
            }
        }
        if self.start_ops.is_empty() {
            self.settle = Settle::Done;
            return true;
        }
        self.settle = Settle::Running(self.start_ops.len());
        false
    }

    /// The start gives up waiting (the engine did not answer in time).
    pub fn give_up(&mut self) {
        if self.settle != Settle::Done {
            self.settle = Settle::Done;
            self.start_ops.clear();
            self.engine_had = None;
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
                return self.start_answered(&StartOp::List);
            }
        };
        let root = self.root.clone();
        let running = matches!(self.settle, Settle::Running(_));
        for i in 0..self.reg.entries.len() {
            let e = &self.reg.entries[i];
            // The engine's copy: by the id it gave, or (an add whose answer was never saved) by the entry's own
            // id, which is the engine's when the manifest has a key.
            let theirs = e
                .engine_id
                .as_deref()
                .and_then(|id| list.iter().find(|l| l.id == id))
                .or_else(|| {
                    e.engine_id
                        .is_none()
                        .then(|| list.iter().find(|l| l.id == e.id))
                        .flatten()
                });
            match theirs {
                Some(l) => {
                    let (lid, on) = (l.id.clone(), l.enabled);
                    let want = e.enabled;
                    if e.engine_id.is_none() {
                        self.reg.entries[i].engine_id = Some(lid.clone());
                        self.jobs.push(ExtJob::Save(self.reg.clone()));
                    }
                    if on != want {
                        self.engine_ops.push(EngineOp::Enable(lid.clone(), want));
                        if running {
                            self.start_ops.insert(StartOp::Enable(lid));
                        }
                    }
                }
                None => {
                    let folder = e.folder(&root);
                    self.adding.insert(folder.clone(), e.id.clone());
                    self.engine_ops.push(EngineOp::Add(folder.clone()));
                    if running {
                        self.start_ops.insert(StartOp::Add(folder));
                    }
                }
            }
        }
        if !self.keep_unknown && running {
            self.engine_had = Some(list.iter().map(|l| l.id.clone()).collect());
        }
        self.changed();
        self.start_answered(&StartOp::List)
    }

    /// The engine answered an add. False when the folder is not one of ours (the probe's). The bool in the answer
    /// is whether the start is done now.
    pub fn on_added(
        &mut self,
        folder: &str,
        result: &Result<LoadedExtension, String>,
    ) -> Option<bool> {
        let id = self.adding.remove(Path::new(folder))?;
        // A new version added over the old copy: the old version's folder goes once the engine has the new one.
        // After a failed add the engine still runs the old files: they stay, the list shows the old version again
        // and the new folder goes (review of PR 31, 7: the row showed a version the engine did not run).
        if let Some(old) = self.replacing.remove(Path::new(folder)) {
            if result.is_ok() {
                self.jobs.push(ExtJob::RemoveVersion(old.id, old.version));
            } else if self.reg.get(&id).is_some() {
                if let Some(new) = self.reg.put(old)
                    && let Some(e) = self.reg.get(&id)
                    && new.version != e.version
                {
                    self.jobs.push(ExtJob::RemoveVersion(new.id, new.version));
                }
                self.save();
            }
        }
        let op = StartOp::Add(PathBuf::from(folder));
        let of_start = self.start_ops.contains(&op);
        // Only the person's own install ends here: an add for a row switched on meanwhile does not.
        let ours = self.installing.as_deref() == Some(Path::new(folder));
        if ours {
            self.installing = None;
            self.busy = false;
        }
        match result {
            Ok(ext) if self.reg.get(&id).is_none() => {
                // Removed while the add was under way: the engine's copy goes too.
                log::info!("extensions: added after its removal: the engine's copy goes");
                self.engine_ops.push(EngineOp::Remove(ext.id.clone()));
            }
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
                    self.engine_ops.push(EngineOp::Enable(eid.clone(), false));
                    if of_start {
                        self.start_ops.insert(StartOp::Enable(eid));
                    }
                }
                let name = self
                    .reg
                    .get(&id)
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                if ours {
                    self.added = Some(Added {
                        id: id.clone(),
                        name: name.clone(),
                    });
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
                self.say(true, format!("{name} could not be loaded: {why}"));
            }
        }
        Some(self.start_answered(&op))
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
            return self.start_answered(&StartOp::Remove(engine_id.to_string()));
        }
        let id = self.reg.by_engine(engine_id).map(|e| e.id.clone());
        let op = match change {
            ExtChange::Enabled(_) => StartOp::Enable(engine_id.to_string()),
            ExtChange::Removed => StartOp::Remove(engine_id.to_string()),
        };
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
            // The engine was not reached at all, so it still has it: the list does too.
            (ExtChange::Removed, Some(id))
                if result == Err(fb_web::NO_NORMAL_VIEW.to_string())
                    && !matches!(self.removing.get(&id), Some(Some(_))) =>
            {
                self.removing.remove(&id);
                self.say(
                    true,
                    "Not removed. Open a page in a normal window and try again.",
                );
            }
            (ExtChange::Removed, Some(id)) => {
                if let Err(why) = &result {
                    log::warn!("extensions: the engine's remove: {why}");
                }
                match self.removing.remove(&id) {
                    // A new version: its folder is added now that the old copy is gone, and the old version's
                    // folder (no longer held by the engine) goes.
                    Some(Some((folder, old_version))) => {
                        if let Some(e) = self.reg.get_mut(&id) {
                            e.engine_id = None;
                        }
                        if let Some(v) = old_version {
                            self.jobs.push(ExtJob::RemoveVersion(id.clone(), v));
                        }
                        self.adding.insert(folder.clone(), id);
                        self.engine_ops.push(EngineOp::Add(folder));
                    }
                    // The person removed it: the list forgets it and its files go.
                    Some(None) | None => {
                        if let Some(e) = self.reg.remove(&id) {
                            self.say(false, format!("{} was removed.", e.name));
                        }
                        self.forget_asking(&id);
                        self.jobs.push(ExtJob::RemoveFiles(id));
                        self.save();
                    }
                }
            }
            (_, None) => {}
        }
        self.start_answered(&op)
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

    /// The page's install field: a store link or id, or a path. The dialog over the page opens for it (PR 14).
    /// Nothing while another install is under way.
    pub fn install(&mut self, text: &str) {
        let text = text.trim().trim_matches('"').trim();
        self.drop_failed();
        if self.busy || self.staged.is_some() || self.dialog_open() {
            return;
        }
        if text.is_empty() {
            self.say(
                true,
                "Paste a Chrome Web Store link, or type the full path of a folder, .crx or .zip file.",
            );
            return;
        }
        self.busy = true;
        self.staging = true;
        self.stage_dropped = false;
        self.asking = Some(Asking::Install);
        self.dialog_error = None;
        self.stages += 1;
        self.say(false, "Getting the extension ready...");
        self.jobs.push(ExtJob::Stage(text.to_string()));
    }

    /// The store page's own Add button for the store id `id` (PR 14). While the dialog is open (a prompt, or an
    /// install being got ready) another click opens nothing more: one dialog, never a stack of them.
    pub fn install_store(&mut self, id: &str) {
        self.drop_failed();
        if self.dialog_open() {
            return;
        }
        if self.busy {
            self.asking = Some(Asking::Install);
            self.dialog_error =
                Some("Another install is under way. Try again once it has ended.".into());
            self.changed();
            return;
        }
        self.install(id);
    }

    /// The store's button in a private window: the dialog says why nothing is installed there.
    pub fn refuse_private(&mut self) {
        self.drop_failed();
        if !self.dialog_open() {
            self.asking = Some(Asking::Install);
            self.dialog_error = Some(
                "Extensions are off in private windows. Open this page in a normal window to add or remove one."
                    .into(),
            );
            self.changed();
        }
    }

    /// The store page's own Remove button for the installed extension `id`: the dialog asks first.
    pub fn ask_remove(&mut self, id: &str) {
        if !self.dialog_open() && self.reg.get(id).is_some() {
            self.asking = Some(Asking::Remove(id.to_string()));
            self.dialog_error = None;
            self.changed();
        }
    }

    /// The thread staged (or could not stage) an extension: the dialog's prompt shows it.
    pub fn on_done(&mut self, done: ExtDone) {
        if matches!(done, ExtDone::Staged(_)) {
            self.staging = false;
        }
        match done {
            // The dialog was closed while it was got ready: it is dropped, unasked.
            ExtDone::Staged(Ok(s)) if self.stage_dropped => {
                self.stage_dropped = false;
                self.busy = false;
                self.jobs.push(ExtJob::Discard(s.folder));
                self.message = None;
                self.changed();
            }
            ExtDone::Staged(Err(_)) if self.stage_dropped => {
                self.stage_dropped = false;
                self.busy = false;
                self.message = None;
                self.changed();
            }
            // An unsigned package (zip or folder) may claim any id through its manifest key. It never replaces a
            // signed extension: that would hand the signed one's id, and so its data, to unproven code.
            ExtDone::Staged(Ok(s))
                if !s.signed && self.reg.get(&s.id).is_some_and(|e| e.signed) =>
            {
                self.busy = false;
                self.jobs.push(ExtJob::Discard(s.folder));
                self.fail("Not installed: an unsigned package cannot replace a signed extension with the same id.");
            }
            // The same version of a store extension is there already: nothing to ask (PR 14).
            ExtDone::Staged(Ok(s))
                if matches!(s.source, fb_ext::Source::Store { .. })
                    && self
                        .reg
                        .get(&s.id)
                        .is_some_and(|e| e.version == s.manifest.version) =>
            {
                self.busy = false;
                self.jobs.push(ExtJob::Discard(s.folder));
                let name = self
                    .reg
                    .get(&s.id)
                    .map(|e| e.name.clone())
                    .unwrap_or_default();
                self.asking = None;
                self.say(false, format!("{name} is already installed."));
            }
            ExtDone::Staged(Ok(s)) => {
                self.busy = false;
                self.message = None;
                self.staged = Some(s);
                self.asking = Some(Asking::Install);
                self.changed();
            }
            ExtDone::Staged(Err(why)) | ExtDone::Committed(Err(why)) => {
                self.busy = false;
                self.fail(&format!("Not installed: {why}"));
            }
            ExtDone::Committed(Ok((s, folder))) => self.committed(&s, folder),
        }
    }

    /// An install could not go on: the page says why, and so does the dialog while it is open.
    /// A failed install's dialog only tells: a new install takes its place.
    fn drop_failed(&mut self) {
        if self.asking == Some(Asking::Install) && self.dialog_error.is_some() && !self.busy {
            self.asking = None;
            self.dialog_error = None;
        }
    }

    fn fail(&mut self, why: &str) {
        if self.asking == Some(Asking::Install) {
            self.dialog_error = Some(why.to_string());
        }
        self.say(true, why);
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
        let icon = fb_ext::manifest::pick_icon(&m.icons, 48)
            .map(str::to_string)
            .or_else(|| m.action_icon(48))
            .map(|p| s.folder.join(p.trim_start_matches('/')));
        Some(Prompt {
            id: s.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            warnings: fb_ext::warnings::warnings(m),
            permissions,
            source: s.source.label(),
            signed: s.signed,
            signing: signing(&s.source, s.signed, &s.id),
            replaces: self.reg.get(&s.id).map(|e| e.version.clone()),
            icon,
        })
    }

    /// What the dialog over the page shows (None: it is closed).
    pub fn dialog(&self) -> Option<DialogView> {
        match self.asking.as_ref()? {
            Asking::Remove(id) => {
                let e = self.reg.get(id)?;
                Some(DialogView::Remove {
                    id: id.clone(),
                    name: e.name.clone(),
                    icon: self.icon_path(e),
                })
            }
            Asking::Install => Some(match (&self.dialog_error, self.prompt()) {
                (Some(why), _) => DialogView::Failed(why.clone()),
                (None, Some(p)) => DialogView::Prompt(p),
                (None, None) => DialogView::Getting,
            }),
        }
    }

    /// Whether a dialog shows: a remove question for an entry that has gone (removed another way) shows none.
    pub fn dialog_open(&self) -> bool {
        match &self.asking {
            Some(Asking::Remove(id)) => self.reg.get(id).is_some(),
            Some(Asking::Install) => true,
            None => false,
        }
    }

    /// An entry left the list: a remove question about it goes too.
    fn forget_asking(&mut self, id: &str) {
        if matches!(&self.asking, Some(Asking::Remove(a)) if a == id) {
            self.asking = None;
        }
    }

    /// How many stagings were asked for in this run.
    pub fn stages(&self) -> u64 {
        self.stages
    }

    /// The dialog's yes: "Add extension", or "Remove".
    pub fn dialog_confirm(&mut self) {
        match self.asking.take() {
            Some(Asking::Install) if self.dialog_error.is_none() && self.staged.is_some() => {
                self.confirm();
            }
            Some(Asking::Install) if self.dialog_error.is_none() => {
                // Still being got ready: the yes waits for the prompt.
                self.asking = Some(Asking::Install);
            }
            Some(Asking::Remove(id)) => self.remove(&id),
            _ => {}
        }
        self.dialog_error = None;
        self.changed();
    }

    /// The dialog's Cancel (or Escape): a prompt's extension is dropped; one being got ready is dropped when it
    /// comes.
    pub fn dialog_cancel(&mut self) {
        if self.asking.take().is_none() {
            return;
        }
        self.dialog_error = None;
        if self.staged.is_some() {
            self.cancel();
        } else if self.staging {
            // Only a stage under way is dropped: a commit or an engine add (a failed dialog over one) goes on.
            self.stage_dropped = true;
            self.message = None;
        }
        self.changed();
    }

    /// The last install the engine took, for the toolbar's bubble (taken once).
    pub fn take_added(&mut self) -> Option<Added> {
        self.added.take()
    }

    /// Whether the store's extension `id` is installed (the store page's button shows Remove for it).
    pub fn has(&self, id: &str) -> bool {
        self.reg.get(id).is_some()
    }

    /// The prompt's Add.
    pub fn confirm(&mut self) {
        if let Some(s) = self.staged.take() {
            self.asking = None;
            self.busy = true;
            self.say(false, format!("Installing {}...", s.manifest.name));
            self.jobs.push(ExtJob::Commit(Box::new(s)));
        }
    }

    /// The prompt's Cancel.
    pub fn cancel(&mut self) {
        if let Some(s) = self.staged.take() {
            self.asking = None;
            self.jobs.push(ExtJob::Discard(s.folder));
            self.message = None;
            self.changed();
        }
    }
    /// The staged extension is in place: the list holds it and the engine is to add it (after the old copy goes,
    /// for a new version).
    fn committed(&mut self, s: &Staged, folder: PathBuf) {
        let m = &s.manifest;
        let entry = Entry::from_manifest(&s.id, m, s.source.clone(), s.signed, (self.clock)());
        self.installing = Some(folder.clone());
        let old = self.reg.put(entry);
        match old {
            Some(old) => {
                let old_version = (old.version != m.version).then(|| old.version.clone());
                match old.engine_id.clone() {
                    // The engine's id is the folder id (the manifest has a key, made if need be): the new copy is
                    // added over the old one, so the engine keeps the extension's saved data. A remove first would
                    // wipe it. The old version's folder goes once the engine has the new one.
                    Some(eid) if eid == s.id => {
                        if let Some(e) = self.reg.get_mut(&s.id) {
                            e.engine_id = Some(eid);
                        }
                        if old_version.is_some() {
                            self.replacing.insert(folder.clone(), old.clone());
                        }
                        self.adding.insert(folder.clone(), s.id.clone());
                        self.engine_ops.push(EngineOp::Add(folder));
                    }
                    // The engine's old copy goes first; the old version's folder goes once it has.
                    Some(eid) => {
                        if let Some(e) = self.reg.get_mut(&s.id) {
                            e.engine_id = Some(eid.clone());
                        }
                        self.removing
                            .insert(s.id.clone(), Some((folder, old_version)));
                        self.engine_ops.push(EngineOp::Remove(eid));
                    }
                    None => {
                        if let Some(v) = old_version {
                            self.jobs.push(ExtJob::RemoveVersion(old.id.clone(), v));
                        }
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

    /// Sets a button's pin (PR 30: the toolbar's menu and the settings page's Toolbar section).
    pub fn set_pin(&mut self, id: &str, on: bool) {
        if let Some(e) = self.reg.get_mut(id)
            && e.pinned != on
        {
            e.pinned = on;
            self.save();
        }
    }

    /// The extensions with a toolbar button (an action in the manifest), for the Toolbar section (PR 30).
    pub fn toolbar_tools(&self) -> Vec<crate::toolbar::ExtTool> {
        self.reg
            .entries
            .iter()
            .filter(|e| e.has_action)
            .map(|e| crate::toolbar::ExtTool {
                id: e.id.clone(),
                name: e.name.clone(),
                pinned: e.pinned,
                enabled: e.enabled,
                icon: self.icon_path(e),
            })
            .collect()
    }

    /// A row's Remove: the engine's copy goes first, then the list's entry and the files.
    pub fn remove(&mut self, id: &str) {
        let Some(e) = self.reg.get(id) else { return };
        match e.engine_id.clone() {
            Some(eid) => {
                // An update waiting for the old copy to go adds nothing now: the install it was ends here, else
                // no other could start for the rest of the run (audit 2026-12-13, 23).
                if let Some(Some((folder, _))) = self.removing.insert(id.to_string(), None)
                    && self.installing.as_ref() == Some(&folder)
                {
                    self.installing = None;
                    self.busy = false;
                    self.changed();
                }
                self.engine_ops.push(EngineOp::Remove(eid));
            }
            None => {
                if let Some(e) = self.reg.remove(id) {
                    self.say(false, format!("{} was removed.", e.name));
                }
                self.forget_asking(id);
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
                    has_action: e.has_action,
                    has_options: e.options_page.is_some(),
                    permissions: if perms.is_empty() {
                        "Asks for no permissions".to_string()
                    } else {
                        format!("Can use: {}", perms.join(", "))
                    },
                    source: format!(
                        "From {}, {}",
                        e.source.label(),
                        signing(&e.source, e.signed, &e.id)
                    ),
                    engine_id: e.engine_id.clone(),
                    icon: self.icon_path(e),
                }
            })
            .collect()
    }

    /// An entry's icon file in its folder, when its manifest names one.
    fn icon_path(&self, e: &fb_ext::registry::Entry) -> Option<PathBuf> {
        e.icon
            .as_deref()
            .map(|p| e.folder(&self.root).join(p.trim_start_matches('/')))
    }

    /// The address bar's buttons: the enabled, pinned extensions the engine has, with an action.
    pub fn buttons(&self) -> Vec<Button> {
        self.reg
            .entries
            .iter()
            .filter(|e| e.enabled && e.pinned && e.engine_id.is_some())
            .filter(|e| e.has_action)
            .map(|e| Button {
                id: e.id.clone(),
                title: e.title.clone(),
                icon: self.icon_path(e),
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

/// What the signature check proved, in words: a store package's proves it is the store's extension of that id; a
/// signed file's proves only that it matches its own key (anyone can make a key).
pub fn signing(source: &fb_ext::Source, signed: bool, id: &str) -> String {
    match (signed, source) {
        (true, fb_ext::Source::Store { .. }) => "signature checked".to_string(),
        (true, _) => format!("self-signed package, id {id}"),
        (false, _) => "unsigned".to_string(),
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
    fn an_unsigned_package_never_replaces_a_signed_extension() {
        let mut x = installed();
        x.install("spoof.zip");
        x.take_jobs();
        let mut s = staged(A, "9.0");
        s.signed = false;
        let folder = s.folder.clone();
        x.on_done(ExtDone::Staged(Ok(s)));
        assert!(x.prompt().is_none() && !x.busy());
        assert!(x.message().unwrap().0);
        assert_eq!(x.take_jobs(), vec![ExtJob::Discard(folder)]);
        assert_eq!(x.registry().get(A).unwrap().version, "1.0");
        // A signed new version still replaces it.
        x.install("again");
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.1"))));
        assert_eq!(x.prompt().unwrap().replaces.as_deref(), Some("1.0"));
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
    fn a_failed_dialog_closed_during_a_commit_does_not_drop_the_next_install() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.take_jobs();
        x.install_store(A);
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        x.dialog_confirm();
        assert!(x.busy() && !x.dialog_open());
        // The store's button again before the engine answers: the dialog says another install is under way.
        x.install_store(A);
        assert!(matches!(x.dialog(), Some(DialogView::Failed(_))));
        x.dialog_cancel();
        assert!(!x.dialog_open());
        let folder = PathBuf::from(format!(r"C:\p\extensions\{A}\1.0"));
        x.on_done(ExtDone::Committed(Ok((staged(A, "1.0"), folder.clone()))));
        x.on_added(folder.to_str().unwrap(), &Ok(loaded(EA, true)));
        assert!(!x.busy());
        assert_eq!(x.take_added().map(|a| a.id).as_deref(), Some(A));
        // The next install's prompt shows: its stage is not dropped.
        x.install_store("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        x.on_done(ExtDone::Staged(Ok(staged(A, "2.0"))));
        assert!(matches!(x.dialog(), Some(DialogView::Prompt(p)) if p.version == "2.0"));
        assert!(!x.busy());
    }

    #[test]
    fn a_cancel_while_staging_drops_that_stage_only() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.take_jobs();
        x.install_store(A);
        x.dialog_cancel();
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        assert!(!x.dialog_open() && !x.busy() && x.prompt().is_none());
        assert!(matches!(&x.take_jobs()[..], [.., ExtJob::Discard(_)]));
        x.install_store(A);
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        assert!(matches!(x.dialog(), Some(DialogView::Prompt(_))));
    }

    #[test]
    fn a_failed_install_dialog_is_replaced_by_the_next_install() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.take_jobs();
        x.install_store(A);
        x.on_done(ExtDone::Staged(Err("offline".into())));
        assert!(
            matches!(x.dialog(), Some(DialogView::Failed(why)) if why == "Not installed: offline")
        );
        let before = x.stages();
        x.install_store(A);
        assert_eq!(x.stages(), before + 1);
        assert!(matches!(x.dialog(), Some(DialogView::Getting)));
        // The same from the extensions page's field.
        x.on_done(ExtDone::Staged(Err("offline".into())));
        x.install("again");
        assert_eq!(x.stages(), before + 2);
        assert!(matches!(x.dialog(), Some(DialogView::Getting)));
    }

    #[test]
    fn a_remove_question_goes_when_its_extension_goes_another_way() {
        let mut x = installed();
        x.ask_remove(A);
        assert!(matches!(x.dialog(), Some(DialogView::Remove { .. })));
        // Removed by another path (the page's row) while the question is up.
        x.remove(A);
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        assert!(x.dialog().is_none() && !x.dialog_open());
        // The store's button works again.
        x.install_store(A);
        assert!(matches!(x.dialog(), Some(DialogView::Getting)));
    }

    /// Audit 2026-12-13, 23: the engine's id of `installed` is not the folder id, so an update removes the old
    /// copy first. A Remove in that gap left the install busy until a restart.
    #[test]
    fn a_remove_that_did_not_reach_the_engine_keeps_the_extension() {
        let mut x = installed();
        let id = x.registry().entries[0].id.clone();
        x.remove(&id);
        x.take_engine_ops();
        x.take_jobs();
        let failed = Err(fb_web::NO_NORMAL_VIEW.to_string());
        x.on_changed(EA, ExtChange::Removed, failed);
        assert!(x.has(&id) && x.take_jobs().is_empty());
        assert!(x.message().is_some_and(|(error, _)| *error));
        // The next try works.
        x.remove(&id);
        assert_eq!(x.take_engine_ops(), [EngineOp::Remove(EA.into())]);
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        assert!(!x.has(&id));
    }

    #[test]
    fn a_remove_while_an_update_waits_for_the_old_copy_ends_the_install() {
        let mut x = installed();
        x.install("update.zip");
        x.on_done(ExtDone::Staged(Ok(staged(A, "2.0"))));
        x.confirm();
        let folder = PathBuf::from(format!(r"C:\p\extensions\{A}\2.0"));
        x.on_done(ExtDone::Committed(Ok((staged(A, "2.0"), folder))));
        assert!(x.busy());
        x.remove(A);
        assert!(!x.busy());
        x.take_jobs();
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        assert!(x.registry().get(A).is_none() && !x.busy());
        x.take_jobs();
        x.install("other");
        assert_eq!(x.take_jobs(), vec![ExtJob::Stage("other".into())]);
    }

    #[test]
    fn a_row_switched_on_during_an_install_raises_no_bubble_and_ends_nothing() {
        let mut x = installed();
        x.take_added();
        x.install("other");
        x.on_done(ExtDone::Staged(Ok(staged(
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "3.0",
        ))));
        x.confirm();
        let folder = PathBuf::from(r"C:\p\extensions\bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\3.0");
        x.on_done(ExtDone::Committed(Ok((
            staged("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "3.0"),
            folder.clone(),
        ))));
        x.take_engine_ops();
        // A row's add (not the install's) answers first.
        let row = PathBuf::from(r"C:\p\extensions\row");
        x.adding.insert(row.clone(), A.into());
        x.on_added(row.to_str().unwrap(), &Ok(loaded(EA, true)));
        assert!(x.busy() && x.take_added().is_none());
        x.on_added(
            folder.to_str().unwrap(),
            &Ok(loaded("ffffffffffffffffffffffffffffffff", true)),
        );
        assert!(!x.busy());
        assert_eq!(
            x.take_added().map(|a| a.id).as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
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
        // The old version's folder stays while the engine may still hold it.
        assert!(
            !x.take_jobs()
                .iter()
                .any(|j| matches!(j, ExtJob::RemoveVersion(..)))
        );
        x.on_changed(EA, ExtChange::Removed, Ok(()));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Add(folder.clone())]);
        assert!(
            x.take_jobs()
                .contains(&ExtJob::RemoveVersion(A.into(), "1.0".into()))
        );
        assert_eq!(x.registry().entries.len(), 1);
        x.on_added(folder.to_str().unwrap(), &Ok(loaded(EA, true)));
        let e = x.registry().get(A).unwrap();
        assert_eq!(e.version, "1.1");
        assert!(!e.pinned);
    }

    /// Audit 2026-12-07 finding 8: when the engine's id is the folder id (a key, made if need be), a new version
    /// is added over the old copy with no remove first, so the engine keeps the extension's saved data. The old
    /// version's folder goes only once the engine has the new one.
    #[test]
    fn a_new_version_with_the_same_engine_id_is_added_over_the_old_copy() {
        let mut x = installed();
        x.reg.get_mut(A).unwrap().engine_id = Some(A.into());
        x.install("again");
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.1"))));
        x.confirm();
        x.take_jobs();
        let folder = PathBuf::from(format!(r"C:\p\extensions\{A}\1.1"));
        x.on_done(ExtDone::Committed(Ok((staged(A, "1.1"), folder.clone()))));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Add(folder.clone())]);
        assert!(
            !x.take_jobs()
                .iter()
                .any(|j| matches!(j, ExtJob::RemoveVersion(..)))
        );
        assert_eq!(x.registry().get(A).unwrap().engine_id.as_deref(), Some(A));
        x.on_added(folder.to_str().unwrap(), &Ok(loaded(A, true)));
        assert!(
            x.take_jobs()
                .contains(&ExtJob::RemoveVersion(A.into(), "1.0".into()))
        );
        let e = x.registry().get(A).unwrap();
        assert_eq!(
            (e.version.as_str(), e.engine_id.as_deref()),
            ("1.1", Some(A))
        );
        assert!(!x.busy());

        // A failed add keeps the old version's folder: the engine may still run its files.
        x.install("again");
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.2"))));
        x.confirm();
        let folder = PathBuf::from(format!(r"C:\p\extensions\{A}\1.2"));
        x.on_done(ExtDone::Committed(Ok((staged(A, "1.2"), folder.clone()))));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Add(folder.clone())]);
        x.take_jobs();
        x.on_added(folder.to_str().unwrap(), &Err("no".into()));
        // Review of PR 31, 7: the list shows the version the engine still runs, and the refused folder goes.
        assert_eq!(
            x.take_jobs()
                .into_iter()
                .filter(|j| matches!(j, ExtJob::RemoveVersion(..)))
                .collect::<Vec<_>>(),
            vec![ExtJob::RemoveVersion(A.into(), "1.2".into())]
        );
        assert!(x.replacing.is_empty());
        let e = x.registry().get(A).unwrap();
        assert_eq!(
            (e.version.as_str(), e.engine_id.as_deref()),
            ("1.1", Some(A))
        );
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
        // The unknown one is removed only once the start's adds have answered.
        assert_eq!(
            ops,
            vec![
                EngineOp::Enable(EA.into(), false),
                EngineOp::Add(PathBuf::from(format!(r"C:\p\extensions\{b}\1.0"))),
            ]
        );
        assert!(!x.on_changed(EA, ExtChange::Enabled(false), Ok(())));
        let done = x
            .on_added(
                &format!(r"C:\p\extensions\{b}\1.0"),
                &Ok(loaded("gggggggggggggggggggggggggggggggg", true)),
            )
            .unwrap();
        assert!(!done);
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Remove(stray.into())]);
        assert!(x.on_changed(stray, ExtChange::Removed, Ok(())));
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
        // No sweep; the list as read is written, so the next start reads a whole one.
        assert_eq!(x.take_jobs(), vec![ExtJob::Save(Registry::default())]);
        x.engine_ready();
        x.take_engine_ops();
        x.on_list(Ok(vec![loaded(EA, true)]));
        assert!(
            !x.take_engine_ops()
                .iter()
                .any(|op| matches!(op, EngineOp::Remove(_)))
        );
    }

    /// A list with `A` (engine id `engine`, on) and nothing else, its start not begun.
    fn started_with(engine: Option<&str>) -> Extensions {
        let mut reg = Registry::default();
        let mut e = installed().registry().get(A).unwrap().clone();
        e.engine_id = engine.map(str::to_string);
        reg.put(e);
        let mut x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, clock);
        x.take_jobs();
        x.engine_ready();
        x.take_engine_ops();
        x
    }

    #[test]
    fn an_add_whose_answer_was_never_saved_is_matched_by_its_key_not_added_and_removed() {
        // A keyed extension: the engine's id is the entry's own. The app ended between the add and the save.
        let mut x = started_with(None);
        assert!(x.on_list(Ok(vec![loaded(A, true)])));
        assert!(x.take_engine_ops().is_empty());
        assert_eq!(x.registry().get(A).unwrap().engine_id.as_deref(), Some(A));
        assert!(matches!(x.take_jobs().last(), Some(ExtJob::Save(_))));
        assert_eq!(x.settle(), Settle::Done);
    }

    #[test]
    fn an_unkeyed_copy_the_engine_has_is_added_again_and_never_removed_as_unknown() {
        // Without a key the engine's id comes from the folder: the add answers with the id it already has.
        let mut x = started_with(None);
        assert!(!x.on_list(Ok(vec![loaded(EA, true)])));
        let folder = format!(r"C:\p\extensions\{A}\1.0");
        assert_eq!(
            x.take_engine_ops(),
            vec![EngineOp::Add(PathBuf::from(&folder))]
        );
        assert_eq!(x.on_added(&folder, &Ok(loaded(EA, true))), Some(true));
        assert!(x.take_engine_ops().is_empty(), "no stray remove");
        assert_eq!(x.registry().get(A).unwrap().engine_id.as_deref(), Some(EA));
    }

    #[test]
    fn an_answer_to_the_persons_own_call_does_not_end_the_start() {
        let mut reg = Registry::default();
        reg.put(installed().registry().get(A).unwrap().clone());
        let b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let mut missing = reg.get(A).unwrap().clone();
        missing.id = b.into();
        missing.engine_id = None;
        reg.put(missing);
        let mut x = Extensions::new(PathBuf::from(r"C:\p\extensions"), reg, clock);
        x.engine_ready();
        x.take_engine_ops();
        assert!(!x.on_list(Ok(vec![loaded(EA, true)])));
        x.take_engine_ops();
        // The person turns A off while B's add is under way: its answer is not the start's.
        x.toggle(A);
        assert_eq!(
            x.take_engine_ops(),
            vec![EngineOp::Enable(EA.into(), false)]
        );
        assert!(!x.on_changed(EA, ExtChange::Enabled(false), Ok(())));
        assert!(matches!(x.settle(), Settle::Running(1)));
        let folder = format!(r"C:\p\extensions\{b}\1.0");
        assert_eq!(
            x.on_added(
                &folder,
                &Ok(loaded("gggggggggggggggggggggggggggggggg", true))
            ),
            Some(true)
        );
        assert_eq!(x.settle(), Settle::Done);
    }

    #[test]
    fn a_remove_while_the_add_is_under_way_removes_the_engines_copy_too() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        x.install("x");
        x.on_done(ExtDone::Staged(Ok(staged(A, "1.0"))));
        x.confirm();
        let folder = format!(r"C:\p\extensions\{A}\1.0");
        x.on_done(ExtDone::Committed(Ok((
            staged(A, "1.0"),
            PathBuf::from(&folder),
        ))));
        x.take_engine_ops();
        x.remove(A);
        assert!(x.registry().entries.is_empty());
        x.on_added(&folder, &Ok(loaded(EA, true)));
        assert_eq!(x.take_engine_ops(), vec![EngineOp::Remove(EA.into())]);
        assert!(x.registry().entries.is_empty());
    }

    #[test]
    fn an_extension_without_an_action_gets_no_pin_and_no_button() {
        let mut x = Extensions::new(
            PathBuf::from(r"C:\p\extensions"),
            Registry::default(),
            clock,
        );
        let mut s = staged(A, "1.0");
        s.manifest = Manifest::parse(
            r#"{"manifest_version":3,"name":"Plain","version":"1.0","content_scripts":[{"matches":["http://*/*"],"js":["c.js"]}]}"#,
        )
        .unwrap();
        x.install("x");
        x.on_done(ExtDone::Staged(Ok(s.clone())));
        x.confirm();
        let folder = format!(r"C:\p\extensions\{A}\1.0");
        x.on_done(ExtDone::Committed(Ok((s, PathBuf::from(&folder)))));
        x.on_added(&folder, &Ok(loaded(EA, true)));
        let row = &x.rows()[0];
        assert!(!row.has_action && !row.pinned);
        // Even pinned by hand, it has no button.
        x.toggle_pin(A);
        assert!(x.buttons().is_empty());
    }

    #[test]
    fn only_a_store_package_is_called_signature_checked() {
        let store = Source::Store { id: A.into() };
        let file = Source::File {
            path: r"C:\x.crx".into(),
        };
        assert_eq!(signing(&store, true, A), "signature checked");
        assert_eq!(
            signing(&file, true, A),
            format!("self-signed package, id {A}")
        );
        assert_eq!(signing(&file, false, A), "unsigned");
    }
}
