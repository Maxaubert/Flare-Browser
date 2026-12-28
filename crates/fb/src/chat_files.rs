//! Pictures and files that go with a message of the chat (docs/chat-plan.md step 7).
//!
//! The page reads what the person pasted, dropped or picked and hands it over in pieces; the app keeps a copy in the
//! chat's own folder, which goes with the chat. A picture is given to the tool as a picture, any other file as its path in
//! the message (as T3 Code does it: `attachmentPrompt.ts`, MIT). The copies have a number before their name: a file called
//! `CLAUDE.md` or `AGENTS.md` must not become the tool's own instructions.
//!
//! The tool may change its folder in every way, also into a link to another one. So the app never follows a link there
//! ([`Held`]), and what it reads again (the small pictures) is not there but in [`chat_store::own`].

use std::fs::{File, OpenOptions};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fb_agents::Picture;
use fb_agents::chat::Attached;
use serde_json::{Value, json};

use crate::chat_list::One;
use crate::{Ctl, chat_store, downloads, with_app};

/// The most that goes with one message: files, bytes of one, and bytes of all.
pub const MOST: usize = 20;
pub const FILE_MAX: usize = 25 * 1024 * 1024;
pub const ALL_MAX: usize = 50 * 1024 * 1024;
/// A larger picture goes as a file: the tool makes it smaller itself.
const PICTURE_MAX: usize = 10 * 1024 * 1024;
/// The pictures of one message together: what is over it goes as files too. A request to the model takes 32 MB, and base64
/// adds a third.
const PICTURES_MAX: usize = 20 * 1024 * 1024;
/// The longest `data:` address of a small picture.
pub const PREVIEW_MAX: usize = 80_000;
/// The folder in the chat's own, and what a small picture's file has behind its picture's name.
const FILES: &str = "files";
const PREVIEW: &str = ".small";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Its pieces come.
    Comes,
    Saves,
    Ready,
}

/// A file that is not sent yet.
#[derive(Debug)]
pub struct Loose {
    /// The page's name for it.
    id: String,
    size: usize,
    /// Base64, as it comes.
    data: String,
    step: Step,
    file: Attached,
    picture: Option<Picture>,
}

/// What goes with a message.
#[derive(Debug, Clone, Default)]
pub struct With {
    pub files: Vec<Attached>,
    pub pictures: Vec<Picture>,
}

/// The kind of a picture that every tool takes, by its first bytes.
pub fn picture_kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// A small picture for the page: nothing but a `data:` address of one.
pub fn is_preview(s: &str) -> bool {
    let data = ["webp", "png", "jpeg"]
        .iter()
        .find_map(|k| s.strip_prefix(&format!("data:image/{k};base64,")));
    s.len() <= PREVIEW_MAX
        && data.is_some_and(|d| {
            d.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        })
}

/// How a chat's file names `f`, a path of ours in the chat's folder; `None` for any other.
pub fn is_ours(f: &str) -> bool {
    f.strip_prefix(FILES)
        .and_then(|f| f.strip_prefix('/'))
        .is_some_and(|n| !n.is_empty() && !n.contains(['/', '\\', ':']) && n != "." && n != "..")
}

/// The chat's folder and the one for files in it, both real ones and held: while this lives neither can be moved, deleted
/// or made a link.
struct Held {
    dir: PathBuf,
    all: [File; 2],
}

impl Held {
    fn new(folder: &Path, make: bool) -> Result<Self, String> {
        let dir = folder.join(FILES);
        if make {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let top = hold(folder)?;
        if make && let Err(e) = std::fs::create_dir(&dir) {
            // One that is there is looked at below.
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.to_string());
            }
        }
        let all = [top, hold(&dir)?];
        Ok(Self { dir, all })
    }

    /// Still no links. An empty folder can be made one while it is held; one with a file in it cannot.
    fn real(&self) -> bool {
        self.all.iter().all(is_real)
    }
}

/// FILE_ATTRIBUTE_REPARSE_POINT: a link or a junction.
fn is_real(f: &File) -> bool {
    f.metadata()
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}

fn hold(dir: &Path) -> Result<File, String> {
    let f = OpenOptions::new()
        // FILE_LIST_DIRECTORY and FILE_READ_ATTRIBUTES; others may only read meanwhile.
        .access_mode(0x81)
        .share_mode(1)
        // FILE_FLAG_BACKUP_SEMANTICS (a folder) and FILE_FLAG_OPEN_REPARSE_POINT (the link itself).
        .custom_flags(0x0220_0000)
        .open(dir)
        .map_err(|e| e.to_string())?;
    if is_real(&f) {
        Ok(f)
    } else {
        Err("the chat's folder is a link".into())
    }
}

