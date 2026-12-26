//! The downloads list as the window sees it (PR 6, spec section 8). Pure, as `library.rs` is: it never touches
//! the engine or the store. The shell hands it what the engine says; what the store is to keep is queued as
//! [`StoreOp`]s that the glue hands to the store's thread.
//!
//! - A download the engine starts gets a file in the downloads folder: its proposed name cleaned
//!   ([`clean_file_name`]) and made unique ([`unique_path`]) against the disk and the downloads under way, so two
//!   at once never get one name. The engine writes its partial file itself and renames it at the end.
//! - Its row is written when it starts and at each change of state, never per byte.
//! - The speed is smoothed from the bytes the engine reports and the time between them.
//! - Rows a previous run left running or paused (the app was killed, or quit while they ran) load as
//!   interrupted: a download never goes on across runs in v1.

use std::path::{Path, PathBuf};

use fb_store::{DownloadRow, Read, Write};
use fb_web::{DownloadControl, DownloadState};

use crate::library::StoreOp;

/// The token of the store's answer with the downloads list (the library's tokens count up from 1).
pub const DOWNLOADS_TOKEN: u64 = u64::MAX;
/// The most rows the list reads at the start.
pub const LIST_MAX: usize = 300;
/// The longest file name given (in characters, the extension included).
pub const FILE_NAME_MAX: usize = 150;
/// The most numbered copies tried (`name (1).ext` and on) before a time stamp is used.
pub const COPIES_MAX: u32 = 100;
/// A name used when nothing of the proposed one is left.
pub const FALLBACK_NAME: &str = "download";
/// The speed is measured over at least this long (ms).
const SAMPLE_MS: i64 = 250;

/// The folder downloads go to: the person's Downloads folder (`known`, asked only outside a test), or under
/// `--e2e` only the test profile's own folder, never a fallback (a test never writes to the real Downloads).
pub fn downloads_folder_for(
    e2e: bool,
    profile: &Path,
    known: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    if e2e {
        Some(profile.join(fb_win::names::E2E_DOWNLOADS_FOLDER))
    } else {
        known()
    }
}

/// A file name from what a page or a server proposes: only its last part (no folder), with no character
/// Windows refuses (`<>:"/\|?*`, control characters), no character that turns text around (a name like
/// `photo<U+202E>gpj.exe` shows as `photoexe.jpg`), no dots or spaces at its ends, never a device name, and
/// at most [`FILE_NAME_MAX`] characters with the extension kept. Nothing left: [`FALLBACK_NAME`].
pub fn clean_file_name(proposed: &str) -> String {
    let last = proposed.rsplit(['\\', '/']).next().unwrap_or("");
    let mut name: String = last
        .chars()
        .filter(|c| !is_hidden_mark(*c))
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    name = name
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if name.is_empty() || name.chars().all(|c| c == '_') {
        return FALLBACK_NAME.to_string();
    }
    let (stem, ext) = split_ext(&name);
    let mut stem = stem.to_string();
    // Windows reads the name up to its first dot (spaces before the dot dropped) as the device.
    if fb_guard::is_device_name(&name) {
        stem = format!("_{stem}");
    }
    let ext: String = ext.chars().take(16).collect();
    let room = FILE_NAME_MAX.saturating_sub(ext.chars().count() + usize::from(!ext.is_empty()));
    let stem: String = stem.chars().take(room.max(1)).collect();
    let stem = stem.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let stem = if stem.is_empty() { FALLBACK_NAME } else { stem };
    let whole = if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    };
    // An extension cut short may end in a space or a dot, which Windows drops.
    whole
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

/// A character that changes how text around it shows, with no look of its own: the bidirectional marks and
/// overrides, and zero-width ones.
fn is_hidden_mark(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// A name's stem and extension (the part after the last dot; none for `.bashrc` or `name.`).
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 && at + 1 < name.len() => (&name[..at], &name[at + 1..]),
        _ => (name, ""),
    }
}

/// The file for `name` in `dir`: `name` itself when `taken` says it is free, else `stem (1).ext`,
/// `stem (2).ext` and on (Windows compares names without case, so `taken` should too), up to [`COPIES_MAX`];
/// past that, a name with `stamp` in it. None only when even that is taken.
pub fn unique_path(
    dir: &Path,
    name: &str,
    stamp: i64,
    taken: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let first = dir.join(name);
    if !taken(&first) {
        return Some(first);
    }
    let (stem, ext) = split_ext(name);
    let named = |tag: String| {
        if ext.is_empty() {
            dir.join(format!("{stem} ({tag})"))
        } else {
            dir.join(format!("{stem} ({tag}).{ext}"))
        }
    };
    (1..=COPIES_MAX)
        .map(|n| named(n.to_string()))
        .chain(std::iter::once(named(stamp.to_string())))
        .find(|p| !taken(p))
}

/// Where a download stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Paused,
    Done,
    Cancelled,
    /// It stopped; the word says why.
    Failed(String),
    /// The app ended while it ran.
    Interrupted,
}

impl Status {
    /// The word the store keeps.
    pub fn word(&self) -> String {
        match self {
            Status::Running => "running".into(),
            Status::Paused => "paused".into(),
            Status::Done => "done".into(),
            Status::Cancelled => "cancelled".into(),
            Status::Failed(why) => format!("failed:{why}"),
            Status::Interrupted => "interrupted".into(),
        }
    }

