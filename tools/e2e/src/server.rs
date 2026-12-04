//! The tiny test server: plain HTTP/1.1 on 127.0.0.1 at a free port, one thread per connection.
//! It serves the e2e pages from memory and nothing else. Every answer closes its connection.
//!
//! Two pages play a site with a login (PR 4): `/login` sets a lasting, HttpOnly cookie (a script cannot
//! read it; only the server sees it come back), and `/whoami` answers by that cookie, in its title.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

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
    let (status, extra, body) = respond(path, &cookie);
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    )?;
    out.flush()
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
