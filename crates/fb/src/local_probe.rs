//! Does a server listen on a port of this PC? Asked on a thread of its own, made at the first ask: a refused loopback
//! connection takes Windows half a second or more. The loopback addresses are the only ones ever tried, and nothing is
//! sent.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use fb_web::url::LocalOrigin;

const LIMIT: Duration = Duration::from_millis(500);

/// One port to try, for the wait `seq` of a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub tab: String,
    pub seq: u64,
    pub origin: LocalOrigin,
}

/// The addresses a host may be served on.
fn addresses(host: &str) -> &'static [IpAddr] {
    const V4: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    const V6: IpAddr = IpAddr::V6(Ipv6Addr::LOCALHOST);
    match host {
        "127.0.0.1" => &[V4],
        "[::1]" => &[V6],
        _ => &[V4, V6],
    }
}

fn up(o: &LocalOrigin) -> bool {
    addresses(o.host)
        .iter()
        .any(|ip| TcpStream::connect_timeout(&SocketAddr::new(*ip, o.port), LIMIT).is_ok())
}

/// The thread, once there was something to ask it.
#[derive(Default)]
pub struct Prober(Option<Sender<Probe>>);

impl Prober {
    /// Tries `probe`'s port; `answer` is called on the thread.
    pub fn ask(&mut self, probe: Probe, answer: fn(Probe, bool)) {
        let tx = self.0.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let made = std::thread::Builder::new()
                .name("local-probe".into())
                .spawn(move || run(&rx, answer));
            if let Err(e) = made {
                log::warn!("no thread to wait for a local server: {e}");
            }
            tx
        });
        // A closed channel (no thread): the tab goes on saying that it waits, and a reload loads it.
        let _ = tx.send(probe);
    }
}

fn run(rx: &Receiver<Probe>, answer: fn(Probe, bool)) {
    // sync-ok: the probe's own thread
    while let Ok(p) = rx.recv() {
        let there = up(&p.origin);
        answer(p, there);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(host: &'static str, port: u16) -> LocalOrigin {
        LocalOrigin {
            https: false,
            host,
            port,
        }
    }

    #[test]
    fn a_listener_is_up_and_a_closed_port_is_not() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(up(&origin("localhost", port)));
        assert!(up(&origin("127.0.0.1", port)));
        drop(l);
        let t = std::time::Instant::now();
        assert!(!up(&origin("localhost", port)));
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn localhost_is_found_on_ipv6_alone() {
        // A PC with IPv6 off has none to bind.
        let Ok(l) = std::net::TcpListener::bind("[::1]:0") else {
            return;
        };
        let port = l.local_addr().unwrap().port();
        assert!(up(&origin("localhost", port)));
        assert!(!up(&origin("127.0.0.1", port)));
    }
}