/// Writes the file `name` into `folder`, the tool's; its small picture into `own`. Its path from `folder`, and what it is
/// as a picture.
fn keep(
    folder: &Path,
    own_dir: &Path,
    name: &str,
    data: &Arc<str>,
    preview: &str,
) -> Result<(String, Option<Picture>), String> {
    let bytes = STANDARD
        .decode(data.as_bytes())
        .map_err(|e| e.to_string())?;
    let held = Held::new(folder, true)?;
    let name = downloads::clean_file_name(name);
    for n in 1..10_000 {
        let own = format!("{n}-{name}");
        let (file, small) = (held.dir.join(&own), own_dir.join(format!("{own}{PREVIEW}")));
        // The tool may have deleted the file of an older message: its small picture stays that one's.
        if small.exists() {
            continue;
        }
        let made = OpenOptions::new().write(true).create_new(true).open(&file);
        let mut to = match made {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        };
        if !held.real() {
            return Err("the chat's folder became a link".into());
        }
        if let Err(e) = std::io::Write::write_all(&mut to, &bytes) {
            drop(to);
            let _ = std::fs::remove_file(&file);
            return Err(e.to_string());
        }
        let kind = picture_kind(&bytes).filter(|_| bytes.len() <= PICTURE_MAX);
        if kind.is_some() && !preview.is_empty() {
            // Without it the page shows the name.
            let _ = std::fs::create_dir_all(own_dir).and_then(|()| std::fs::write(&small, preview));
        }
        let picture = kind.map(|k| Picture {
            kind: k.into(),
            file,
            data: data.clone(),
        });
        return Ok((format!("{FILES}/{own}"), picture));
    }
    Err("too many files of that name".into())
}

fn drop_file(folder: &Path, own_dir: &Path, file: &str) {
    if !is_ours(file) {
        return;
    }
    let _ = std::fs::remove_file(small_of(own_dir, file));
    match Held::new(folder, false) {
        Ok(h) if h.real() => {
            let _ = std::fs::remove_file(folder.join(file));
        }
        Ok(_) => log::warn!("a chat's folder became a link: its file stays"),
        Err(e) => log::warn!("a chat's file stays: {e}"),
    }
}

fn small_of(own_dir: &Path, file: &str) -> PathBuf {
    let name = file.rsplit('/').next().unwrap_or_default();
    own_dir.join(format!("{name}{PREVIEW}"))
}

/// The small picture of `file`, as it was kept.
pub fn preview_of(own_dir: &Path, file: &str) -> Arc<str> {
    let f = File::open(small_of(own_dir, file)).ok();
    let s = f.and_then(|f| fb_guard::read_capped_string(f, PREVIEW_MAX as u64).ok());
    s.filter(|s| is_preview(s)).unwrap_or_default().into()
}

/// The person's `text` with the paths of what goes along and is no picture for the tool. `folder`: the chat's.
pub fn with_paths(text: &str, with: &With, folder: &Path) -> String {
    let files = with.files.iter().filter(|f| !f.picture);
    let paths: Vec<String> = files
        .map(|f| {
            let own = f.file.replace('/', std::path::MAIN_SEPARATOR_STR);
            format!("- {}", folder.join(own).display())
        })
        .collect();
    if paths.is_empty() {
        return text.to_string();
    }
    let all = format!("Files that I attached:\n{}", paths.join("\n"));
    if text.is_empty() {
        all
    } else {
        format!("{text}\n\n{all}")
    }
}

/// For the page: what is attached and not sent.
/// `got`: the last one the page told of.
pub fn page(all: &[Loose], note: &str, got: &str) -> Value {
    let rows = all.iter().map(|l| {
        json!({
            "id": l.id, "name": l.file.name, "preview": &*l.file.preview, "ready": l.step == Step::Ready,
        })
    });
    json!({"t": "files", "rows": rows.collect::<Vec<_>>(), "note": note, "got": got})
}

/// The same of a message.
pub fn of_message(files: &[Attached]) -> Value {
    let rows = files
        .iter()
        .map(|f| json!({"name": f.name, "preview": &*f.preview}));
    rows.collect()
}

