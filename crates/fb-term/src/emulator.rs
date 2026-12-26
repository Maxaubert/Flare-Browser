//! Emulator, TermEvent, ModeSnapshot.
//!
//! One `alacritty_terminal::Term` plus the `vte` processor plus the byte `Scanner` for what
//! alacritty drops (OSC and `CSI > q`). `feed` runs `vte` in slices that end exactly at each
//! scanner event and acts on the event between slices, so replies come out in stream order.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52 as AlacrittyOsc52, Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use fb_render::decor::{Decor, DecorInk, RowSpan};
use fb_render::grid::Grid;
use fb_shells::cwd::{has_control, parse_cwd_report};

use crate::cells::{
    BufferLike, CellInfo, ScratchCell, buffer_row_cells, char_at_cell, logical_line,
};
use crate::click_caret::MouseTracking;
use crate::file_marks::MARK_ROWS;
use crate::find::{CountJob, Dir, FindMatch, FindOpts, Finder, StepJob, index_of, scroll_to_show};
use crate::grid_map::{snapshot_grid, snapshot_grid_into};
use crate::link_scan::{LinkCtx, LinkMark, LinkScanner, LinkTarget, Piece};
use crate::link_target::shown_link_over;
use crate::links::find_links;
use crate::osc8::is_web_link;
use crate::osc52::{OSC52_MAX, Osc52, parse_osc52};
use crate::replies::{
    Ground, colour_query_replies, decrqm_reply, dsr_theme_reply, ground_mode, xtversion_reply,
};
use crate::scan::{Erase, ScanEvent, Scanner};
use crate::sel_machine::{Anchor, SelEnv, SelOut, SelSpec, Span};
use crate::sel_text::selection_text;
use crate::term_buf::{TermBuf, abs_to_line, line_to_abs, total_rows, viewport_top};
use crate::version::{ALACRITTY_TERMINAL_VERSION, FB_TERM_VERSION};
use crate::word_at::word_range;
use fb_theme::reports::{THEME_REPORTS_OFF, ThemeReports, note_theme_mode, theme_reports};

/// The size handed to `Term::new` and `Term::resize`.
pub struct Dims {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermEvent {
    /// Bytes to write back to the pty (an answer to a query in its stream).
    Reply(Vec<u8>),
    Title(String),
    ResetTitle,
    Bell,
    /// OSC 9;9 folder report. It can be a UNC path from the shell, so a consumer must reject remote
    /// (`\\server\share`) paths before it opens or runs anything there.
    Cwd(String),
    /// OSC 52 write, at most `OSC52_MAX` chars.
    ClipboardWrite(String),
    /// OSC 777 or OSC 7501 passed up raw (the agent code parses it).
    Osc {
        ident: u32,
        data: String,
    },
    Started,
    StartFailed,
    Exited(Option<u32>),
    /// One per drained batch of pty output (the handle queues it, never the emulator).
    Output,
    /// A person typed: a key, text or a paste (PT `markTouched`).
    Typed,
    /// The encoded bytes of Enter, Esc, Ctrl+C or a digit 1 to 9 that a user key sent.
    AnswerKey(String),
    /// `TermHandle::resize` ran (output we caused by a refit is not work).
    Resized,
    /// A resuming tab's terminal is shown now (the agent painted, a key, an exit, the ceiling).
    Revealed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeSnapshot {
    pub app_cursor: bool,
    pub alt_screen: bool,
    pub bracketed_paste: bool,
    pub cursor_visible: bool,
    pub mouse: MouseTracking,
    pub sgr_mouse: bool,
    pub alternate_scroll: bool,
    pub focus_reporting: bool,
}

/// Forwards alacritty's events to the emulator's own queue.
pub struct Listener(Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

pub struct Emulator {
    term: Term<Listener>,
    processor: Processor,
    scanner: Scanner,
    events: Receiver<Event>,
    fg: String,
    bg: String,
    /// What the program asked of theme reports (?2031h) and the mode it was last told.
    reports: ThemeReports,
    find_query: String,
    find_job: Option<CountJob>,
    /// A recount after output: the previous count stays on show until the new one is done, so
    /// the bar never flashes "none" or a partial number while the same query is counted again.
    find_recount: bool,
    find_hits: Vec<FindMatch>,
    find_active: Option<FindMatch>,
    links: LinkScanner,
    /// The marks of the last `link_marks` call; None before the first scan.
    link_last: Option<Vec<LinkMark>>,
}

/// What the find bar shows: the counted matches (at most `HIGHLIGHT_LIMIT`), the active match
/// and its place among the counted (None when it is not one of them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindView {
    pub matches: Vec<FindMatch>,
    pub active: Option<FindMatch>,
    pub count: usize,
    pub index: Option<usize>,
    /// True when the count has walked the whole buffer.
    pub done: bool,
}

/// alacritty answers DA1 with `ESC[?6c`; xterm.js (and the e2e parity check) say `ESC[?1;2c`.
fn normalise_reply(s: String) -> Vec<u8> {
    if s == "\x1b[?6c" {
        b"\x1b[?1;2c".to_vec()
    } else {
        s.into_bytes()
    }
}

impl Emulator {
    pub const SCROLLBACK: usize = 10_000;

    pub fn new(cols: usize, rows: usize) -> Self {
        let (tx, rx) = channel();
        let config = Config {
            scrolling_history: Self::SCROLLBACK,
            osc52: AlacrittyOsc52::Disabled,
            kitty_keyboard: false,
            ..Config::default()
        };
        let term = Term::new(config, &Dims { cols, rows }, Listener(tx));
        Self {
            term,
            processor: Processor::new(),
            scanner: Scanner::new(),
            events: rx,
            fg: "#dedacf".to_string(),
            bg: "#171717".to_string(),
            reports: THEME_REPORTS_OFF,
            find_query: String::new(),
            find_job: None,
            find_recount: false,
            find_hits: Vec::new(),
            find_active: None,
            links: LinkScanner::new(),
            link_last: None,
        }
    }

    /// What the program asked of theme reports, and the mode it was last told.
    pub fn theme_reports(&self) -> ThemeReports {
        self.reports
    }

    /// What OSC 10 and 11 queries are answered with.
    pub fn set_colours(&mut self, fg: &str, bg: &str) {
        self.fg = fg.to_string();
        self.bg = bg.to_string();
    }

    /// Scans the chunk, then feeds `vte` in slices that end at each scanner event, acting on the
    /// event between slices. Returns the events in stream order.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TermEvent> {
        let scanned = self.scanner.scan(bytes);
        let mut out = Vec::new();
        let mut at = 0;
        for ev in scanned {
            if let ScanEvent::SelectionGuard { start, end, erase } = ev {
                let (start, end) = (start.min(bytes.len()), end.min(bytes.len()));
                if start > at {
                    self.processor.advance(&mut self.term, &bytes[at..start]);
                    at = start;
                }
                let saved = self.term.selection.clone();
                let moved = if erase == Erase::Screen {
                    self.viewport_used_lines()
                } else {
                    0
                };
                if end > at {
                    self.processor.advance(&mut self.term, &bytes[at..end]);
                    at = end;
                }
                self.restore_selection(saved, moved);
                continue;
            }
            let end = match &ev {
                ScanEvent::Osc { end, .. }
                | ScanEvent::Xtversion { end }
                | ScanEvent::ThemeQuery { end }
                | ScanEvent::Decrqm { end, .. }
                | ScanEvent::PrivateMode { end, .. }
                | ScanEvent::Ris { end } => (*end).min(bytes.len()),
                ScanEvent::SelectionGuard { .. } => continue,
            };
            if end > at {
                self.processor.advance(&mut self.term, &bytes[at..end]);
                at = end;
            }
            self.drain(&mut out);
            self.act(ev, &mut out);
        }
        if at < bytes.len() {
            self.processor.advance(&mut self.term, &bytes[at..]);
        }
        self.drain(&mut out);
        out
    }

    fn act(&mut self, ev: ScanEvent, out: &mut Vec<TermEvent>) {
        match ev {
            ScanEvent::SelectionGuard { .. } => {}
            ScanEvent::ThemeQuery { .. } => {
                let mode = ground_mode(&self.bg);
                out.push(TermEvent::Reply(dsr_theme_reply(mode).into_bytes()));
                self.reports = note_theme_mode(self.reports, mode);
            }
            ScanEvent::Decrqm { mode, .. } => {
                if mode == 2031 {
                    out.push(TermEvent::Reply(
                        decrqm_reply(2031, self.reports.on).into_bytes(),
                    ));
                }
            }
            ScanEvent::PrivateMode { set, .. } => {
                self.reports = theme_reports(self.reports, set, ground_mode(&self.bg));
            }
            ScanEvent::Ris { .. } => self.reports = THEME_REPORTS_OFF,
            ScanEvent::Xtversion { .. } => out.push(TermEvent::Reply(
                xtversion_reply(FB_TERM_VERSION, ALACRITTY_TERMINAL_VERSION).into_bytes(),
            )),
            ScanEvent::Osc { payload, .. } => {
                let text = String::from_utf8_lossy(&payload).into_owned();
                let (ident_text, data) = text.split_once(';').unwrap_or((text.as_str(), ""));
                let Ok(ident) = ident_text.parse::<u32>() else {
                    return;
                };
                match ident {
                    // OSC 9;9 only; OSC 7 is never a folder report (`parse_cwd_report`).
                    9 => {
                        if let Some(p) = parse_cwd_report(ident, data).filter(|p| !has_control(p)) {
                            out.push(TermEvent::Cwd(p));
                        }
                    }
                    52 => {
                        if let Some(Osc52::Write(t)) = parse_osc52(data, OSC52_MAX) {
                            out.push(TermEvent::ClipboardWrite(t));
                        }
                    }
                    10 | 11 => {
                        let ground = Ground {
                            fg: &self.fg,
                            bg: &self.bg,
                        };
                        if let Some(rs) = colour_query_replies(ident as u8, data, &ground) {
                            if ident == 11 || rs.len() > 1 {
                                let mode = ground_mode(&self.bg);
                                self.reports = note_theme_mode(self.reports, mode);
                            }
                            out.extend(rs.into_iter().map(|r| TermEvent::Reply(r.into_bytes())));
                        }
                    }
                    777 | 7501 => out.push(TermEvent::Osc {
                        ident,
                        data: data.to_string(),
                    }),
                    _ => {}
                }
            }
        }
    }

