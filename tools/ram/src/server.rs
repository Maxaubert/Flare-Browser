//! The RAM tool's pages, from a tiny HTTP server on loopback (one server per site: `127.0.0.1` to `127.0.0.10`), so
//! the numbers never depend on the network (spec section 10.3).
//!
//! `/p?i=<n>` is page `n`: an article of 150 paragraphs, a table of 300 rows, a 1024 x 768 canvas drawn once, 8 MiB of
//! script memory it has written to, and a timer that ticks every second (so a suspended page has something to stop).
//! Its title becomes `fb-ram ready <n>` once all of that is in place. Every page is the same size, so a tab costs the
//! same wherever it is.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

/// The script memory each page holds, in MiB.
pub const HELD_MB: usize = 8;
/// The longest request head read.
const HEAD_MAX: u64 = 16 * 1024;

/// Starts a server on `ip` on its own thread; the answer is its base address.
pub fn start_on(ip: &str) -> std::io::Result<String> {
    let listener = TcpListener::bind(format!("{ip}:0"))?;
    let base = format!("http://{}", listener.local_addr()?);
    std::thread::Builder::new()
        .name("fb-ram-server".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let _ = answer(stream);
                });
            }
        })?;
    Ok(base)
}

/// The title page `n` has once it is ready.
pub fn ready_title(n: usize) -> String {
    format!("fb-ram ready {n}")
}

/// Page `n`.
pub fn page(n: usize) -> String {
    let paragraphs: String = (0..150)
        .map(|i| {
            format!(
                "<p>Paragraph {i} of page {n}. A plain text that reads like an article, long enough to wrap over a few \
lines in a normal window, so the layout has real work to do.</p>"
            )
        })
        .collect();
    let rows: String = (0..300)
        .map(|i| {
            format!(
                "<tr><td>{i}</td><td>Row {i}</td><td>{}</td></tr>",
                i * 7 % 101
            )
        })
        .collect();
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>fb-ram page {n}</title></head><body>\
<h1>Page {n}</h1><canvas id=\"c\" width=\"1024\" height=\"768\"></canvas><p id=\"tick\">0</p>{paragraphs}\
<table>{rows}</table><script>\
const c = document.getElementById('c').getContext('2d'); const g = c.createLinearGradient(0, 0, 1024, 768); \
g.addColorStop(0, '#203040'); g.addColorStop(1, '#a0c0e0'); c.fillStyle = g; c.fillRect(0, 0, 1024, 768); \
window.held = []; for (let i = 0; i < {HELD_MB}; i++) {{ const a = new Uint8Array(1 << 20); \
for (let j = 0; j < a.length; j += 4096) a[j] = 1 + (j & 127); window.held.push(a); }} \
let t = 0; setInterval(() => {{ document.getElementById('tick').textContent = ++t; }}, 1000); \
document.title = '{}';</script></body></html>",
        ready_title(n)
    )
}

fn answer(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?).take(HEAD_MAX);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut header = String::new();
    while reader.read_line(&mut header)? > 2 {
        header.clear();
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let (status, body) = match path.split_once('?') {
        Some(("/p", q)) => match q
            .split('&')
            .find_map(|kv| kv.strip_prefix("i="))
            .and_then(|n| n.parse::<usize>().ok())
        {
            Some(n) => ("200 OK", page(n)),
            None => ("404 Not Found", String::new()),
        },
        _ => ("404 Not Found", String::new()),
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

    fn get(base: &str, path: &str) -> String {
        let host = base.trim_start_matches("http://");
        let mut s = TcpStream::connect(host).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut text = String::new();
        s.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn a_page_is_the_same_size_for_every_number_and_says_when_it_is_ready() {
        let a = page(1);
        let b = page(7);
        assert!(a.contains(&ready_title(1)) && b.contains(&ready_title(7)));
        assert!(a.len().abs_diff(b.len()) < 64);
        assert_eq!(a.matches("<tr>").count(), 300);
        assert!(a.contains(&format!("i < {HELD_MB};")));
    }

    #[test]
    fn the_server_answers_a_page_and_nothing_else() {
        let base = start_on("127.0.0.1").unwrap();
        let ok = get(&base, "/p?i=3");
        assert!(ok.starts_with("HTTP/1.1 200 OK") && ok.contains("fb-ram ready 3"));
        assert!(get(&base, "/p?i=x").starts_with("HTTP/1.1 404"));
        assert!(get(&base, "/other").starts_with("HTTP/1.1 404"));
    }
}
