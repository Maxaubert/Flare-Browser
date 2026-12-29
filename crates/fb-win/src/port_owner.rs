//! Which process holds the other end of a connection on this PC. A program that ended leaves its port free, and any
//! other may listen there: who is about to be told a key is looked at first.

use std::net::{Ipv4Addr, SocketAddr, TcpStream};

use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows_sys::Win32::Networking::WinSock::AF_INET;

/// The process that took `c`, a connection to this PC's 127.0.0.1.
pub fn server_of(c: &TcpStream) -> Option<u32> {
    let (SocketAddr::V4(mine), SocketAddr::V4(theirs)) =
        (c.local_addr().ok()?, c.peer_addr().ok()?)
    else {
        return None;
    };
    if *theirs.ip() != Ipv4Addr::LOCALHOST {
        return None;
    }
    // Their row: their address is the local one there. Addresses and ports are in network order.
    let ip = |a: &Ipv4Addr| u32::from_ne_bytes(a.octets());
    let port = |p: u16| u32::from(p.to_be());
    rows()?
        .iter()
        .find(|r| {
            (r.dwLocalAddr, r.dwLocalPort) == (ip(theirs.ip()), port(theirs.port()))
                && (r.dwRemoteAddr, r.dwRemotePort) == (ip(mine.ip()), port(mine.port()))
        })
        .map(|r| r.dwOwningPid)
}

fn rows() -> Option<Vec<MIB_TCPROW_OWNER_PID>> {
    let mut size = 0u32;
    // It may grow between the two calls.
    for _ in 0..8 {
        // `u64`s, so that the rows are aligned.
        let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
        size = u32::try_from(buf.len() * 8).ok()?;
        // SAFETY: `buf` holds `size` bytes and lives through the call.
        let r = unsafe {
            GetExtendedTcpTable(
                buf.as_mut_ptr().cast(),
                &mut size,
                0,
                u32::from(AF_INET),
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        const TOO_SMALL: u32 = 122;
        if r == TOO_SMALL {
            continue;
        }
        if r != 0 {
            return None;
        }
        let table = buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        let at = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        // SAFETY: the call filled `buf`: a count, then as many rows; the count is held against the buffer's size.
        return unsafe {
            let n = (*table).dwNumEntries as usize;
            let room = (buf.len() * 8 - at) / size_of::<MIB_TCPROW_OWNER_PID>();
            let first = buf
                .as_ptr()
                .cast::<u8>()
                .add(at)
                .cast::<MIB_TCPROW_OWNER_PID>();
            Some(std::slice::from_raw_parts(first, n.min(room)).to_vec())
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_here_is_this_process() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let _s = l.accept().unwrap();
        assert_eq!(server_of(&c), Some(std::process::id()));
    }
}