    /// Maps what alacritty queued; everything unlisted is dropped (never answer a clipboard
    /// load, colour queries come from the scanner).
    fn drain(&mut self, out: &mut Vec<TermEvent>) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::PtyWrite(s) => {
                    let r = normalise_reply(s);
                    // alacritty does not know mode 2031 and answers "reset"; the answer is
                    // Flare's, whenever alacritty gets round to it (a synchronized update holds
                    // its reply back until the block ends).
                    if r != b"\x1b[?2031;0$y" {
                        out.push(TermEvent::Reply(r));
                    }
                }
                Event::Title(t) => out.push(TermEvent::Title(t)),
                Event::ResetTitle => out.push(TermEvent::ResetTitle),
                Event::Bell => out.push(TermEvent::Bell),
                _ => {}
            }
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        // alacritty drops the selection when the column count changes; xterm keeps it (decision
        // O23), so it is read before and set again after with its columns clamped to the width.
        let new_cols = cols != self.cols();
        let kept = if new_cols { self.sel_bounds() } else { None };
        let kept_text = kept.map(|_| self.sel_text()).unwrap_or_default();
        crate::resize::resize_conpty(&mut self.term, cols, rows);
        if new_cols {
            // The lines reflowed: the matches counted at the old width point at other cells now (audit 2026-12-06,
            // 26). They are dropped and counted again; the active one comes back with the next step.
            self.find_hits.clear();
            self.find_active = None;
            self.find_refresh();
            // Nothing old is left to keep on show while the count runs: its matches show as they are found.
            self.find_recount = false;
        }
        if let Some((s, e, block)) = kept
            && self.term.selection.is_none()
        {
            let c = self.cols();
            self.sel_apply(SelOut::Set(SelSpec {
                block,
                start: Anchor {
                    row: s.0,
                    b: s.1.min(c),
                },
                end: Anchor {
                    row: e.0,
                    b: e.1.min(c),
                },
            }));
            // The rows are the old numbers: a reflow above them can put other text there, and Ctrl+C would copy
            // it. The selection stays only while it holds what it held (or the part the width left of it).
            if !holds_part_of(&self.sel_text(), &kept_text) {
                self.term.selection = None;
            }
        }
    }

    /// Screen lines `clear_viewport` (ED 2) pushes into the history: down to the last line that
    /// holds anything, counted the way alacritty counts it (none on the alternate screen).
    fn viewport_used_lines(&self) -> usize {
        if self.term.mode().contains(TermMode::ALT_SCREEN) {
            return 0;
        }
        let grid = self.term.grid();
        for line in (0..self.rows()).rev() {
            for col in 0..self.cols() {
                let at = Point::new(Line(line as i32), Column(col));
                if !alacritty_terminal::grid::GridCell::is_empty(&grid[at]) {
                    return line + 1;
                }
            }
        }
        0
    }

    /// Puts back the selection an erase took away (decision O23). `moved` is the number of lines an
    /// ED 2 scrolled into the history: the selection rides up with the text it was on.
    fn restore_selection(&mut self, saved: Option<Selection>, moved: usize) {
        let Some(sel) = saved else { return };
        let lines = Line(self.rows() as i32);
        self.term.selection = if moved == 0 {
            Some(sel)
        } else {
            sel.rotate(&self.term, &(Line(0)..lines), moved as i32)
        };
    }

    pub fn cols(&self) -> usize {
        self.term.columns()
    }

    pub fn rows(&self) -> usize {
        self.term.screen_lines()
    }

    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// (line, column) in screen coordinates.
    pub fn cursor(&self) -> (i32, usize) {
        let p = self.term.grid().cursor.point;
        (p.line.0, p.column.0)
    }

    /// Positive moves toward older output.
    pub fn scroll_view(&mut self, delta_lines: i32) {
        self.term.scroll_display(Scroll::Delta(delta_lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn mode(&self) -> ModeSnapshot {
        let m = self.term.mode();
        let mouse = if m.contains(TermMode::MOUSE_MOTION) {
            MouseTracking::Any
        } else if m.contains(TermMode::MOUSE_DRAG) {
            MouseTracking::Drag
        } else if m.contains(TermMode::MOUSE_REPORT_CLICK) {
            MouseTracking::Vt200
        } else {
            MouseTracking::None
        };
        ModeSnapshot {
            app_cursor: m.contains(TermMode::APP_CURSOR),
            alt_screen: m.contains(TermMode::ALT_SCREEN),
            bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
            cursor_visible: m.contains(TermMode::SHOW_CURSOR),
            mouse,
            sgr_mouse: m.contains(TermMode::SGR_MOUSE),
            alternate_scroll: m.contains(TermMode::ALTERNATE_SCROLL),
            focus_reporting: m.contains(TermMode::FOCUS_IN_OUT),
        }
    }

    pub fn snapshot(&self) -> Grid {
        snapshot_grid(&self.term)
    }

    /// [`Emulator::snapshot`] into a grid the caller keeps and refills each frame, so the copy under
    /// the lock allocates nothing.
    pub fn snapshot_into(&self, out: &mut Grid) {
        snapshot_grid_into(&self.term, out);
    }

    /// The cells of one screen line as text, trailing blanks trimmed, wide spacers skipped.
    pub fn row_text(&self, line: i32) -> String {
        self.row_text_with(line, false)
    }

    /// `row_text`, with `ghosts` true blanking the cells that are not typed ink: dim (SGR 2), reverse
    /// video (a cursor block drawn over a character) and bright-black grey, which is how an agent paints
    /// a placeholder or a suggested prompt in an empty box.
    fn row_text_with(&self, line: i32, ghosts: bool) -> String {
        use alacritty_terminal::vte::ansi::{Color, NamedColor};
        let grid = self.term.grid();
        let mut s = String::new();
        for col in 0..self.term.columns() {
            let cell = &grid[Point::new(Line(line), Column(col))];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            if ghosts
                && (cell.flags.intersects(Flags::DIM | Flags::INVERSE)
                    || matches!(
                        cell.fg,
                        Color::Named(NamedColor::BrightBlack | NamedColor::DimBlack)
                            | Color::Indexed(8)
                    ))
            {
                s.push(' ');
                continue;
            }
            s.push(if cell.c == '\0' { ' ' } else { cell.c });
            if let Some(z) = cell.zerowidth() {
                s.extend(z.iter());
            }
        }
        s.trim_end().to_string()
    }

    /// PT `setScreenTail`: scan from the bottom screen line up through the history for the last
    /// line whose text is not blank; return the `rows` lines ending at it (trailing blanks
    /// trimmed, blanks above it kept), clipped at the top of the buffer. Every line blank: the
    /// single top line.
    pub fn text_tail(&self, rows: usize) -> Vec<String> {
        let top = -(self.history_size() as i32);
        let bottom = self.rows() as i32 - 1;
        let mut last = None;
        for line in (top..=bottom).rev() {
            let t = self.row_text(line);
            if !t.trim().is_empty() {
                last = Some(line);
                break;
            }
        }
        let Some(last) = last else {
            return vec![self.row_text(top)];
        };
        let start = (last - rows.max(1) as i32 + 1).max(top);
        (start..=last).map(|l| self.row_text(l)).collect()
    }

    pub fn term(&self) -> &Term<Listener> {
        &self.term
    }

    /// While a synchronized update (DEC 2026) holds bytes back: when it must be let go.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.processor.sync_timeout().sync_timeout()
    }

    /// Lets a synchronized update go when its deadline has passed.
    pub fn release_sync_if_due(&mut self, now: Instant) -> Vec<TermEvent> {
        match self.sync_deadline() {
            Some(d) if now >= d => self.release_sync(),
            _ => Vec::new(),
        }
    }

    /// Lets a synchronized update go now, whatever its deadline: the grid then holds every byte fed so far
    /// (a remote snapshot, rule 285). Nothing when no update is open.
    pub fn release_sync(&mut self) -> Vec<TermEvent> {
        let mut out = Vec::new();
        if self.sync_deadline().is_some() {
            self.processor.stop_sync(&mut self.term);
            self.drain(&mut out);
        }
        out
    }
}

/// The ordered boundaries `(row, b)` of a selection and whether it is a block.
pub type SelBounds = ((usize, usize), (usize, usize), bool);

/// The cells of one logical line, with its first row.
struct LineCells {
    first: usize,
    cells: Vec<CellInfo>,
}

/// A `SelEnv` over the current buffer. Built per call; clicks only.
pub struct TermSelEnv<'a> {
    emu: &'a Emulator,
    buf: TermBuf<'a>,
}

impl TermSelEnv<'_> {
    fn line_cells(&self, row: usize) -> LineCells {
        let cols = self.emu.cols();
        let ll = logical_line(&self.buf, cols, row);
        let mut scratch = ScratchCell::default();
        let mut cells = Vec::new();
        for y in ll.first..=ll.last {
            cells
                .extend(buffer_row_cells(self.buf.line(y), cols, &mut scratch).unwrap_or_default());
        }
        LineCells {
            first: ll.first,
            cells,
        }
    }

    /// The hyperlink on the cell at line index `i` (a spacer shares its character's).
    fn hyperlink_at(&self, lc: &LineCells, i: usize) -> Option<(String, String)> {
        let cols = self.emu.cols();
        let mut i = i;
        if lc.cells[i].width == 0 && i > 0 {
            i -= 1;
        }
        let line = abs_to_line(self.emu.history_size(), lc.first + i / cols);
        let cell = &self.emu.term.grid()[Point::new(line, Column(i % cols))];
        cell.hyperlink()
            .map(|h| (h.id().to_string(), h.uri().to_string()))
    }

    /// Cells `s..e` of the line as a span of boundaries.
    fn span_of(&self, first: usize, s: usize, e: usize) -> Span {
        let cols = self.emu.cols();
        let last = e.max(s + 1) - 1;
        Span {
            start: Anchor {
                row: first + s / cols,
                b: s % cols,
            },
            end: Anchor {
                row: first + last / cols,
                b: last + 1 - (last / cols) * cols,
            },
        }
    }
}

impl SelEnv for TermSelEnv<'_> {
    fn cols(&self) -> usize {
        self.emu.cols()
    }

    fn total_rows(&self) -> usize {
        total_rows(&self.emu.term)
    }

    fn cell_width(&self, row: usize, col: usize) -> u8 {
        let mut s = ScratchCell::default();
        match self.buf.line(row) {
            Some(l) if l.load_cell(col, &mut s) => s.width,
            _ => 1,
        }
    }

    fn word_at(&self, row: usize, col: usize, allow_whitespace_only: bool) -> Option<Span> {
        let lc = self.line_cells(row);
        let at = (row - lc.first) * self.cols() + col;
        let (s, e) = word_range(&lc.cells, at, allow_whitespace_only)?;
        Some(self.span_of(lc.first, s, e))
    }

    fn line_at(&self, row: usize) -> (usize, usize) {
        let ll = logical_line(&self.buf, self.cols(), row);
        (ll.first, ll.last)
    }

    fn link_at(&self, row: usize, col: usize) -> Option<Span> {
        let cols = self.cols();
        if let Some(vrow) = row.checked_sub(self.emu.viewport_top())
            && vrow < self.emu.view_rows()
            && let Some(mark) = self.emu.link_at_view(vrow, col)
            && let (Some(a), Some(b)) = (mark.pieces.first(), mark.pieces.last())
        {
            return Some(Span {
                start: Anchor {
                    row: a.row,
                    b: a.col,
                },
                end: Anchor {
                    row: b.row,
                    b: b.col + b.width,
                },
            });
        }
        let ll = logical_line(&self.buf, cols, row);
        let lc = self.line_cells(row);
        let at = (row - lc.first) * cols + col;
        if at >= lc.cells.len() {
            return None;
        }
        if let Some(link) = self.hyperlink_at(&lc, at)
            && is_web_link(&link.1)
        {
            let same = |i: usize| self.hyperlink_at(&lc, i).as_ref() == Some(&link);
            let mut s = at;
            while s > 0 && same(s - 1) {
                s -= 1;
            }
            let mut e = at + 1;
            while e < lc.cells.len() && same(e) {
                e += 1;
            }
            return Some(self.span_of(lc.first, s, e));
        }
        let c = char_at_cell(&ll, cols, row as i32, col as i32);
        let m = find_links(&ll.text)
            .into_iter()
            .find(|m| m.start <= c && c < m.end)?;
        let n = ll.widths.len();
        let s = (0..n).find(|&i| ll.index[i] >= m.start && ll.widths[i] > 0)?;
        let e = (0..n).find(|&i| ll.index[i] >= m.end).unwrap_or(n);
        Some(self.span_of(ll.first, s, e.max(s + 1)))
    }
}