impl One {
    /// All that is attached goes with a message now. `None`: some of it is not here yet.
    pub fn take_files(&mut self) -> Option<With> {
        if self.attach.iter().any(|l| l.step != Step::Ready) {
            return None;
        }
        let mut out = With::default();
        let mut left = PICTURES_MAX;
        for mut l in std::mem::take(&mut self.attach) {
            if l.picture.is_some() && l.size > left {
                (l.picture, l.file.picture) = (None, false);
            }
            if l.picture.is_some() {
                left -= l.size;
            }
            out.files.push(l.file);
            out.pictures.extend(l.picture);
        }
        Some(out)
    }

    /// One more reason why a file does not go along.
    fn attach_failed(&mut self, why: &str) {
        if !self.attach_note.contains(why) {
            let gap = if self.attach_note.is_empty() { "" } else { " " };
            self.attach_note.push_str(gap);
            self.attach_note.push_str(why);
        }
    }

    /// The page has a file of `size` bytes. Why it cannot go along, if so.
    fn attach(&mut self, id: &str, name: &str, size: usize, preview: &str) -> Result<(), String> {
        let all: usize = self.attach.iter().map(|l| l.size).sum();
        let name = crate::helper::clean_text(name, 200);
        let mb = |n: usize| n / (1024 * 1024);
        if self.attach.iter().any(|l| l.id == id) {
            return Err(String::new());
        } else if self.attach.len() >= MOST {
            return Err(format!("At most {MOST} files go with one message."));
        } else if size == 0 {
            return Err(format!("{name} is empty."));
        } else if size > FILE_MAX {
            return Err(format!(
                "{name} is too large: {} MB is the most.",
                mb(FILE_MAX)
            ));
        } else if all + size > ALL_MAX {
            return Err(format!(
                "That is too much for one message: {} MB is the most.",
                mb(ALL_MAX)
            ));
        }
        let preview = Some(preview).filter(|p| is_preview(p)).unwrap_or_default();
        self.attach.push(Loose {
            id: id.to_string(),
            size,
            data: String::new(),
            step: Step::Comes,
            file: Attached {
                name,
                file: String::new(),
                picture: false,
                preview: preview.into(),
            },
            picture: None,
        });
        Ok(())
    }

    /// The next piece of a file. True: that was the last one.
    fn piece(&mut self, id: &str, data: &str) -> Option<bool> {
        let l = self.attach.iter_mut();
        let l = l
            .into_iter()
            .find(|l| l.id == id && l.step == Step::Comes)?;
        let whole = l.size.div_ceil(3) * 4;
        if l.data.len() + data.len() > whole {
            return None;
        }
        l.data.reserve_exact(whole - l.data.len());
        l.data.push_str(data);
        Some(l.data.len() == whole)
    }
}

impl Ctl {
    /// A new page of the chat: files that the old one was still handing over never come whole.
    pub(crate) fn chat_files_cut(&mut self) {
        for c in &mut self.chat.chats.all {
            let (cut, kept) = std::mem::take(&mut c.attach)
                .into_iter()
                .partition(|l| l.step == Step::Comes);
            c.attach = kept;
            let cut: Vec<Loose> = cut;
            for l in cut {
                c.attach_failed(&format!(
                    "{} did not get here whole. Add it again.",
                    l.file.name
                ));
            }
        }
    }

