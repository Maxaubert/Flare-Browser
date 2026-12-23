//! `claude` in Flare Browser's terminal: starts the real `claude` (`FB_HELPER_CLAUDE`) with the helper's MCP server,
//! hooks and system prompt note. The app copies this program to `<profile>\\helper\\bin\\claude.exe`, first on the
//! shells' `PATH` (`helper::write_files`); the helper's files are one folder up.

#[path = "../claude_args.rs"]
mod claude_args;

use std::process::{Command, exit};

/// Ctrl+C and Ctrl+Break go to every program of the console: the real `claude` decides, this one waits for it.
unsafe extern "system" fn stay(kind: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT};
    i32::from(kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT)
}

fn main() {
    let Some(real) = std::env::var_os("FB_HELPER_CLAUDE").filter(|v| !v.is_empty()) else {
        eprintln!("Flare Browser: claude was not found on PATH.");
        exit(9009);
    };
    let me = std::env::current_exe().unwrap_or_default();
    let Some(dir) = me.parent().and_then(|bin| bin.parent()) else {
        eprintln!("Flare Browser: the helper's folder was not found.");
        exit(1);
    };
    // SAFETY: a handler of this program's own, for its whole life (a child does not inherit it).
    unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(stay), 1) };
    let args = claude_args::full(dir, std::env::args_os().skip(1).collect());
    match Command::new(&real).args(args).status() {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("Flare Browser: {} did not start: {e}", real.display());
            exit(1);
        }
    }
}
