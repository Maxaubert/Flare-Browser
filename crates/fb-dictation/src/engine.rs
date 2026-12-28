//! The engine: whisper.cpp's `parakeet-cli.exe`, one process for one piece of sound. The sound goes in through a pipe and
//! the words come out, so nothing is on the disk. Measured 2026-12-28 on 8 threads: 1.6 s for 11 s of speech (0.7 s of it
//! the model's load), 7 s for 70 s, 33 s for 212 s: it slows down with the length, so `take` gives it short pieces.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fb_win::job::Job;
use sha2::{Digest, Sha256};

/// The longest one piece may take. A slow PC is no error.
const LIMIT: Duration = Duration::from_secs(180);
const NO_WINDOW: u32 = 0x0800_0000;
const EXE: &str = "parakeet-cli.exe";

/// The folder beside the program, and in it every file of whisper.cpp b5130 that is started or loaded, with its SHA-256.
/// `tools/fetch-speech.ps1` has the same list.
pub const FOLDER: &str = "speech";
const FILES: [(&str, &str); 13] = [
    (
        EXE,
        "8de0c0805272b17d779aa2a0a12d4e6e99b076d3843e12da54ee5ae7fe00c829",
    ),
    (
        "parakeet.dll",
        "fac30f11a9ed424e7897ed02c7186377ff7201bc9bc59bc5e025c84d296cd367",
    ),
    (
        "ggml.dll",
        "c6e88687d6aa0238f2e834a87958f38d2dc96075a6a7bf6fb8b9cd728a0faed2",
    ),
    (
        "ggml-base.dll",
        "a5241b52206f61c9dfd6f0f53a8ef19076f9528ead2db1e039a66d7e03817bfc",
    ),
    (
        "ggml-cpu-alderlake.dll",
        "5a5b11dcd38e321b13f85c95414940db9eab1132be3da6342f03dfb1d8e51bd5",
    ),
    (
        "ggml-cpu-cannonlake.dll",
        "2c858781450b52eda95c381232cc65c9e19cbf621cc7b254d8c44fdbab77791e",
    ),
    (
        "ggml-cpu-cascadelake.dll",
        "ddf49bb749b34800afcb3d6224544966a05c5d00f1d0b6565bee9f3b010dd53c",
    ),
    (
        "ggml-cpu-haswell.dll",
        "6b772e094b8976e22b4c043be86a1a8deda4b50511dc803a693b652c51b24944",
    ),
    (
        "ggml-cpu-icelake.dll",
        "bbd87ea5920edc401054848071ad2ef8c96bbf8007c4e4cd0ea82ba9b9e3bd10",
    ),
    (
        "ggml-cpu-sandybridge.dll",
        "de2ad5f84c7dfa557d515b3678d6452ce0216590268b2ca79cc537fe87cf239d",
    ),
    (
        "ggml-cpu-skylakex.dll",
        "9fa3f9d984ca42d568181dd345072299db2978b328800343218c2c7f000b7152",
    ),
    (
        "ggml-cpu-sse42.dll",
        "740fc769ef433985dfdb24a609a42d5acf188abda52287a4d89b89b567507c19",
    ),
    (
        "ggml-cpu-x64.dll",
        "43ccf32b9b70aa4c47d0a12ac2ed3c241e0045571acdad565ecd9d1f99ffc08b",
    ),
];

/// What writes the words down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Engine {
    Real {
        dir: PathBuf,
        model: PathBuf,
    },
    /// A test's: a file with what each piece is said to hold, a line for each; the last one stays.
    Says(PathBuf),
}

/// The SHA-256 of a file.
pub fn sha256(path: &Path) -> std::io::Result<String> {
    // sync-ok: a worker's call
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Every file is there and is the one it should be; else the name of the first that is not.
pub fn check(dir: &Path) -> Result<(), &'static str> {
    let wrong = FILES
        .iter()
        .find(|(name, want)| sha256(&dir.join(name)).ok().as_deref() != Some(want));
    wrong.map_or(Ok(()), |(name, _)| Err(name))
}

/// The engine reads the model's path in the code page of Windows: a name it cannot spell goes in its short form.
fn plain(path: &Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    if path.as_os_str().is_ascii() {
        return path.to_path_buf();
    }
    let long: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut short = [0u16; 1024];
    // SAFETY: a string with its end, and a buffer with its length.
    let n = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(
            long.as_ptr(),
            short.as_mut_ptr(),
            short.len() as u32,
        )
    } as usize;
    if n == 0 || n >= short.len() {
        return path.to_path_buf();
    }
    std::ffi::OsString::from_wide(&short[..n]).into()
}

