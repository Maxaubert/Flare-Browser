//! A reply's markdown as the corner card draws it (docs/quick-message.md 2.4): split into blocks the card's Slint
//! shows one by one. Paragraphs and lists go to Slint's `StyledText` (bold, italic, inline code, lists and links);
//! headings, code blocks, table rows and rules, which `StyledText` does not draw, are blocks of their own. Pure: the
//! window's side is `card_glue.rs`.
//!
//! The text is Claude's (and so may hold a page's words): a `<` that could open an HTML tag and every `[` `]` that is
//! not part of a link this file writes are escaped, so the text can set no colour, tag or link of its own. The result
//! is then read by the parser `StyledText` uses (pulldown-cmark, with Slint's options): a text with any HTML, image or
//! link to an address [`link_target`] refuses shows as plain words instead ([`styled_md`]).
//!
//! Links (Max, 2026-12-09: "the names in the tables could be links and it would open the page in the tab that im
//! currently in"): a markdown link `[words](address)`, an autolink `<https://...>` or a bare `https://...` address
//! is a link in the card when its address is a web page ([`link_target`]: `http` or `https`, checked by the address
//! field's rule). Any other link (`javascript:`, `file:`, no scheme) shows its words only. A table cell with a link
//! is a link as a whole (its first web address). A click on one opens it in the front tab (`card_glue`, which checks
//! the address again). The words are Claude's and may come from a page, so the host a link opens is always shown: in
//! running text after the link's words (unless they hold it), and for a cell on hover (`card.slint`).
//!
//! Every scan is bounded ([`LINK_WORDS_MAX`], [`LINK_URL_MAX`]), so a long line of `[` or `)` costs little on the UI
//! thread.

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
/// The longest address a link of a card may have (bytes, as written and as parsed); a longer one shows its words only.
pub const LINK_URL_MAX: usize = 512;
/// The longest words (and title) a markdown link may have (bytes); past that the `[` is a plain bracket.
pub const LINK_WORDS_MAX: usize = 512;
/// How far a markdown link's address is read before the `[` is taken as a plain bracket (bytes): a longer address
/// than [`LINK_URL_MAX`] is still read as one, so the link shows its words.
const LINK_SCAN_MAX: usize = 4 * LINK_URL_MAX;

