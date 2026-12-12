//! The browsing helper's channel (PR 18): a local named pipe through which a program started in the terminal panel
//! (the `--helper-hook` and `--helper-mcp` subcommands that Claude Code runs) asks the running browser about the
//! page in front. One JSON request line per connection, one JSON answer line back.
//!
//! Safety, in layers (the pattern of the single-instance pipe and of Flare's control pipe):
//! - The name carries the user's SID, the session and the profile's hash, so two profiles or users never meet.
//! - The pipe has a protected DACL with one ACE (the current user), rejects remote clients and is made
//!   first-instance, so a squatter's pipe of the same name makes the server's start fail instead.
//! - The client checks that the process serving the pipe is the one the shell was told about (`FB_HELPER_PID`)
//!   and runs as the same user in the same session, before it writes a byte.
//! - The app checks a random token of this run (`FB_HELPER_TOKEN`, given only to the shells it starts, never
//!   written to disk or logged) on every request.

use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE,
    LocalFree,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
    PIPE_WAIT,
};

use crate::single_instance::{
    Identity, IdentitySource, WindowsIdentity, current_identity, dacl_sddl, descriptor_from_sddl,
    profile_hash, verify_peer,
};

/// The longest request line the server reads.
pub const REQUEST_MAX: usize = 64 * 1024;
/// The longest answer line a client reads (a page's text or a screenshot fits).
pub const ANSWER_MAX: usize = 24 * 1024 * 1024;
/// How long a client that connected may take to write its request.
const READ_DEADLINE: Duration = Duration::from_secs(2);
/// How long a client may take to read its answer (a screenshot of some megabytes is read in far less).
const WRITE_DEADLINE: Duration = if cfg!(test) {
    Duration::from_millis(1500)
} else {
    Duration::from_secs(10)
};
/// After a deadline, how often the watchdog cancels again until the I/O has ended.
const CANCEL_AGAIN: Duration = Duration::from_millis(50);
/// How long `HelperServer::stop` tries to reach its own pipe.
const STOP_WAIT: Duration = Duration::from_secs(1);
/// Connections served at once; more are refused (closed) until one ends.
const MAX_CLIENTS: usize = 8;

/// `\\.\pipe\<HELPER_PIPE_PREFIX>.<sid>.<session>.<profile hash>`.
pub fn pipe_name_for(profile: &std::path::Path, who: &Identity) -> String {
    format!(
        "\\\\.\\pipe\\{}.{}.{}.{}",
        crate::names::HELPER_PIPE_PREFIX,
        who.sid,
        who.session,
        profile_hash(profile)
    )
}

/// The helper pipe's name for this user, session and profile; None when Windows will not say who we are.
pub fn pipe_name(profile: &std::path::Path) -> Option<String> {
    current_identity().map(|who| pipe_name_for(profile, &who))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// What answers a request: the request line in, the answer line out (no line ends in either).
pub type Handler = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// The running server. Dropping it stops it.
pub struct HelperServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pipe: String,
}

fn create_instance(
    name: &[u16],
    sd: windows_sys::Win32::Security::PSECURITY_DESCRIPTOR,
    first: bool,
) -> Result<usize, String> {
    let attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let open_mode = PIPE_ACCESS_DUPLEX
        | if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    // SAFETY: `name` is NUL-terminated and `attrs` points at a live descriptor; both outlive the call.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            &attrs,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: the last error of the call above.
        return Err(format!("CreateNamedPipeW failed (error {})", unsafe {
            GetLastError()
        }));
    }
    Ok(h as usize)
}

