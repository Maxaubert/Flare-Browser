//! The tiny test server: plain HTTP/1.1 on 127.0.0.1 at a free port, one thread per connection.
//! It serves the e2e pages from memory and nothing else. Every answer closes its connection.
//!
//! Two pages play a site with a login (PR 4): `/login` sets a lasting, HttpOnly cookie (a script cannot
//! read it; only the server sees it come back), and `/whoami` answers by that cookie, in its title.
//!
//! Two files are downloads (PR 6): `/file.bin` is [`FILE_LEN`] known bytes ([`file_bytes`]) sent at once as an
//! attachment named [`FILE_NAME`], and `/slow.bin` claims [`SLOW_LEN`] bytes but sends a first piece and then a
//! little at a time, so a test can cancel it while it runs. It stops when the browser goes away, and after
//! [`SLOW_LIMIT`] at most.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// The size of `/file.bin`.
pub const FILE_LEN: usize = 256 * 1024;
/// The name `/file.bin` is sent with (a space in it, as real names have).
pub const FILE_NAME: &str = "fb-e2e file.bin";
/// The size `/slow.bin` claims (it never sends it all within a test).
pub const SLOW_LEN: usize = 64 * 1024 * 1024;
/// The longest `/slow.bin` keeps sending.
pub const SLOW_LIMIT: Duration = Duration::from_secs(120);
/// The name `/slow.bin` is sent with.
pub const SLOW_NAME: &str = "fb-e2e slow.bin";

/// The bytes of `/file.bin`: a pattern that is not the same in any two places near each other.
pub fn file_bytes() -> Vec<u8> {
    (0..FILE_LEN)
        .map(|i| ((i * 31 + i / 251 + 7) % 251) as u8)
        .collect()
}

/// The pages, by path: (path, title, body).
const PAGES: &[(&str, &str, &str)] = &[
    (
        "/boot",
        "fb-e2e boot",
        "<p id=\"boot\">Flare Browser e2e boot page.</p>",
    ),
    (
        "/ext-page",
        "fb-e2e ext page",
        "<p id=\"ext\">A page for the extension probe's content script.</p>",
    ),
    ("/page-a", "fb-e2e page a", "<p>Page A.</p>"),
    ("/page-b", "fb-e2e page b", "<p>Page B.</p>"),
    ("/page-c", "fb-e2e page c", "<p>Page C.</p>"),
    (
        "/nav-1",
        "fb-e2e nav 1",
        "<p>The first page of the navigation test.</p>",
    ),
    (
        "/nav-2",
        "fb-e2e nav 2",
        "<p>The second page of the navigation test.</p>",
    ),
    (
        "/opener",
        "fb-e2e opener",
        "<p><a id=\"blank\" href=\"/popup-target\" target=\"_blank\" style=\"display:inline-block;padding:20px\">a link that opens a new window</a></p>",
    ),
    (
        "/popup-target",
        "fb-e2e popup target",
        "<p>Opened in a tab of its own.</p>",
    ),
    (
        "/scripted",
        "fb-e2e scripted",
        "<p>Opened by window.open.</p>",
    ),
    (
        "/find",
        "fb-e2e find",
        "<p>A kiwi is a bird.</p><p style=\"margin-top:900px\">The second kiwi is far down.</p><p style=\"margin-top:900px\">The third kiwi ends the page.</p>",
    ),
    (
        "/auto-popup",
        "fb-e2e auto popup",
        "<p>This page tries to open a window by itself.</p><script>setTimeout(() => { window.open('/scripted'); document.title = 'fb-e2e auto popup tried'; }, 50);</script>",
    ),
];

/// Starts the server on its own thread; the answer is its base address (`http://127.0.0.1:<port>`).
pub fn start() -> std::io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    std::thread::Builder::new()
        .name("fb-e2e-server".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = answer(stream);
                });
            }
        })?;
    Ok(base)
}

/// The page for a request path (a query is ignored).
pub fn page(path: &str) -> Option<String> {
    let path = path.split(['?', '#']).next().unwrap_or("");
    PAGES.iter().find(|(p, _, _)| *p == path).map(|(_, title, body)| {
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>"
        )
    })
}

/// The login cookie `/login` sets: a lasting one (a session cookie may end with the browser).
pub const LOGIN_COOKIE: &str = "fb_login=yes";
/// `/whoami`'s titles.
pub const LOGGED_IN: &str = "fb-e2e logged in";
pub const LOGGED_OUT: &str = "fb-e2e logged out";
/// `/login`'s title.
pub const LOGIN_DONE: &str = "fb-e2e login done";

