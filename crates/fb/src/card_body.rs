//! A reply's markdown as the corner card draws it (docs/quick-message.md 2.4): split into blocks the card's Slint
//! shows one by one. Paragraphs and lists go to Slint's `StyledText` (bold, italic, inline code and lists); headings,
//! code blocks, table rows and rules, which `StyledText` does not draw, are blocks of their own. Pure: the window's
//! side is `card_glue.rs`.
//!
//! The text is Claude's (and so may hold a page's words): a `<` that could open an HTML tag is escaped, so the text
//! can set no colour or tag of its own, and links are never followed (the card wires no link callback).

/// One block of a card's body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Paragraphs and lists, as markdown for `StyledText` (already escaped).
    Text(String),
    /// A heading, as plain text.
    Heading(String),
    /// A fenced or indented code block, its lines as they are.
    Code(String),
    /// A table row, its cells as plain text; `head`: the row above a `|---|` line.
    Row { cells: Vec<String>, head: bool },
    /// A line across (`---`).
    Rule,
}

/// The most cells of a table row the card shows.
pub const ROW_CELLS: usize = 4;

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
    out.push(Block::Text(escape(&text.join("\n"))));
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

/// A table row's cells as plain text (at most [`ROW_CELLS`]).
fn cells(t: &str) -> Vec<String> {
    let inner = t.trim().trim_start_matches('|');
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner
        .split('|')
        .map(|c| plain(c.trim()))
        .take(ROW_CELLS)
        .collect()
}

/// Text with its inline marks (bold, italic, code ticks) gone, for the blocks Slint draws as plain text.
pub fn plain(s: &str) -> String {
    s.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_string()
}

/// Markdown for `StyledText` with every `<` that could open an HTML tag escaped (outside inline code, where an
/// escape would show), so the text sets no tag, colour or underline of its own.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_code = false;
    for c in s.chars() {
        match c {
            '`' => {
                in_code = !in_code;
                out.push(c);
            }
            '\n' => {
                // An unclosed code tick ends with its line.
                in_code = false;
                out.push(c);
            }
            '<' if !in_code => out.push_str("\\<"),
            '>' if !in_code => out.push_str("\\>"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
                Block::Row {
                    cells: vec!["Shop".into(), "Price".into()],
                    head: true
                },
                Block::Row {
                    cells: vec!["Kjell".into(), "189 kr".into()],
                    head: false
                },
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
            vec![Block::Row {
                cells: vec!["a".into(), "b".into(), "c".into(), "d".into()],
                head: false
            }]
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
    fn plain_drops_inline_marks() {
        assert_eq!(plain(" **Kjell** `189` __kr__ "), "Kjell 189 kr");
    }
}