impl Emulator {
    pub fn total_rows(&self) -> usize {
        total_rows(&self.term)
    }

    pub fn viewport_top(&self) -> usize {
        viewport_top(&self.term)
    }

    pub fn view_rows(&self) -> usize {
        self.term.screen_lines()
    }

    pub fn is_scrolled_back(&self) -> bool {
        self.display_offset() > 0
    }

    /// A `SelEnv` over the current buffer. Only tests build one; nothing in the app does yet.
    #[cfg(test)]
    pub fn sel_env(&self) -> TermSelEnv<'_> {
        TermSelEnv {
            emu: self,
            buf: TermBuf::all(&self.term),
        }
    }

    fn sel_point(&self, a: Anchor) -> (Point, Side) {
        let cols = self.cols();
        let line = abs_to_line(self.history_size(), a.row);
        let side = if a.b < cols { Side::Left } else { Side::Right };
        (
            Point::new(line, Column(a.b.min(cols.saturating_sub(1)))),
            side,
        )
    }

    /// Applies a machine output. Marks nothing dirty by itself (the handle does).
    pub fn sel_apply(&mut self, out: SelOut) {
        match out {
            SelOut::Nothing => {}
            SelOut::Clear => self.term.selection = None,
            SelOut::Set(spec) => {
                if spec.is_empty() {
                    self.term.selection = None;
                    return;
                }
                let ty = if spec.block {
                    SelectionType::Block
                } else {
                    SelectionType::Simple
                };
                let (p, side) = self.sel_point(spec.start);
                let mut sel = Selection::new(ty, p, side);
                let (p, side) = self.sel_point(spec.end);
                sel.update(p, side);
                self.term.selection = Some(sel);
            }
            SelOut::Extend(a) => {
                let Some((s, e, block)) = self.sel_bounds() else {
                    return;
                };
                let cols = self.cols();
                let lin = |p: (usize, usize)| (p.0 * (cols + 1) + p.1) as i64;
                let at = lin((a.row, a.b));
                let fixed = if at < lin(s) {
                    e
                } else if at > lin(e) || at - lin(s) >= lin(e) - at {
                    s
                } else {
                    e
                };
                self.sel_apply(SelOut::Set(SelSpec {
                    block,
                    start: Anchor {
                        row: fixed.0,
                        b: fixed.1,
                    },
                    end: a,
                }));
            }
        }
    }

    /// A non-empty Simple or Block selection stands.
    pub fn has_selection(&self) -> bool {
        self.sel_bounds().is_some()
    }

    /// The ordered boundaries of the selection and whether it is a block.
    pub fn sel_bounds(&self) -> Option<SelBounds> {
        let sel = self.term.selection.as_ref()?;
        if !matches!(sel.ty, SelectionType::Simple | SelectionType::Block) {
            return None;
        }
        let r = sel.to_range(&self.term)?;
        let hist = self.history_size();
        Some((
            (line_to_abs(hist, r.start.line), r.start.column.0),
            (line_to_abs(hist, r.end.line), r.end.column.0 + 1),
            r.is_block,
        ))
    }

    pub fn sel_text(&self) -> String {
        let Some((s, e, block)) = self.sel_bounds() else {
            return String::new();
        };
        selection_text(&TermBuf::all(&self.term), self.cols(), s, e, block)
    }

    /// The selection's pieces on viewport rows.
    pub fn sel_spans(&self) -> Vec<RowSpan> {
        let Some((s, e, block)) = self.sel_bounds() else {
            return Vec::new();
        };
        let cols = self.cols();
        let top = self.viewport_top();
        let mut out = Vec::new();
        for r in 0..self.view_rows() {
            let abs = top + r;
            if abs < s.0 || abs > e.0 {
                continue;
            }
            let (from, to) = if block {
                (s.1.min(e.1), s.1.max(e.1))
            } else {
                (
                    if abs == s.0 { s.1 } else { 0 },
                    if abs == e.0 { e.1 } else { cols },
                )
            };
            if to > from {
                out.push(RowSpan {
                    row: r,
                    col: from,
                    width: to - from,
                });
            }
        }
        out
    }

    pub fn sel_clear(&mut self) {
        self.term.selection = None;
    }

    /// Selects the cells between boundaries `start` and `end` (absolute rows, end exclusive): the agent prompt's
    /// selection (rule 1235).
    pub fn sel_cells(&mut self, start: (usize, usize), end: (usize, usize)) {
        self.sel_apply(SelOut::Set(SelSpec {
            block: false,
            start: Anchor {
                row: start.0,
                b: start.1,
            },
            end: Anchor {
                row: end.0,
                b: end.1,
            },
        }));
    }

    /// Selects one match: a Simple selection over its cells. The end is the last cell's
    /// boundary plus one, so a match ending at a row's last cell stays on that row.
    fn select_match(&mut self, m: FindMatch) {
        let Some((start, end)) = self.match_bounds(m) else {
            return;
        };
        self.sel_apply(SelOut::Set(SelSpec {
            block: false,
            start: Anchor {
                row: start.0,
                b: start.1,
            },
            end: Anchor {
                row: end.0,
                b: end.1,
            },
        }));
    }

    /// The (row, boundary) start and end `select_match` selects for a match.
    fn match_bounds(&self, m: FindMatch) -> Option<((usize, usize), (usize, usize))> {
        let cols = self.cols();
        if cols == 0 {
            return None;
        }
        let last = m.row * cols + m.col + m.size.max(1) - 1;
        Some(((m.row, m.col), (last / cols, last % cols + 1)))
    }

    /// The find bar closed: the highlights go, and so does the selection when it is the one the active
    /// match put there (a Ctrl+C with it would copy the match instead of interrupting the program, and
    /// Backspace could delete it). A selection the owner made themselves stays.
    pub fn find_close(&mut self) {
        let found = self
            .find_active
            .and_then(|m| self.match_bounds(m))
            .zip(self.sel_bounds());
        if let Some(((start, end), (s, e, block))) = found
            && !block
            && s == start
            && e == end
        {
            self.sel_clear();
        }
        self.find_clear();
    }

    /// The match a search starts from: the active one, else a zero-size match at the selection's
    /// start (xterm starts from the terminal's selection).
    fn find_anchor(&self) -> Option<FindMatch> {
        if let Some(a) = self.find_active {
            return Some(a);
        }
        let ((row, b), _, _) = self.sel_bounds()?;
        Some(FindMatch {
            row,
            col: b,
            size: 0,
        })
    }

    /// Makes `found` the active match, selects it and says how far to scroll to show it.
    /// No match clears the active one and leaves the selection as it is.
    fn find_land(&mut self, found: Option<FindMatch>) -> Option<(FindMatch, Option<i32>)> {
        let Some(m) = found else {
            self.find_active = None;
            return None;
        };
        self.find_active = Some(m);
        self.select_match(m);
        let scroll = scroll_to_show(m.row, self.viewport_top(), self.view_rows());
        Some((m, scroll))
    }

    /// A new query: forgets the counted matches and starts a new count, but keeps the active
    /// match, so the incremental search that follows starts at it. No scroll, no selection.
    pub fn find_set(&mut self, query: &str) {
        if query.is_empty() {
            self.find_clear();
            return;
        }
        self.find_query = query.to_string();
        self.find_hits.clear();
        self.find_recount = false;
        self.find_restart();
    }

    fn find_restart(&mut self) {
        let total = self.total_rows();
        self.find_job =
            Finder::new(&self.find_query, FindOpts::default()).map(|f| CountJob::new(f, total));
    }

    /// Enter (`incremental: false`) and typing (`incremental: true`): the next match after the
    /// anchor, answered at once. Returns the match and the scroll the caller applies as
    /// `scroll_view(-scroll)`.
    pub fn find_next(
        &mut self,
        query: &str,
        incremental: bool,
    ) -> Option<(FindMatch, Option<i32>)> {
        self.find_now(query, Dir::Next, !incremental)
    }

    /// Shift+Enter and the up button: the match before the anchor, answered at once.
    pub fn find_prev(&mut self, query: &str) -> Option<(FindMatch, Option<i32>)> {
        self.find_now(query, Dir::Prev, true)
    }

    /// A search run to its end in this call (no budget).
    fn find_now(
        &mut self,
        query: &str,
        dir: Dir,
        same_term: bool,
    ) -> Option<(FindMatch, Option<i32>)> {
        let f = Finder::new(query, FindOpts::default())?;
        let prev = self.find_anchor();
        let cols = self.cols();
        let total = self.total_rows();
        let found = {
            let b = TermBuf::all(&self.term);
            let mut job = StepJob::new(f, dir, prev, same_term, total);
            job.run(&b, cols)
        };
        self.find_land(found)
    }

    /// Whether the count still has slices to run.
    pub fn find_busy(&self) -> bool {
        self.find_job.as_ref().is_some_and(|j| !j.done())
    }

    /// Runs ONE slice of the count job, so one UI turn holds one slice. A search runs whole in
    /// `find_next` and `find_prev`, so nothing lands or scrolls here.
    pub fn find_step(&mut self, now: &dyn Fn() -> f64) {
        let cols = self.cols();
        if let Some(job) = self.find_job.as_mut() {
            let done = {
                let b = TermBuf::all(&self.term);
                job.step(&b, cols, now)
            };
            if done || !self.find_recount {
                self.find_hits = job.results();
            }
            if done {
                self.find_recount = false;
            }
        }
    }

    /// A fresh count after output or a resize, WITHOUT scrolling or moving the active match.
    pub fn find_refresh(&mut self) {
        if !self.find_query.is_empty() {
            self.find_recount = true;
            self.find_restart();
        }
    }

    /// Closing the bar: the highlights and the active match go; the selection stays (D17).
    pub fn find_clear(&mut self) {
        self.find_query.clear();
        self.find_job = None;
        self.find_recount = false;
        self.find_hits.clear();
        self.find_active = None;
    }

    pub fn find_view(&self) -> FindView {
        FindView {
            matches: self.find_hits.clone(),
            active: self.find_active,
            count: self.find_hits.len(),
            index: self.find_active.and_then(|a| index_of(&self.find_hits, &a)),
            done: self.find_job.as_ref().is_none_or(|j| j.done()),
        }
    }

    /// The visible pieces on viewport rows: every counted match, then the active match's.
    pub fn find_spans(&self) -> (Vec<RowSpan>, Vec<RowSpan>) {
        let cols = self.cols();
        let top = self.viewport_top();
        let rows = self.view_rows();
        let all = self
            .find_hits
            .iter()
            .flat_map(|m| visible_pieces(*m, cols, top, rows))
            .collect();
        let active = self
            .find_active
            .map(|m| visible_pieces(m, cols, top, rows))
            .unwrap_or_default();
        (all, active)
    }
}

