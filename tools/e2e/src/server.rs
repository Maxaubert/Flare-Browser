//! The tiny test server: plain HTTP/1.1 on 127.0.0.1 at a free port, one thread per connection.
//! It serves the e2e pages from memory and nothing else. Every answer closes its connection.

use std::io::{BufRead, BufReader, Write};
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

fn answer(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    // Read the headers to the blank line, so the client is not cut off mid-send.
    let mut header = String::new();
    while reader.read_line(&mut header)? > 2 {
        header.clear();
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let (status, body) = match page(path) {
        Some(b) => ("200 OK", b),
        None => (
            "404 Not Found",
            "<!doctype html><title>404</title>".to_string(),
        ),
    };
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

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
