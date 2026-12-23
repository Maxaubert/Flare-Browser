//! The `claude` of the terminal (`src/bin/fb-claude.rs`) against a stand-in for the real one.

use std::path::Path;
use std::process::Command;

fn run(root: &Path, args: &[&str]) -> (String, Option<i32>) {
    let bin = root.join("helper").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let me = bin.join("claude.exe");
    if !me.exists() {
        std::fs::copy(env!("CARGO_BIN_EXE_fb-claude"), &me).unwrap();
    }
    let real = root.join("claude.cmd");
    std::fs::write(&real, "@echo ARGS: %*\r\n@exit /b 7\r\n").unwrap();
    let out = Command::new(&me)
        .args(args)
        .env("FB_HELPER_CLAUDE", &real)
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.code(),
    )
}

#[test]
fn arguments_arrive_as_they_were_given() {
    let dir = tempfile::tempdir().unwrap();
    let (out, code) = run(dir.path(), &["hello", "two words"]);
    assert_eq!(code, Some(7), "the exit code comes through");
    assert!(out.contains("mcp.json") && out.contains("--append-system-prompt-file"));
    assert!(out.trim_end().ends_with("\"two words\""), "{out}");
    let (out, _) = run(dir.path(), &["mcp", "list"]);
    assert!(
        !out.contains("--mcp-config") && out.contains("list"),
        "{out}"
    );
    // Text is text: one line comes back, whatever is in it.
    for odd in ["a & echo two", "a\" & echo two & \"", "a | b > c", "%OS%"] {
        let (out, _) = run(dir.path(), &["-p", odd]);
        assert_eq!(out.lines().count(), 1, "{odd}: {out}");
    }
    assert!(!dir.path().join("c").exists());
}

#[test]
fn without_the_real_claude_it_says_so() {
    let out = Command::new(env!("CARGO_BIN_EXE_fb-claude"))
        .env_remove("FB_HELPER_CLAUDE")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(9009));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not found"));
}
