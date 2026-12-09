//! A reply's markdown as the corner card draws it (docs/quick-message.md 2.4): split into blocks the card's Slint
//! shows one by one. Paragraphs and lists go to Slint's `StyledText` (bold, italic, inline code, lists and links);
//! headings, code blocks, table rows and rules, which `StyledText` does not draw, are blocks of their own. Pure: the
//! window's side is `card_glue.rs`.
//!
//! The text is Claude's (and so may hold a page's words): a `<` that could open an HTML tag is escaped, so the text
//! can set no colour or tag of its own.
//!
//! Links (Max, 2026-12-09: "the names in the tables could be links and it would open the page in the tab that im
//! currently in"): a markdown link `[words](address)`, an autolink `<https://...>` or a bare `https://...` address
//! is a link in the card when its address is a web page ([`link_target`]: `http` or `https`, checked by the address
//! field's rule). Any other link (`javascript:`, `file:`, no scheme) shows its words only. A table cell with a link
//! is a link as a whole (its first web address). A click on one opens it in the front tab (`card_glue`, which checks
//! the address again).

/// One block of a card's body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Paragraphs and lists, as markdown for `StyledText` (already escaped, its links checked: [`styled_md`]).
    Text(String),
    /// A heading, as plain text.
    Heading(String),
    /// A fenced or indented code block, its lines as they are.
    Code(String),
    /// A table row, its cells as plain text with their link; `head`: the row above a `|---|` line.
    Row { cells: Vec<Cell>, head: bool },
    /// A line across (`---`).
    Rule,
}

/// A table cell: its words, and the web address it opens (checked by [`link_target`]) when it holds a link.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    pub link: Option<String>,
}

/// The most cells of a table row the card shows.
pub const ROW_CELLS: usize = 4;
/// The longest address a link of a card may have (bytes); a longer one shows its words only.
pub const LINK_URL_MAX: usize = 512;

/// The body's blocks, in order.
pub fn blocks(md: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    for line in md.lines() {
        if let Some(lines) = code.as_mut() {
            if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
                out.push(Block::Code(lines.join("\n")));
                code = None;
            } else {
                lines.push(line);
            }
            continue;
        }
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut out, &mut text);
            code = Some(Vec::new());
            continue;
        }
        if t.is_empty() {
            flush(&mut out, &mut text);
            continue;
        }
        if is_rule(t) {
            flush(&mut out, &mut text);
            out.push(Block::Rule);
            continue;
        }
        if let Some(h) = heading(t) {
            flush(&mut out, &mut text);
            out.push(Block::Heading(plain(h)));
            continue;
        }
        if t.starts_with('|') {
            flush(&mut out, &mut text);
            if is_divider(t) {
                if let Some(Block::Row { head, .. }) = out.last_mut() {
                    *head = true;
                }
            } else {
                out.push(Block::Row {
                    cells: cells(t),
                    head: false,
                });
            }
            continue;
        }
        // A quote's mark goes; its words stay.
        let line = match t.strip_prefix('>') {
            Some(q) => q.trim_start(),
            None => line,
        };
        text.push(line);
    }
    if let Some(lines) = code {
        out.push(Block::Code(lines.join("\n")));
    }
    flush(&mut out, &mut text);
    out
}

/// A paragraph's lines as one text block.
fn flush(out: &mut Vec<Block>, text: &mut Vec<&str>) {
    if text.is_empty() {
        return;
    }
    out.push(Block::Text(styled_md(&text.join("\n"))));
    text.clear();
}

fn is_rule(t: &str) -> bool {
    let c: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    c.len() >= 3
        && (c.chars().all(|c| c == '-')
            || c.chars().all(|c| c == '*')
            || c.chars().all(|c| c == '_'))
}

/// A heading's words (`#` to `######` and a space).
fn heading(t: &str) -> Option<&str> {
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &t[hashes..];
    (rest.is_empty() || rest.starts_with(' ')).then(|| rest.trim().trim_end_matches('#').trim())
}