impl HelperServer {
    /// Makes the pipe `name` for the current user and serves it on threads of its own. Fails when a pipe of
    /// that name exists already (another run of this profile, or a squatter).
    pub fn start(name: &str, handler: Handler) -> Result<Self, String> {
        let who = current_identity().ok_or("could not read the current user")?;
        let sd = descriptor_from_sddl(&dacl_sddl(&who.sid))?;
        let wname = wide(name);
        let first = match create_instance(&wname, sd, true) {
            Ok(h) => h,
            Err(e) => {
                // SAFETY: the descriptor came from the SDDL conversion; freed once.
                unsafe { LocalFree(sd) };
                return Err(e);
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let sd_raw = sd as usize;
        let thread = std::thread::Builder::new()
            .name("fb-helper-accept".into())
            .spawn(move || {
                accept_loop(first, &wname, sd_raw, &flag, &handler);
                // SAFETY: the descriptor came from the SDDL conversion; this thread was its last user.
                unsafe { LocalFree(sd_raw as _) };
            })
            .map_err(|e| {
                // SAFETY: the thread did not start, so the first instance and the descriptor are still ours; each
                // is freed once.
                unsafe {
                    CloseHandle(first as _);
                    LocalFree(sd_raw as _);
                }
                format!("could not start the helper's thread: {e}")
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
            pipe: name.to_string(),
        })
    }

    pub fn pipe(&self) -> &str {
        &self.pipe
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.stop.store(true, Ordering::SeqCst);
        // A connect unblocks the accept thread's ConnectNamedPipe.
        let started = Instant::now();
        while !thread.is_finished() && started.elapsed() < STOP_WAIT {
            let _ = std::fs::OpenOptions::new() // sync-ok: quit, bounded by STOP_WAIT
                .read(true)
                .write(true)
                .open(&self.pipe);
            std::thread::sleep(Duration::from_millis(10)); // sync-ok: quit, bounded by STOP_WAIT
        }
        if thread.is_finished() {
            let _ = thread.join(); // sync-ok: the accept thread has finished
        } else {
            log::warn!("the helper pipe's thread did not stop; leaving it behind");
        }
    }
}

impl Drop for HelperServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(first: usize, name: &[u16], sd: usize, stop: &AtomicBool, handler: &Handler) {
    let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut pending = first;
    loop {
        // SAFETY: `pending` is a pipe instance this thread owns; no OVERLAPPED, so it blocks.
        let ok = unsafe { ConnectNamedPipe(pending as _, std::ptr::null_mut()) }; // sync-ok: accept thread waits for a client
        // SAFETY: the last error of the call above.
        let err = unsafe { GetLastError() };
        if stop.load(Ordering::SeqCst) {
            // SAFETY: the instance this thread owns, closed once.
            unsafe { CloseHandle(pending as _) };
            return;
        }
        let connected = ok != 0 || err == ERROR_PIPE_CONNECTED;
        let conn = pending;
        // Listen again before serving, so the next client never meets a missing pipe.
        pending = loop {
            match create_instance(name, sd as _, false) {
                Ok(h) => break h,
                Err(e) => {
                    log::warn!("the helper pipe: {e}");
                    if stop.load(Ordering::SeqCst) {
                        // SAFETY: the connected instance, closed once.
                        unsafe { CloseHandle(conn as _) };
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100)); // sync-ok: the accept thread, retrying
                }
            }
        };
        if !connected || active.load(Ordering::SeqCst) >= MAX_CLIENTS {
            // SAFETY: an instance this thread owns, closed once.
            unsafe { CloseHandle(conn as _) };
            continue;
        }
        active.fetch_add(1, Ordering::SeqCst);
        let (handler, count) = (Arc::clone(handler), Arc::clone(&active));
        let spawned = std::thread::Builder::new()
            .name("fb-helper-client".into())
            .spawn(move || {
                serve(conn, &handler);
                count.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            active.fetch_sub(1, Ordering::SeqCst);
            // SAFETY: the thread did not start, so the instance is still ours; closed once.
            unsafe { CloseHandle(conn as _) };
        }
    }
}

/// One connection: its request line, the handler's answer, then the pipe is closed. Reading the request and
/// writing the answer each have a deadline, so a client that never writes or never reads frees its slot.
fn serve(conn: usize, handler: &Handler) {
    // SAFETY: `conn` is a connected pipe instance this thread now owns; the File closes it once.
    let mut file = unsafe { std::fs::File::from_raw_handle(conn as _) };
    let request = read_line_within(&mut file, REQUEST_MAX, READ_DEADLINE);
    if let Some(line) = request {
        // The handler is not under the deadline: it waits for the app with its own limit.
        let mut answer = handler(&line);
        answer.retain(|c| c != '\n' && c != '\r');
        answer.push('\n');
        within(WRITE_DEADLINE, || {
            if file.write_all(answer.as_bytes()).is_ok() {
                // SAFETY: the open pipe handle; waits until the client read what was written (or left, or the
                // deadline cancelled the wait).
                unsafe { FlushFileBuffers(file.as_raw_handle() as _) };
            }
        });
    }
    // SAFETY: the open pipe handle; ends the connection before the handle closes.
    unsafe { DisconnectNamedPipe(file.as_raw_handle() as _) };
}

/// Runs `io` on this thread and cancels its blocking I/O once `deadline` has passed, and again every
/// [`CANCEL_AGAIN`] until `io` returns: a cancel that lands between two reads or writes is not the last.
fn within<T>(deadline: Duration, io: impl FnOnce() -> T) -> T {
    use windows_sys::Win32::System::IO::CancelSynchronousIo;
    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenThread, THREAD_TERMINATE};
    // SAFETY: plain call; the id names this thread.
    let tid = unsafe { GetCurrentThreadId() };
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let dog = std::thread::Builder::new()
        .name("fb-helper-watch".into())
        .spawn(move || {
            let mut next = deadline;
            // sync-ok: the watchdog thread, ends when told (or when `io`'s thread drops the sender)
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(next) {
                // SAFETY: a handle opened here and closed here; a null handle is checked.
                let h = unsafe { OpenThread(THREAD_TERMINATE, 0, tid) };
                if !h.is_null() {
                    // SAFETY: `h` is a live thread handle with the right the call needs.
                    unsafe {
                        CancelSynchronousIo(h);
                        CloseHandle(h);
                    }
                }
                next = CANCEL_AGAIN;
            }
        })
        .ok();
    let got = io();
    let _ = done.send(());
    if let Some(d) = dog {
        // Joined before any other I/O on this thread, so a late cancel cannot reach it.
        let _ = d.join(); // sync-ok: the watchdog ends at once once told
    }
    got
}

/// Reads up to the first `\n` (not kept), at most `max` bytes, cancelling reads past `deadline`.
/// None on a too-long line, a read error, the time running out, or bytes that are not UTF-8.
fn read_line_within(file: &mut std::fs::File, max: usize, deadline: Duration) -> Option<String> {
    within(deadline, || read_line(file, max))
}
fn read_line(r: &mut impl Read, max: usize) -> Option<String> {
    let mut data: Vec<u8> = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = r.read(&mut buf).ok()?; // sync-ok: a worker or client thread, bounded by its watchdog
        if n == 0 {
            break;
        }
        if let Some(i) = buf[..n].iter().position(|b| *b == b'\n') {
            if data.len() + i > max {
                return None;
            }
            data.extend_from_slice(&buf[..i]);
            break;
        }
        if data.len() + n > max {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
    }
    let mut s = String::from_utf8(data).ok()?;
    if s.ends_with('\r') {
        s.pop();
    }
    Some(s)
}

/// Why a call did not get an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum CallError {
    /// No pipe of that name: the browser is not running (or this shell is not one of its).
    NotRunning,
    /// The pipe is served by another process, user or session than the one named: nothing was written.
    Untrusted(String),
    /// Anything else (a timeout, a broken pipe, an answer too long).
    Failed(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str("Flare Browser is not running"),
            Self::Untrusted(m) | Self::Failed(m) => f.write_str(m),
        }
    }
}