fn html(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body>{body}</body></html>"
    )
}

/// The answer to `path` given the request's `Cookie` header: status, extra headers and body.
pub fn respond(path: &str, cookie: &str) -> (&'static str, String, String) {
    let bare = path.split(['?', '#']).next().unwrap_or("");
    match bare {
        "/login" => (
            "200 OK",
            format!("Set-Cookie: {LOGIN_COOKIE}; Max-Age=86400; Path=/; HttpOnly\r\n"),
            html(LOGIN_DONE, "<p>Logged in.</p>"),
        ),
        "/whoami" => {
            let logged_in = cookie.split(';').any(|c| c.trim() == LOGIN_COOKIE);
            let title = if logged_in { LOGGED_IN } else { LOGGED_OUT };
            ("200 OK", String::new(), html(title, "<p>Who am I?</p>"))
        }
        _ => match page(path) {
            Some(b) => ("200 OK", String::new(), b),
            None => (
                "404 Not Found",
                String::new(),
                "<!doctype html><title>404</title>".to_string(),
            ),
        },
    }
}

/// The longest request head read (the request line and the headers); the rest is ignored.
const HEAD_MAX: usize = 16 * 1024;

fn answer(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?).take(HEAD_MAX as u64);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    // Read the headers to the blank line, so the client is not cut off mid-send; the cookie is kept.
    let mut header = String::new();
    let mut cookie = String::new();
    while reader.read_line(&mut header)? > 2 {
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("cookie")
        {
            cookie = value.trim().to_string();
        }
        header.clear();
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let bare = path.split(['?', '#']).next().unwrap_or("");
    if bare == "/file.bin" {
        return send_file(stream, FILE_NAME, &file_bytes(), file_bytes().len(), None);
    }
    if bare == "/slow.bin" {
        let first = vec![b's'; 64 * 1024];
        return send_file(stream, SLOW_NAME, &first, SLOW_LEN, Some(SLOW_LIMIT));
    }
    let (status, extra, body) = respond(path, &cookie);
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    )?;
    out.flush()
}

/// Sends a download: the head (an attachment of `len` bytes named `name`), then `first`; with `dribble`, then 1 KB
/// every 100 ms until `len` is sent, the browser goes away or the time is up.
fn send_file(
    mut out: TcpStream,
    name: &str,
    first: &[u8],
    len: usize,
    dribble: Option<Duration>,
) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    )?;
    out.write_all(first)?;
    out.flush()?;
    let Some(limit) = dribble else {
        return Ok(());
    };
    let (t0, mut sent) = (Instant::now(), first.len());
    let piece = [b's'; 1024];
    while sent < len && t0.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(100));
        let n = piece.len().min(len - sent);
        // A write error: the browser cancelled, or it is gone.
        out.write_all(&piece[..n])?;
        out.flush()?;
        sent += n;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_page_has_its_title_and_others_are_missing() {
        assert!(
            page("/boot?x=1")
                .unwrap()
                .contains("<title>fb-e2e boot</title>")
        );
        assert!(page("/nope").is_none());
    }

    #[test]
    fn the_login_pages_answer_by_the_cookie() {
        let (_, set, body) = respond("/login", "");
        assert!(set.contains("fb_login=yes; Max-Age=86400"));
        assert!(set.contains("HttpOnly"));
        assert!(body.contains(LOGIN_DONE));
        assert!(respond("/whoami", "").2.contains(LOGGED_OUT));
        assert!(
            respond("/whoami", "a=b; fb_login=yes")
                .2
                .contains(LOGGED_IN)
        );
        assert!(respond("/whoami", "fb_login=yesno").2.contains(LOGGED_OUT));
        assert_eq!(respond("/nope", "").0, "404 Not Found");
    }

    #[test]
    fn the_file_is_sent_whole_as_an_attachment() {
        let base = start().unwrap();
        let addr = base.trim_start_matches("http://");
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(b"GET /file.bin HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut got = Vec::new();
        s.read_to_end(&mut got).unwrap();
        let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&got[..at]);
        assert!(head.contains("attachment; filename=\"fb-e2e file.bin\""));
        assert!(head.contains(&format!("Content-Length: {FILE_LEN}")));
        assert_eq!(&got[at + 4..], &file_bytes()[..]);
        assert!(page("/find").unwrap().matches("kiwi").count() == 3);
    }

    #[test]
    fn the_server_answers_over_http() {
        let base = start().unwrap();
        let addr = base.trim_start_matches("http://");
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(b"GET /boot HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut got = String::new();
        s.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 200 OK"));
        assert!(got.contains("fb-e2e boot"));
    }
}
