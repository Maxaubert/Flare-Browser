//! Pick 7.2B: which part of a suggestion row's text the person's typing matches. The row draws that part in the
//! accent (and flashes it on each key), so the list shows why a row is there. Pure text work: the window draws it.

/// The most characters kept before the match; a longer start is cut to "..." and the last ones, so the match stays
/// in the part of the row that shows.
const LEAD_MAX: usize = 24;

/// A space at the end of a part is measured only when it is a no-break space.
fn firm(s: &str) -> String {
    let mut out: Vec<char> = s.chars().collect();
    if out.first() == Some(&' ') {
        out[0] = '\u{a0}';
    }
    if out.last() == Some(&' ') {
        let n = out.len() - 1;
        out[n] = '\u{a0}';
    }
    out.into_iter().collect()
}

/// `text` as (before, match, after). The match is the whole typed text when it is in `text`, else the longest typed
/// word that is. No match, or nothing typed: the whole text is "before". Letters match in any case (ASCII).
pub fn split(text: &str, query: &str) -> [String; 3] {
    let q = query.trim();
    let whole = || [text.to_string(), String::new(), String::new()];
    if q.is_empty() || text.is_empty() {
        return whole();
    }
    let hay = text.to_ascii_lowercase();
    let mut words: Vec<&str> = q.split_whitespace().collect();
    words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    let mut tries = vec![q];
    tries.extend(words);
    for t in tries {
        let needle = t.to_ascii_lowercase();
        if let Some(at) = hay.find(&needle) {
            let end = at + needle.len();
            // `to_ascii_lowercase` keeps every byte's place, so `at` and `end` are boundaries of `text` too.
            let (pre, hit, post) = (&text[..at], &text[at..end], &text[end..]);
            let n = pre.chars().count();
            let pre = if n > LEAD_MAX {
                let tail: String = pre.chars().skip(n - LEAD_MAX).collect();
                format!("...{tail}")
            } else {
                pre.to_string()
            };
            return [firm(&pre), firm(hit), firm(post)];
        }
    }
    whole()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_text_is_marked_in_any_case() {
        let [a, b, c] = split("Slint docs: Animations", "slint");
        assert_eq!(
            (a.as_str(), b.as_str(), c.as_str()),
            ("", "Slint", "\u{a0}docs: Animations")
        );
    }

    #[test]
    fn a_word_marks_when_the_whole_text_is_not_in_the_row() {
        let [a, b, c] = split("github.com/slint-ui/slint", "git slint");
        assert_eq!(b, "slint");
        assert!(a.starts_with("github.com/"));
        assert_eq!(c, "-ui/slint");
    }

    #[test]
    fn no_match_or_no_text_leaves_the_row_plain() {
        assert_eq!(split("Hacker News", "xyz"), ["Hacker News", "", ""]);
        assert_eq!(split("Hacker News", "  "), ["Hacker News", "", ""]);
        assert_eq!(split("", "a"), ["", "", ""]);
    }

    #[test]
    fn a_long_start_is_cut_and_other_letters_are_safe() {
        let long = "x".repeat(60) + "needle";
        let [a, b, _] = split(&long, "needle");
        assert_eq!(b, "needle");
        assert_eq!(a.chars().count(), LEAD_MAX + 3);
        let [a, b, c] = split("Caf\u{e9} Z\u{fc}rich", "z");
        assert_eq!(
            (a.as_str(), b.as_str(), c.as_str()),
            ("Caf\u{e9}\u{a0}", "Z", "\u{fc}rich")
        );
    }
}