/// What a right click lands on (Prism Terminal's `termContextAt`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermContext {
    pub selection: String,
    pub link: Option<LinkMark>,
    /// What the menu copies and opens for `link` (an OSC 8 label that shows another address: that one).
    pub link_text: Option<String>,
}

impl Emulator {
    /// The marks on the viewport (D5). Only the logical lines on screen are scanned, and a line
    /// that did not change is not scanned again.
    pub fn link_marks(&mut self, cwd: Option<&str>, ink_key: u32) -> Vec<LinkMark> {
        let cols = self.cols();
        let rows = self.view_rows();
        if cols == 0 || rows == 0 {
            self.link_last = Some(Vec::new());
            return Vec::new();
        }
        let top = self.viewport_top();
        let last = top + rows - 1;
        let hist = self.history_size();
        let term = &self.term;
        // Extended over rows broken by hand too: the scan reads such a group whole. A file link may start a few
        // rows above the view or end a few below it (`file_marks::MARK_ROWS`).
        let buf = TermBuf::window_in(
            term,
            top.saturating_sub(MARK_ROWS),
            last.saturating_add(MARK_ROWS),
            true,
        );
        let hyperlink = |row: usize, col: usize| {
            if col >= cols {
                return None;
            }
            let cell = &term.grid()[Point::new(abs_to_line(hist, row), Column(col))];
            cell.hyperlink()
                .map(|h| (h.id().to_string(), h.uri().to_string()))
        };
        let mut ctx = LinkCtx {
            cwd,
            ink_key,
            hyperlink: &hyperlink,
        };
        let marks = self.links.scan(&buf, cols, top, last, &mut ctx);
        self.link_last = Some(marks.clone());
        marks
    }

    /// Logical lines scanned so far (a test and the speed guard read it).
    pub fn lines_scanned(&self) -> usize {
        self.links.lines_scanned()
    }

    /// The marks of the last `link_marks`: what the last painted screen links to.
    pub fn last_links(&self) -> &[LinkMark] {
        self.link_last.as_deref().unwrap_or_default()
    }

    /// The mark under a viewport cell, from the last `link_marks` (None before the first scan).
    pub fn link_at_view(&self, row: usize, col: usize) -> Option<LinkMark> {
        let abs = self.viewport_top() + row;
        self.link_last
            .as_ref()?
            .iter()
            .find(|m| {
                m.pieces
                    .iter()
                    .any(|p| p.row == abs && col >= p.col && col < p.col + p.width)
            })
            .cloned()
    }

    /// The logical line of a mark and the char range the mark covers on it.
    fn mark_chars(&self, mark: &LinkMark) -> Option<(crate::cells::LogicalLine, usize, usize)> {
        let cols = self.cols();
        let (a, b): (&Piece, &Piece) = (mark.pieces.first()?, mark.pieces.last()?);
        let buf = TermBuf::window(&self.term, a.row, b.row);
        let ll = logical_line(&buf, cols, a.row);
        let s = (a.row - ll.first) * cols + a.col;
        let e = (b.row - ll.first) * cols + b.col + b.width;
        let from = *ll.index.get(s)?;
        let to = *ll.index.get(e.min(ll.index.len() - 1))?;
        Some((ll, from, to))
    }

    /// For a click: the address an OSC 8 label shows (Prism Terminal's `shownLinkOver`).
    pub fn shown_for(&self, mark: &LinkMark) -> Option<String> {
        if !matches!(mark.target, LinkTarget::Osc8 { .. }) {
            return None;
        }
        let (ll, from, to) = self.mark_chars(mark)?;
        shown_link_over(&ll.text, from, to)
    }
}

/// The inputs of one frame's decoration (Task 16d). `cwd` and `ink_key` go to the link scan; `hover` is the
/// viewport cell under the pointer.
pub struct DecorReq<'a> {
    pub cwd: Option<&'a str>,
    pub ink_key: u32,
    pub hover: Option<(usize, usize)>,
    pub find_open: bool,
    pub ink: Option<DecorInk>,
}

