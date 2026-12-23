//! Inline autofill for the address field and the centered bar (they share it: both ask `Library::autofill`).
//!
//! The person types the start of a site; the field shows the rest of its address after the text, selected, so
//! Enter takes it and Backspace drops it. Chrome's rule: only a single word is completed; a text with no path
//! completes to the end of the host, one with a path to the end of the address. The scheme and `www.` may be left
//! out of what is typed.

/// The text the field should show for `typed`: `typed` plus the rest of the first of `urls` (best first) that it
/// starts, or None when none does, or when `typed` is one of them as it is. The typed letters keep the case the person typed.
pub fn complete<'a>(typed: &str, urls: impl IntoIterator<Item = &'a str>) -> Option<String> {
    if typed.is_empty() || typed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let with_scheme = starts_with_ci(typed, "http://") || starts_with_ci(typed, "https://");
    let with_www = starts_with_ci(typed, "www.");
    let mut found = None;
    for url in urls {
        let mut shown = url;
        if !with_scheme {
            shown = shown
                .strip_prefix("https://")
                .or_else(|| shown.strip_prefix("http://"))
                .unwrap_or(shown);
        }
        if !with_scheme && !with_www {
            shown = shown.strip_prefix("www.").unwrap_or(shown);
        }
        let Some(head) = shown.get(..typed.len()) else {
            continue;
        };
        if !head.eq_ignore_ascii_case(typed) {
            continue;
        }
        let rest = &shown[typed.len()..];
        // No path typed: only the host is completed (`exam` gives `example.com`, not `example.com/a/b`).
        let rest = if typed_past_host(typed) {
            rest
        } else {
            rest.split(['/', '?', '#']).next().unwrap_or("")
        };
        // The whole address of a page the person knows is typed: Enter goes there, not to a longer one
        // (`example.com` never becomes `example.com.br`).
        if rest.is_empty() || rest == "/" {
            return None;
        }
        found = found.or_else(|| Some(format!("{typed}{rest}")));
    }
    found
}

fn starts_with_ci(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|h| h.eq_ignore_ascii_case(prefix))
}

/// The typed text already holds a `/` after its scheme (a path is being typed).
fn typed_past_host(typed: &str) -> bool {
    let rest = typed.find("://").map_or(typed, |at| &typed[at + 3..]);
    rest.contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_is_completed_without_scheme_or_www() {
        let urls = ["https://www.example.com/a/b?x=1"];
        assert_eq!(complete("exa", urls).as_deref(), Some("example.com"));
        assert_eq!(complete("ww", urls).as_deref(), None);
        assert_eq!(complete("www.ex", urls).as_deref(), Some("www.example.com"));
    }

    #[test]
    fn a_whole_address_is_never_made_longer() {
        let hosts = ["https://example.com.br/", "https://example.com/"];
        assert_eq!(complete("example.com", hosts), None);
        assert_eq!(
            complete("example.co", hosts).as_deref(),
            Some("example.com.br")
        );
        let paths = ["https://github.com/foo-bar", "https://github.com/foo"];
        assert_eq!(complete("github.com/foo", paths), None);
        assert_eq!(
            complete("github.com/fo", paths).as_deref(),
            Some("github.com/foo-bar")
        );
    }

    #[test]
    fn a_typed_path_or_scheme_goes_on_to_the_address() {
        let urls = ["https://example.com/docs/intro"];
        assert_eq!(
            complete("example.com/do", urls).as_deref(),
            Some("example.com/docs/intro")
        );
        assert_eq!(
            complete("https://exam", urls).as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn a_host_with_a_port_is_completed() {
        let urls = [
            "http://127.0.0.1:50940/nav-1",
            "http://127.0.0.1:50940/page-a",
        ];
        assert_eq!(
            complete("127.0.0.1:509", urls).as_deref(),
            Some("127.0.0.1:50940")
        );
    }

    #[test]
    fn the_typed_case_stays_and_the_complete_text_gives_nothing() {
        let urls = ["https://example.com/"];
        assert_eq!(complete("EXA", urls).as_deref(), Some("EXAmple.com"));
        assert_eq!(complete("example.com", urls), None);
        assert_eq!(complete("example.com/", urls), None);
    }

    #[test]
    fn words_and_misses_give_nothing_and_the_first_fit_wins() {
        let urls = ["https://other.org/", "http://example.net/x"];
        assert_eq!(complete("two words", urls), None);
        assert_eq!(complete("", urls), None);
        assert_eq!(complete("exa", urls).as_deref(), Some("example.net"));
        assert_eq!(complete("zzz", urls), None);
        assert_eq!(complete("é", ["https://x.org/"]), None);
    }
}