/// A table's `|---|:--:|` line.
fn is_divider(t: &str) -> bool {
    t.contains('-') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

/// A table row's cells (at most [`ROW_CELLS`]). A `|` inside a link's address or words does not split the cell.
fn cells(t: &str) -> Vec<Cell> {
    let inner = t.trim().trim_start_matches('|');
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    split_cells(inner)
        .into_iter()
        .map(|c| cell(c.trim()))
        .take(ROW_CELLS)
        .collect()
}

/// A row's inside split at its `|`s, except those inside a link (`[..](..)`) or after a back slash.
fn split_cells(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let b = s.as_bytes();
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'[' => {
                if let Some((_, _, len)) = link_at(&s[i..]) {
                    i += len;
                    continue;
                }
            }
            b'|' => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&s[start.min(s.len())..]);
    out
}

/// A table cell's words with its marks and links' addresses gone, and the first web address among its links.
pub fn cell(s: &str) -> Cell {
    let segs = segments(s);
    let link = segs
        .iter()
        .filter_map(|g| g.url.as_deref())
        .find_map(link_target);
    let words: String = segs.iter().map(|g| g.text.as_str()).collect();
    Cell {
        text: drop_marks(&words.replace("\\|", "|")),
        link,
    }
}

/// Text with its inline marks (bold, italic, code ticks) gone and each link as its words, for the blocks Slint draws
/// as plain text (a title, a heading).
pub fn plain(s: &str) -> String {
    let words: String = segments(s).iter().map(|g| g.text.as_str()).collect();
    drop_marks(&words)
}

fn drop_marks(s: &str) -> String {
    s.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_string()
}

/// Markdown for `StyledText` with every `<` that could open an HTML tag escaped (outside inline code, where an
/// escape would show), so the text sets no tag, colour or underline of its own. Links are left as written: see
/// [`styled_md`] for the card's text, which escapes its words this way.
#[cfg(test)]
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_code = false;
    escape_into(&mut out, s, &mut in_code);
    out
}

fn escape_into(out: &mut String, s: &str, in_code: &mut bool) {
    for c in s.chars() {
        match c {
            '`' => {
                *in_code = !*in_code;
                out.push(c);
            }
            '\n' => {
                // An unclosed code tick ends with its line.
                *in_code = false;
                out.push(c);
            }
            '<' if !*in_code => out.push_str("\\<"),
            '>' if !*in_code => out.push_str("\\>"),
            c => out.push(c),
        }
    }
}

/// The card's markdown for `StyledText`: escaped as [`escape`] does, each link to a web page kept as a link (its
/// address checked and its brackets percent-encoded, so it cannot end the link early), a bare or `<...>` address made
/// a link, and every other link reduced to its words.
pub fn styled_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut in_code = false;
    for g in segments(s) {
        match g.url.as_deref().and_then(link_target) {
            Some(url) => {
                out.push('[');
                if g.bare {
                    // An address as its own words: no `_` or `*` in it may start an emphasis.
                    for c in g.text.chars() {
                        if matches!(c, '_' | '*' | '[' | ']' | '`' | '\\') {
                            out.push('\\');
                        }
                        match c {
                            '<' => out.push_str("\\<"),
                            '>' => out.push_str("\\>"),
                            c => out.push(c),
                        }
                    }
                } else {
                    escape_into(&mut out, &g.text, &mut false);
                }
                out.push_str("](");
                out.push_str(&encode_url(&url));
                out.push(')');
            }
            None => escape_into(&mut out, &g.text, &mut in_code),
        }
    }
    out
}

/// The characters of an address that could end a markdown link or open a tag, percent-encoded.
fn encode_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        match c {
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            ' ' => out.push_str("%20"),
            c => out.push(c),
        }
    }
    out
}

/// The address a card's link may open: an `http` or `https` page by the address field's rule (no login, a host, at
/// most [`LINK_URL_MAX`] bytes), in its parsed form. `javascript:`, `file:`, `about:` and text with no scheme are
/// refused.
pub fn link_target(url: &str) -> Option<String> {
    let url = url.trim();
    if url.len() > LINK_URL_MAX || !starts_web(url) {
        return None;
    }
    fb_web::url::normalize_url(url)
        .ok()
        .filter(|u| starts_web(u))
}