    /// A word from the store. One it does not know is an interrupted download.
    pub fn of_word(word: &str) -> Self {
        match word {
            "running" => Status::Running,
            "paused" => Status::Paused,
            "done" => Status::Done,
            "cancelled" => Status::Cancelled,
            w => match w.strip_prefix("failed:") {
                Some(why) => Status::Failed(why.to_string()),
                None => Status::Interrupted,
            },
        }
    }

    /// It may still go on (running or paused).
    pub fn active(&self) -> bool {
        matches!(self, Status::Running | Status::Paused)
    }

    fn of_engine(state: DownloadState) -> Self {
        match state {
            DownloadState::Running => Status::Running,
            DownloadState::Paused => Status::Paused,
            DownloadState::Done => Status::Done,
            DownloadState::Cancelled => Status::Cancelled,
            DownloadState::Failed(why) => Status::Failed(why.to_string()),
        }
    }
}

/// Which downloads a window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Normal,
    /// A private window's own kind.
    Private,
    /// A private window with no normal one open: the normal downloads of this run too, or nobody could see or stop one.
    Alone,
}

impl Shown {
    /// The places in [`Downloads::unseen_done`].
    fn kinds(self) -> &'static [usize] {
        match self {
            Shown::Normal => &[0],
            Shown::Private => &[1],
            Shown::Alone => &[0, 1],
        }
    }
}

/// One download in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The app's id (the store's row).
    pub id: i64,
    /// The engine's id, while it is under way in this run.
    pub engine: Option<u64>,
    pub url: String,
    pub path: PathBuf,
    pub status: Status,
    pub received: u64,
    pub total: Option<u64>,
    /// Started and ended (ms since the Unix epoch; 0: not ended).
    pub started: i64,
    pub ended: i64,
    /// Bytes per second, smoothed (0 when it does not run).
    pub speed: f64,
    /// The last measure of the speed: when, and the bytes then.
    sample: Option<(i64, u64)>,
    /// Of a private window: in memory only, and shown in private windows only.
    pub private: bool,
    /// Begun in this run.
    fresh: bool,
}

impl Item {
    /// The file's name as the list shows it.
    pub fn file(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// How far it is, 0 to 1 (None: the size is not known).
    pub fn fraction(&self) -> Option<f32> {
        match (&self.status, self.total) {
            (Status::Done, _) => Some(1.0),
            (_, Some(t)) if t > 0 => Some((self.received as f64 / t as f64).min(1.0) as f32),
            _ => None,
        }
    }

    fn row(&self) -> DownloadRow {
        DownloadRow {
            id: self.id,
            url: self.url.clone(),
            path: self.path.to_string_lossy().into_owned(),
            state: self.status.word(),
            received: i64::try_from(self.received).unwrap_or(i64::MAX),
            total: self.total.and_then(|t| i64::try_from(t).ok()).unwrap_or(-1),
            started: self.started,
            ended: self.ended,
        }
    }

    fn of_row(r: DownloadRow) -> Self {
        Self {
            id: r.id,
            engine: None,
            url: r.url,
            path: PathBuf::from(r.path),
            status: Status::of_word(&r.state),
            received: u64::try_from(r.received).unwrap_or(0),
            total: u64::try_from(r.total).ok().filter(|t| *t > 0),
            started: r.started,
            ended: r.ended,
            speed: 0.0,
            sample: None,
            private: false,
            fresh: false,
        }
    }
}

/// The downloads button's mark: how many run, and how far they are together (None: a size is unknown).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    pub active: usize,
    pub fraction: Option<f32>,
    /// A download ended well and nobody has looked yet (the button shows a check mark; opening the popup or the
    /// list clears it).
    pub done: bool,
}

#[derive(Debug, Default)]
pub struct Downloads {
    /// Where downloads go (None: they are refused).
    folder: Option<PathBuf>,
    /// The newest first.
    items: Vec<Item>,
    ops: Vec<StoreOp>,
    /// The store's list has come.
    loaded: bool,
    /// Ids given in this run, so two in one ms differ.
    seq: i64,
    /// The list page is open.
    open: bool,
    /// Counts the changes to what the window shows.
    generation: u64,
    /// Downloads begun, and ended well, in this run (the popup's toast follows the first).
    starts: u64,
    finishes: u64,
    /// A download ended well and the popup or the list was not looked at since: a normal one, a private one.
    unseen_done: [bool; 2],
    /// Rows whose file was not there when Open or Show in folder was pressed (this run only: a file put back
    /// shows again after a restart).
    gone: std::collections::HashSet<i64>,
    /// A clear made before the store's list came: its rows are left out of it.
    cleared: Option<(i64, i64)>,
}

/// What the list says of a finished download whose file is not there any more.
pub const GONE_TEXT: &str = "Moved or deleted";