impl Engine {
    /// The words in `wav`. `Err` says what went wrong, for the log: never what was said. `piece` counts from 0.
    pub fn words(&self, wav: &[u8], piece: usize, stop: &AtomicBool) -> Result<String, String> {
        match self {
            Self::Real { dir, model } => run(dir, model, wav, stop),
            Self::Says(file) => {
                // sync-ok: a test's
                let all = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
                let line = all.lines().nth(piece).or(all.lines().last());
                match line {
                    Some("!") | None => Err("the stand-in fails".into()),
                    Some(l) => Ok(l.to_string()),
                }
            }
        }
    }
}

fn run(dir: &Path, model: &Path, wav: &[u8], stop: &AtomicBool) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 8));
    let job = Job::kill_on_close().map_err(|e| e.to_string())?;
    let mut child = Command::new(dir.join(EXE))
        .arg("-m")
        .arg(plain(model))
        .args(["-f", "-", "-np", "-ng", "-t", &threads.to_string()])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Err(e) = job.assign(child.id()) {
        let _ = child.kill();
        return Err(format!("not in its job: {e}"));
    }
    let (sound, out, err) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    std::thread::scope(|s| {
        // A process that ended closes its pipe: its answer says why.
        s.spawn(move || sound.map(|mut p| p.write_all(wav)));
        let out = s.spawn(move || all_of(out));
        let err = s.spawn(move || all_of(err));
        let until = Instant::now() + LIMIT;
        let code = loop {
            match child.try_wait() {
                Ok(Some(c)) => break c.code(),
                Ok(None) if stop.load(Ordering::SeqCst) || Instant::now() > until => {
                    let _ = child.kill();
                    // sync-ok: `take`'s own thread, and the process was just ended
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)), // sync-ok: `take`'s own thread
                Err(_) => break None,
            }
        };
        // The process is gone, so its pipes are at their end.
        let out = out.join().unwrap_or_default(); // sync-ok: as said
        let err = err.join().unwrap_or_default(); // sync-ok: as said
        // It says that it cannot read the sound with the code 0.
        match err.lines().find(|l| l.starts_with("error:")) {
            Some(l) => Err(l.trim().chars().take(200).collect()),
            None if code != Some(0) => Err(format!("it ended with {code:?}")),
            None => Ok(out.trim().to_string()),
        }
    })
}

fn all_of(pipe: Option<impl Read>) -> String {
    let mut all = Vec::new();
    if let Some(p) = pipe {
        let _ = p.take(4 * 1024 * 1024).read_to_end(&mut all);
    }
    String::from_utf8_lossy(&all).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/x64")
    }

    #[test]
    fn the_fetched_files_are_the_right_ones() {
        assert_eq!(check(&bundled()), Ok(()), "run tools/fetch-speech.ps1");
        let t = tempfile::tempdir().unwrap();
        assert_eq!(check(t.path()), Err(EXE));
    }

    #[test]
    fn the_script_fetches_the_same_files() {
        let ps = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/fetch-speech.ps1");
        let ps = std::fs::read_to_string(ps).unwrap();
        for (name, hash) in FILES {
            assert!(ps.contains(&format!("'{name}' = '{hash}'")), "{name}");
        }
    }

    #[test]
    fn a_missing_model_is_an_error_and_not_no_words() {
        let r = run(
            &bundled(),
            Path::new("C:/no/model.bin"),
            &crate::wav::encode(&[0.0; 1600]),
            &AtomicBool::new(false),
        );
        assert!(r.is_err(), "{r:?}");
    }

    /// By hand: `FB_SPEECH_MODEL` is the model and `FB_SPEECH_WAV` some speech.
    #[test]
    #[ignore = "needs the model"]
    fn real_words() {
        let at = |n: &str| PathBuf::from(std::env::var_os(n).unwrap());
        let wav = std::fs::read(at("FB_SPEECH_WAV")).unwrap();
        let words = run(
            &bundled(),
            &at("FB_SPEECH_MODEL"),
            &wav,
            &AtomicBool::new(false),
        )
        .unwrap();
        println!("{words}");
        assert!(words.split_whitespace().count() > 5);
    }
}