/// `s` starts with `http://` or `https://` (any case).
fn starts_web(s: &str) -> bool {
    let head = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    head.starts_with("https://") || head.starts_with("http://")
}

/// A piece of inline text: words, or a link's words and its address as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seg {
    pub text: String,
    pub url: Option<String>,
    /// A bare address (its words are the address).
    pub bare: bool,
}

/// `s` as words and links, in order. Inside an inline code span nothing is a link.
pub fn segments(s: &str) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let mut words = String::new();
    let mut in_code = false;
    let mut i = 0;
    let push_words = |out: &mut Vec<Seg>, words: &mut String| {
        if !words.is_empty() {
            out.push(Seg {
                text: std::mem::take(words),
                url: None,
                bare: false,
            });
        }
    };
    while i < s.len() {
        let rest = &s[i..];
        let Some(c) = rest.chars().next() else {
            break;
        };
        if !in_code {
            if c == '\\' {
                // An escaped mark stays as written (`StyledText` reads the escape).
                let next = rest[1..].chars().next().map_or(0, char::len_utf8);
                words.push_str(&rest[..1 + next]);
                i += 1 + next;
                continue;
            }
            if c == '['
                && let Some((text, url, len)) = link_at(rest)
            {
                push_words(&mut out, &mut words);
                out.push(Seg {
                    text: text.to_string(),
                    url: Some(url.to_string()),
                    bare: false,
                });
                i += len;
                continue;
            }
            if c == '<'
                && let Some(len) = bare_at(&rest[1..])
                && rest[1 + len..].starts_with('>')
            {
                push_words(&mut out, &mut words);
                let url = &rest[1..1 + len];
                out.push(Seg {
                    text: url.to_string(),
                    url: Some(url.to_string()),
                    bare: true,
                });
                i += len + 2;
                continue;
            }
            let boundary = s[..i]
                .chars()
                .next_back()
                .is_none_or(|p| p.is_whitespace() || matches!(p, '(' | '"' | '\''));
            if matches!(c, 'h' | 'H')
                && boundary
                && let Some(len) = bare_at(rest)
            {
                push_words(&mut out, &mut words);
                out.push(Seg {
                    text: rest[..len].to_string(),
                    url: Some(rest[..len].to_string()),
                    bare: true,
                });
                i += len;
                continue;
            }
        }
        match c {
            '`' => in_code = !in_code,
            '\n' => in_code = false,
            _ => {}
        }
        words.push(c);
        i += c.len_utf8();
    }
    push_words(&mut out, &mut words);
    out
}

/// A markdown link at the start of `s`: `[words](address)` or `[words](address "title")`, on one line. Its words,
/// its address and its length in bytes.
fn link_at(s: &str) -> Option<(&str, &str, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'[') {
        return None;
    }
    // The words: up to the first `]` not escaped, nested `[` `]` pairs allowed.
    let mut depth = 0usize;
    let mut i = 1;
    let close = loop {
        match *b.get(i)? {
            b'\\' => i += 1,
            b'\n' => return None,
            b'[' => depth += 1,
            b']' if depth == 0 => break i,
            b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    };
    if b.get(close + 1) != Some(&b'(') {
        return None;
    }
    let start = close + 2;
    let mut j = start;
    let (url_from, url_to) = if b.get(j) == Some(&b'<') {
        let end = start + 1 + s[start + 1..].find('>')?;
        if s[start + 1..end].contains('\n') {
            return None;
        }
        j = end + 1;
        (start + 1, end)
    } else {
        let mut parens = 0usize;
        while let Some(&c) = b.get(j) {
            match c {
                b'(' => parens += 1,
                b')' if parens == 0 => break,
                b')' => parens -= 1,
                c if c.is_ascii_whitespace() => break,
                _ => {}
            }
            j += 1;
        }
        (start, j)
    };
    // An optional title in quotes, then the `)`.
    while b.get(j).is_some_and(|c| *c == b' ' || *c == b'\t') {
        j += 1;
    }
    if let Some(&q) = b.get(j).filter(|c| matches!(**c, b'"' | b'\'')) {
        let end = j + 1 + s[j + 1..].find(q as char)?;
        if s[j..end].contains('\n') {
            return None;
        }
        j = end + 1;
        while b.get(j).is_some_and(|c| *c == b' ' || *c == b'\t') {
            j += 1;
        }
    }
    if b.get(j) != Some(&b')') {
        return None;
    }
    Some((&s[1..close], &s[url_from..url_to], j + 1))
}