impl Downloads {
    /// Downloads go to `folder`; None refuses them all. The store is asked for the list.
    pub fn new(folder: Option<PathBuf>) -> Self {
        let mut d = Self {
            folder,
            ..Self::default()
        };
        d.ops.push(StoreOp::Read {
            token: DOWNLOADS_TOKEN,
            read: Read::Downloads { limit: LIST_MAX },
        });
        d
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The downloads a window shows.
    pub fn items_for(&self, shown: Shown) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| match shown {
            Shown::Normal => !i.private,
            Shown::Private => i.private,
            Shown::Alone => i.private || i.fresh,
        })
    }

    /// The engine's ids of the private downloads under way.
    pub fn private_running(&self) -> Vec<u64> {
        (self.items_for(Shown::Private))
            .filter_map(|i| i.engine)
            .collect()
    }

    /// Their files' names.
    pub fn private_files(&self) -> Vec<String> {
        (self.items_for(Shown::Private))
            .filter(|i| i.engine.is_some())
            .map(Item::file)
            .collect()
    }

    /// The last private window closed: its downloads leave the list (the files stay).
    pub fn forget_private(&mut self) {
        if self.items.iter().any(|i| i.private) {
            self.items.retain(|i| !i.private);
            self.changed();
        }
        self.unseen_done[1] = false;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens or closes the list page. True when it is open now.
    pub fn set_open(&mut self, open: bool) {
        if self.open != open {
            self.open = open;
            self.changed();
        }
    }

    /// Downloads begun in this run.
    #[cfg(test)]
    pub fn starts(&self) -> u64 {
        self.starts
    }

    /// Downloads ended well in this run.
    pub fn finishes(&self) -> u64 {
        self.finishes
    }

    /// The person looked (the popup is open, or the list): the button's check mark goes.
    pub fn note_seen(&mut self, shown: Shown) {
        if self.unseen(shown) {
            for kind in shown.kinds() {
                self.unseen_done[*kind] = false;
            }
            self.changed();
        }
    }

    fn unseen(&self, shown: Shown) -> bool {
        shown.kinds().iter().any(|k| self.unseen_done[*k])
    }

    /// What the store is to do now (taken, so each is sent once).
    pub fn take_ops(&mut self) -> Vec<StoreOp> {
        std::mem::take(&mut self.ops)
    }

    fn changed(&mut self) {
        self.generation += 1;
    }

    fn put(&mut self, at: usize) {
        if self.items[at].private {
            return;
        }
        let row = self.items[at].row();
        self.ops.push(StoreOp::Write(Write::PutDownload(row)));
    }

    /// The store's list came. Rows left running or paused by a run before are interrupted now (and written so).
    /// Downloads this run started before the answer stay at the top.
    pub fn on_loaded(&mut self, rows: Vec<DownloadRow>) {
        self.loaded = true;
        for r in rows {
            let cleared = (self.cleared).is_some_and(|(from, to)| (from..to).contains(&r.started));
            if cleared || self.items.iter().any(|i| i.id == r.id) {
                continue;
            }
            let mut item = Item::of_row(r);
            let stale = item.status.active();
            if stale {
                item.status = Status::Interrupted;
                item.speed = 0.0;
            }
            self.items.push(item);
            if stale {
                let at = self.items.len() - 1;
                self.put(at);
            }
        }
        self.changed();
    }

    /// The store could not answer: the list starts empty.
    pub fn load_failed(&mut self) {
        self.loaded = true;
        self.changed();
    }

    /// The engine started download `engine` from `url`, proposing the name `proposed` (`private`: in a private window,
    /// so no row of it is written): the file it is saved to,
    /// or None when it is refused (no folder, or no free name). `taken` says whether a file exists on disk.
    pub fn begin(
        &mut self,
        engine: u64,
        (url, proposed): (&str, &str),
        private: bool,
        now: i64,
        taken: impl Fn(&Path) -> bool,
    ) -> Option<PathBuf> {
        let folder = self.folder.clone()?;
        let name = clean_file_name(proposed);
        // The files of the downloads under way are taken too: their final file is made only at the end.
        let busy: Vec<String> = self
            .items
            .iter()
            .filter(|i| i.status.active())
            .map(|i| i.path.to_string_lossy().to_lowercase())
            .collect();
        let path = unique_path(&folder, &name, now, |p| {
            busy.contains(&p.to_string_lossy().to_lowercase()) || taken(p)
        })?;
        self.seq += 1;
        let id = now.saturating_mul(1000).saturating_add(self.seq % 1000);
        self.items.insert(
            0,
            Item {
                id,
                engine: Some(engine),
                url: url.to_string(),
                path: path.clone(),
                status: Status::Running,
                received: 0,
                total: None,
                started: now,
                ended: 0,
                speed: 0.0,
                sample: Some((now, 0)),
                private,
                fresh: true,
            },
        );
        self.starts += 1;
        self.put(0);
        self.changed();
        Some(path)
    }

    /// The engine told how download `engine` goes. True when what the window shows changed.
    pub fn progress(
        &mut self,
        engine: u64,
        received: u64,
        total: Option<u64>,
        state: DownloadState,
        now: i64,
    ) -> bool {
        let Some(at) = self.items.iter().position(|i| i.engine == Some(engine)) else {
            return false;
        };
        let status = Status::of_engine(state);
        let item = &mut self.items[at];
        let before = (item.status.clone(), item.received, item.total);
        // A failed or cancelled download keeps the bytes it had; the engine may say 0 after a cancel.
        if received > 0 || status == Status::Running || status == Status::Done {
            item.received = received;
        }
        if total.is_some() {
            item.total = total;
        }
        if status == Status::Running {
            match item.sample {
                Some((t0, b0)) if now - t0 >= SAMPLE_MS => {
                    let ms = (now - t0) as f64;
                    let now_speed = received.saturating_sub(b0) as f64 * 1000.0 / ms;
                    item.speed = if item.speed <= 0.0 {
                        now_speed
                    } else {
                        0.7 * item.speed + 0.3 * now_speed
                    };
                    item.sample = Some((now, received));
                }
                Some(_) => {}
                None => item.sample = Some((now, received)),
            }
        } else {
            item.speed = 0.0;
            // A resume measures from where it goes on, not from before the pause.
            item.sample = None;
        }
        if state.ended() {
            item.engine = None;
            item.ended = now;
            if status == Status::Done
                && let Some(t) = item.total
            {
                item.received = item.received.max(t);
            }
        }
        let status_changed = before.0 != status;
        item.status = status;
        let changed = status_changed || before.1 != item.received || before.2 != item.total;
        if status_changed {
            self.put(at);
            if self.items[at].status == Status::Done {
                self.finishes += 1;
                self.unseen_done[usize::from(self.items[at].private)] = true;
            }
        }
        if changed {
            self.changed();
        }
        changed
    }

    /// The row with the list's id `id` (a button names its row by id, never by place: a new download moves
    /// every row down).
    fn item(&self, id: i64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// What the engine is to do for the button `control` on the row `id`: the engine's id, when the
    /// download is under way and the control fits its state.
    pub fn control(&self, id: i64, control: DownloadControl) -> Option<u64> {
        let item = self.item(id)?;
        let fits = match control {
            DownloadControl::Pause => item.status == Status::Running,
            DownloadControl::Resume => item.status == Status::Paused,
            DownloadControl::Cancel => item.status.active(),
        };
        if fits { item.engine } else { None }
    }

    /// Removes the row `id` from the list (the file stays). A download under way is not removed.
    pub fn remove(&mut self, id: i64) -> bool {
        let Some(index) = self.items.iter().position(|i| i.id == id) else {
            return false;
        };
        if self.items[index].status.active() {
            return false;
        }
        let item = self.items.remove(index);
        self.gone.remove(&item.id);
        if !item.private {
            self.ops
                .push(StoreOp::Write(Write::RemoveDownload(item.id)));
        }
        self.changed();
        true
    }

    /// Removes the downloads started in `from..to` that have ended from the list (the files stay).
    pub fn clear_range(&mut self, from: i64, to: i64) {
        self.items
            .retain(|i| i.status.active() || !(from..to).contains(&i.started));
        let left = &self.items;
        self.gone.retain(|id| left.iter().any(|i| i.id == *id));
        if self.items.is_empty() {
            self.unseen_done = [false; 2];
        }
        if !self.loaded {
            self.cleared = Some((from, to));
        }
        self.ops
            .push(StoreOp::Write(Write::ClearDownloads { from, to }));
        self.changed();
    }

    /// The file to open for the row `id`: a finished download's, when its path is a whole one.
    pub fn open_target(&self, id: i64) -> Option<PathBuf> {
        let item = self.item(id)?;
        (item.status == Status::Done && whole_path(&item.path)).then(|| item.path.clone())
    }

    /// The file to show in its folder for the row `id`, when its path is a whole one.
    pub fn folder_target(&self, id: i64) -> Option<PathBuf> {
        let item = self.item(id)?;
        whole_path(&item.path).then(|| item.path.clone())
    }

    /// The row `id`'s file was not found at a press on Open or Show in folder: the row says so and offers only
    /// Remove (audit 2026-12-07, finding 19: the press did nothing visible).
    pub fn mark_gone(&mut self, id: i64) {
        let done = self.item(id).is_some_and(|i| i.status == Status::Done);
        if done && self.gone.insert(id) {
            self.changed();
        }
    }

    pub fn is_gone(&self, id: i64) -> bool {
        self.gone.contains(&id)
    }

    /// What the list says under the row's name ([`status_text`], or [`GONE_TEXT`]).
    pub fn text_of(&self, item: &Item) -> String {
        if self.is_gone(item.id) {
            GONE_TEXT.to_string()
        } else {
            status_text(item)
        }
    }

    /// The app is ending: the downloads under way stop with it (the engine cancels them), so they are written
    /// as interrupted.
    pub fn ending(&mut self, now: i64) {
        for at in 0..self.items.len() {
            if self.items[at].status.active() {
                let item = &mut self.items[at];
                item.status = Status::Interrupted;
                item.engine = None;
                item.ended = now;
                item.speed = 0.0;
                self.put(at);
            }
        }
    }

    /// The button's mark.
    pub fn mark(&self, shown: Shown) -> Mark {
        let active: Vec<&Item> = (self.items_for(shown))
            .filter(|i| i.status.active())
            .collect();
        let fraction = if active.is_empty() || active.iter().any(|i| i.total.is_none()) {
            None
        } else {
            let got: u64 = active.iter().map(|i| i.received).sum();
            let all: u64 = active.iter().filter_map(|i| i.total).sum();
            (all > 0).then(|| (got as f64 / all as f64).min(1.0) as f32)
        };
        Mark {
            active: active.len(),
            fraction,
            done: self.unseen(shown),
        }
    }
}

/// A path read from the file is opened only when it is a whole one (a drive and a folder), never a relative
/// one that Windows would look up against the app's own folder.
fn whole_path(p: &Path) -> bool {
    p.is_absolute() && p.file_name().is_some()
}

/// A size as the list shows it.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    // Round to the shown precision first, then move up a unit when the
    // rounded value reaches 1000 (audit 2026-12-07, finding 40: 999.6 KB
    // showed as "1000 KB", 9.96 KB as "10.0 KB").
    let mut v = bytes as f64;
    let mut i = 0;
    v /= 1000.0;
    loop {
        let shown = if v < 10.0 {
            (v * 10.0).round() / 10.0
        } else {
            v.round()
        };
        if shown >= 1000.0 && i + 1 < UNITS.len() {
            v /= 1000.0;
            i += 1;
            continue;
        }
        let unit = UNITS[i];
        return if shown < 10.0 {
            format!("{shown:.1} {unit}")
        } else {
            format!("{shown:.0} {unit}")
        };
    }
}

