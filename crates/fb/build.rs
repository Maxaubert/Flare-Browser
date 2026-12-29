use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(windows)]
#[path = "src/rc_text.rs"]
#[allow(dead_code)]
mod rc_text;

/// The ConPTY files the terminal loads (fetched by tools/fetch-conpty.ps1, hash-checked again at run time).
const BUNDLED: [&str; 2] = ["conpty.dll", "OpenConsole.exe"];

/// The third-party notices at the repo's root, shipped next to the exe.
const NOTICES: [&str; 2] = ["THIRD-PARTY-NOTICES.md", "THIRD-PARTY-CRATES.md"];

fn main() {
    embed_icons();
    slint_build::compile("ui/app.slint").expect("Slint UI failed to compile");
    // The target, not the host: `cfg!(windows)` in a build script describes the machine running it.
    let target_windows = env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    if target_windows {
        write_resource();
        copy_bundled_conpty();
        copy_speech();
        copy_notices();
        // An 8 MiB main thread stack, as macOS and Linux give. Windows gives 1 MiB, and in a debug build
        // Slint's window constructor puts several copies of the window struct on it (Flare, #346).
        if env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc") {
            println!("cargo:rustc-link-arg-bin=FlareBrowser=/STACK:8388608");
        }
    }
}

/// The exe's icon and version resource: Max's app icon (`build/icon.ico`, made by `tools/make-icon.py`)
/// and the workspace version, written as resource text into OUT_DIR and compiled there. A missing
/// RC.EXE fails the build here, loudly.
#[cfg(windows)]
fn write_resource() {
    let manifest =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets the manifest dir"));
    // crates/fb -> the workspace root, two levels up, with no `..` left in the path.
    let icon = manifest
        .parent()
        .and_then(Path::parent)
        .expect("the fb crate sits two levels under the workspace root")
        .join("build")
        .join("icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed=src/rc_text.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let version = env::var("CARGO_PKG_VERSION").expect("cargo sets the package version");
    let text = rc_text::rc_text(&version, &icon.to_string_lossy());
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("fb.rc");
    fs::write(&out, text).expect("write the generated resource script");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_required()
        .expect("embed the exe resource (fb.rc)");
}

/// A Windows exe built on a non-Windows host: embed-resource is a Windows-host build dependency, so
/// the resource cannot be compiled here. Cross-building the Windows exe is not supported.
#[cfg(not(windows))]
fn write_resource() {
    panic!("the Windows exe resource (fb.rc) can only be built on a Windows host");
}

/// Copies the fetched ConPTY files next to the built exe (the profile folder), so a debug or release run finds
/// them (copied from Flare's build step). Best effort: a missing file is a build warning (run
/// tools/fetch-conpty.ps1), and the terminal says so at run time; the app itself starts without them.
fn copy_bundled_conpty() {
    let src_dir = Path::new("../fb-term/bundled/x64");
    for name in BUNDLED {
        println!("cargo:rerun-if-changed={}", src_dir.join(name).display());
    }
    let Some(profile) = profile_dir() else {
        println!("cargo:warning=cannot find the profile folder; the bundled ConPTY is not copied");
        return;
    };
    for name in BUNDLED {
        let from = src_dir.join(name);
        if !from.is_file() {
            println!(
                "cargo:warning={} is missing: run tools/fetch-conpty.ps1 (the terminal needs it)",
                from.display()
            );
            continue;
        }
        if let Err(e) = fs::copy(&from, profile.join(name)) {
            println!(
                "cargo:warning=cannot copy {} next to the exe: {e}",
                from.display()
            );
        }
    }
}

/// The speech engine's files (tools/fetch-speech.ps1) go into `speech` next to the exe; `fb-dictation` checks their hashes
/// before it uses them. Without them the app starts, and the chat's microphone says that they are missing.
fn copy_speech() {
    let from = Path::new("../fb-dictation/bundled/x64");
    println!("cargo:rerun-if-changed={}", from.display());
    let Some(to) = profile_dir().map(|p| p.join("speech")) else {
        println!("cargo:warning=cannot find the profile folder; the speech engine is not copied");
        return;
    };
    let Ok(files) = fs::read_dir(from) else {
        println!("cargo:warning=the speech engine is missing: run tools/fetch-speech.ps1");
        return;
    };
    let made = fs::create_dir_all(&to);
    let copied = made.and_then(|()| {
        files
            .flatten()
            .try_for_each(|f| fs::copy(f.path(), to.join(f.file_name())).map(|_| ()))
    });
    if let Err(e) = copied {
        println!("cargo:warning=cannot copy the speech engine next to the exe: {e}");
    }
}

/// The icons a tile can have (tools/fetch-icons.ps1) go into the exe, for `icon_pack.rs`. Without them the picker is empty.
fn embed_icons() {
    let from = Path::new("bundled/icons.pack");
    println!("cargo:rerun-if-changed={}", from.display());
    let pack = fs::read(from).unwrap_or_else(|_| {
        println!("cargo:warning=the tiles' icons are missing: run tools/fetch-icons.ps1");
        Vec::new()
    });
    let to = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("icons.pack");
    fs::write(&to, pack).expect("write the icons for the exe");
}

/// The third-party notices (PR 21, audit finding 1) go next to the built exe, so they ship with it, as the shield
/// page's About block says. A missing file is a build warning.
fn copy_notices() {
    let Some(profile) = profile_dir() else {
        println!("cargo:warning=cannot find the profile folder; the notices are not copied");
        return;
    };
    for name in NOTICES {
        let from = Path::new("../..").join(name);
        println!("cargo:rerun-if-changed={}", from.display());
        if let Err(e) = fs::copy(&from, profile.join(name)) {
            println!(
                "cargo:warning=cannot copy {} next to the exe: {e}",
                from.display()
            );
        }
    }
}

/// OUT_DIR is `<profile>/build/<pkg>-<hash>/out`, so the profile folder is its third ancestor.
fn profile_dir() -> Option<PathBuf> {
    let out = env::var("OUT_DIR").ok()?;
    Path::new(&out).ancestors().nth(3).map(Path::to_path_buf)
}