/// A bare address at the start of `s` (`http://` or `https://` and more, up to white space), its length in bytes:
/// a sentence's end (`.`, `,`, `;`, `:`, `!`, `?`, a quote) and a `)` with no `(` in it stay outside.
fn bare_at(s: &str) -> Option<usize> {
    if !starts_web(s) {
        return None;
    }
    let scheme = if s
        .as_bytes()
        .get(4)
        .is_some_and(|c| *c == b's' || *c == b'S')
    {
        8
    } else {
        7
    };
    let mut end = s
        .char_indices()
        .find(|(_, c)| c.is_whitespace() || matches!(c, '<' | '>' | '`' | '"'))
        .map_or(s.len(), |(i, _)| i);
    loop {
        let t = &s[..end];
        let Some(last) = t.chars().next_back() else {
            break;
        };
        let unbalanced = last == ')' && t.matches('(').count() < t.matches(')').count();
        if matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | ']' | '*' | '_'
        ) || unbalanced
        {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > scheme).then_some(end)
}

/// `s` (one line, already cleaned) cut to at most `max` characters of words: an address in a link does not count and
/// is never cut. A cut ends in `...`. At most `max_links` links to web pages ([`link_target`]) stay links; the rest,
/// and every other link, become their words. Cutting again gives the same text (the app checks a card a second
/// time).
pub fn cut_words(s: &str, max: usize, max_links: usize) -> String {
    let mut out = String::new();
    let mut left = max;
    let mut links = 0usize;
    for g in segments(s) {
        let url = g.url.as_deref().filter(|u| link_target(u).is_some());
        let keep = url.is_some() && links < max_links;
        let n = g.text.chars().count();
        let (text, cut) = if n > left {
            (g.text.chars().take(left).collect::<String>() + "...", true)
        } else {
            (g.text.clone(), false)
        };
        left = left.saturating_sub(n);
        match url {
            Some(u) if keep => {
                links += 1;
                if g.bare && !cut {
                    out.push_str(u);
                } else {
                    out.push('[');
                    out.push_str(&text);
                    out.push_str("](");
                    out.push_str(u);
                    out.push(')');
                }
            }
            _ => out.push_str(&text),
        }
        if cut {
            break;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[(&str, Option<&str>)], head: bool) -> Block {
        Block::Row {
            cells: cells
                .iter()
                .map(|(t, l)| Cell {
                    text: (*t).into(),
                    link: l.map(str::to_string),
                })
                .collect(),
            head,
        }
    }

    #[test]
    fn paragraphs_and_lists_are_text_blocks() {
        let b = blocks("First **bold** line\nsame paragraph\n\n- one\n- two\n");
        assert_eq!(
            b,
            vec![
                Block::Text("First **bold** line\nsame paragraph".into()),
                Block::Text("- one\n- two".into()),
            ]
        );
    }

    #[test]
    fn headings_code_rules_and_tables_are_their_own_blocks() {
        let md = "## Prices\n\n```rust\nlet x = 1;\n\nlet y = 2;\n```\n---\n| Shop | Price |\n|---|--:|\n| **Kjell** | 189 kr |\n";
        assert_eq!(
            blocks(md),
            vec![
                Block::Heading("Prices".into()),
                Block::Code("let x = 1;\n\nlet y = 2;".into()),
                Block::Rule,
                row(&[("Shop", None), ("Price", None)], true),
                row(&[("Kjell", None), ("189 kr", None)], false),
            ]
        );
    }

    #[test]
    fn an_unclosed_code_block_keeps_its_lines() {
        assert_eq!(blocks("```\na\nb"), vec![Block::Code("a\nb".into())]);
    }

    #[test]
    fn a_hash_with_no_space_is_no_heading_and_quotes_lose_their_mark() {
        assert_eq!(
            blocks("#hashtag\n> quoted"),
            vec![Block::Text("#hashtag\nquoted".into())]
        );
        assert_eq!(blocks("### Done ###"), vec![Block::Heading("Done".into())]);
    }

    #[test]
    fn a_wide_row_is_cut_to_four_cells() {
        let b = blocks("| a | b | c | d | e | f |");
        assert_eq!(
            b,
            vec![row(
                &[("a", None), ("b", None), ("c", None), ("d", None)],
                false
            )]
        );
    }

    #[test]
    fn tags_in_the_text_are_escaped_but_not_in_code() {
        assert_eq!(
            escape("a <font color=\"red\">b</font> `x<y` c<d"),
            "a \\<font color=\"red\"\\>b\\</font\\> `x<y` c\\<d"
        );
        // An unclosed tick ends at its line.
        assert_eq!(escape("`a\n<u>"), "`a\n\\<u\\>");
        // A text block is escaped; a code block keeps its text.
        assert_eq!(
            blocks("<u>x</u>\n```\n<u>\n```"),
            vec![
                Block::Text("\\<u\\>x\\</u\\>".into()),
                Block::Code("<u>".into())
            ]
        );
    }

    #[test]
    fn plain_drops_inline_marks_and_link_addresses() {
        assert_eq!(plain(" **Kjell** `189` __kr__ "), "Kjell 189 kr");
        assert_eq!(
            plain("## [Anker 100W](https://shop.example/a) wins"),
            "## Anker 100W wins"
        );
        assert_eq!(
            blocks("## See [the shop](https://shop.example/)"),
            vec![Block::Heading("See the shop".into())]
        );
    }

    /// Max's case (2026-12-09): a table of chargers, each name a link to its shop page.
    #[test]
    fn a_product_table_s_names_are_links() {
        let md = "| Charger | Watts | Price |\n|---|---|---|\n\
                  | [Anker Prime 100W](https://www.komplett.no/product/1234) | 100 | 799 kr |\n\
                  | [UGREEN Nexode](https://www.elkjop.no/p/ugreen?x=1|2) | 140 | 1 099 kr |\n\
                  | **Baseus** | 100 | 699 kr |\n";
        assert_eq!(
            blocks(md),
            vec![
                row(&[("Charger", None), ("Watts", None), ("Price", None)], true),
                row(
                    &[
                        (
                            "Anker Prime 100W",
                            Some("https://www.komplett.no/product/1234")
                        ),
                        ("100", None),
                        ("799 kr", None)
                    ],
                    false
                ),
                // A `|` in the address does not split the cell.
                row(
                    &[
                        (
                            "UGREEN Nexode",
                            Some("https://www.elkjop.no/p/ugreen?x=1|2")
                        ),
                        ("140", None),
                        ("1 099 kr", None)
                    ],
                    false
                ),
                row(&[("Baseus", None), ("100", None), ("699 kr", None)], false),
            ]
        );
        // A cell with words around its link is a link as a whole; a bare address too.
        assert_eq!(
            cell("**[Anker](https://a.example/x)** (best)"),
            Cell {
                text: "Anker (best)".into(),
                link: Some("https://a.example/x".into())
            }
        );
        assert_eq!(
            cell("https://a.example/x."),
            Cell {
                text: "https://a.example/x.".into(),
                link: Some("https://a.example/x".into())
            }
        );
    }

    #[test]
    fn only_web_pages_are_links() {
        for bad in [
            "javascript:alert(1)",
            "JAVASCRIPT:alert(1)",
            "file:///C:/Windows/win.ini",
            "about:blank",
            "data:text/html,hi",
            "example.com",
            "//example.com",
            "https://user:pass@example.com/",
            "http://",
            "ms-settings:privacy",
        ] {
            assert_eq!(link_target(bad), None, "{bad}");
            assert_eq!(cell(&format!("[x]({bad})")).link, None, "{bad}");
            // Its words show, not the address.
            assert_eq!(
                styled_md(&format!("see [x]({bad}) now")),
                "see x now",
                "{bad}"
            );
        }
        assert_eq!(
            link_target("HTTPS://Shop.Example/a?b=1"),
            Some("https://shop.example/a?b=1".into())
        );
        let long = format!("https://a.example/{}", "x".repeat(LINK_URL_MAX));
        assert_eq!(link_target(&long), None);
    }

    #[test]
    fn styled_text_keeps_web_links_and_escapes_the_rest() {
        assert_eq!(
            styled_md("Buy [the **Anker**](https://a.example/p) <b>now</b>"),
            "Buy [the **Anker**](https://a.example/p) \\<b\\>now\\</b\\>"
        );
        // A bracket in the address cannot end the link early; a title is dropped.
        assert_eq!(
            styled_md("[w](https://en.example/wiki/A_(b) \"t\")"),
            "[w](https://en.example/wiki/A_%28b%29)"
        );
        // Bare and `<...>` addresses become links; a sentence's end stays outside; `_` cannot start emphasis.
        assert_eq!(
            styled_md("See https://a.example/x_y_z. Or <https://b.example>!"),
            "See [https://a.example/x\\_y\\_z](https://a.example/x_y_z). Or [https://b.example](https://b.example/)!"
        );
        // In code nothing is a link, and a tag-looking word is left as is there.
        assert_eq!(
            styled_md("`[a](https://a.example) <i>` [b](https://b.example)"),
            "`[a](https://a.example) <i>` [b](https://b.example/)"
        );
        // A word that only starts like an address is no link.
        assert_eq!(styled_md("xhttps://a.example"), "xhttps://a.example");
        // The link's words are escaped too.
        assert_eq!(
            styled_md("[<u>x</u>](https://a.example)"),
            "[\\<u\\>x\\</u\\>](https://a.example/)"
        );
        // A text block of the body carries them.
        assert_eq!(
            blocks("Pick [Anker](https://a.example/p)."),
            vec![Block::Text("Pick [Anker](https://a.example/p).".into())]
        );
    }

    #[test]
    fn segments_find_links_and_escapes() {
        assert_eq!(
            segments("a \\[b](https://x.example) [c](https://y.example)"),
            vec![
                Seg {
                    text: "a \\[b](".into(),
                    url: None,
                    bare: false
                },
                Seg {
                    text: "https://x.example".into(),
                    url: Some("https://x.example".into()),
                    bare: true
                },
                Seg {
                    text: ") ".into(),
                    url: None,
                    bare: false
                },
                Seg {
                    text: "c".into(),
                    url: Some("https://y.example".into()),
                    bare: false
                },
            ]
        );
        // An unclosed link is words; its address is still a bare one.
        assert_eq!(
            segments("[a](https://x"),
            vec![
                Seg {
                    text: "[a](".into(),
                    url: None,
                    bare: false
                },
                Seg {
                    text: "https://x".into(),
                    url: Some("https://x".into()),
                    bare: true
                }
            ]
        );
    }

    #[test]
    fn a_cut_counts_words_never_cuts_an_address_and_holds_on_a_second_pass() {
        let s = "[Anker Prime 100W charger](https://www.komplett.no/product/1234567) is best";
        // The address does not count: 30 characters of words fit.
        assert_eq!(cut_words(s, 40, 4), s);
        let cut = cut_words(s, 10, 4);
        assert_eq!(
            cut,
            "[Anker Prim...](https://www.komplett.no/product/1234567)"
        );
        assert_eq!(cut_words(&cut, 10, 4), cut);
        let cut = cut_words("Cheap: https://a.example/x and more words here", 12, 4);
        assert_eq!(cut, "Cheap: [https...](https://a.example/x)");
        assert_eq!(cut_words(&cut, 12, 4), cut);
        // Past the links allowed, and any link that is no web page, only the words stay.
        assert_eq!(
            cut_words(
                "[a](https://a.example) [b](https://b.example) [c](javascript:x)",
                99,
                1
            ),
            "[a](https://a.example) b c"
        );
        let long = format!("[w](https://a.example/{})", "x".repeat(LINK_URL_MAX));
        assert_eq!(cut_words(&long, 99, 4), "w");
    }
}