/// How long a running download still needs, as a short text ("21 s left"); None when it cannot be told.
pub fn left_text(item: &Item) -> Option<String> {
    let total = item.total?;
    if item.status != Status::Running || item.speed < 1.0 {
        return None;
    }
    let secs = (total.saturating_sub(item.received) as f64 / item.speed).ceil() as u64;
    Some(match secs {
        0..=59 => format!("{} s left", secs.max(1)),
        60..=3599 => format!("{} min left", secs.div_ceil(60)),
        _ => format!(
            "{} h {} min left",
            secs / 3600,
            (secs % 3600).div_ceil(60) % 60
        ),
    })
}

/// What the popup says under the row's name: how much, how fast and how long still (the list's text when the
/// download is not under way).
pub fn popup_text(item: &Item) -> String {
    if item.status != Status::Running {
        return status_text(item);
    }
    let mut parts = vec![match item.total {
        Some(t) => format!("{} of {}", size_text(item.received), size_text(t)),
        None => size_text(item.received),
    }];
    if item.speed >= 1.0 {
        parts.push(format!("{}/s", size_text(item.speed as u64)));
    }
    parts.extend(left_text(item));
    parts.join(", ")
}

/// What the list says of a download under its name.
pub fn status_text(item: &Item) -> String {
    let sizes = match item.total {
        Some(t) => format!("{} of {}", size_text(item.received), size_text(t)),
        None => size_text(item.received),
    };
    match &item.status {
        Status::Running if item.speed > 0.0 => {
            format!("{sizes}, {}/s", size_text(item.speed as u64))
        }
        Status::Running => sizes,
        Status::Paused => format!("Paused, {sizes}"),
        Status::Done => size_text(item.total.unwrap_or(item.received).max(item.received)),
        Status::Cancelled => "Cancelled".to_string(),
        Status::Failed(why) => format!("Failed ({why})"),
        Status::Interrupted => "Stopped when the browser closed".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_proposed_name_keeps_only_its_last_part_and_safe_characters() {
        assert_eq!(clean_file_name("report.pdf"), "report.pdf");
        assert_eq!(clean_file_name(r"..\..\Windows\evil.exe"), "evil.exe");
        assert_eq!(clean_file_name("a/b/c.txt"), "c.txt");
        assert_eq!(clean_file_name("we<i>rd:na|me?.txt"), "we_i_rd_na_me_.txt");
        assert_eq!(clean_file_name("tab\there\u{7}.txt"), "tab_here_.txt");
        assert_eq!(clean_file_name("  .hidden.  "), "hidden");
        assert_eq!(clean_file_name("name. . ."), "name");
        // A name that turns its text around shows what it is.
        assert_eq!(clean_file_name("photo\u{202E}gpj.exe"), "photogpj.exe");
        assert_eq!(clean_file_name("zero\u{200B}width.txt"), "zerowidth.txt");
        for empty in ["", "   ", "...", "/", "\\", "???", "\u{202E}"] {
            assert_eq!(clean_file_name(empty), FALLBACK_NAME, "{empty:?}");
        }
    }

    #[test]
    fn a_device_name_is_never_given() {
        assert_eq!(clean_file_name("CON"), "_CON");
        assert_eq!(clean_file_name("con.txt"), "_con.txt");
        assert_eq!(clean_file_name("LPT1.tar.gz"), "_LPT1.tar.gz");
        assert_eq!(clean_file_name("NUL.tar.gz"), "_NUL.tar.gz");
        assert_eq!(clean_file_name("aux .txt"), "_aux.txt");
        assert_eq!(clean_file_name("COM\u{B9}.log"), "_COM\u{B9}.log");
        assert_eq!(clean_file_name("lpt\u{B3}"), "_lpt\u{B3}");
        assert_eq!(clean_file_name("LPT10.txt"), "LPT10.txt");
        assert_eq!(clean_file_name("nullable.tar.gz"), "nullable.tar.gz");
        assert_eq!(clean_file_name("nul.tar"), "_nul.tar");
        assert_eq!(clean_file_name("console.txt"), "console.txt");
    }

    #[test]
    fn a_long_name_is_cut_and_keeps_its_extension() {
        let long = format!("{}.zip", "a".repeat(400));
        let c = clean_file_name(&long);
        assert_eq!(c.chars().count(), FILE_NAME_MAX);
        assert!(c.ends_with(".zip"));
        let wide = format!("{}.txt", "å".repeat(400));
        assert_eq!(clean_file_name(&wide).chars().count(), FILE_NAME_MAX);
        // An extension that is really a long name is cut too.
        let odd = format!("x.{}", "e".repeat(400));
        assert!(clean_file_name(&odd).chars().count() <= FILE_NAME_MAX);
        // An extension cut at a space never leaves the name ending in it.
        assert_eq!(
            clean_file_name("notes.abcdefghijklmno pq"),
            "notes.abcdefghijklmno"
        );
    }

    #[test]
    fn a_taken_name_gets_the_next_free_number() {
        let dir = Path::new(r"C:\dl");
        let taken: BTreeSet<PathBuf> = [
            dir.join("a.txt"),
            dir.join("a (1).txt"),
            dir.join("a (2).txt"),
            dir.join("noext"),
        ]
        .into();
        let is = |p: &Path| taken.contains(p);
        assert_eq!(unique_path(dir, "b.txt", 9, is), Some(dir.join("b.txt")));
        assert_eq!(
            unique_path(dir, "a.txt", 9, is),
            Some(dir.join("a (3).txt"))
        );
        assert_eq!(
            unique_path(dir, "noext", 9, is),
            Some(dir.join("noext (1)"))
        );
        // Every number taken: the stamp; that taken too: none.
        assert_eq!(
            unique_path(dir, "x.bin", 77, |p| !p.ends_with("x (77).bin")),
            Some(dir.join("x (77).bin"))
        );
        assert_eq!(unique_path(dir, "x.bin", 77, |_| true), None);
    }

    #[test]
    fn a_name_on_disk_is_found_taken() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("f.bin"), b"x").unwrap();
        let p = unique_path(dir.path(), "f.bin", 1, |p| p.exists()).unwrap();
        assert_eq!(p, dir.path().join("f (1).bin"));
    }

    #[test]
    fn a_test_saves_only_to_its_own_profile() {
        let profile = Path::new("C:/t/profile");
        let e2e = downloads_folder_for(true, profile, || panic!("a test asked for Downloads"));
        assert_eq!(e2e, Some(profile.join(fb_win::names::E2E_DOWNLOADS_FOLDER)));
        assert!(e2e.is_some_and(|f| f.starts_with(profile)));
        let person = Some(PathBuf::from("C:/Users/a/Downloads"));
        assert_eq!(
            downloads_folder_for(false, profile, || person.clone()),
            person
        );
        assert_eq!(downloads_folder_for(false, profile, || None), None);
    }

    /// The list's id of the row at `i` (-1: no row there).
    fn id_at(d: &Downloads, i: usize) -> i64 {
        d.items().get(i).map_or(-1, |x| x.id)
    }

    fn list(folder: Option<&str>) -> Downloads {
        let mut d = Downloads::new(folder.map(PathBuf::from));
        assert_eq!(
            d.take_ops(),
            [StoreOp::Read {
                token: DOWNLOADS_TOKEN,
                read: Read::Downloads { limit: LIST_MAX },
            }]
        );
        d
    }

    fn writes(d: &mut Downloads) -> Vec<DownloadRow> {
        d.take_ops()
            .into_iter()
            .filter_map(|o| match o {
                StoreOp::Write(Write::PutDownload(r)) => Some(r),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn no_folder_refuses_every_download() {
        let mut d = list(None);
        assert_eq!(
            d.begin(1, ("http://a/f.bin", "f.bin"), false, 10, |_| false),
            None
        );
        assert!(d.items().is_empty());
        assert!(d.take_ops().is_empty());
    }

    #[test]
    fn two_downloads_at_once_never_get_one_name() {
        let mut d = list(Some(r"C:\dl"));
        let a = d
            .begin(1, ("http://a/f.bin", "f.bin"), false, 10, |_| false)
            .unwrap();
        let b = d
            .begin(2, ("http://a/f.bin", "F.BIN"), false, 11, |_| false)
            .unwrap();
        assert_eq!(a, Path::new(r"C:\dl\f.bin"));
        assert_eq!(b, Path::new(r"C:\dl\F (1).BIN"));
        assert_ne!(d.items()[0].id, d.items()[1].id);
        // Once the first is over, its name is the disk's business again.
        d.progress(1, 5, Some(5), DownloadState::Done, 20);
        let c = d
            .begin(3, ("http://a/f.bin", "f.bin"), false, 30, |_| false)
            .unwrap();
        assert_eq!(c, Path::new(r"C:\dl\f.bin"));
    }

    #[test]
    fn a_download_runs_pauses_resumes_and_ends_with_a_write_per_change() {
        let mut d = list(Some(r"C:\dl"));
        d.begin(7, ("http://a/big.iso", "big.iso"), false, 1_000, |_| false);
        let first = writes(&mut d);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].state, "running");
        // Bytes alone write nothing.
        assert!(d.progress(7, 100, Some(1_000), DownloadState::Running, 1_500));
        assert!(d.progress(7, 300, Some(1_000), DownloadState::Running, 2_000));
        assert!(writes(&mut d).is_empty());
        let item = &d.items()[0];
        assert!(item.speed > 0.0, "{item:?}");
        assert_eq!(item.fraction(), Some(0.3));
        assert_eq!(d.control(id_at(&d, 0), DownloadControl::Pause), Some(7));
        assert_eq!(d.control(id_at(&d, 0), DownloadControl::Resume), None);
        d.progress(7, 300, Some(1_000), DownloadState::Paused, 2_100);
        assert_eq!(writes(&mut d)[0].state, "paused");
        assert_eq!(d.items()[0].speed, 0.0);
        assert_eq!(d.control(id_at(&d, 0), DownloadControl::Pause), None);
        assert_eq!(d.control(id_at(&d, 0), DownloadControl::Resume), Some(7));
        assert_eq!(d.control(id_at(&d, 0), DownloadControl::Cancel), Some(7));
        // A paused download cannot be removed from the list.
        assert!(!d.remove(id_at(&d, 0)));
        d.progress(7, 300, Some(1_000), DownloadState::Running, 5_000);
        // The speed after a resume is measured from the resume, not over the pause.
        d.progress(7, 400, Some(1_000), DownloadState::Running, 5_500);
        assert!(d.items()[0].speed > 150.0, "{:?}", d.items()[0]);
        d.progress(7, 1_000, Some(1_000), DownloadState::Done, 6_000);
        let rows = writes(&mut d);
        assert_eq!(
            rows.iter().map(|r| r.state.as_str()).collect::<Vec<_>>(),
            ["running", "done"]
        );
        assert_eq!(rows[1].ended, 6_000);
        assert_eq!(rows[1].received, 1_000);
        let item = &d.items()[0];
        assert_eq!((item.engine, item.status.clone()), (None, Status::Done));
        assert_eq!(d.control(id_at(&d, 0), DownloadControl::Cancel), None);
        assert_eq!(
            d.open_target(id_at(&d, 0)),
            Some(PathBuf::from(r"C:\dl\big.iso"))
        );
        // Later words of the engine for it are ignored.
        assert!(!d.progress(7, 5, None, DownloadState::Running, 7_000));
        assert!(d.remove(id_at(&d, 0)));
        assert!(d.items().is_empty());
        assert_eq!(
            d.take_ops(),
            [StoreOp::Write(Write::RemoveDownload(1_000_001))]
        );
    }

    #[test]
    fn a_cancelled_or_failed_download_keeps_its_bytes_and_opens_nothing() {
        let mut d = list(Some(r"C:\dl"));
        d.begin(1, ("http://a/x", "x.bin"), false, 10, |_| false);
        d.progress(1, 50, Some(100), DownloadState::Running, 20);
        d.progress(1, 0, None, DownloadState::Cancelled, 30);
        let item = &d.items()[0];
        assert_eq!(
            (item.status.clone(), item.received, item.total),
            (Status::Cancelled, 50, Some(100))
        );
        assert_eq!(d.open_target(id_at(&d, 0)), None);
        assert_eq!(status_text(item), "Cancelled");
        d.begin(2, ("http://a/y", "y.bin"), false, 40, |_| false);
        d.progress(2, 0, None, DownloadState::Failed("network"), 50);
        assert_eq!(d.items()[0].status, Status::Failed("network".into()));
        assert_eq!(status_text(&d.items()[0]), "Failed (network)");
        assert_eq!(d.items()[0].status.word(), "failed:network");
    }

    #[test]
    fn rows_a_run_before_left_running_load_as_interrupted() {
        let mut d = list(Some(r"C:\dl"));
        // One started in this run before the list came stays first.
        d.begin(1, ("http://a/new", "new.bin"), false, 500, |_| false);
        writes(&mut d);
        let row = |id: i64, state: &str| DownloadRow {
            id,
            url: "http://a/old".into(),
            path: format!(r"C:\dl\{id}.bin"),
            state: state.into(),
            received: 3,
            total: 10,
            started: id,
            ended: 0,
        };
        d.on_loaded(vec![
            row(40, "running"),
            row(30, "paused"),
            row(20, "done"),
            row(10, "something new"),
        ]);
        let states: Vec<Status> = d.items().iter().map(|i| i.status.clone()).collect();
        assert_eq!(
            states,
            [
                Status::Running,
                Status::Interrupted,
                Status::Interrupted,
                Status::Done,
                Status::Interrupted
            ]
        );
        let fixed = writes(&mut d);
        assert_eq!(fixed.iter().map(|r| r.id).collect::<Vec<_>>(), [40, 30]);
        assert!(fixed.iter().all(|r| r.state == "interrupted"));
        // An old row is never driven by this run's engine ids.
        assert!(d.items()[1].engine.is_none());
    }

    #[test]
    fn the_quit_writes_the_downloads_under_way_as_interrupted() {
        let mut d = list(Some(r"C:\dl"));
        d.begin(1, ("http://a/a", "a"), false, 1, |_| false);
        d.begin(2, ("http://a/b", "b"), false, 2, |_| false);
        d.progress(2, 1, Some(1), DownloadState::Done, 3);
        writes(&mut d);
        d.ending(9);
        let rows = writes(&mut d);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].state.as_str(), rows[0].ended), ("interrupted", 9));
    }

    #[test]
    fn a_path_from_the_file_opens_only_when_it_is_whole() {
        let mut d = list(Some(r"C:\dl"));
        let row = |id: i64, path: &str| DownloadRow {
            id,
            url: String::new(),
            path: path.into(),
            state: "done".into(),
            received: 1,
            total: 1,
            started: id,
            ended: id,
        };
        d.on_loaded(vec![
            row(3, r"C:\dl\ok.txt"),
            row(2, r"evil.exe"),
            row(1, ""),
        ]);
        assert_eq!(
            d.open_target(id_at(&d, 0)),
            Some(PathBuf::from(r"C:\dl\ok.txt"))
        );
        assert_eq!(d.open_target(id_at(&d, 1)), None);
        assert_eq!(d.folder_target(id_at(&d, 1)), None);
        assert_eq!(d.open_target(id_at(&d, 2)), None);
        assert_eq!(d.open_target(id_at(&d, 9)), None);
    }

    #[test]
    fn the_mark_counts_what_runs_and_how_far() {
        let mut d = list(Some(r"C:\dl"));
        assert_eq!(d.mark(Shown::Normal), Mark::default());
        d.begin(1, ("u", "a"), false, 1, |_| false);
        d.begin(2, ("u", "b"), false, 1, |_| false);
        d.progress(1, 25, Some(100), DownloadState::Running, 2);
        assert_eq!(
            d.mark(Shown::Normal),
            Mark {
                active: 2,
                fraction: None,
                done: false
            }
        );
        d.progress(2, 25, Some(100), DownloadState::Paused, 2);
        assert_eq!(
            d.mark(Shown::Normal),
            Mark {
                active: 2,
                fraction: Some(0.25),
                done: false
            }
        );
    }

    #[test]
    fn a_download_that_ends_well_leaves_a_check_until_it_is_looked_at() {
        let mut d = list(Some(r"C:\dl"));
        d.begin(1, ("u", "a"), false, 1, |_| false);
        assert_eq!(
            (d.starts(), d.finishes(), d.mark(Shown::Normal).done),
            (1, 0, false)
        );
        d.progress(1, 50, Some(100), DownloadState::Running, 2);
        assert!(!d.mark(Shown::Normal).done);
        d.progress(1, 100, Some(100), DownloadState::Done, 3);
        assert_eq!((d.finishes(), d.mark(Shown::Normal).done), (1, true));
        // Looking clears it; the next one sets it again.
        d.note_seen(Shown::Normal);
        assert!(!d.mark(Shown::Normal).done);
        d.begin(2, ("u", "b"), false, 4, |_| false);
        d.progress(2, 5, Some(10), DownloadState::Cancelled, 5);
        assert!(!d.mark(Shown::Normal).done, "a cancel is no news");
        d.progress(2, 5, Some(10), DownloadState::Cancelled, 6);
        d.begin(3, ("u", "c"), false, 7, |_| false);
        d.progress(3, 10, Some(10), DownloadState::Done, 8);
        assert!(d.mark(Shown::Normal).done);
        d.begin(4, ("u", "d"), true, 9, |_| false);
        d.progress(4, 10, Some(10), DownloadState::Done, 10);
        d.note_seen(Shown::Normal);
        assert!(!d.mark(Shown::Normal).done, "a look at the list");
        assert!(
            d.mark(Shown::Private).done,
            "a private window's own is another"
        );
    }

    #[test]
    fn the_popup_says_how_much_how_fast_and_how_long_still() {
        let mut d = list(Some(r"C:\dl"));
        d.begin(1, ("u", "a.bin"), false, 1000, |_| false);
        d.progress(1, 0, Some(80_000_000), DownloadState::Running, 1000);
        d.progress(
            1,
            12_400_000,
            Some(80_000_000),
            DownloadState::Running,
            5000,
        );
        let item = d.items()[0].clone();
        assert!(item.speed > 1.0);
        let text = popup_text(&item);
        assert!(text.starts_with("12 MB of 80 MB, "), "{text}");
        assert!(text.contains("/s, "), "{text}");
        assert!(text.ends_with(" left"), "{text}");
        let mut slow = item.clone();
        slow.speed = 1000.0;
        slow.received = 0;
        slow.total = Some(100_000);
        assert_eq!(left_text(&slow).as_deref(), Some("2 min left"));
        slow.total = Some(30_000);
        assert_eq!(left_text(&slow).as_deref(), Some("30 s left"));
        slow.total = Some(7_300_000);
        assert_eq!(left_text(&slow).as_deref(), Some("2 h 2 min left"));
        slow.speed = 0.0;
        assert_eq!(left_text(&slow), None);
        slow.total = None;
        assert_eq!(left_text(&slow), None);
        // Not running: the list's own words.
        let mut done = item;
        done.status = Status::Done;
        assert_eq!(popup_text(&done), status_text(&done));
    }

    #[test]
    fn sizes_and_states_read_as_words() {
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(1_500), "1.5 KB");
        assert_eq!(size_text(25_000_000), "25 MB");
        assert_eq!(size_text(3_200_000_000), "3.2 GB");
        for s in [
            Status::Running,
            Status::Paused,
            Status::Done,
            Status::Cancelled,
            Status::Failed("server".into()),
            Status::Interrupted,
        ] {
            assert_eq!(Status::of_word(&s.word()), s);
        }
    }

    /// Audit 2026-12-07, finding 40: a size that rounds up to the next
    /// unit or past 10 shows as that, never "1000 KB" or "10.0 KB".
    #[test]
    fn sizes_at_a_unit_edge_round_into_the_next() {
        assert_eq!(size_text(999_600), "1.0 MB");
        assert_eq!(size_text(999_499), "999 KB");
        assert_eq!(size_text(9_960), "10 KB");
        assert_eq!(size_text(9_940), "9.9 KB");
        assert_eq!(size_text(1_000), "1.0 KB");
        assert_eq!(size_text(999_960_000), "1.0 GB");
        assert_eq!(size_text(9_999_999_999_999_999), "10000 TB");
    }
}
