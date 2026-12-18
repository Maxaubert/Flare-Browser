//! The settings search (look plan P3, pick 6.4A): Slint's strings have no "contains", so the page asks this. A text
//! matches when every word of the query is in it, with no regard to case.

/// True when every word of `query` is somewhere in `text` (an empty query matches nothing: the page shows all
/// rows then, without asking).
pub fn hit(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    let mut words = query.split_whitespace().peekable();
    words.peek().is_some() && words.all(|w| text.contains(&w.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::hit;

    #[test]
    fn every_word_must_match() {
        assert!(hit("Let AI act in tabs", "ai tabs"));
        assert!(hit("Let AI act in tabs", "ACT"));
        assert!(!hit("Let AI act in tabs", "ai cookies"));
    }

    #[test]
    fn blank_query_and_blank_text_match_nothing() {
        assert!(!hit("anything", ""));
        assert!(!hit("anything", "   "));
        assert!(!hit("", "a"));
    }
}
