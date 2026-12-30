//! fb-win: the Windows glue of the window (copied from Flare's `flare-win`, selected files): the
//! names the outside world sees, the profile folders, window state, monitors, the single-instance
//! lock and hand-off, the frameless window's edges, the DWM frame, the e2e parking spot, the Job
//! Object, the clipboard write, the shell open, the end of the Windows session and the memory of processes. Also the
//! quick message key while the window is in front (`front_key`) and the e2e's typed keys (`page_key`).

#[cfg(windows)]
pub mod advanced_color;
pub mod atomic;
pub mod capture_use;
pub mod child_order;
pub mod clipboard;
pub mod debounce;
pub mod default_browser;
#[cfg(windows)]
pub mod detached;
pub mod diag;
#[cfg(windows)]
pub mod dim_window;
pub mod disk;
pub mod dwm;
pub mod file_dialog;
pub mod front_key;
#[cfg(windows)]
pub mod helper_pipe;
pub mod job;
pub mod keyboard;
pub mod keys_home;
pub mod languages;
#[cfg(windows)]
pub mod layered;
pub mod loop_window;
pub mod mem;
pub mod monitors;
pub mod names;
pub mod owned;
pub mod page_key;
pub mod paths;
pub mod popup_look;
pub mod port_owner;
pub mod power;
pub mod private;
pub mod private_file;
#[cfg(windows)]
pub mod proc_watch;
pub mod resize_edges;
pub mod session_end;
pub mod shell_open;
#[cfg(windows)]
pub mod shroud;
pub mod single_instance;
pub mod sys_stats;
#[cfg(windows)]
pub mod system_caret;
pub mod system_theme;
/// Process helpers for tests (the `test-util` feature).
#[cfg(all(windows, any(test, feature = "test-util")))]
pub mod test_proc;
#[cfg(target_arch = "x86_64")]
pub mod thread_stack;
pub mod time_zone;
pub mod tip_look;
pub mod window_app_id;
pub mod window_edge;
pub mod window_icon;
pub mod window_park;
pub mod window_state;