/// Sends one request line to the pipe `name`, which must be served by process `pid` running as this user in this
/// session, and gives its answer line. Waits at most `timeout` in all.
pub fn call(name: &str, pid: u32, request: &str, timeout: Duration) -> Result<String, CallError> {
    call_with(name, pid, request, timeout, &WindowsIdentity)
}

/// [`call`] with the identity source made explicit (a test stands in another user).
pub fn call_with(
    name: &str,
    pid: u32,
    request: &str,
    timeout: Duration,
    source: &dyn IdentitySource,
) -> Result<String, CallError> {
    let started = Instant::now();
    let me = current_identity().ok_or_else(|| CallError::Failed("no identity".into()))?;
    let mut file = loop {
        // SECURITY_IDENTIFICATION: the server can learn who we are, never act as us.
        match std::fs::OpenOptions::new() // sync-ok: a short-lived helper process, bounded by `timeout`
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name)
        {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                if started.elapsed() >= timeout {
                    return Err(CallError::Failed("the browser is busy".into()));
                }
                std::thread::sleep(Duration::from_millis(20)); // sync-ok: a helper process, bounded
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(CallError::NotRunning);
            }
            Err(e) => return Err(CallError::Failed(e.to_string())),
        }
    };
    let mut server: u32 = 0;
    // SAFETY: the open pipe handle; `server` outlives the call.
    if unsafe { GetNamedPipeServerProcessId(file.as_raw_handle() as _, &mut server) } == 0 {
        return Err(CallError::Untrusted(
            "could not tell who serves the pipe".into(),
        ));
    }
    if server != pid {
        return Err(CallError::Untrusted(
            "the pipe is not served by the browser that started this terminal".into(),
        ));
    }
    verify_peer(&me, source.of_pid(server).as_ref()).map_err(CallError::Untrusted)?;
    let mut line = request.replace(['\n', '\r'], " ");
    line.push('\n');
    file.write_all(line.as_bytes())
        .map_err(|e| CallError::Failed(e.to_string()))?;
    let left = timeout.saturating_sub(started.elapsed());
    read_line_within(&mut file, ANSWER_MAX, left.max(Duration::from_millis(50)))
        .ok_or_else(|| CallError::Failed("no answer from the browser in time".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_name() -> String {
        let who = current_identity().expect("identity");
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fb-helper-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        pipe_name_for(&dir, &who)
    }

    fn me() -> u32 {
        std::process::id()
    }

    #[test]
    fn the_name_carries_the_prefix_the_user_and_the_profile() {
        let who = Identity {
            sid: "S-1-5-21-1".into(),
            session: 2,
        };
        let a = pipe_name_for(std::path::Path::new("C:\\p\\one"), &who);
        let b = pipe_name_for(std::path::Path::new("C:\\p\\two"), &who);
        assert!(a.starts_with("\\\\.\\pipe\\FlareBrowser.Helper.S-1-5-21-1.2."));
        assert_ne!(a, b);
    }

    #[test]
    fn a_request_gets_its_answer_and_many_clients_are_served() {
        let name = unique_name();
        let server = HelperServer::start(
            &name,
            Arc::new(|req: &str| format!("{{\"echo\":{}}}", req.len())),
        )
        .expect("server");
        for i in 0..5 {
            let req = "x".repeat(10 + i);
            let a = call(&name, me(), &req, Duration::from_secs(5)).expect("answer");
            assert_eq!(a, format!("{{\"echo\":{}}}", 10 + i));
        }
        server.stop();
    }

    #[test]
    fn a_second_server_of_the_same_name_cannot_start() {
        let name = unique_name();
        let _one = HelperServer::start(&name, Arc::new(|_: &str| String::new())).expect("first");
        assert!(HelperServer::start(&name, Arc::new(|_: &str| String::new())).is_err());
    }

    #[test]
    fn a_pipe_served_by_another_pid_is_refused_before_writing() {
        let name = unique_name();
        let hit = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&hit);
        let _server = HelperServer::start(
            &name,
            Arc::new(move |_: &str| {
                seen.store(true, Ordering::SeqCst);
                "{}".into()
            }),
        )
        .expect("server");
        let r = call(&name, me() + 1, "{}", Duration::from_secs(2));
        assert!(matches!(r, Err(CallError::Untrusted(_))), "{r:?}");
        assert!(!hit.load(Ordering::SeqCst));
    }

    struct OtherUser;
    impl IdentitySource for OtherUser {
        fn of_pid(&self, _pid: u32) -> Option<Identity> {
            Some(Identity {
                sid: "S-1-5-21-other".into(),
                session: 0,
            })
        }
    }

    #[test]
    fn a_pipe_of_another_user_is_refused() {
        let name = unique_name();
        let _server = HelperServer::start(&name, Arc::new(|_: &str| "{}".into())).expect("server");
        let r = call_with(&name, me(), "{}", Duration::from_secs(2), &OtherUser);
        assert!(matches!(r, Err(CallError::Untrusted(_))), "{r:?}");
    }

    #[test]
    fn no_pipe_is_not_running() {
        let r = call(&unique_name(), me(), "{}", Duration::from_secs(1));
        assert_eq!(r, Err(CallError::NotRunning));
    }

    /// A raw client of the pipe: connected, nothing checked, nothing read.
    fn raw_client(name: &str) -> std::fs::File {
        let t0 = Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(name)
            {
                Ok(f) => return f,
                Err(e)
                    if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                        && t0.elapsed() < Duration::from_secs(5) =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => panic!("connect: {e}"),
            }
        }
    }

    /// Waits up to `limit` for a call to get the echo answer.
    fn served_within(name: &str, limit: Duration) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < limit {
            if call(name, me(), "ping", Duration::from_secs(1)).as_deref() == Ok("pong") {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    fn pong_server(name: &str, answer: String) -> HelperServer {
        HelperServer::start(
            name,
            Arc::new(move |req: &str| {
                if req == "ping" {
                    "pong".into()
                } else {
                    answer.clone()
                }
            }),
        )
        .expect("server")
    }

    #[test]
    fn clients_that_never_write_free_their_slots_after_the_read_deadline() {
        let name = unique_name();
        let server = pong_server(&name, "{}".into());
        // MAX_CLIENTS clients connect and write nothing: every slot is taken.
        let idle: Vec<_> = (0..MAX_CLIENTS).map(|_| raw_client(&name)).collect();
        std::thread::sleep(Duration::from_millis(300));
        let r = call(&name, me(), "ping", Duration::from_millis(500));
        assert_ne!(r.as_deref(), Ok("pong"), "a call past the cap was served");
        // The read deadline frees them, though the clients keep their handles open.
        let t0 = Instant::now();
        assert!(
            served_within(&name, READ_DEADLINE + Duration::from_secs(3)),
            "no slot came free"
        );
        assert!(t0.elapsed() < READ_DEADLINE + Duration::from_secs(3));
        drop(idle);
        server.stop();
    }

    #[test]
    fn clients_that_never_read_free_their_slots_after_the_write_deadline() {
        // A small answer (the client never reads, so the flush waits) and one larger than the pipe's buffer (the
        // write itself waits): both are cancelled at the write deadline.
        for answer in ["{}".to_string(), "z".repeat(300 * 1024)] {
            let name = unique_name();
            let len = answer.len();
            let server = pong_server(&name, answer);
            let stuck: Vec<_> = (0..MAX_CLIENTS)
                .map(|_| {
                    let mut f = raw_client(&name);
                    f.write_all(b"hold\n").expect("write");
                    f
                })
                .collect();
            std::thread::sleep(Duration::from_millis(300));
            let r = call(&name, me(), "ping", Duration::from_millis(500));
            assert_ne!(r.as_deref(), Ok("pong"), "a call past the cap was served");
            assert!(
                served_within(&name, WRITE_DEADLINE + Duration::from_secs(3)),
                "no slot came free (answer of {len} bytes)"
            );
            drop(stuck);
            server.stop();
        }
    }

    #[test]
    fn clients_at_the_same_time_are_all_served() {
        let name = unique_name();
        let server = HelperServer::start(
            &name,
            Arc::new(|req: &str| {
                // Long enough that the calls overlap.
                std::thread::sleep(Duration::from_millis(300));
                format!("re:{req}")
            }),
        )
        .expect("server");
        let t0 = Instant::now();
        let calls: Vec<_> = (0..6)
            .map(|i| {
                let name = name.clone();
                std::thread::spawn(move || {
                    call(&name, me(), &format!("c{i}"), Duration::from_secs(5))
                })
            })
            .collect();
        for (i, c) in calls.into_iter().enumerate() {
            assert_eq!(
                c.join().unwrap().as_deref(),
                Ok(format!("re:c{i}").as_str())
            );
        }
        // Served side by side, not one after another (6 x 300 ms).
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "{:?}",
            t0.elapsed()
        );
        server.stop();
    }

    #[test]
    fn a_request_over_the_limit_is_never_handled() {
        let name = unique_name();
        let hit = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&hit);
        let server = HelperServer::start(
            &name,
            Arc::new(move |_: &str| {
                seen.store(true, Ordering::SeqCst);
                "handled".into()
            }),
        )
        .expect("server");
        let r = call(
            &name,
            me(),
            &"q".repeat(REQUEST_MAX + 10),
            Duration::from_secs(3),
        );
        assert_ne!(r.as_deref(), Ok("handled"));
        assert!(!hit.load(Ordering::SeqCst));
        // The server goes on.
        let r = call(&name, me(), "small", Duration::from_secs(3));
        assert_eq!(r.as_deref(), Ok("handled"));
        server.stop();
    }

    #[test]
    fn a_line_is_read_up_to_its_end_and_a_long_one_is_refused() {
        let mut r: &[u8] = b"hello\r\nworld";
        assert_eq!(read_line(&mut r, 100).as_deref(), Some("hello"));
        let mut r: &[u8] = b"abcdef\n";
        assert_eq!(read_line(&mut r, 3), None);
        let mut r: &[u8] = b"no end";
        assert_eq!(read_line(&mut r, 100).as_deref(), Some("no end"));
    }
}
