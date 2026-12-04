use std::env;
use std::fs;
use std::path::PathBuf;

#[cfg(windows)]
#[path = "src/rc_text.rs"]
#[allow(dead_code)]
mod rc_text;

fn main() {
    slint_build::compile("ui/app.slint").expect("Slint UI failed to compile");
    // The target, not the host: `cfg!(windows)` in a build script describes the machine running it.
    let target_windows = env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    if target_windows {
        write_resource();
        // An 8 MiB main thread stack, as macOS and Linux give. Windows gives 1 MiB, and in a debug build
        // Slint's window constructor puts several copies of the window struct on it (Flare, #346).
        if env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|e| e == "msvc") {
            println!("cargo:rustc-link-arg-bin=FlareBrowser=/STACK:8388608");
        }
    }
}

/// The exe's version resource: the workspace version, written as resource text into OUT_DIR and
/// compiled there. A missing RC.EXE fails the build here, loudly.
#[cfg(windows)]
fn write_resource() {
    println!("cargo:rerun-if-changed=src/rc_text.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let version = env::var("CARGO_PKG_VERSION").expect("cargo sets the package version");
    let text = rc_text::rc_text(&version);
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
