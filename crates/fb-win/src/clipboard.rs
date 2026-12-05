//! set_text: the clipboard write for Copy folder path (Task 17). get_text: the terminal's paste (PR 8).

#[cfg(windows)]
use std::ptr;
#[cfg(windows)]
use std::thread::sleep; // sync-ok: the clipboard retry below, at most 80 ms
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use windows_sys::Win32::Foundation::GlobalFree;
#[cfg(windows)]
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};

/// CF_UNICODETEXT.
#[cfg(windows)]
const CF_UNICODETEXT: u32 = 13;

/// UTF-16 code units of `s`, with a terminating zero.
pub fn utf16_with_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A movable global block holding `wide` (already zero-terminated), or why it could not be made.
/// `size` is the block's byte size (the text's, except in the test that asks for an impossible one).
#[cfg(windows)]
fn alloc_text_block(wide: &[u16], size: usize) -> Result<*mut core::ffi::c_void, String> {
    let bytes = std::mem::size_of_val(wide);
    // SAFETY: the block is ours until SetClipboardData takes it or the caller frees it; every
    // handle is checked for null before it is used; the copy stays inside both buffers.
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, size);
        if block.is_null() {
            return Err("could not allocate clipboard memory".to_string());
        }
        let target = GlobalLock(block);
        if target.is_null() {
            GlobalFree(block);
            return Err("could not lock clipboard memory".to_string());
        }
        ptr::copy_nonoverlapping(
            wide.as_ptr().cast::<u8>(),
            target.cast::<u8>(),
            bytes.min(size),
        );
        GlobalUnlock(block);
        Ok(block)
    }
}

/// Puts `text` on the clipboard as Unicode text. The block is made BEFORE the clipboard is
/// touched, so a failed allocation never wipes what the user already copied. Opening the
/// clipboard can fail while another program holds it, so it is retried five times, 20 ms apart.
#[cfg(windows)]
pub fn set_text(text: &str) -> Result<(), String> {
    let wide = utf16_with_nul(text);
    let bytes = wide.len() * std::mem::size_of::<u16>();
    let block = alloc_text_block(&wide, bytes)?;

    let mut opened = false;
    for attempt in 0..5 {
        // SAFETY: a null owner opens the clipboard for this thread; the result is checked.
        if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
            opened = true;
            break;
        }
        if attempt < 4 {
            sleep(Duration::from_millis(20)); // sync-ok: clipboard retry, at most 80 ms on a busy clipboard
        }
    }
    if !opened {
        // SAFETY: the block was never handed over; it is ours to free.
        unsafe { GlobalFree(block) };
        return Err("the clipboard is busy".to_string());
    }

    // SAFETY: the clipboard is open on this thread (opened above); the block is ours until
    // SetClipboardData takes it, and it is freed here when that call fails.
    let result = unsafe {
        EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT, block).is_null() {
            GlobalFree(block);
            Err("the clipboard refused the text".to_string())
        } else {
            Ok(())
        }
    };
    // SAFETY: the clipboard was opened on this thread above and is closed exactly once here.
    unsafe {
        CloseClipboard();
    }
    result
}

/// The text in a global block of UTF-16 units, up to its first zero or its end, when the block holds at most
/// `max_units` units and a zero (its size is looked at first: a bigger block is never read). None for a null handle.
///
/// # Safety
/// `h` is null or a live global memory handle that no other thread frees while this runs.
#[cfg(windows)]
unsafe fn read_text_block(h: *mut core::ffi::c_void, max_units: usize) -> Option<String> {
    if h.is_null() {
        return None;
    }
    // SAFETY: `h` is a live global handle (the caller's promise); the block is locked while it is read and its size
    // bounds every read.
    unsafe {
        let units = GlobalSize(h) / std::mem::size_of::<u16>();
        if units > max_units.saturating_add(1) {
            return None;
        }
        let p = GlobalLock(h).cast::<u16>();
        if p.is_null() {
            return None;
        }
        let all = std::slice::from_raw_parts(p, units);
        let len = all.iter().position(|&c| c == 0).unwrap_or(units);
        let s = String::from_utf16_lossy(&all[..len]);
        GlobalUnlock(h);
        Some(s)
    }
}

/// The text on the clipboard, at most `max_units` UTF-16 units (the block's size is looked at first: a bigger text is
/// refused, never copied whole). None when there is no text, the clipboard is busy, or the text is too long.
#[cfg(windows)]
pub fn get_text(max_units: usize) -> Option<String> {
    let mut opened = false;
    for attempt in 0..5 {
        // SAFETY: a null owner opens the clipboard for this thread; the result is checked.
        if unsafe { OpenClipboard(ptr::null_mut()) } != 0 {
            opened = true;
            break;
        }
        if attempt < 4 {
            sleep(Duration::from_millis(20)); // sync-ok: clipboard retry, at most 80 ms on a busy clipboard
        }
    }
    if !opened {
        return None;
    }
    // SAFETY: the clipboard is open on this thread, so the handle it gives stays valid until it is closed, exactly
    // once, below.
    let text = unsafe { read_text_block(GetClipboardData(CF_UNICODETEXT), max_units) };
    // SAFETY: opened above on this thread.
    unsafe {
        CloseClipboard();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paste's read, on blocks of our own (the person's clipboard is never touched).
    #[cfg(windows)]
    #[test]
    fn a_text_block_is_read_only_when_it_is_small_enough() {
        let read = |text: &str, size: usize, max: usize| {
            let wide = utf16_with_nul(text);
            let block = alloc_text_block(&wide, size).expect("a small block");
            // SAFETY: the block is ours and live until it is freed just below.
            let got = unsafe { read_text_block(block, max) };
            // SAFETY: made above, never handed to the clipboard.
            unsafe { GlobalFree(block) };
            got
        };
        let size = |t: &str| (t.encode_utf16().count() + 1) * 2;
        assert_eq!(
            read("fb-paste", size("fb-paste"), 100).as_deref(),
            Some("fb-paste")
        );
        assert_eq!(read("abc", size("abc"), 3).as_deref(), Some("abc"));
        // One unit over the limit: refused, never copied.
        assert_eq!(read("abcd", size("abcd"), 3), None);
        // A block bigger than its text: the text ends at the first zero.
        assert_eq!(read("hi", 64, 100).as_deref(), Some("hi"));
        // Non-ASCII text survives the round trip.
        assert_eq!(
            read("bl\u{e5}b\u{e6}r", 64, 100).as_deref(),
            Some("bl\u{e5}b\u{e6}r")
        );
        // SAFETY: a null handle is allowed.
        assert_eq!(unsafe { read_text_block(std::ptr::null_mut(), 10) }, None);
    }

    #[cfg(windows)]
    #[test]
    fn the_block_is_made_before_the_clipboard_is_touched_and_can_fail_alone() {
        let wide = utf16_with_nul("kept");
        let ok = alloc_text_block(&wide, wide.len() * 2).expect("a small block");
        // SAFETY: made just above, never handed to the clipboard.
        unsafe { GlobalFree(ok) };
        // An impossible size fails here, with no clipboard call anywhere near it.
        assert!(alloc_text_block(&wide, usize::MAX / 2).is_err());
    }

    #[test]
    fn utf16_has_a_terminating_zero_and_surrogates() {
        assert_eq!(utf16_with_nul("a\u{1F600}"), vec![0x61, 0xD83D, 0xDE00, 0]);
    }
}
