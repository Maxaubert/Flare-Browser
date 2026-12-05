//! Where a browser view sits (copied from Flare's `flare-surfaces/src/slot.rs`, adapted to page tabs):
//! a slot is an owner and a kind. A tab's page is the slot `{tab, page}`. A small view placed above
//! a tab's page (an extension popup, a prompt with web content; spec section 3) is `{tab, overlay}`.
//! The host keys its views and their callbacks by slot.

/// What a view in a slot is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ViewKind {
    /// The page of a tab.
    Page,
    /// A small second view above a tab's page (an extension popup, PR 2 and PR 9).
    Overlay,
}

impl ViewKind {
    /// The word a log prints.
    pub fn name(self) -> &'static str {
        match self {
            ViewKind::Page => "page",
            ViewKind::Overlay => "overlay",
        }
    }
}

/// A view's place: the tab that owns it and what it is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot {
    pub owner: String,
    pub kind: ViewKind,
}

impl Slot {
    /// The tab's page.
    pub fn page(tab: &str) -> Self {
        Self {
            owner: tab.to_string(),
            kind: ViewKind::Page,
        }
    }

    /// The small view above the tab's page.
    pub fn overlay(tab: &str) -> Self {
        Self {
            owner: tab.to_string(),
            kind: ViewKind::Overlay,
        }
    }

    /// The tab the view sits in.
    pub fn tab(&self) -> &str {
        &self.owner
    }

    pub fn is_page(&self) -> bool {
        self.kind == ViewKind::Page
    }
}

/// A bare tab id means that tab's page.
impl From<&str> for Slot {
    fn from(tab: &str) -> Self {
        Slot::page(tab)
    }
}

impl From<&String> for Slot {
    fn from(tab: &String) -> Self {
        Slot::page(tab)
    }
}

impl From<&Slot> for Slot {
    fn from(s: &Slot) -> Self {
        s.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_and_an_overlay_name_their_tab() {
        assert_eq!(Slot::page("t1").tab(), "t1");
        assert_eq!(Slot::overlay("t1").tab(), "t1");
        assert!(Slot::page("t1").is_page());
        assert!(!Slot::overlay("t1").is_page());
    }

    #[test]
    fn the_same_owner_in_two_kinds_is_two_slots() {
        assert_ne!(Slot::page("x"), Slot::overlay("x"));
        let set: std::collections::HashSet<Slot> = [Slot::page("x"), Slot::overlay("x")].into();
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn a_bare_tab_is_its_page() {
        assert_eq!(Slot::from("t1"), Slot::page("t1"));
        assert_eq!(Slot::from(&"t1".to_string()), Slot::page("t1"));
        assert_eq!(ViewKind::Overlay.name(), "overlay");
        assert_eq!(ViewKind::Page.name(), "page");
    }
}
