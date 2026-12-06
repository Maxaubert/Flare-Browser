//! Small checks on untrusted input that more than one crate needs (audit 2026-12-06, findings 21 and 22). Each
//! was copied by hand before, with small differences; a fix now lands once.
//!
//! - [`read_capped`] and [`read_capped_string`]: a read that stops one byte past a limit, so a body or a file
//!   that is larger (or grows while it is read) is refused, not held in memory whole.
//! - [`is_device_name`]: whether Windows opens a device instead of a file for a name.

use std::io::Read;

/// Why a capped read gave nothing.
#[derive(Debug)]
pub enum Capped {
    /// More than the limit was there.
    TooLarge,
    /// The read itself failed (for the string read: also text that is not UTF-8).
    Io(std::io::Error),
}

impl std::fmt::Display for Capped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Capped::TooLarge => f.write_str("over the size limit"),
            Capped::Io(e) => e.fmt(f),
        }
    }
}

/// All of `reader`, when it holds at most `max` bytes. The read stops at `max + 1` bytes, so no more than that
/// is ever held.
pub fn read_capped(reader: impl Read, max: u64) -> Result<Vec<u8>, Capped> {
    let mut bytes = Vec::new();
    reader
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(Capped::Io)?;
    if bytes.len() as u64 > max {
        return Err(Capped::TooLarge);
    }
    Ok(bytes)
}

/// [`read_capped`] for UTF-8 text. Text that is not UTF-8 is a [`Capped::Io`] (`InvalidData`). The size is
/// checked first, so an over-limit text whose cut falls inside a character is still [`Capped::TooLarge`].
pub fn read_capped_string(reader: impl Read, max: u64) -> Result<String, Capped> {
    let bytes = read_capped(reader, max)?;
    String::from_utf8(bytes)
        .map_err(|e| Capped::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))
}

/// Windows' device names, in upper case. A file may not be called this, with any extension or several
/// (`NUL.tar.gz` is `NUL` up to Windows 10). Windows also reads the superscript digits 1, 2 and 3 as the plain
/// ones.
const DEVICE_NAMES: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{B9}",
    "COM\u{B2}",
    "COM\u{B3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{B9}",
    "LPT\u{B2}",
    "LPT\u{B3}",
];

/// Whether Windows opens a device for a file (or folder) called `name`: it reads the name up to its first dot,
/// with the spaces before that dot dropped, as the device, in any case (`con .txt` and `Nul.tar.gz` are
/// devices). `name` is one part of a path, with no separators.
pub fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    DEVICE_NAMES.iter().any(|d| d.eq_ignore_ascii_case(stem))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_at_the_limit_is_whole_and_one_byte_over_is_refused() {
        assert_eq!(read_capped(&b"abcd"[..], 4).unwrap(), b"abcd");
        assert_eq!(read_capped(&b""[..], 0).unwrap(), b"");
        assert!(matches!(
            read_capped(&b"abcde"[..], 4),
            Err(Capped::TooLarge)
        ));
        assert!(matches!(read_capped(&b"a"[..], 0), Err(Capped::TooLarge)));
        assert_eq!(read_capped(&b"ab"[..], u64::MAX).unwrap(), b"ab");
    }

    #[test]
    fn a_capped_read_stops_one_byte_past_the_limit() {
        // An endless reader: the read must end after max + 1 bytes.
        let endless = std::io::repeat(b'x');
        assert!(matches!(read_capped(endless, 1000), Err(Capped::TooLarge)));
        let endless = std::io::repeat(b'x');
        assert!(matches!(
            read_capped_string(endless, 1000),
            Err(Capped::TooLarge)
        ));
    }

    #[test]
    fn a_string_read_refuses_text_that_is_not_utf8() {
        assert_eq!(read_capped_string(&b"h\xc3\xa9"[..], 3).unwrap(), "h\u{e9}");
        assert!(matches!(
            read_capped_string(&b"h\xc3\xa9"[..], 2),
            Err(Capped::TooLarge)
        ));
        assert!(matches!(
            read_capped_string(&b"\xff\xfe"[..], 10),
            Err(Capped::Io(_))
        ));
    }

    #[test]
    fn an_over_limit_string_cut_inside_a_character_is_too_large() {
        // "a\u{e9}b": the cut at max + 1 = 2 bytes splits the two-byte character.
        assert!(matches!(
            read_capped_string(&b"a\xc3\xa9b"[..], 1),
            Err(Capped::TooLarge)
        ));
    }

    #[test]
    fn a_failed_read_is_io() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("gone"))
            }
        }
        assert!(matches!(read_capped(Broken, 10), Err(Capped::Io(_))));
        assert!(matches!(read_capped_string(Broken, 10), Err(Capped::Io(_))));
    }

    #[test]
    fn device_names_in_any_case_with_any_extension() {
        for n in [
            "CON",
            "con",
            "Nul.txt",
            "nul.tar.gz",
            "con .txt",
            "aux ",
            "COM1",
            "lpt9.log",
            "CONIN$",
            "conout$.x",
            "COM\u{B9}",
            "lpt\u{B3}.txt",
            "com0",
        ] {
            assert!(is_device_name(n), "{n}");
        }
        for n in [
            "CONSOLE",
            "con1",
            "x.con",
            "COM10",
            "LPT",
            "nul_",
            " nul",
            "a",
            "",
            ".con",
            "COM\u{B4}",
        ] {
            assert!(!is_device_name(n), "{n}");
        }
    }
}
