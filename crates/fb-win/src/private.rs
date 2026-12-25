//! Which tabs are private. A private window's tabs have ids of their own (`p12`; a normal one's is `t12`), so every
//! layer that is handed a tab's id knows it, down to the engine, and a private tab cannot turn into a normal one.

/// The first letter of a private tab's id.
pub const PREFIX: char = 'p';

/// The tab `id` is one of a private window: nothing of it may be kept.
pub fn is_private(id: &str) -> bool {
    id.strip_prefix(PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_tab_is_known_by_its_id() {
        for (id, private) in [
            ("p1", true),
            ("p120", true),
            ("t1", false),
            ("p", false),
            ("", false),
            ("page1", false),
            ("P1", false),
        ] {
            assert_eq!(is_private(id), private, "{id}");
        }
    }
}