    pub(crate) fn chat_attach(
        &mut self,
        id: &str,
        file: (&str, &str, usize),
        preview: &str,
        first: bool,
    ) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        let (of, name, size) = file;
        if first {
            c.attach_note.clear();
        }
        c.attach_got = of.to_string();
        if let Err(why) = c.attach(of, name, size, preview) {
            c.attach_failed(&why);
        }
    }

    /// A piece of the file `of`; with the last one it is written, on the files' thread.
    pub(crate) fn chat_piece(&mut self, id: &str, of: &str, data: &str) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        if c.piece(of, data) != Some(true) {
            return;
        }
        let Some(l) = c.attach.iter_mut().find(|l| l.id == of) else {
            return;
        };
        l.step = Step::Saves;
        let data: Arc<str> = std::mem::take(&mut l.data).into();
        let (name, preview) = (l.file.name.clone(), l.file.preview.clone());
        let (id, of) = (id.to_string(), of.to_string());
        self.chat.chats.store.then(move |p| {
            let kept = chat_store::folder(p, &id)
                .zip(chat_store::own(p, &id))
                .ok_or_else(|| "not a chat's id".to_string())
                .and_then(|(f, own)| keep(&f, &own, &name, &data, &preview));
            let _ = slint::invoke_from_event_loop(move || {
                with_app(move |c| c.chat_file_kept(&id, &of, kept));
            });
        });
    }

    fn chat_file_kept(
        &mut self,
        id: &str,
        of: &str,
        kept: Result<(String, Option<Picture>), String>,
    ) {
        let c = self.chat.chats.get(id);
        let at = c.and_then(|c| Some((c.attach.iter().position(|l| l.id == of)?, c)));
        match (at, kept) {
            (Some((n, c)), Ok((file, picture))) => {
                let l = &mut c.attach[n];
                (l.file.file, l.file.picture) = (file, picture.is_some());
                if picture.is_none() {
                    l.file.preview = "".into();
                }
                (l.picture, l.step) = (picture, Step::Ready);
            }
            (Some((n, c)), Err(e)) => {
                log::warn!("a file for the chat was not kept: {e}");
                let l = c.attach.remove(n);
                c.attach_failed(&format!("{} could not be saved.", l.file.name));
            }
            // It was taken away meanwhile.
            (None, Ok((file, _))) => self.chat_file_drop(id, file),
            (None, Err(_)) => {}
        }
        self.chat_push(false);
        self.write_state();
    }

    pub(crate) fn chat_unattach(&mut self, id: &str, of: &str, failed: bool) {
        let Some(c) = self.chat.chats.get(id) else {
            return;
        };
        if !failed {
            c.attach_note.clear();
        }
        if let Some(n) = c.attach.iter().position(|l| l.id == of) {
            let file = c.attach.remove(n).file;
            if failed {
                c.attach_failed(&format!("{} could not be read.", file.name));
            }
            self.chat_file_drop(id, file.file);
        }
    }

    fn chat_file_drop(&self, id: &str, file: String) {
        let id = id.to_string();
        self.chat.chats.store.then(move |p| {
            if let Some((f, own)) = chat_store::folder(p, &id).zip(chat_store::own(p, &id)) {
                drop_file(&f, &own, &file);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quick_agent::Pick;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn b64(b: &[u8]) -> Arc<str> {
        STANDARD.encode(b).into()
    }

    #[test]
    fn a_file_is_kept_under_a_name_that_is_no_instruction() {
        let d = tempfile::tempdir().unwrap();
        let own = d.path().join("own");
        let small = "data:image/webp;base64,QUJD";
        let (a, p) = keep(d.path(), &own, "..\\..\\CLAUDE.md", &b64(b"hi"), small).unwrap();
        assert_eq!((a.as_str(), p), ("files/1-CLAUDE.md", None));
        assert_eq!(std::fs::read(d.path().join(&a)).unwrap(), b"hi");
        assert_eq!(&*preview_of(&own, &a), "", "no picture has none");
        let (b, _) = keep(d.path(), &own, "CLAUDE.md", &b64(b"two"), "").unwrap();
        assert_eq!(b, "files/2-CLAUDE.md");
        // What it is, its bytes say, not its name.
        let (c, p) = keep(d.path(), &own, "x.txt", &b64(PNG), small).unwrap();
        let p = p.expect("a picture");
        assert_eq!((p.kind.as_str(), &*p.data), ("image/png", &*b64(PNG)));
        assert_eq!(&*preview_of(&own, &c), small);
        assert!(is_ours(&a) && is_ours(&c));
        drop_file(d.path(), &own, &c);
        assert_eq!(std::fs::read_dir(d.path().join(FILES)).unwrap().count(), 2);
        assert!(keep(d.path(), &own, "x", &"%%%".into(), "").is_err());
    }

    #[test]
    fn a_folder_that_is_a_link_is_never_written_or_deleted_in() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(n);
        let own = at("own");
        // A junction needs no rights, so the tool can make one.
        let link = |from: &Path, to: &Path| {
            let done = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([from, to])
                .output();
            assert!(done.unwrap().status.success());
        };
        std::fs::create_dir_all(at("theirs").join(FILES)).unwrap();
        std::fs::write(at("theirs").join("1-a"), "x").unwrap();
        std::fs::write(at("theirs").join("files/1-a"), "x").unwrap();
        std::fs::create_dir(at("chat")).unwrap();
        link(&at("chat").join(FILES), &at("theirs"));
        link(&at("chat2"), &at("theirs"));
        for chat in ["chat", "chat2"] {
            assert!(keep(&at(chat), &own, "b", &b64(b"hi"), "").is_err());
            drop_file(&at(chat), &own, "files/1-a");
        }
        assert!(at("theirs").join("1-a").exists() && at("theirs").join("files/1-a").exists());
        assert_eq!(std::fs::read_dir(at("theirs")).unwrap().count(), 2);
        // A real one cannot be swapped while the app is at it.
        let h = Held::new(&at("chat3"), true).unwrap();
        assert!(std::fs::rename(at("chat3").join(FILES), at("chat3").join("x")).is_err());
        assert!(std::fs::rename(at("chat3"), at("x")).is_err());
        drop(h);
        assert!(std::fs::rename(at("chat3"), at("x")).is_ok());
    }

    #[test]
    fn only_a_file_of_ours_and_a_small_picture_are_taken_from_the_disk() {
        for bad in [
            "",
            "files",
            "files/",
            "files/..",
            "files/a/b",
            "files/a\\b",
            "files/C:x",
            "/files/a",
            "../a",
            "C:\\a",
        ] {
            assert!(!is_ours(bad), "{bad}");
        }
        assert!(is_preview("data:image/png;base64,QUJD+/=="));
        for bad in [
            "",
            "https://a.no/x.png",
            "data:text/html;base64,QUJD",
            "data:image/svg+xml;base64,QUJD",
            "data:image/png;base64,\"onload=",
        ] {
            assert!(!is_preview(bad), "{bad}");
        }
        assert!(!is_preview(&format!(
            "data:image/png;base64,{}",
            "A".repeat(PREVIEW_MAX)
        )));
    }

    #[test]
    fn a_file_comes_in_pieces_and_never_more_than_it_said() {
        let mut c = One::new("a".into(), &Pick::default());
        assert_eq!(c.attach("1", "a.txt", 4, ""), Ok(()));
        assert_eq!(c.piece("2", "QUJD"), None);
        assert_eq!(c.piece("1", "QUJD"), Some(false));
        assert!(c.take_files().is_none(), "it is not here yet");
        assert_eq!(c.piece("1", "RAAAA"), None);
        assert_eq!(c.piece("1", "RA=="), Some(true));
        assert!(c.attach("3", "b", FILE_MAX + 1, "").is_err());
        assert!(c.attach("3", "b", 0, "").is_err());
        assert_eq!(c.attach("3", "b", FILE_MAX, ""), Ok(()));
        assert!(c.attach("4", "c", FILE_MAX, "").is_err(), "all of them");
        for n in 0..18 {
            assert_eq!(c.attach(&format!("n{n}"), "x", 1, ""), Ok(()));
        }
        assert!(c.attach("5", "x", 1, "").is_err());
    }

    #[test]
    fn too_many_large_pictures_go_as_files_and_reasons_stay() {
        let mut c = One::new("a".into(), &Pick::default());
        for n in ["1", "2", "3"] {
            assert_eq!(c.attach(n, "a.png", 8 * 1024 * 1024, ""), Ok(()));
            let l = c.attach.last_mut().unwrap();
            (l.step, l.file.picture) = (Step::Ready, true);
            l.picture = Some(Picture {
                kind: "image/png".into(),
                file: n.into(),
                data: "".into(),
            });
        }
        let w = c.take_files().unwrap();
        assert_eq!((w.pictures.len(), w.files.len()), (2, 3));
        assert!(!w.files[2].picture, "its path is in the text");
        for why in ["A.", "B.", "A."] {
            c.attach_failed(why);
        }
        assert_eq!(c.attach_note, "A. B.");
    }

    #[test]
    fn files_go_as_paths_and_pictures_do_not() {
        let f = |file: &str, picture| Attached {
            name: "x".into(),
            file: file.into(),
            picture,
            ..Attached::default()
        };
        let dir = Path::new("C:\\p\\chats\\a");
        let mut w = With {
            files: vec![f("files/1-a.png", true)],
            ..With::default()
        };
        assert_eq!(with_paths("Hi", &w, dir), "Hi");
        assert_eq!(with_paths("", &w, dir), "");
        w.files.push(f("files/2-b.pdf", false));
        let list = "Files that I attached:\n- C:\\p\\chats\\a\\files\\2-b.pdf";
        assert_eq!(with_paths("Hi", &w, dir), format!("Hi\n\n{list}"));
        assert_eq!(with_paths("", &w, dir), list);
    }
}