impl Emulator {
    /// Everything one frame paints over the grid, on viewport rows. The link marks come from
    /// `link_marks`, so a frame scans only the logical lines that changed.
    pub fn decor(&mut self, req: &mut DecorReq) -> Decor {
        let marks = self.link_marks(req.cwd, req.ink_key);
        let top = self.viewport_top();
        let rows = self.view_rows();
        let cols = self.cols();
        let on_view = |pieces: &[Piece]| -> Vec<RowSpan> {
            pieces
                .iter()
                .filter_map(|p| {
                    let r = p.row.checked_sub(top)?;
                    (r < rows && p.col < cols).then_some(RowSpan {
                        row: r,
                        col: p.col,
                        width: p.width.min(cols.saturating_sub(p.col)),
                    })
                })
                .collect()
        };
        let links: Vec<RowSpan> = marks.iter().flat_map(|m| on_view(&m.pieces)).collect();
        let hover = match req.hover {
            Some((row, col)) => self
                .link_at_view(row, col)
                .map(|m| on_view(&m.pieces))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let (find, find_active) = if req.find_open {
            self.find_spans()
        } else {
            (Vec::new(), Vec::new())
        };
        Decor {
            selection: self.sel_spans(),
            find,
            find_active,
            links,
            hover,
            ink: req.ink,
        }
    }
}

/// Each line of `now` is the start of the same line of `before` (and blank only where that was blank).
fn holds_part_of(now: &str, before: &str) -> bool {
    now.split("\r\n").count() == before.split("\r\n").count()
        && now
            .split("\r\n")
            .zip(before.split("\r\n"))
            .all(|(n, b)| b.starts_with(n) && (!n.is_empty() || b.is_empty()))
}

/// A match's pieces that fall on the viewport `top..top + rows`, as viewport rows.
fn visible_pieces(m: FindMatch, cols: usize, top: usize, rows: usize) -> Vec<RowSpan> {
    m.pieces(cols)
        .into_iter()
        .filter_map(|(row, col, width)| {
            let r = row.checked_sub(top)?;
            (r < rows).then_some(RowSpan { row: r, col, width })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path_grammar::native_text;
    use fb_render::grid::CellFlags;
    use std::time::Duration;

    fn replies(evs: &[TermEvent]) -> Vec<Vec<u8>> {
        evs.iter()
            .filter_map(|e| match e {
                TermEvent::Reply(b) => Some(b.clone()),
                _ => None,
            })
            .collect()
    }

    fn xt() -> Vec<u8> {
        format!("\x1bP>|FlareBrowser {FB_TERM_VERSION} (alacritty_terminal 0.26.0)\x1b\\")
            .into_bytes()
    }

    /// A busy 480 x 135 screen: coloured, bold and wide cells on every row.
    fn busy_emulator() -> Emulator {
        let mut e = Emulator::new(480, 135);
        let mut s = String::new();
        for i in 0..400 {
            s.push_str(&format!(
                "\x1b[3{}m\x1b[1m{i:05} the quick brown fox \x1b[0m\x1b[44m jumps \x1b[0m over \u{4e2d}\u{6587} {}\r\n",
                i % 8,
                "0123456789".repeat(40)
            ));
        }
        e.feed(s.as_bytes());
        e
    }

    #[test]
    fn snapshot_into_equals_snapshot_and_survives_a_resize() {
        let mut e = busy_emulator();
        let mut buf = Grid::new(3, 3);
        e.snapshot_into(&mut buf);
        assert_eq!(buf, e.snapshot());
        // Refilled from a buffer that held something else, and after the screen changed size.
        e.feed(b"\x1b[2J\x1b[Hnew");
        e.snapshot_into(&mut buf);
        assert_eq!(buf, e.snapshot());
        e.resize(100, 30);
        e.snapshot_into(&mut buf);
        assert_eq!((buf.cols(), buf.rows()), (100, 30));
        assert_eq!(buf, e.snapshot());
    }

    #[test]
    fn snapshot_holds_the_lock_under_1_ms() {
        // The UI copies the visible rows under the emulator's lock while the parser waits for it, so the
        // hold must be short: 480 x 135 is a maximised window on a 4K screen at 100%. The copy refills
        // a reused buffer, so it allocates nothing. Bounded is the best of 300 holds, the copy's own cost: on a
        // shared macOS CI runner the 90th percentile was 41 ms where the dev Mac's is 7 ms (2026-11-10), as other
        // tests take the cores between holds, and a slower copy is slower in every hold, the best one too.
        let emu = alacritty_terminal::sync::FairMutex::new(busy_emulator());
        let mut buf = Grid::new(1, 1);
        emu.lock().snapshot_into(&mut buf);
        let mut holds = Vec::new();
        for _ in 0..300 {
            let t = std::time::Instant::now();
            emu.lock().snapshot_into(&mut buf);
            holds.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        holds.sort_by(|a, b| a.total_cmp(b));
        let (best, p90) = (holds[0], holds[holds.len() * 9 / 10]);
        let mut fresh = Vec::new();
        for _ in 0..300 {
            let t = std::time::Instant::now();
            drop(emu.lock().snapshot());
            fresh.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        fresh.sort_by(|a, b| a.total_cmp(b));
        println!(
            "480 x 135 hold: reused buffer best {best:.3} ms, p90 {p90:.3} ms; fresh grid p90 {:.3} ms",
            fresh[fresh.len() * 9 / 10]
        );
        let limit = if cfg!(debug_assertions) { 40.0 } else { 1.0 };
        assert!(
            best < limit,
            "the best of 300 holds was {best:.3} ms (limit {limit} ms)"
        );
    }

    #[test]
    fn scrollback_matches_the_reference_terminals_line_count() {
        // Prism Terminal's xterm is built with `scrollback: 10000` (core/renderer/components/
        // TerminalPanel.tsx, v0.55.6). Parity of lines stays; the memory diet leaves it alone because
        // alacritty's cell cannot be made smaller (size_of::<Cell>() is what it is).
        assert_eq!(Emulator::SCROLLBACK, 10_000);
    }
    #[test]
    fn scrollback_is_ten_thousand_lines() {
        let mut e = Emulator::new(80, 24);
        for chunk in 0..11 {
            let mut s = String::new();
            for i in chunk * 1000..(chunk + 1) * 1000 {
                s.push_str(&format!("l{i}\r\n"));
            }
            e.feed(s.as_bytes());
        }
        assert_eq!(e.history_size(), 10_000);
    }

    #[test]
    fn da1_is_answered_the_xterm_way() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(replies(&e.feed(b"\x1b[c")), vec![b"\x1b[?1;2c".to_vec()]);
    }

    #[test]
    fn cpr_is_answered_with_the_cursor() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            replies(&e.feed(b"\x1b[3;5H\x1b[6n")),
            vec![b"\x1b[3;5R".to_vec()]
        );
    }

    #[test]
    fn device_status_ok_is_answered() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(replies(&e.feed(b"\x1b[5n")), vec![b"\x1b[0n".to_vec()]);
    }

    #[test]
    fn xtversion_is_answered_in_stream_order() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            replies(&e.feed(b"\x1b[>q\x1b[c")),
            vec![xt(), b"\x1b[?1;2c".to_vec()]
        );
        assert_eq!(
            replies(&e.feed(b"\x1b[c\x1b[>q")),
            vec![b"\x1b[?1;2c".to_vec(), xt()]
        );
    }

    #[test]
    fn xtversion_split_across_two_feeds_is_answered_once() {
        let mut e = Emulator::new(80, 24);
        let mut all = replies(&e.feed(b"\x1b["));
        all.extend(replies(&e.feed(b">q")));
        assert_eq!(all, vec![xt()]);
    }

    #[test]
    fn osc_11_and_10_queries_answer_the_ground() {
        let mut e = Emulator::new(80, 24);
        e.set_colours("#3d2a1f", "#e6d8c0");
        assert_eq!(
            replies(&e.feed(b"\x1b]11;?\x1b\\")),
            vec![b"\x1b]11;rgb:e6e6/d8d8/c0c0\x1b\\".to_vec()]
        );
        assert_eq!(
            replies(&e.feed(b"\x1b]10;?;?\x07")),
            vec![
                b"\x1b]10;rgb:3d3d/2a2a/1f1f\x1b\\".to_vec(),
                b"\x1b]11;rgb:e6e6/d8d8/c0c0\x1b\\".to_vec()
            ]
        );
        assert!(replies(&e.feed(b"\x1b]11;rgb:00/00/00\x07")).is_empty());
    }

    #[test]
    fn osc_52_write_becomes_an_event_and_a_read_is_never_answered() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            e.feed(b"\x1b]52;c;aGVsbG8=\x07"),
            vec![TermEvent::ClipboardWrite("hello".into())]
        );
        assert!(e.feed(b"\x1b]52;c;?\x07").is_empty());
        assert!(e.feed(b"\x1b]52;p;aGVsbG8=\x07").is_empty());
    }

    #[test]
    fn osc_9_9_is_the_folder_report() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            e.feed(b"\x1b]9;9;C:\\Users\\me\x1b\\"),
            vec![TermEvent::Cwd("C:\\Users\\me".into())]
        );
        assert!(e.feed(b"\x1b]9;4;100;50\x07").is_empty());
    }

    #[test]
    fn osc_7_is_never_a_folder_report() {
        let mut e = Emulator::new(80, 24);
        for bad in [
            &b"\x1b]7;file:///Users/me/a%20b\x1b\\"[..],
            b"\x1b]7;file://localhost/tmp\x07",
            b"\x1b]7;file://far-away/home/me\x07",
        ] {
            let evs = e.feed(bad);
            assert!(
                !evs.iter().any(|ev| matches!(ev, TermEvent::Cwd(_))),
                "{evs:?}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn osc_7_is_no_folder_report_on_windows() {
        let mut e = Emulator::new(80, 24);
        assert!(e.feed(b"\x1b]7;file:///C:/Users/me\x07").is_empty());
    }

    #[test]
    fn osc_9_9_with_a_control_character_never_emits_a_folder() {
        let mut e = Emulator::new(80, 24);
        let evs = e.feed("\x1b]9;9;C:\\x\u{85}calc\x07".as_bytes());
        assert!(
            !evs.iter().any(|ev| matches!(ev, TermEvent::Cwd(_))),
            "{evs:?}"
        );
        let evs = e.feed(b"\x1b]9;9;C:\\x\rcalc\x07");
        assert!(
            !evs.iter().any(|ev| matches!(ev, TermEvent::Cwd(_))),
            "{evs:?}"
        );
    }

    #[test]
    fn osc_777_is_passed_up_raw() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            e.feed(b"\x1b]777;flare-agent;state=working\x07"),
            vec![TermEvent::Osc {
                ident: 777,
                data: "flare-agent;state=working".into()
            }]
        );
    }

    #[test]
    fn osc_7501_is_passed_up_raw_with_either_terminator_and_across_chunks() {
        let mut e = Emulator::new(80, 24);
        let report = |data: &str| TermEvent::Osc {
            ident: 7501,
            data: data.into(),
        };
        assert_eq!(
            e.feed(b"\x1b]7501;state=working:app=agy\x1b\\"),
            vec![report("state=working:app=agy")]
        );
        assert_eq!(
            e.feed(b"\x1b]7501;state=idle\x07"),
            vec![report("state=idle")]
        );
        assert!(e.feed(b"ab\x1b]7501;state=bl").is_empty());
        assert_eq!(
            e.feed(b"ocked:kind=question\x1b\\cd"),
            vec![report("state=blocked:kind=question")]
        );
        // The feature query is passed up too (the agent code reads it as no report); nothing is answered.
        let evs = e.feed(b"\x1b]7501;?\x1b\\");
        assert!(replies(&evs).is_empty());
    }

    #[test]
    fn a_7501_inside_another_osc_is_that_osc_text() {
        let mut e = Emulator::new(80, 24);
        let evs = e.feed(b"\x1b]0;x ]7501;state=working y\x07");
        assert_eq!(
            evs,
            vec![TermEvent::Title("x ]7501;state=working y".into())]
        );
    }

    #[test]
    fn title_and_bell() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            e.feed(b"\x1b]0;hello\x07"),
            vec![TermEvent::Title("hello".into())]
        );
        assert_eq!(e.feed(b"\x07"), vec![TermEvent::Bell]);
    }

    #[test]
    fn unasked_things_are_not_answered() {
        let mut e = Emulator::new(80, 24);
        let evs = e.feed(b"\x1b[?1004h\x1b[?9001h");
        assert!(replies(&evs).is_empty());
    }

    const DARK_DSR: &[u8] = b"\x1b[?997;1n";
    const LIGHT_DSR: &[u8] = b"\x1b[?997;2n";

    #[test]
    fn csi_996n_answers_the_ground_mode() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(replies(&e.feed(b"\x1b[?996n")), vec![DARK_DSR.to_vec()]);
        e.set_colours("#3d2a1f", "#e6d8c0");
        assert_eq!(replies(&e.feed(b"\x1b[?996n")), vec![LIGHT_DSR.to_vec()]);
        assert_eq!(e.theme_reports().last, Some(fb_theme::marks::Mode::Light));
        assert!(!e.theme_reports().on);
    }

    #[test]
    fn decrqm_2031_answers_set_after_2031h_and_reset_after_2031l() {
        let mut e = Emulator::new(80, 24);
        assert_eq!(
            replies(&e.feed(b"\x1b[?2031$p")),
            vec![b"\x1b[?2031;2$y".to_vec()]
        );
        e.feed(b"\x1b[?2031h");
        assert!(e.theme_reports().on);
        assert_eq!(
            replies(&e.feed(b"\x1b[?2031$p")),
            vec![b"\x1b[?2031;1$y".to_vec()]
        );
        e.feed(b"\x1b[?2031l");
        assert_eq!(
            replies(&e.feed(b"\x1b[?2031$p")),
            vec![b"\x1b[?2031;2$y".to_vec()]
        );
    }

    #[test]
    fn another_decrqm_is_left_to_alacritty() {
        let mut e = Emulator::new(80, 24);
        let r = replies(&e.feed(b"\x1b[?2004$p"));
        assert_eq!(r, vec![b"\x1b[?2004;2$y".to_vec()]);
    }

    #[test]
    fn replies_keep_stream_order_with_da1_last() {
        let mut e = Emulator::new(80, 24);
        let got = replies(&e.feed(
            b"\x1b]11;?\x07\x1b]10;?\x07\x1b[?996n\x1b[?2031h\x1b[?2031$p\x1b[>q\x1b[>q\x1b[c",
        ));
        assert_eq!(got.len(), 7, "{got:?}");
        assert!(got[0].starts_with(b"\x1b]11;"));
        assert!(got[1].starts_with(b"\x1b]10;"));
        assert_eq!(got[2], DARK_DSR);
        assert_eq!(got[3], b"\x1b[?2031;1$y");
        assert_eq!(got[4], xt());
        assert_eq!(got[5], xt());
        assert_eq!(got[6], b"\x1b[?1;2c");
    }

    #[test]
    fn ris_turns_theme_reports_off() {
        let mut e = Emulator::new(80, 24);
        e.feed(b"\x1b[?2031h");
        assert!(e.theme_reports().on);
        e.feed(b"\x1bc");
        assert_eq!(e.theme_reports(), THEME_REPORTS_OFF);
    }

    #[test]
    fn osc11_notes_the_mode() {
        let mut e = Emulator::new(80, 24);
        e.set_colours("#3d2a1f", "#e6d8c0");
        e.feed(b"\x1b]11;?\x07");
        assert_eq!(e.theme_reports().last, Some(fb_theme::marks::Mode::Light));
    }

    #[test]
    fn modes_follow_the_stream() {
        let mut e = Emulator::new(80, 24);
        e.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1000h\x1b[?1006h");
        let m = e.mode();
        assert!(m.app_cursor && m.bracketed_paste && m.sgr_mouse);
        assert_eq!(m.mouse, MouseTracking::Vt200);
        e.feed(b"\x1b[?1002h");
        assert_eq!(e.mode().mouse, MouseTracking::Drag);
        e.feed(b"\x1b[?1003h");
        assert_eq!(e.mode().mouse, MouseTracking::Any);
        e.feed(b"\x1b[?1049h");
        assert!(e.mode().alt_screen);
        e.feed(b"\x1b[?25l");
        assert!(!e.mode().cursor_visible);
        e.feed(b"\x1b[?1004h");
        assert!(e.mode().focus_reporting);
    }

    #[test]
    fn wide_and_combining_survive_into_the_snapshot() {
        let mut e = Emulator::new(80, 24);
        e.feed("\u{4e2d}e\u{301}".as_bytes());
        let g = e.snapshot();
        assert_eq!(g.cell(0, 0).cluster(), "\u{4e2d}");
        assert!(g.cell(0, 0).flags.contains(CellFlags::WIDE));
        assert!(g.cell(1, 0).flags.contains(CellFlags::WIDE_SPACER));
        assert_eq!(g.cell(2, 0).cluster(), "e\u{301}");
    }

    #[test]
    fn row_text_trims_and_skips_spacers() {
        let mut e = Emulator::new(80, 24);
        e.feed("a\u{4e2d}b".as_bytes());
        assert_eq!(e.row_text(0), "a\u{4e2d}b");
    }

    #[test]
    fn scroll_view_moves_and_a_key_snaps_back() {
        let mut e = Emulator::new(5, 3);
        for i in 0..10 {
            e.feed(format!("{i}\r\n").as_bytes());
        }
        e.scroll_view(2);
        assert_eq!(e.display_offset(), 2);
        e.scroll_to_bottom();
        assert_eq!(e.display_offset(), 0);
    }

    fn lines(e: &mut Emulator, n: usize) {
        let all: Vec<String> = (1..=n).map(|i| format!("line{i}")).collect();
        e.feed(all.join("\r\n").as_bytes());
    }

    #[test]
    fn an_empty_title_is_reported_as_an_empty_title() {
        // Recorded behaviour of alacritty-terminal: an empty OSC 0/2 reaches us as the event
        // checked below; either way the app sees Title("").
        let mut e = Emulator::new(80, 24);
        e.feed(b"\x1b]0;x\x07");
        assert_eq!(
            e.feed(b"\x1b]0;\x07"),
            vec![TermEvent::Title(String::new())]
        );
        assert_eq!(
            e.feed(b"\x1b]2;\x07"),
            vec![TermEvent::Title(String::new())]
        );
    }

    #[test]
    fn a_real_reset_title_is_still_a_reset() {
        let mut e = Emulator::new(80, 24);
        e.feed(b"\x1b[22t");
        e.feed(b"\x1b]0;other\x07");
        assert_eq!(e.feed(b"\x1b[23t"), vec![TermEvent::ResetTitle]);
    }

    #[test]
    fn the_tail_ends_at_the_last_text_not_the_bottom_of_the_screen() {
        let mut e = Emulator::new(20, 10);
        e.feed(b"a\r\nb\r\nc");
        assert_eq!(e.text_tail(16), vec!["a", "b", "c"]);
        let mut e = Emulator::new(20, 10);
        lines(&mut e, 30);
        assert_eq!(e.history_size(), 20);
        assert_eq!(e.text_tail(4), vec!["line27", "line28", "line29", "line30"]);
        let t = e.text_tail(16);
        assert_eq!((t[0].as_str(), t[15].as_str()), ("line15", "line30"));
        assert_eq!(t.len(), 16);
    }

    #[test]
    fn an_all_blank_buffer_gives_the_single_top_line() {
        let e = Emulator::new(20, 10);
        assert_eq!(e.text_tail(16), vec![String::new()]);
    }

    #[test]
    fn blanks_above_the_last_line_are_kept() {
        let mut e = Emulator::new(20, 10);
        e.feed(b"first\x1b[6;1Hlast");
        assert_eq!(e.text_tail(16), vec!["first", "", "", "", "", "last"]);
    }

    #[test]
    fn wide_characters_and_trailing_blanks_are_trimmed() {
        let mut e = Emulator::new(20, 10);
        e.feed("日本 ".as_bytes());
        assert_eq!(e.text_tail(4), vec!["日本"]);
    }

    #[test]
    fn a_garbled_stream_does_not_panic() {
        let mut e = Emulator::new(80, 24);
        let mut x: u32 = 1;
        let bytes: Vec<u8> = (0..65_536)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        e.feed(&bytes);
        assert_eq!(e.rows(), 24);
    }

    #[test]
    fn a_closed_synchronized_update_shows_at_once() {
        let mut e = Emulator::new(80, 24);
        e.feed(b"\x1b[?2026hA\x1b[?2026l");
        assert_eq!(e.row_text(0), "A");
        assert_eq!(e.sync_deadline(), None);
    }

    #[test]
    fn an_open_synchronized_update_is_let_go_at_its_deadline() {
        let mut e = Emulator::new(80, 24);
        e.feed(b"\x1b[?2026hB");
        assert_eq!(e.row_text(0), "");
        let d = e.sync_deadline().expect("deadline");
        assert!(
            e.release_sync_if_due(d - Duration::from_millis(1))
                .is_empty()
        );
        assert_eq!(e.row_text(0), "");
        e.release_sync_if_due(d);
        assert_eq!(e.row_text(0), "B");
        assert_eq!(e.sync_deadline(), None);
    }

    #[test]
    fn a_query_held_in_a_synchronized_update_is_answered_when_let_go() {
        let mut e = Emulator::new(80, 24);
        assert!(replies(&e.feed(b"\x1b[?2026h\x1b[5n")).is_empty());
        let d = e.sync_deadline().expect("deadline");
        assert_eq!(
            e.release_sync_if_due(d),
            vec![TermEvent::Reply(b"\x1b[0n".to_vec())]
        );
    }

    #[test]
    fn decrqm_2031_inside_a_synchronized_update_gets_one_answer() {
        let mut e = Emulator::new(80, 24);
        let first = replies(&e.feed(b"\x1b[?2026h\x1b[?2031$p"));
        assert_eq!(first, vec![b"\x1b[?2031;2$y".to_vec()]);
        let d = e.sync_deadline().expect("deadline");
        assert!(replies(&e.release_sync_if_due(d)).is_empty());
    }

    fn sel(block: bool, r0: usize, b0: usize, r1: usize, b1: usize) -> SelOut {
        SelOut::Set(SelSpec {
            block,
            start: Anchor { row: r0, b: b0 },
            end: Anchor { row: r1, b: b1 },
        })
    }

    #[test]
    fn a_set_selection_reads_back_as_text() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        assert_eq!(e.sel_text(), "hello");
        assert!(e.has_selection());
    }

    #[test]
    fn an_empty_spec_clears() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.sel_apply(sel(false, 0, 2, 0, 2));
        assert!(!e.has_selection());
    }

    #[test]
    fn clear_removes_it() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.sel_apply(SelOut::Clear);
        assert!(!e.has_selection());
        assert_eq!(e.sel_text(), "");
    }

    #[test]
    fn a_selection_survives_new_output_below() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        for _ in 0..5 {
            e.feed(b"\r\nnext");
        }
        assert_eq!(e.sel_text(), "hello");
    }

    #[test]
    fn a_selection_in_the_scrollback_survives_a_screen_clear_below() {
        let mut e = Emulator::new(10, 3);
        for i in 0..10 {
            e.feed(format!("line{i}\r\n").as_bytes());
        }
        e.sel_apply(sel(false, 1, 0, 1, 5));
        assert_eq!(e.sel_text(), "line1");
        // ED 0 clears only over screen lines; alacritty clears the whole selection on ED 2.
        e.feed(b"\x1b[J");
        assert_eq!(e.sel_text(), "line1");
    }

    #[test]
    fn an_erase_over_the_selection_keeps_it_and_copies_the_new_text() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.feed(b"\x1b[2K");
        assert!(e.has_selection());
        assert_eq!(e.sel_text(), "");
        e.feed(b"\rHELLO");
        assert_eq!(e.sel_text(), "HELLO");
    }

    #[test]
    fn el_inside_a_selection_keeps_it() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 11));
        e.feed(b"\x1b[1;6H\x1b[K");
        assert!(e.has_selection());
        assert_eq!(e.sel_text(), "hello");
    }

    /// Claude-style: cursor home and rewrite the whole screen, many times.
    #[test]
    fn a_selection_survives_a_cursor_home_redraw_of_the_whole_screen() {
        let mut e = Emulator::new(20, 24);
        for i in 0..20 {
            e.feed(format!("row {i:02}\r\n").as_bytes());
        }
        e.sel_apply(sel(false, 3, 0, 5, 6));
        for pass in 0..3 {
            e.feed(b"\x1b[H");
            for i in 0..20 {
                e.feed(format!("\x1b[2Kline {pass}{i:02}\r\n").as_bytes());
            }
            e.feed(b"\x1b[J");
            assert!(e.has_selection(), "pass {pass}");
        }
        assert_eq!(e.sel_text(), "line 203\r\nline 204\r\nline 2");
    }

    #[test]
    fn a_selection_follows_the_text_when_history_trims() {
        let mut e = Emulator::new(10, 3);
        for i in 0..6 {
            e.feed(format!("line{i}\r\n").as_bytes());
        }
        e.sel_apply(sel(false, 2, 0, 2, 5));
        assert_eq!(e.sel_text(), "line2");
        for i in 6..30 {
            e.feed(format!("line{i}\r\n").as_bytes());
        }
        assert_eq!(e.sel_text(), "line2");
    }

    #[test]
    fn ed2_keeps_the_selection_on_the_text_it_moved_into_history() {
        let mut e = Emulator::new(10, 4);
        e.feed(b"aaa\r\nbbb\r\nccc");
        e.sel_apply(sel(false, 1, 0, 1, 3));
        assert_eq!(e.sel_text(), "bbb");
        e.feed(b"\x1b[2J");
        assert!(e.has_selection());
        assert_eq!(e.sel_text(), "bbb");
        e.feed(b"\x1b[Hnew");
        assert_eq!(e.sel_text(), "bbb");
    }

    #[test]
    fn ed2_on_a_selection_over_the_screen_keeps_it_in_history() {
        let mut e = Emulator::new(10, 4);
        for i in 0..8 {
            e.feed(format!("l{i}\r\n").as_bytes());
        }
        e.sel_apply(sel(false, 5, 0, 6, 2));
        let before = e.sel_text();
        assert_eq!(before, "l5\r\nl6");
        e.feed(b"\x1b[2J");
        assert_eq!(e.sel_text(), before);
    }

    #[test]
    fn ed3_clears_a_selection_in_the_cleared_history() {
        let mut e = Emulator::new(10, 3);
        for i in 0..10 {
            e.feed(format!("line{i}\r\n").as_bytes());
        }
        e.sel_apply(sel(false, 1, 0, 1, 5));
        e.feed(b"\x1b[3J");
        assert!(!e.has_selection());
    }

    #[test]
    fn the_alt_screen_clears_the_selection() {
        let mut e = Emulator::new(10, 3);
        e.feed(b"hello");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.feed(b"\x1b[?1049h");
        assert!(!e.has_selection());
    }

    #[test]
    fn ris_clears_the_selection() {
        let mut e = Emulator::new(10, 3);
        e.feed(b"hello");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.feed(b"\x1bc");
        assert!(!e.has_selection());
    }

    #[test]
    fn a_column_resize_clamps_the_selection() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world foo");
        e.sel_apply(sel(false, 0, 6, 0, 15));
        e.resize(10, 3);
        assert!(e.has_selection());
        let (s, end, _) = e.sel_bounds().expect("selection");
        assert_eq!(s.1, 6);
        assert_eq!(end.1, 10);
        e.resize(20, 3);
        assert!(e.has_selection());
    }

    #[test]
    fn a_column_resize_drops_a_selection_that_became_empty() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world foo");
        e.sel_apply(sel(false, 0, 12, 0, 15));
        e.resize(10, 3);
        assert!(!e.has_selection());
    }

    /// A reflow above the selection puts other text on its rows: it goes, and Ctrl+C cannot copy the wrong line.
    #[test]
    fn a_column_resize_drops_a_selection_the_reflow_moved_off() {
        let mut e = Emulator::new(20, 6);
        e.feed(b"hello world foo bar baz\r\nsecond");
        e.sel_apply(sel(false, 2, 0, 2, 6));
        assert_eq!(e.sel_text(), "second");
        e.resize(10, 6);
        assert!(!e.has_selection(), "{:?}", e.sel_text());
    }

    #[test]
    fn a_row_resize_keeps_the_selection() {
        let mut e = Emulator::new(20, 6);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.resize(20, 4);
        assert_eq!(e.sel_text(), "hello");
        e.resize(20, 8);
        assert_eq!(e.sel_text(), "hello");
    }

    #[test]
    fn a_block_selection_survives_a_redraw() {
        let mut e = Emulator::new(20, 4);
        e.feed(b"abcdef\r\nghijkl");
        e.sel_apply(sel(true, 0, 2, 1, 4));
        e.feed(b"\x1b[H\x1b[2Kabcdef\r\n\x1b[2Kghijkl\x1b[J");
        assert!(e.has_selection());
        assert_eq!(e.sel_text(), "cd\r\nij");
    }

    #[test]
    fn find_still_selects_a_match() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.find_next("world", false);
        assert!(e.has_selection());
        assert_eq!(e.sel_text(), "world");
    }

    /// Audit 2026-12-06, 26: narrowing the grid with a match far right drops the old positions and counts again at
    /// the new width; drawing the pieces never overflows.
    #[test]
    fn a_narrower_grid_counts_the_matches_again() {
        let mut e = Emulator::new(60, 3);
        e.feed(format!("{}needle", " ".repeat(50)).as_bytes());
        e.find_set("needle");
        let found = e.find_next("needle", true);
        assert_eq!(found.map(|(m, _)| m.col), Some(50));
        let clock = find_clock();
        while e.find_busy() {
            e.find_step(&clock);
        }
        assert_eq!(e.find_view().count, 1);
        e.resize(20, 3);
        let v = e.find_view();
        assert_eq!((v.active, v.count), (None, 0), "the old cells are gone");
        // Drawing now is safe, and the count at the new width finds the match where the reflow put it.
        let _ = e.find_spans();
        while e.find_busy() {
            e.find_step(&clock);
        }
        let v = e.find_view();
        assert_eq!(v.count, 1);
        assert!(v.matches.iter().all(|m| m.col < 20), "{:?}", v.matches);
        let _ = e.find_spans();
    }

    #[test]
    fn an_insert_line_above_moves_the_selection_down() {
        let mut e = Emulator::new(10, 5);
        e.feed(b"one\r\ntwo\r\nthree");
        e.sel_apply(sel(false, 1, 0, 1, 3));
        assert_eq!(e.sel_text(), "two");
        e.feed(b"\x1b[1;1H\x1b[L");
        assert_eq!(e.sel_text(), "two");
        let (s, _, _) = e.sel_bounds().expect("selection");
        assert_eq!(s.0, 2);
    }

    #[test]
    fn a_guard_split_across_two_feeds_still_keeps_the_selection() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"hello world");
        e.sel_apply(sel(false, 0, 0, 0, 5));
        e.feed(b"\x1b[2");
        e.feed(b"Kx");
        assert!(e.has_selection());
    }

    /// 200 selections over a static screen (history and screen, simple and block): the text
    /// `sel_text` returns is the text captured into the fixture before the redraw change.
    #[test]
    fn copy_text_is_unchanged_for_an_unchanged_screen() {
        let mut e = Emulator::new(24, 8);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        for i in 0..40 {
            let n = next(24);
            let body: String = (0..n)
                .map(|k| (b'a' + ((i + k) % 26) as u8) as char)
                .collect();
            e.feed(format!("{i:02} {body}\r\n").as_bytes());
        }
        let total = e.history_size() + e.rows();
        let mut got = String::new();
        for k in 0..200 {
            let (r0, r1) = (next(total), next(total));
            let (b0, b1) = (next(25), next(25));
            e.sel_apply(sel(k % 3 == 0, r0, b0, r1, b1));
            got.push_str(&format!("{:?}\n", e.sel_text()));
        }
        if std::env::var_os("FB_WRITE_SEL_FIXTURE").is_some() {
            std::fs::write(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/sel_text_200.txt"
                ),
                &got,
            )
            .expect("write fixture");
        }
        let want = include_str!("../tests/fixtures/sel_text_200.txt");
        assert_eq!(got.replace("\r\n", "\n"), want.replace("\r\n", "\n"));
    }

    #[test]
    fn a_block_selection_is_rectangular() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"abcdef\r\nghijkl");
        e.sel_apply(sel(true, 0, 2, 1, 4));
        assert_eq!(e.sel_text(), "cd\r\nij");
    }

    #[test]
    fn extend_keeps_the_far_end() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"0123456789abcdef");
        e.sel_apply(sel(false, 0, 2, 0, 5));
        e.sel_apply(SelOut::Extend(Anchor { row: 0, b: 9 }));
        assert_eq!(e.sel_text(), "2345678");
        e.sel_apply(sel(false, 0, 2, 0, 5));
        e.sel_apply(SelOut::Extend(Anchor { row: 0, b: 0 }));
        assert_eq!(e.sel_text(), "01234");
    }

    #[test]
    fn a_wide_character_selects_whole() {
        let mut e = Emulator::new(20, 3);
        e.feed("日本x".as_bytes());
        e.sel_apply(sel(false, 0, 1, 0, 3));
        assert_eq!(e.sel_text(), "日本");
    }

    #[test]
    fn the_end_boundary_cols_selects_to_the_row_end() {
        let mut e = Emulator::new(10, 3);
        e.feed(b"abcdefg");
        e.sel_apply(sel(false, 0, 3, 0, 10));
        assert_eq!(e.sel_text(), "defg");
    }

    #[test]
    fn sel_spans_follow_the_viewport() {
        let mut e = Emulator::new(10, 3);
        for i in 0..9 {
            e.feed(format!("l{i}\r\n").as_bytes());
        }
        e.feed(b"l9");
        e.scroll_view(2);
        let top = e.viewport_top();
        e.sel_apply(sel(false, top + 1, 0, top + 1, 2));
        assert_eq!(
            e.sel_spans(),
            vec![RowSpan {
                row: 1,
                col: 0,
                width: 2
            }]
        );
        e.sel_apply(sel(false, top - 2, 0, top - 2, 2));
        assert!(e.sel_spans().is_empty());
    }

    /// A clock that moves one unit per read, so a slice holds a handful of rows.
    fn find_clock() -> impl Fn() -> f64 {
        let t = std::cell::Cell::new(0.0f64);
        move || {
            t.set(t.get() + 1.0);
            t.get()
        }
    }

    /// Runs the count to its end, as the frame pump does.
    fn count_all(e: &mut Emulator) {
        let now = find_clock();
        for _ in 0..100_000 {
            if e.find_view().done {
                return;
            }
            e.find_step(&now);
        }
        panic!("the count never finished");
    }

    #[test]
    fn typing_selects_the_first_match_and_keeps_it_while_it_still_matches() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo bar foo");
        for q in ["f", "fo", "foo"] {
            e.find_set(q);
            let (m, _) = e.find_next(q, true).unwrap();
            assert_eq!((m.row, m.col), (0, 0));
        }
    }

    #[test]
    fn enter_after_typing_moves_to_the_second() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo bar foo");
        e.find_set("foo");
        e.find_next("foo", true);
        let (m, _) = e.find_next("foo", false).unwrap();
        assert_eq!((m.row, m.col), (0, 8));
    }

    #[test]
    fn enter_steps_and_wraps() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo foo foo");
        let got: Vec<usize> = (0..4)
            .map(|_| e.find_next("foo", false).unwrap().0.col)
            .collect();
        assert_eq!(got, vec![0, 4, 8, 0]);
    }

    #[test]
    fn previous_steps_back() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo foo foo");
        e.find_next("foo", false);
        e.find_next("foo", false);
        let (m, _) = e.find_prev("foo").unwrap();
        assert_eq!(m.col, 0);
    }

    #[test]
    fn the_match_is_selected() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo bar foo");
        e.find_next("foo", false);
        assert_eq!(e.sel_text(), "foo");
    }

    #[test]
    fn a_match_outside_the_view_asks_for_a_scroll_to_the_middle() {
        let mut e = Emulator::new(10, 3);
        e.feed(b"foo\r\n");
        for _ in 0..40 {
            e.feed(b"row\r\n");
        }
        let top = e.viewport_top();
        let (m, scroll) = e.find_next("foo", false).unwrap();
        assert_eq!(m.row, 0);
        assert_eq!(scroll, crate::find::scroll_to_show(0, top, e.view_rows()));
        assert!(scroll.unwrap() < 0);
    }

    #[test]
    fn a_match_in_view_asks_for_no_scroll() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo");
        assert_eq!(e.find_next("foo", false).unwrap().1, None);
    }

    #[test]
    fn the_count_grows_with_steps_and_caps_at_1000() {
        let mut e = Emulator::new(20, 3);
        for _ in 0..3000 {
            e.feed(b"foo\r\n");
        }
        e.find_set("foo");
        count_all(&mut e);
        let v = e.find_view();
        assert_eq!(v.count, 1000);
        assert!(v.done);
        // The 1001st match is active; it is not among the counted, so it has no index.
        for _ in 0..1001 {
            e.find_next("foo", false);
        }
        assert_eq!(e.find_view().index, None);
    }

    #[test]
    fn refresh_keeps_the_active_match_and_does_not_scroll() {
        let mut e = Emulator::new(20, 10);
        e.feed(b"foo");
        e.find_set("foo");
        e.find_next("foo", false);
        let active = e.find_view().active;
        e.feed(b"\r\nfoo");
        e.find_refresh();
        assert_eq!(e.find_view().active, active);
        assert_eq!(e.display_offset(), 0);
        count_all(&mut e);
        assert_eq!(e.find_view().count, 2);
    }

    #[test]
    fn a_recount_after_output_keeps_the_old_count_until_it_is_done() {
        let mut e = Emulator::new(20, 10);
        e.feed(b"foo\r\nfoo");
        e.find_set("foo");
        count_all(&mut e);
        assert_eq!(e.find_view().count, 2);
        e.feed(b"\r\nfoo");
        e.find_refresh();
        // Counting again: the bar keeps showing the last full count, never 0 or a partial one.
        let v = e.find_view();
        assert!(!v.done);
        assert_eq!(v.count, 2);
        count_all(&mut e);
        assert_eq!(e.find_view().count, 3);
        // A new query starts from nothing.
        e.find_set("fo");
        assert_eq!(e.find_view().count, 0);
    }

    #[test]
    fn clear_drops_highlights_but_not_the_selection() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo bar");
        e.find_set("foo");
        count_all(&mut e);
        e.find_next("foo", false);
        assert!(!e.find_spans().0.is_empty());
        e.find_clear();
        assert_eq!(e.find_spans(), (Vec::new(), Vec::new()));
        assert!(e.has_selection());
    }

    #[test]
    fn closing_find_drops_the_selection_the_match_made_so_ctrl_c_is_the_programs() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo bar");
        e.find_set("foo");
        count_all(&mut e);
        e.find_next("foo", false);
        assert!(e.has_selection(), "the active match is selected");
        e.find_close();
        assert!(
            !e.has_selection(),
            "closing the bar must not leave the match selected"
        );
        assert_eq!(e.find_spans(), (Vec::new(), Vec::new()));
    }

    #[test]
    fn closing_find_keeps_a_selection_the_owner_made() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo bar");
        e.find_set("foo");
        count_all(&mut e);
        e.find_next("foo", false);
        // The owner then selects "bar" themselves.
        e.sel_apply(SelOut::Set(SelSpec {
            block: false,
            start: Anchor { row: 0, b: 4 },
            end: Anchor { row: 0, b: 7 },
        }));
        e.find_close();
        assert!(e.has_selection(), "the owner's own selection stays");
    }

    #[test]
    fn highlights_cover_the_alternate_screen() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"\x1b[?1049h");
        e.feed(b"foo");
        e.find_set("foo");
        count_all(&mut e);
        e.find_next("foo", false);
        assert_eq!(
            e.find_spans().0,
            vec![RowSpan {
                row: 0,
                col: 0,
                width: 3
            }]
        );
    }

    #[test]
    fn an_empty_query_clears() {
        let mut e = Emulator::new(20, 3);
        e.feed(b"foo");
        e.find_set("foo");
        count_all(&mut e);
        e.find_next("foo", false);
        e.find_set("");
        let v = e.find_view();
        assert!(v.matches.is_empty());
        assert_eq!(v.active, None);
        assert_eq!(v.count, 0);
    }

    fn marks(e: &mut Emulator) -> Vec<LinkMark> {
        e.link_marks(None, 1)
    }

    #[test]
    fn marks_cover_the_viewport_only() {
        let mut e = Emulator::new(40, 4);
        for i in 0..40 {
            let nl = if i < 39 { "\r\n" } else { "" };
            e.feed(format!("see https://a.io/{i}{nl}").as_bytes());
        }
        let m = marks(&mut e);
        assert!(m.len() <= 4 && !m.is_empty());
        assert_eq!(e.lines_scanned(), 4);
    }

    #[test]
    fn a_wrapped_link_is_one_mark_with_two_pieces() {
        let mut e = Emulator::new(10, 4);
        e.feed(b"https://example.com/abc");
        let m = marks(&mut e);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].pieces.len(), 3);
        assert_eq!(
            m[0].target,
            LinkTarget::Web("https://example.com/abc".into())
        );
    }

    #[test]
    fn an_osc8_link_comes_from_the_cell() {
        let mut e = Emulator::new(40, 3);
        e.feed(b"\x1b]8;;https://x.io/a\x07label\x1b]8;;\x07");
        let m = marks(&mut e);
        assert_eq!(m.len(), 1);
        assert_eq!(
            m[0].target,
            LinkTarget::Osc8 {
                uri: "https://x.io/a".into()
            }
        );
        assert_eq!(
            m[0].pieces,
            vec![Piece {
                row: 0,
                col: 0,
                width: 5
            }]
        );
    }

    #[test]
    fn an_alternate_screen_osc8_label_is_marked() {
        let mut e = Emulator::new(40, 3);
        e.feed(b"\x1b[?1049h\x1b]8;;https://x.io/a\x07label\x1b]8;;\x07");
        assert_eq!(marks(&mut e).len(), 1);
    }

    #[test]
    fn a_hyperlink_does_not_survive_being_overwritten() {
        let mut e = Emulator::new(40, 3);
        e.feed(b"\x1b]8;;https://x.io/a\x07label\x1b]8;;\x07");
        assert_eq!(marks(&mut e).len(), 1);
        e.feed(b"\rplain");
        assert!(marks(&mut e).is_empty());
    }

    /// The spec's case (2026-11-11): Claude Code cut a marked path at its own width and indented the rest.
    #[test]
    fn a_marked_path_broken_by_hand_and_indented_is_one_link() {
        let mut e = Emulator::new(14, 4);
        e.feed(native_text("see \u{27E6}C:\\t\\scra\r\n  tch\\a.rs:7\u{27E7}").as_bytes());
        let m = e.link_marks(None, 1);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(
            m[0].target,
            LinkTarget::Path {
                text: native_text("C:\\t\\scratch\\a.rs"),
                line: Some(7),
                col: None,
                alts: vec![native_text("C:\\t\\scra tch\\a.rs")],
            }
        );
        assert_eq!(
            m[0].pieces,
            vec![
                Piece {
                    row: 0,
                    col: 4,
                    width: 10
                },
                Piece {
                    row: 1,
                    col: 2,
                    width: 11
                }
            ]
        );
    }

    #[test]
    fn a_marked_path_on_the_alternate_screen_is_a_link() {
        let mut e = Emulator::new(30, 4);
        e.feed(native_text("\x1b[?1049h\x1b[Hsee \u{27E6}C:\\a\\b.txt\u{27E7}").as_bytes());
        let m = e.link_marks(None, 1);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].target, LinkTarget::path(&native_text("C:\\a\\b.txt")));
    }

    #[test]
    fn a_marked_path_that_starts_above_the_view_is_whole() {
        let mut e = Emulator::new(16, 3);
        e.feed(native_text("\u{27E6}C:\\a\\long\r\n  \\b.txt\u{27E7}\r\nx\r\ny\r\nz").as_bytes());
        // Scrolled so the first row of the link is just above the view.
        e.scroll_view(1);
        let top = e.viewport_top();
        let m = e.link_marks(None, 1);
        let files: Vec<&LinkMark> = m
            .iter()
            .filter(|k| matches!(k.target, LinkTarget::Path { .. }))
            .collect();
        assert_eq!(files.len(), 1, "{m:?}");
        assert_eq!(
            files[0].target,
            LinkTarget::Path {
                text: native_text("C:\\a\\long\\b.txt"),
                line: None,
                col: None,
                alts: vec![native_text("C:\\a\\long \\b.txt")],
            }
        );
        assert_eq!(files[0].pieces[0].row + 1, top);
    }
    #[test]
    fn a_web_link_is_carried_across_a_row_broken_by_hand_review_37() {
        let mut e = Emulator::new(17, 4);
        e.feed(b"go https://a.io/x\r\n/y/z");
        let m = marks(&mut e);
        let web: Vec<&LinkTarget> = m
            .iter()
            .map(|m| &m.target)
            .filter(|t| matches!(t, LinkTarget::Web(_)))
            .collect();
        assert_eq!(web, vec![&LinkTarget::Web("https://a.io/x/y/z".into())]);
    }

    fn decor_of(e: &mut Emulator, hover: Option<(usize, usize)>, find_open: bool) -> Decor {
        e.decor(&mut DecorReq {
            cwd: None,
            ink_key: 1,
            hover,
            find_open,
            ink: None,
        })
    }

    #[test]
    fn selection_find_and_links_all_appear_in_one_decor() {
        let mut e = Emulator::new(40, 4);
        e.feed(b"see https://example.com/x alpha\r\nalpha");
        e.find_set("alpha");
        count_all(&mut e);
        e.find_next("alpha", true);
        e.sel_apply(sel(false, 0, 0, 0, 2));
        let d = decor_of(&mut e, None, true);
        assert!(!d.selection.is_empty());
        assert!(!d.find.is_empty());
        assert!(!d.find_active.is_empty());
        assert!(!d.links.is_empty());
    }

    #[test]
    fn find_pieces_appear_only_while_the_bar_is_open() {
        let mut e = Emulator::new(40, 4);
        e.feed(b"alpha beta alpha");
        e.find_set("alpha");
        count_all(&mut e);
        e.find_next("alpha", true);
        let closed = decor_of(&mut e, None, false);
        assert!(closed.find.is_empty() && closed.find_active.is_empty());
        let open = decor_of(&mut e, None, true);
        assert!(!open.find.is_empty() && !open.find_active.is_empty());
    }

    #[test]
    fn rows_are_viewport_rows() {
        let mut e = Emulator::new(10, 3);
        for i in 0..9 {
            e.feed(format!("l{i}\r\n").as_bytes());
        }
        e.feed(b"l9");
        e.scroll_view(3);
        let top = e.viewport_top();
        e.sel_apply(sel(false, top + 1, 0, top + 1, 2));
        let d = decor_of(&mut e, None, false);
        assert_eq!(
            d.selection,
            vec![RowSpan {
                row: 1,
                col: 0,
                width: 2
            }]
        );
    }

    #[test]
    fn a_hovered_link_is_in_hover_too() {
        let mut e = Emulator::new(40, 3);
        e.feed(b"see https://a.io/x now");
        let d = decor_of(&mut e, Some((0, 6)), false);
        assert!(!d.links.is_empty());
        assert_eq!(d.hover, d.links);
        let d = decor_of(&mut e, Some((0, 0)), false);
        assert!(d.hover.is_empty());
    }

    #[test]
    fn a_big_scrollback_frame_stays_fast() {
        let mut e = Emulator::new(80, 24);
        for i in 0..10_200 {
            e.feed(format!("https://x.io/{i}\r\n").as_bytes());
        }
        decor_of(&mut e, None, false);
        let first = e.lines_scanned();
        assert!(first <= 24, "the first frame scanned {first} lines");
        for _ in 0..9 {
            decor_of(&mut e, None, false);
        }
        assert_eq!(e.lines_scanned(), first);
    }

    #[test]
    fn the_env_finds_words_lines_and_links() {
        let mut e = Emulator::new(40, 3);
        e.feed(b"git status\r\nsee https://example.com/x now");
        let env = e.sel_env();
        let w = env.word_at(0, 1, true).unwrap();
        assert_eq!(
            (w.start, w.end),
            (Anchor { row: 0, b: 0 }, Anchor { row: 0, b: 3 })
        );
        let l = env.link_at(1, 10).unwrap();
        assert_eq!(
            (l.start, l.end),
            (Anchor { row: 1, b: 4 }, Anchor { row: 1, b: 25 })
        );
        assert!(env.link_at(1, 1).is_none());
        let mut e = Emulator::new(10, 3);
        e.feed(b"aaaaaaaaaabbbbb");
        assert_eq!(e.sel_env().line_at(1), (0, 1));
    }

    #[test]
    fn an_osc8_link_is_found_from_the_cell() {
        let mut e = Emulator::new(40, 3);
        e.feed(b"x \x1b]8;;https://a.example/p\x1b\\click\x1b]8;;\x1b\\ y");
        let l = e.sel_env().link_at(0, 4).unwrap();
        assert_eq!(
            (l.start, l.end),
            (Anchor { row: 0, b: 2 }, Anchor { row: 0, b: 7 })
        );
    }

    #[test]
    fn the_env_reports_widths() {
        let mut e = Emulator::new(10, 3);
        e.feed("日a".as_bytes());
        let env = e.sel_env();
        assert_eq!(env.cell_width(0, 0), 2);
        assert_eq!(env.cell_width(0, 1), 0);
        assert_eq!(env.cell_width(0, 2), 1);
    }
}