/// The body's blocks, in order.
pub fn blocks(md: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text: Vec<&str> = Vec::new();
    // An open code block: its fence (the character and how many of it), and its lines.
    let mut code: Option<((char, usize), Vec<&str>)> = None;
    // The `|` lines right above this one (the table it is in).
    let mut table_lines = 0;
    for line in md.lines() {
        let above = std::mem::take(&mut table_lines);
        if let Some((open, lines)) = code.as_mut() {
            if closes_fence(line, *open) {
                out.push(Block::Code(lines.join("\n")));
                code = None;
            } else {
                lines.push(line);
            }
            continue;
        }
        let t = line.trim();
        if let Some(open) = fence(t) {
            flush(&mut out, &mut text);
            code = Some((open, Vec::new()));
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
            table_lines = above + 1;
            // A divider only counts right under a table's first row: further down, dashes are a row's cells.
            if above <= 1 && is_divider(t) {
                if above == 1
                    && let Some(Block::Row { head, .. }) = out.last_mut()
                {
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
    if let Some((_, lines)) = code {
        out.push(Block::Code(lines.join("\n")));
    }
    flush(&mut out, &mut text);
    out
}

/// The code fence a line opens (three or more of a back tick or `~`): its character and how many of it.
fn fence(t: &str) -> Option<(char, usize)> {
    let c = t.chars().next().filter(|&c| c == '`' || c == '~')?;
    let n = t.chars().take_while(|&x| x == c).count();
    (n >= 3).then_some((c, n))
}

/// Whether `line` closes the block `open` began: the same character, at least as many, and nothing after them (so a
/// shorter or other fence quoted inside stays code).
fn closes_fence(line: &str, open: (char, usize)) -> bool {
    let t = line.trim();
    fence(t).is_some_and(|(c, n)| c == open.0 && n >= open.1 && t.chars().all(|x| x == c))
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
        text: unescape(&drop_marks(&words)),
        link,
    }
}

/// Text with its inline marks (bold, italic, code ticks) gone, its escapes undone and each link as its words, for the
/// blocks Slint draws as plain text (a title, a heading).
pub fn plain(s: &str) -> String {
    let words: String = segments(s).iter().map(|g| g.text.as_str()).collect();
    unescape(&drop_marks(&words))
}

fn drop_marks(s: &str) -> String {
    s.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_string()
}

/// A markdown escape (`\` and a mark) as the mark alone.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&n) = chars.peek()
            && n.is_ascii_punctuation()
        {
            out.push(n);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

/// The host a web address opens (`shop.example`, or `127.0.0.1:8080`), shown beside a link's words.
pub fn link_host(url: &str) -> Option<String> {
    let url = link_target(url)?;
    let rest = &url[url.find("://")? + 3..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(rest[..end].to_string()).filter(|h| !h.is_empty())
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
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // An escape stays as written: the mark after it is plain already.
            '\\' if !*in_code => {
                out.push(c);
                if let Some(&n) = chars.peek()
                    && n.is_ascii_punctuation()
                {
                    out.push(n);
                    chars.next();
                }
            }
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
            // A bracket here is no link of the card's (those are written by `styled_md`), so it opens none.
            '[' if !*in_code => out.push_str("\\["),
            ']' if !*in_code => out.push_str("\\]"),
            c => out.push(c),
        }
    }
}

/// Every mark escaped: `s` as words only, for markdown (no emphasis, code, tag or link can start in it).
fn escape_all(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The card's markdown for `StyledText`: escaped as [`escape`] does, each link to a web page kept as a link (its
/// address checked and its brackets percent-encoded, so it cannot end the link early) with the host it opens after
/// its words, a bare or `<...>` address made a link, and every other link reduced to its words. When the parser
/// `StyledText` uses still finds HTML, an image or a link the card did not mean in the result (a code span the scan
/// here read otherwise), the text shows as plain words.
pub fn styled_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    let mut in_code = false;
    for g in segments(s) {
        match g.url.as_deref().and_then(link_target) {
            Some(url) => {
                // A `!` right before would make it an image.
                if out.ends_with('!') && !out.ends_with("\\!") {
                    out.pop();
                    out.push_str("\\!");
                }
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
                // The host it opens, unless its words show it: words may say one shop and open another.
                if let Some(host) = link_host(&url)
                    && !shows_host(&g.text, &host)
                {
                    out.push_str(" (");
                    escape_into(&mut out, &host, &mut false);
                    out.push(')');
                }
            }
            None => escape_into(&mut out, &g.text, &mut in_code),
        }
    }
    if md_safe(&out) {
        out
    } else {
        escape_all(&plain_words(s))
    }
}

/// The link's `words` show the `host` it opens (or the host past its `www.`) as a whole name: no letter, digit, `-` or
/// `.` right before it, nor right after it (but a sentence's closing dot). "komplett.com" does not show `t.co`.
fn shows_host(words: &str, host: &str) -> bool {
    let words = words.to_lowercase();
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '.'));
    [host, host.strip_prefix("www.").unwrap_or(host)]
        .into_iter()
        .any(|h| {
            words.match_indices(h).any(|(at, _)| {
                let before = words[..at].chars().next_back();
                let rest = &words[at + h.len()..];
                let mut after = rest.chars();
                let next = after.next();
                // A dot that ends a sentence is no part of the name.
                let next = if next == Some('.') && !part(after.next()) {
                    None
                } else {
                    next
                };
                !part(before) && !part(next)
            })
        })
}

/// `s`'s words with its links' addresses gone (no marks dropped), for a text shown plain.
fn plain_words(s: &str) -> String {
    segments(s).iter().map(|g| g.text.as_str()).collect()
}

/// The markdown as `StyledText` reads it (pulldown-cmark, Slint's options) holds no HTML, no image and no link but to
/// a web page [`link_target`] takes.
fn md_safe(md: &str) -> bool {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    Parser::new_ext(md, Options::ENABLE_STRIKETHROUGH).all(|ev| match ev {
        Event::Html(_) | Event::InlineHtml(_) | Event::Start(Tag::Image { .. }) => false,
        // The card writes its addresses percent-encoded, a little longer than `link_target` allows.
        Event::Start(Tag::Link { dest_url, .. }) => web_page(&dest_url, 3 * LINK_URL_MAX).is_some(),
        _ => true,
    })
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
/// most [`LINK_URL_MAX`] bytes as written and as parsed: parsing may encode it longer), in its parsed form.
/// `javascript:`, `file:`, `about:` and text with no scheme are refused.
pub fn link_target(url: &str) -> Option<String> {
    web_page(url, LINK_URL_MAX)
}

/// [`link_target`] with its longest address `max`.
fn web_page(url: &str, max: usize) -> Option<String> {
    let url = url.trim();
    if url.len() > max || !starts_web(url) {
        return None;
    }
    fb_web::url::normalize_url(url)
        .ok()
        .filter(|u| starts_web(u) && u.len() <= max)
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
/// its address and its length in bytes. Its words and title are at most [`LINK_WORDS_MAX`] bytes and its address at
/// most [`LINK_URL_MAX`], so a look costs little however long the line.
fn link_at(s: &str) -> Option<(&str, &str, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'[') {
        return None;
    }
    // The words: up to the first `]` not escaped, nested `[` `]` pairs allowed.
    let mut depth = 0usize;
    let mut i = 1;
    let close = loop {
        if i > LINK_WORDS_MAX {
            return None;
        }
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
        let window = &b[start + 1..b.len().min(start + 2 + LINK_SCAN_MAX)];
        let end = start + 1 + window.iter().position(|&c| c == b'>')?;
        if s[start + 1..end].contains('\n') {
            return None;
        }
        j = end + 1;
        (start + 1, end)
    } else {
        let mut parens = 0usize;
        while let Some(&c) = b.get(j) {
            if j - start > LINK_SCAN_MAX {
                return None;
            }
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
        let window = &b[j + 1..b.len().min(j + 2 + LINK_WORDS_MAX)];
        let end = j + 1 + window.iter().position(|&c| c == q)?;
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
/// a sentence's end (`.`, `,`, `;`, `:`, `!`, `?`, a quote) and a `)` with no `(` in it stay outside. One longer than
/// [`LINK_URL_MAX`] is cut there (it is no link: [`link_target`] refuses it), so the look stays short.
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
    let mut end = s.len();
    for (i, c) in s.char_indices() {
        if c.is_whitespace() || matches!(c, '<' | '>' | '`' | '"') {
            end = i;
            break;
        }
        if i > LINK_URL_MAX {
            // Too long to be a link: its words as far as here.
            return Some(i);
        }
    }
    // Counted once, then kept as the end moves back (no `(` is ever taken off).
    let opens = s[..end].matches('(').count();
    let mut closes = s[..end].matches(')').count();
    while let Some(last) = s[..end].chars().next_back() {
        let unbalanced = last == ')' && opens < closes;
        if matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | ']' | '*' | '_'
        ) || unbalanced
        {
            if last == ')' {
                closes -= 1;
            }
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > scheme).then_some(end)
}

/// `s` (one line, already cleaned) cut to at most `max` characters of words: an address in a link does not count and
/// is never cut. A cut ends in `...`. At most `max_links` links to web pages ([`link_target`]) stay links; the rest,
/// and every other link, become their words, written so no address in them is found again (`https\://`). A kept
/// link is written with its parsed address, so cutting again gives the same text (the app checks a card a second
/// time).
pub fn cut_words(s: &str, max: usize, max_links: usize) -> String {
    let mut out = String::new();
    let mut left = max;
    let mut links = 0usize;
    for g in segments(s) {
        let url = g.url.as_deref().and_then(link_target);
        let keep = url.is_some() && links < max_links;
        // The `\` this cut writes into a dropped address does not count, so a second pass counts the same.
        let n = g.text.chars().count() - g.text.matches("\\://").count();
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
                    out.push_str(&g.text);
                } else {
                    out.push('[');
                    out.push_str(&text);
                    out.push_str("](");
                    out.push_str(&encode_url(&u));
                    out.push(')');
                }
            }
            // A link's words (or a bare address) as words: an address in them must not turn back into a link.
            _ if g.url.is_some() => out.push_str(&text.replace("://", "\\://")),
            _ => out.push_str(&text),
        }
        if cut {
            break;
        }
    }
    out.trim().to_string()
}

/// `s` cleaned as the helper does (`helper::clean_text`, one line) and cut to at most `max` characters as written.
/// A link the cut runs through goes: its broken address would be a bare link to the wrong page, and its words lose
/// their brackets.
pub fn cut_raw(s: &str, max: usize) -> String {
    let c = crate::helper::clean_text(s, max);
    if c.chars().count() <= max {
        return c;
    }
    let mut body = c.strip_suffix("...").unwrap_or(&c);
    // An address at the cut goes: the last word (no white space) from its `http://` or `https://` on, whatever the
    // cut left after it (a `.` or `_` the bare scan would leave outside).
    let word = body.rfind(char::is_whitespace).map_or(0, |i| i + 1);
    let tail = body[word..].to_ascii_lowercase();
    if let Some(at) = tail
        .find("http://")
        .into_iter()
        .chain(tail.find("https://"))
        .min()
    {
        body = &body[..word + at];
    }
    let mut out = body.to_string();
    // A link cut in its address: `[words](` is left; its words stay.
    if let Some(head) = body.strip_suffix("](<").or_else(|| body.strip_suffix("]("))
        && let Some(open) = head.rfind('[')
    {
        out = format!("{}{}", &head[..open], &head[open + 1..]);
    }
    out.push_str("...");
    out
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
    fn a_row_of_dashes_below_the_first_row_is_a_row() {
        assert_eq!(
            blocks("| x | y |\n|---|---|\n| - | - |"),
            vec![
                row(&[("x", None), ("y", None)], true),
                row(&[("-", None), ("-", None)], false),
            ]
        );
        // A table after a blank line takes its own divider.
        assert_eq!(
            blocks("| a |\n| b |\n\n| c |\n|---|"),
            vec![
                row(&[("a", None)], false),
                row(&[("b", None)], false),
                row(&[("c", None)], true),
            ]
        );
    }

    #[test]
    fn a_fence_closes_only_on_its_own_kind_and_length() {
        assert_eq!(
            blocks("````md\n```js\nx\n```\n````"),
            vec![Block::Code("```js\nx\n```".into())]
        );
        assert_eq!(blocks("~~~\n```\n~~~"), vec![Block::Code("```".into())]);
        // A longer fence closes a shorter one.
        assert_eq!(blocks("```\na\n````"), vec![Block::Code("a".into())]);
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
            "Buy [the **Anker**](https://a.example/p) (a.example) \\<b\\>now\\</b\\>"
        );
        // A bracket in the address cannot end the link early; a title is dropped.
        assert_eq!(
            styled_md("[w](https://en.example/wiki/A_(b) \"t\")"),
            "[w](https://en.example/wiki/A_%28b%29) (en.example)"
        );
        // Bare and `<...>` addresses become links; a sentence's end stays outside; `_` cannot start emphasis.
        assert_eq!(
            styled_md("See https://a.example/x_y_z. Or <https://b.example>!"),
            "See [https://a.example/x\\_y\\_z](https://a.example/x_y_z). Or [https://b.example](https://b.example/)!"
        );
        // In code nothing is a link, and a tag-looking word is left as is there.
        assert_eq!(
            styled_md("`[a](https://a.example) <i>` [b](https://b.example)"),
            "`[a](https://a.example) <i>` [b](https://b.example/) (b.example)"
        );
        // A word that only starts like an address is no link.
        assert_eq!(styled_md("xhttps://a.example"), "xhttps://a.example");
        // The link's words are escaped too.
        assert_eq!(
            styled_md("[<u>x</u>](https://a.example)"),
            "[\\<u\\>x\\</u\\>](https://a.example/) (a.example)"
        );
        // A text block of the body carries them.
        assert_eq!(
            blocks("Pick [Anker](https://a.example/p)."),
            vec![Block::Text(
                "Pick [Anker](https://a.example/p) (a.example).".into()
            )]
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
            "[a](https://a.example/) b c"
        );
        let long = format!("[w](https://a.example/{})", "x".repeat(LINK_URL_MAX));
        assert_eq!(cut_words(&long, 99, 4), "w");
    }

    /// The links in `md` as `StyledText`'s parser reads them.
    fn parsed_links(md: &str) -> Vec<String> {
        use pulldown_cmark::{Event, Options, Parser, Tag};
        Parser::new_ext(md, Options::ENABLE_STRIKETHROUGH)
            .filter_map(|ev| match ev {
                Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.to_string()),
                _ => None,
            })
            .collect()
    }

    /// Forms the card's own scan does not read as CommonMark does: none may give a live link to anything but a web
    /// page, nor a tag or an image.
    #[test]
    fn no_commonmark_form_slips_a_link_through() {
        for (md, words) in [
            // Link words over two lines.
            ("[a\nb](javascript:x)", "a\nb"),
            // A space before the address.
            ("[x]( javascript:x)", "x"),
            // Nested links: the inner one wins in CommonMark.
            ("[[a](javascript:x)](https://ok.example)", "a"),
            // A reference link and its definition.
            ("[x][r]\n\n[r]: file:///C:/Windows/win.ini", "x"),
            ("[x][r]\n[r]: javascript:alert(1)", "x"),
            // An unclosed code tick: the scan here reads code to the line's end, CommonMark reads no code.
            ("`[x](javascript:x) <u>y</u>", "x"),
            ("``a` [x](javascript:x)", "x"),
            // An image.
            ("![x](https://a.example/i.png)", "x"),
        ] {
            let out = styled_md(md);
            assert!(md_safe(&out), "{md:?} gave {out:?}");
            for l in parsed_links(&out) {
                assert!(link_target(&l).is_some(), "{md:?} gave a link to {l}");
            }
            assert!(
                out.contains(words.split('\n').next().unwrap()),
                "{md:?} lost its words: {out:?}"
            );
        }
        // A web link next to such a form keeps working where the parser agrees.
        let out = styled_md("[ok](https://ok.example/) and [x]( javascript:x)");
        assert_eq!(parsed_links(&out), vec!["https://ok.example/".to_string()]);
        // A plain bracket stays a bracket.
        assert_eq!(styled_md("a [b] c"), "a \\[b\\] c");
        assert_eq!(styled_md("a \\[b\\] c"), "a \\[b\\] c");
    }

    #[test]
    fn a_link_s_host_shows_unless_its_words_hold_it() {
        assert_eq!(
            styled_md("[Komplett Anker 100W](https://evil.example/x)"),
            "[Komplett Anker 100W](https://evil.example/x) (evil.example)"
        );
        assert_eq!(
            styled_md("[komplett.no](https://www.komplett.no/p)"),
            "[komplett.no](https://www.komplett.no/p)"
        );
        assert_eq!(
            link_host("https://www.komplett.no/p?x=1"),
            Some("www.komplett.no".into())
        );
        assert_eq!(
            link_host("http://127.0.0.1:8080/a"),
            Some("127.0.0.1:8080".into())
        );
        assert_eq!(link_host("javascript:x"), None);
        // Only the whole name counts: "komplett.com" does not show t.co, nor any word a one-label host.
        assert_eq!(
            styled_md("[Komplett.com Anker](https://t.co/x)"),
            "[Komplett.com Anker](https://t.co/x) (t.co)"
        );
        assert_eq!(
            styled_md("[Planning outings](http://an/)"),
            "[Planning outings](http://an/) (an)"
        );
        assert_eq!(
            styled_md("[See komplett.no.](https://komplett.no/)"),
            "[See komplett.no.](https://komplett.no/)"
        );
        // A bare address shows its host as written; one with a non-ASCII host gets its parsed (punycode) host.
        assert_eq!(
            styled_md("https://a.example/x"),
            "[https://a.example/x](https://a.example/x)"
        );
        let out = styled_md("https://b\u{fc}cher.example/");
        assert!(out.ends_with("(xn--bcher-kva.example)"), "{out}");
    }

    #[test]
    fn a_second_cut_keeps_an_angle_address_and_one_with_brackets() {
        for s in [
            "[w](<https://a.example/a b>) after",
            "[w](https://en.example/wiki/A_(b)) after",
            "[w](https://en.example/wiki/A_(b) after",
            "see https://en.example/wiki/A_(b)) now",
        ] {
            let once = cut_words(s, 99, 4);
            assert_eq!(cut_words(&once, 99, 4), once, "{s}");
            assert_eq!(styled_md(&once), styled_md(&cut_words(&once, 99, 4)), "{s}");
        }
        // An address with a space is no web page (the address field's rule): its words stay.
        assert_eq!(
            cut_words("[w](<https://a.example/a b>) after", 99, 4),
            "w after"
        );
        // Brackets in an address are written encoded, so the second pass reads the same address.
        assert_eq!(
            cut_words("[w](https://en.example/wiki/A_(b)) after", 99, 4),
            "[w](https://en.example/wiki/A_%28b%29) after"
        );
    }

    #[test]
    fn bare_addresses_past_the_limit_stay_words() {
        let s = (1..=6)
            .map(|i| format!("https://a{i}.example/"))
            .collect::<Vec<_>>()
            .join(" ");
        let cut = cut_words(&s, 999, 4);
        assert_eq!(cut_words(&cut, 999, 4), cut);
        assert_eq!(parsed_links(&styled_md(&cut)).len(), 4, "{cut}");
        // A cell keeps one; the rest show as words, not with their escapes.
        let cut = cut_words("https://a.example/ or https://b.example/", 99, 1);
        assert_eq!(cut, "https://a.example/ or https\\://b.example/");
        assert_eq!(parsed_links(&styled_md(&cut)).len(), 1);
        assert_eq!(cell(&cut).text, "https://a.example/ or https://b.example/");
        // Cut to exactly its words, a second pass still does not cut (the escape's `\` does not count).
        let s = "https://a.example/ or https://b.example/";
        let n = s.chars().count();
        let cut = cut_words(s, n, 1);
        assert_eq!(cut_words(&cut, n, 1), cut);
        assert!(!cut.ends_with("..."), "{cut}");
        // A link's words that are an address do not turn into a link of their own.
        let cut = cut_words("[https://evil.example](javascript:x)", 99, 4);
        assert!(parsed_links(&styled_md(&cut)).is_empty(), "{cut}");
        assert_eq!(plain(&cut), "https://evil.example");
    }

    #[test]
    fn a_long_line_of_brackets_or_parens_is_quick() {
        let t = std::time::Instant::now();
        for s in [
            "[".repeat(48 * 1024),
            format!("https://a.example/{}", ")".repeat(48 * 1024)),
            format!("[w]({}", "(".repeat(48 * 1024)),
            "[a](\"".repeat(10 * 1024),
            "| [".repeat(16 * 1024),
        ] {
            let _ = blocks(&s);
            let _ = cut_words(&s, 300, 4);
        }
        assert!(
            t.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            t.elapsed()
        );
    }

    #[test]
    fn an_address_that_grows_when_parsed_is_held_to_the_limit() {
        // 100 non-ASCII letters: about 200 bytes as written, 600 once percent-encoded.
        let url = format!("https://a.example/{}", "\u{e6}".repeat(200));
        assert!(url.len() <= LINK_URL_MAX);
        assert_eq!(link_target(&url), None);
    }

    #[test]
    fn a_raw_cut_through_a_link_drops_its_broken_address() {
        let s = format!("Pick [Anker](https://a.example/{}) now", "x".repeat(80));
        let cut = cut_raw(&s, 40);
        assert_eq!(cut, "Pick Anker...");
        let s = format!("See https://a.example/{} now", "x".repeat(80));
        assert_eq!(cut_raw(&s, 40), "See ...");
        // A cut right after a `.` or `_` in the address (which a bare scan leaves outside) drops it too.
        for s in [
            "See https://a.example/abcdefghij/index.html now",
            "See https://a.example/abcdefghijklm_nop now",
            "Pick [Anker 100W](https://a.example/abcdefghi_x) now",
        ] {
            let cut = cut_raw(s, 36);
            assert!(!cut.contains("://"), "{s} gave {cut}");
        }
        // A whole link before the cut stays.
        let s = format!("[A](https://a.example/) {}", "w".repeat(80));
        assert!(cut_raw(&s, 40).starts_with("[A](https://a.example/) www"));
        // No cut: as clean_text gives it.
        assert_eq!(cut_raw("a  b", 40), "a b");
    }
}
