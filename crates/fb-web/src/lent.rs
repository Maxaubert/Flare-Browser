//! The click the app lends a page (`WebBackend::cdp_click`): the engine floats a video only on a person's click, so
//! that call counts as one. The page's own scripts can run inside the call, or soon after it while the engine still
//! takes the click for good. A window the page asks for then was not asked for by the person.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long the engine takes a click for good (Chromium's transient activation), counted from the call's answer.
const LASTS: Duration = Duration::from_secs(5);

/// The tabs whose page has a lent click: until when (None: the call is not answered yet).
#[derive(Clone, Default)]
pub(crate) struct LentClicks(Rc<RefCell<HashMap<String, Option<Instant>>>>);

impl LentClicks {
    pub(crate) fn lend(&self, tab: &str) {
        self.0.borrow_mut().insert(tab.to_string(), None);
    }

    /// The call was answered at `now`: the page may have started it only then.
    pub(crate) fn answered(&self, tab: &str, now: Instant) {
        if let Some(until) = self.0.borrow_mut().get_mut(tab) {
            *until = Some(now + LASTS);
        }
    }

    /// Whether a click the engine reports for `tab` is the lent one. `pressed`: the person clicked or pressed a key
    /// since it was lent, so it is theirs, and so is every later one.
    pub(crate) fn is_lent(&self, tab: &str, now: Instant, pressed: impl FnOnce() -> bool) -> bool {
        let mut all = self.0.borrow_mut();
        let Some(until) = all.get(tab) else {
            return false;
        };
        if until.is_some_and(|t| now >= t) || pressed() {
            all.remove(tab);
            return false;
        }
        true
    }
}

/// The left or middle button, Enter or Space was pressed since this was asked last. A view tells the app of no click
/// in its page, so Windows is asked. Another program that asks may take the answer first: a link that opens a window
/// then does nothing for the few seconds a lent click lasts.
pub(crate) fn pressed_since() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RETURN, VK_SPACE,
    };
    // Every key is asked, so none keeps an old press.
    let mut any = false;
    for key in [VK_LBUTTON, VK_MBUTTON, VK_RETURN, VK_SPACE] {
        // SAFETY: GetAsyncKeyState only reads the key's state.
        let state = unsafe { GetAsyncKeyState(i32::from(key)) };
        // The low bit: a key held down since before is no new press.
        any |= state & 1 != 0;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lent_click_is_the_page_s_until_it_ends_or_the_person_clicks() {
        let (l, t0) = (LentClicks::default(), Instant::now());
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert!(!l.is_lent("t1", t0, || false), "none was lent");
        l.lend("t1");
        // A page that answers late: the click starts late too.
        assert!(l.is_lent("t1", at(60), || false));
        assert!(!l.is_lent("t2", at(60), || false), "another tab");
        l.answered("t1", at(60));
        l.answered("t2", at(60));
        assert!(l.is_lent("t1", at(64), || false));
        assert!(!l.is_lent("t1", at(65), || false));
        assert!(!l.is_lent("t2", at(60), || false));
        l.lend("t1");
        assert!(!l.is_lent("t1", at(70), || true), "the person's own");
        assert!(!l.is_lent("t1", at(70), || false), "and every later one");
    }
}
