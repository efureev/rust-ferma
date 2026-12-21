use std::io::Write as _;

use unicode_width::UnicodeWidthChar;
use vte::{Params, Perform};

use crate::cell::{Cell, CellKind};
use crate::charset::{Charset, Charsets};
use crate::grid::{Grid, RowFlags, Spot};
use crate::osc;
use crate::sgr;
use crate::style::{Style, StyleId, StyleTable};
use crate::tables::{
    GraphemeTable, Link, LinkTable, MAX_CLUSTER_BYTES, MAX_LINK_ID_BYTES, MAX_URI_BYTES, cells_to_text,
};

mod rest;
mod snapshot;

pub use snapshot::SNAPSHOT_FORMAT;

/// Size of the OSC buffer inside the parser. Longer OSC strings are truncated by the
/// parser and then ignored here, so memory stays bounded whatever the program prints.
pub const OSC_BUFFER: usize = 64 * 1024;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_REPEAT: usize = 65_535;
/// Refused table inserts skipped after a compaction that freed no room.
const COMPACTION_COOLDOWN: u32 = 1024;

#[derive(Clone, Debug)]
pub struct Config {
    /// Hot history rows kept above the screen (docs/memory-model.md, section 5).
    pub max_history: usize,
    /// Reported for OSC 10/11/12 queries.
    pub foreground: [u8; 3],
    pub background: [u8; 3],
    pub cursor: [u8; 3],
}

impl Default for Config {
    fn default() -> Self {
        Self { max_history: 2000, foreground: [0xd8; 3], background: [0x1e; 3], cursor: [0xd8; 3] }
    }
}

/// How far a program says it is (OSC 9;4, FR-TAB-17); shares are 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Nothing is under way.
    None,
    Share(u8),
    /// It failed; without a share, wherever it was.
    Error(Option<u8>),
    /// Under way, no one knows how far.
    Busy,
    Paused(Option<u8>),
}

/// Something the host has to act on. Drained with [`Terminal::drain_events`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Title(String),
    Bell,
    /// OSC 7: the folder, and the host the program named for it (empty when it named none):
    /// a shell on another computer (ssh) names that computer.
    WorkingDirectory {
        path: String,
        host: String,
    },
    Notification {
        title: String,
        body: String,
    },
    Progress(Progress),
    ClipboardWrite(Vec<u8>),
    ScrollbackCleared,
    /// A new prompt row (OSC 133;A, FR-HIS-8): the command typed after it starts here.
    Prompt,
    /// A typed command starts running (OSC 133;C).
    CommandStart,
    /// It ended, with its code when the shell told it (OSC 133;D).
    CommandEnd(Option<i32>),
    /// Prompt rows were erased (ED, RIS, DECALN; FR-HIS-8): `count` of them. `newest`: they
    /// were the newest, the prompt of the command now typed among them, which then gets no
    /// mark; else they were older ones and the newest prompt stays (a shell drew its prompt
    /// at the top and erased what was below).
    PromptsErased {
        count: usize,
        newest: bool,
    },
}

/// A row leaving hot history, with the tables needed to decode it.
pub struct EvictedRow<'a> {
    pub abs: u64,
    pub cells: &'a [Cell],
    /// The cells from this index on are `Cell::EMPTY`: a reader may stop there.
    pub used: usize,
    pub flags: RowFlags,
    pub styles: &'a StyleTable,
    pub graphemes: &'a GraphemeTable,
    pub links: &'a LinkTable,
}

impl EvictedRow<'_> {
    pub fn text(&self) -> String {
        let mut s = String::new();
        cells_to_text(self.cells, self.graphemes, &mut s);
        s.truncate(s.trim_end().len());
        s
    }
}

/// Receives rows that leave hot history (the warm tier lives outside this crate).
pub trait Scrollback {
    fn evict(&mut self, row: EvictedRow<'_>);

    /// ED 3: every row evicted so far is gone. Called at the moment the sequence
    /// is parsed, so rows evicted later in the same `advance` stay.
    fn clear_history(&mut self) {}
}

/// Drops evicted rows.
pub struct NoScrollback;

impl Scrollback for NoScrollback {
    #[inline]
    fn evict(&mut self, _row: EvictedRow<'_>) {}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes(u32);

impl Modes {
    pub const APP_CURSOR: Modes = Modes(1 << 0);
    pub const ORIGIN: Modes = Modes(1 << 1);
    pub const AUTOWRAP: Modes = Modes(1 << 2);
    pub const CURSOR_BLINK: Modes = Modes(1 << 3);
    pub const CURSOR_VISIBLE: Modes = Modes(1 << 4);
    pub const ALT_SCREEN: Modes = Modes(1 << 5);
    pub const FOCUS_EVENTS: Modes = Modes(1 << 6);
    pub const BRACKETED_PASTE: Modes = Modes(1 << 7);
    pub const SYNC_OUTPUT: Modes = Modes(1 << 8);
    pub const INSERT: Modes = Modes(1 << 9);
    pub const LINEFEED_NEWLINE: Modes = Modes(1 << 10);
    pub const APP_KEYPAD: Modes = Modes(1 << 11);
    pub const MOUSE_CLICK: Modes = Modes(1 << 12);
    pub const MOUSE_DRAG: Modes = Modes(1 << 13);
    pub const MOUSE_MOTION: Modes = Modes(1 << 14);
    pub const MOUSE_SGR: Modes = Modes(1 << 15);
    /// The program asked for a cursor that does not blink (DECSCUSR 2/4/6, `ESC[?12l`):
    /// the window does not blink it even with `cursor_blink` on (FR-VT-11).
    pub const CURSOR_STEADY: Modes = Modes(1 << 16);

    #[inline]
    pub const fn raw(self) -> u32 {
        self.0
    }

    #[inline]
    pub const fn from_raw(raw: u32) -> Modes {
        Modes(raw)
    }

    #[inline]
    pub const fn contains(self, other: Modes) -> bool {
        self.0 & other.0 == other.0
    }

    #[inline]
    pub fn set(&mut self, other: Modes, on: bool) {
        if on {
            self.0 |= other.0;
        } else {
            self.0 &= !other.0;
        }
    }

    fn initial() -> Modes {
        Modes(Self::AUTOWRAP.0 | Self::CURSOR_VISIBLE.0)
    }
}

fn dec_mode(n: u16) -> Option<Modes> {
    Some(match n {
        1 => Modes::APP_CURSOR,
        6 => Modes::ORIGIN,
        7 => Modes::AUTOWRAP,
        12 => Modes::CURSOR_BLINK,
        25 => Modes::CURSOR_VISIBLE,
        47 | 1047 | 1049 => Modes::ALT_SCREEN,
        1000 => Modes::MOUSE_CLICK,
        1002 => Modes::MOUSE_DRAG,
        1003 => Modes::MOUSE_MOTION,
        1004 => Modes::FOCUS_EVENTS,
        1006 => Modes::MOUSE_SGR,
        2004 => Modes::BRACKETED_PASTE,
        2026 => Modes::SYNC_OUTPUT,
        _ => return None,
    })
}

fn ansi_mode(n: u16) -> Option<Modes> {
    match n {
        4 => Some(Modes::INSERT),
        20 => Some(Modes::LINEFEED_NEWLINE),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorView {
    pub x: usize,
    pub y: usize,
    pub visible: bool,
    pub shape: CursorShape,
    pub blinking: bool,
}

#[derive(Clone, Copy, Debug)]
struct Pen {
    style: Style,
    id: StyleId,
    /// Cell used for erasing: blank with the current background (BCE).
    erase: Cell,
    link: u16,
}

impl Default for Pen {
    fn default() -> Self {
        Pen { style: Style::default(), id: StyleId::DEFAULT, erase: Cell::EMPTY, link: 0 }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Cursor {
    x: usize,
    y: usize,
    /// The last column was written; the next printable wraps first (DEC "last column flag").
    pending_wrap: bool,
    pen: Pen,
}

#[derive(Clone, Copy, Debug)]
struct Saved {
    cursor: Cursor,
    origin: bool,
    charsets: Charsets,
}

/// Kitty keyboard protocol flags with their push/pop stack.
#[derive(Clone, Copy, Debug, Default)]
struct KittyStack {
    stack: [u8; 8],
    len: usize,
    current: u8,
}

impl KittyStack {
    fn push(&mut self, flags: u8) {
        if self.len == self.stack.len() {
            self.stack.copy_within(1.., 0);
            self.len -= 1;
        }
        self.stack[self.len] = self.current;
        self.len += 1;
        self.current = flags;
    }

    fn pop(&mut self, n: usize) {
        for _ in 0..n {
            if self.len == 0 {
                self.current = 0;
                return;
            }
            self.len -= 1;
            self.current = self.stack[self.len];
        }
    }
}

/// Terminal emulator state: parser plus screen.
pub struct Terminal {
    parser: Box<vte::Parser<OSC_BUFFER>>,
    /// The parser is known to be in its ground state with no partial UTF-8 pending:
    /// plain text can bypass it (section 7 of docs/architecture.md). False only means
    /// "not known"; the parser then runs until a sequence ends.
    ground: bool,
    /// Off only in the differential test: everything through the parser.
    fast: bool,
    st: State,
    /// Incomplete UTF-8 sequence held back from the end of the previous chunk.
    carry: [u8; 4],
    carry_len: usize,
}

/// Length of the UTF-8 sequence a lead byte starts; 0 for ASCII and invalid leads.
#[inline]
fn utf8_len(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

#[inline]
fn is_continuation(b: u8) -> bool {
    b & 0xC0 == 0x80
}

/// Where a trailing incomplete UTF-8 sequence starts, or `bytes.len()` if there is none.
#[inline]
fn incomplete_tail(bytes: &[u8]) -> usize {
    let n = bytes.len();
    for back in 1..=n.min(3) {
        let b = bytes[n - back];
        if is_continuation(b) {
            continue;
        }
        return if utf8_len(b) > back { n - back } else { n };
    }
    n
}

/// Flags as others see them: which prompt is current is the core's own business (FR-HIS-8).
fn hide_current(mut f: RowFlags) -> RowFlags {
    f.set(RowFlags::CURRENT, false);
    f
}

impl Terminal {
    pub fn new(cols: usize, rows: usize, config: Config) -> Self {
        Self {
            parser: Box::new(vte::Parser::new_with_size()),
            ground: true,
            fast: true,
            st: State::new(cols.max(1), rows.max(1), config),
            carry: [0; 4],
            carry_len: 0,
        }
    }

    /// Feeds program output. Rows leaving hot history go to `sink`.
    ///
    /// The parser only ever sees whole UTF-8 sequences at chunk ends: vte 0.15 drops
    /// bytes when it completes a sequence split across calls and more characters follow
    /// (`Parser::advance_partial_utf8` returns `valid_bytes - old_bytes`). A trailing
    /// incomplete sequence is held back here and completed from the next chunk.
    pub fn advance<S: Scrollback>(&mut self, mut bytes: &[u8], sink: &mut S) {
        if self.carry_len > 0 {
            let have = self.carry_len;
            let need = utf8_len(self.carry[0]) - have;
            let k = bytes.iter().take(need).take_while(|&&b| is_continuation(b)).count();
            let mut seq = self.carry;
            seq[have..have + k].copy_from_slice(&bytes[..k]);
            bytes = &bytes[k..];
            if k < need && bytes.is_empty() {
                self.carry = seq;
                self.carry_len = have + k;
                return;
            }
            self.carry_len = 0;
            let mut p = Performer { st: &mut self.st, sink: &mut *sink, ended: false };
            self.parser.advance(&mut p, &seq[..have + k]);
            if k < need {
                // An invalid sequence: the parser keeps part of it and settles it with the
                // next bytes, so they must go through the parser.
                self.ground = false;
            }
        }
        let split = incomplete_tail(bytes);
        self.feed(&bytes[..split], sink);
        let tail = &bytes[split..];
        self.carry[..tail.len()].copy_from_slice(tail);
        self.carry_len = tail.len();
    }

    /// Parses whole UTF-8 sequences. In the ground state printable ASCII goes into the
    /// cells in runs and C0 controls are executed directly, as the parser would do them;
    /// escape sequences, other text and anything uncertain go through the parser.
    fn feed<S: Scrollback>(&mut self, bytes: &[u8], sink: &mut S) {
        let mut i = 0;
        while i < bytes.len() {
            if !self.ground || !self.fast {
                let mut p = Performer { st: &mut self.st, sink: &mut *sink, ended: false };
                i += self.parser.advance_until_terminated(&mut p, &bytes[i..]);
                self.ground = p.ended;
                continue;
            }
            let rest = &bytes[i..];
            match rest[0] {
                0x20..=0x7E => {
                    let n = rest.iter().position(|b| !(0x20..=0x7E).contains(b)).unwrap_or(rest.len());
                    self.st.print_ascii(&rest[..n], sink);
                    i += n;
                }
                0x1B => self.ground = false,
                0x7F => {
                    // The parser prints DEL; print drops it.
                    self.st.print('\x7f', sink);
                    i += 1;
                }
                b @ 0x00..=0x1F => {
                    self.st.execute(b, sink);
                    i += 1;
                }
                _ => {
                    let n = rest.iter().position(|&b| b < 0x80).unwrap_or(rest.len());
                    let run = &rest[..n];
                    // U+0080..U+009F (0xC2 0x80..0x9F) are C1 controls the parser executes.
                    let c1 = run.windows(2).any(|w| w[0] == 0xC2 && w[1] < 0xA0);
                    if let (Ok(text), false) = (std::str::from_utf8(run), c1) {
                        // No ESC and no control in it: what the parser would do is print each
                        // character, so print them here and skip decoding the run a second time.
                        for c in text.chars() {
                            self.st.print(c, sink);
                        }
                        i += n;
                    } else if std::str::from_utf8(run).is_ok() {
                        // No ESC in it: the parser takes the run and stays in the ground state.
                        let mut p = Performer { st: &mut self.st, sink: &mut *sink, ended: false };
                        self.parser.advance(&mut p, run);
                        i += n;
                    } else {
                        self.ground = false;
                    }
                }
            }
        }
    }

    /// Sends everything through the parser, as before the fast path: the reference of
    /// the differential test (tests/fuzz.rs).
    #[doc(hidden)]
    pub fn disable_fast_path(&mut self) {
        self.fast = false;
    }

    pub fn resize<S: Scrollback>(&mut self, cols: usize, rows: usize, sink: &mut S) {
        self.st.resize(cols.max(1), rows.max(1), sink);
    }

    pub fn cols(&self) -> usize {
        self.st.cols
    }

    pub fn rows(&self) -> usize {
        self.st.rows
    }

    pub fn modes(&self) -> Modes {
        self.st.modes
    }

    pub fn cursor(&self) -> CursorView {
        CursorView {
            x: self.st.cur.x,
            y: self.st.cur.y,
            visible: self.st.modes.contains(Modes::CURSOR_VISIBLE),
            shape: self.st.cursor_shape,
            blinking: self.st.modes.contains(Modes::CURSOR_BLINK),
        }
    }

    /// OSC 133;A came and its row is not known yet: it is the row of the prompt's first
    /// character (FR-HIS-8). `fermad` counts this prompt with the rows.
    pub fn prompt_pending(&self) -> bool {
        self.st.prompt_at_wrap
    }

    /// The last column was written and the next character wraps first (DEC "last column
    /// flag"); the cursor stays on that column meanwhile.
    pub fn pending_wrap(&self) -> bool {
        self.st.cur.pending_wrap
    }

    /// Visible row `y` of the active screen.
    pub fn row(&self, y: usize) -> &[Cell] {
        self.st.grid().vrow(y)
    }

    pub fn row_flags(&self, y: usize) -> RowFlags {
        hide_current(self.st.grid().vflags(y))
    }

    /// The flags of a stored row on screen row `y` of a view of deep history (`RowFlags::VIEW`).
    pub fn set_view_flags(&mut self, y: usize, flags: RowFlags) {
        if y < self.rows() {
            let f = self.st.primary.vflags_mut(y);
            f.set(RowFlags::VIEW, false);
            f.set(flags.intersection(RowFlags::VIEW), true);
            self.st.mark_dirty(y);
        }
    }

    /// Sets the marks of a command (FR-HIS-8) on screen row `y`.
    pub fn set_row_marks(&mut self, y: usize, marks: RowFlags) {
        if y < self.rows() {
            let f = self.st.primary.vflags_mut(y);
            f.set(RowFlags::MARKS, false);
            f.set(marks.intersection(RowFlags::MARKS), true);
            self.st.mark_dirty(y);
        }
    }

    /// Drops the hot history of the primary screen whatever screen is shown
    /// (Cmd+K, FR-IN-9). ED 3 from a program on the alternate screen keeps it.
    pub fn clear_history(&mut self) {
        self.st.primary.clear_history();
    }

    /// Colours reported for OSC 10/11/12 after the settings changed (FR-CFG-3).
    pub fn set_colors(&mut self, foreground: [u8; 3], background: [u8; 3], cursor: [u8; 3]) {
        self.st.config.foreground = foreground;
        self.st.config.background = background;
        self.st.config.cursor = cursor;
    }

    /// Hot history rows of the primary screen.
    pub fn history_len(&self) -> usize {
        self.st.primary.history_len()
    }

    /// Hot history row `i`, oldest first.
    pub fn history_row(&self, i: usize) -> &[Cell] {
        self.st.primary.row(i)
    }

    /// Flags (soft wrap) of hot history row `i`.
    pub fn history_row_flags(&self, i: usize) -> RowFlags {
        hide_current(self.st.primary.flags(i))
    }

    /// FR-HIS-8: how many commands have started (OSC 133;C) on the primary screen.
    pub fn command_starts(&self) -> u64 {
        self.st.command_starts
    }

    /// FR-HIS-8: where the output of the command that started last (OSC 133;C) begins, as an
    /// absolute row of the primary screen; None before any, and once it ended.
    pub fn output_row(&self) -> Option<u64> {
        self.st.output_row
    }

    /// FR-HIS-8, Copy Last Command Output: the absolute rows of the output of the last command
    /// that ended (from its OSC 133;C to its D, the end not included); None before any.
    pub fn last_output(&self) -> Option<(u64, u64)> {
        self.st.last_output
    }

    /// Absolute number of the oldest hot history row of the primary screen.
    pub fn first_abs_row(&self) -> u64 {
        self.st.primary.first_abs()
    }

    /// Changes whenever the tables are compacted and their entries renumbered.
    /// Between changes the tables only grow by appending, so a mirror that knows
    /// the epoch and the table lengths can be brought up to date with new entries.
    pub fn table_epoch(&self) -> u64 {
        self.st.compactions
    }

    pub fn styles(&self) -> &StyleTable {
        &self.st.styles
    }

    pub fn graphemes(&self) -> &GraphemeTable {
        &self.st.graphemes
    }

    pub fn links(&self) -> &LinkTable {
        &self.st.links
    }

    pub fn kitty_keyboard_flags(&self) -> u8 {
        self.st.kitty().current
    }

    /// Bytes the terminal answers to the program (DA, DSR, ...). Write them to the PTY.
    pub fn responses(&self) -> &[u8] {
        &self.st.responses
    }

    pub fn clear_responses(&mut self) {
        self.st.responses.clear();
    }

    pub fn drain_events(&mut self) -> std::vec::Drain<'_, Event> {
        self.st.events.drain(..)
    }

    /// Visible rows changed since the last [`Terminal::clear_dirty`].
    pub fn dirty_rows(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.st.rows).filter(|&y| self.st.dirty[y / 64] & (1 << (y % 64)) != 0)
    }

    pub fn clear_dirty(&mut self) {
        self.st.dirty.fill(0);
    }

    /// Bytes held by screen storage and tables, for budgets and stats.
    pub fn heap_bytes(&self) -> usize {
        self.st.primary.heap_bytes()
            + self.st.alt.as_ref().map_or(0, Grid::heap_bytes)
            + self.st.styles.len() * std::mem::size_of::<Style>() * 2
            + self.st.graphemes.heap_bytes()
            + self.st.links.heap_bytes()
            + OSC_BUFFER
    }

    /// Visible text, rows joined with '\n', trailing spaces trimmed.
    pub fn visible_text(&self) -> String {
        let mut out = String::new();
        for y in 0..self.st.rows {
            if y > 0 {
                out.push('\n');
            }
            let start = out.len();
            cells_to_text(self.row(y), &self.st.graphemes, &mut out);
            let keep = out[start..].trim_end().len();
            out.truncate(start + keep);
        }
        out
    }
}

struct Performer<'a, S: Scrollback> {
    st: &'a mut State,
    sink: &'a mut S,
    /// A sequence just ended with the parser back in its ground state: csi_dispatch,
    /// esc_dispatch and a BEL-terminated osc_dispatch always leave it there. Other
    /// endings are not marked; the text after them goes through the parser.
    ended: bool,
}

impl<S: Scrollback> Perform for Performer<'_, S> {
    #[inline]
    fn print(&mut self, c: char) {
        self.st.print(c, self.sink);
    }

    fn execute(&mut self, byte: u8) {
        // FR-VT-1: a byte that is no UTF-8 (0x84 of a file in CP866), not a control of eight bits.
        if byte >= 0x80 {
            self.st.print('\u{FFFD}', self.sink);
        } else {
            self.st.execute(byte, self.sink);
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        self.ended = true;
        if !ignore {
            self.st.csi(params, intermediates, action, self.sink);
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        self.ended = true;
        if !ignore {
            self.st.esc(intermediates, byte, self.sink);
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell_terminated: bool) {
        self.ended = bell_terminated;
        self.st.osc(params, bell_terminated, self.sink);
    }

    #[inline]
    fn terminated(&self) -> bool {
        self.ended
    }
}

struct State {
    cols: usize,
    rows: usize,
    config: Config,
    primary: Grid,
    alt: Option<Grid>,
    cur: Cursor,
    saved_primary: Option<Saved>,
    saved_alt: Option<Saved>,
    /// The alternate screen was entered with the primary cursor saved (?1049h), so
    /// `saved_primary` tells where that cursor is; ?47h and ?1047h save none (FR-VT-13).
    alt_saved: bool,
    modes: Modes,
    cursor_shape: CursorShape,
    scroll_top: usize,
    scroll_bottom: usize,
    tabs: Vec<bool>,
    charsets: Charsets,
    styles: StyleTable,
    graphemes: GraphemeTable,
    links: LinkTable,
    dirty: Vec<u64>,
    responses: Vec<u8>,
    events: Vec<Event>,
    kitty: [KittyStack; 2],
    last_char: Option<char>,
    /// FR-HIS-8: OSC 133;A came while a line waited to wrap; the prompt starts on the row
    /// its first character goes to.
    prompt_at_wrap: bool,
    /// FR-HIS-8: the absolute row the cursor was on at the last OSC 133;C of the primary
    /// screen: where the output of the command that started then begins.
    output_row: Option<u64>,
    /// FR-HIS-8: OSC 133;C of the primary screen so far: what came after something else
    /// (the agent's answer) is told by a change of this count, not by rows a reflow renumbers.
    command_starts: u64,
    /// The rows of the output of the last command that ended (C to D), the end not included.
    last_output: Option<(u64, u64)>,
    /// Cell the last printable went to, for combining marks.
    last_cell: Option<(usize, usize)>,
    /// The row that goes on into the next and was written over to its last column.
    rewritten: Option<usize>,
    /// The previous codepoint was ZWJ: the next one joins the same cluster.
    join_next: bool,
    /// Refused table inserts to skip before compacting again (see `relieve_tables`).
    compaction_cooldown: u32,
    /// Compactions run so far (tests and stats).
    compactions: u64,
    /// The text of the screen and the history cannot be erased whole (`hold_scrollback`).
    held: bool,
    scratch: String,
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|x| x % 8 == 0 && x != 0).collect()
}

fn arg(params: &Params, i: usize, default: u16) -> u16 {
    match params.iter().nth(i) {
        Some(p) if p[0] != 0 => p[0],
        _ => default,
    }
}

impl State {
    fn new(cols: usize, rows: usize, config: Config) -> Self {
        State {
            cols,
            rows,
            primary: Grid::new(cols, rows, config.max_history),
            config,
            alt: None,
            cur: Cursor::default(),
            saved_primary: None,
            saved_alt: None,
            alt_saved: false,
            modes: Modes::initial(),
            cursor_shape: CursorShape::Block,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            tabs: default_tabs(cols),
            charsets: Charsets::default(),
            styles: StyleTable::new(),
            graphemes: GraphemeTable::default(),
            links: LinkTable::default(),
            dirty: vec![!0; rows.div_ceil(64)],
            responses: Vec::with_capacity(64),
            events: Vec::new(),
            kitty: [KittyStack::default(); 2],
            last_char: None,
            prompt_at_wrap: false,
            output_row: None,
            command_starts: 0,
            last_output: None,
            last_cell: None,
            rewritten: None,
            join_next: false,
            compaction_cooldown: 0,
            compactions: 0,
            held: false,
            scratch: String::new(),
        }
    }

    #[inline]
    fn grid(&self) -> &Grid {
        self.alt.as_ref().unwrap_or(&self.primary)
    }

    #[inline]
    fn grid_mut(&mut self) -> &mut Grid {
        self.alt.as_mut().unwrap_or(&mut self.primary)
    }

    fn kitty(&self) -> &KittyStack {
        &self.kitty[usize::from(self.alt.is_some())]
    }

    fn kitty_mut(&mut self) -> &mut KittyStack {
        &mut self.kitty[usize::from(self.alt.is_some())]
    }

    #[inline]
    fn mark_dirty(&mut self, y: usize) {
        self.dirty[y / 64] |= 1 << (y % 64);
    }

    /// Rows `from..=to_inclusive`, a word of 64 rows at a time (every scroll inside a region).
    fn mark_dirty_range(&mut self, from: usize, to_inclusive: usize) {
        let mut y = from;
        while y <= to_inclusive {
            let (w, bit) = (y / 64, y % 64);
            let n = (to_inclusive + 1 - y).min(64 - bit);
            let mask = if n == 64 { !0 } else { ((1u64 << n) - 1) << bit };
            self.dirty[w] |= mask;
            y += n;
        }
    }

    fn dirty_all(&mut self) {
        self.dirty.fill(!0);
    }

    fn reply(&mut self, bytes: &[u8]) {
        self.responses.extend_from_slice(bytes);
    }

    // ---- printing ----

    #[inline]
    fn print(&mut self, c: char, sink: &mut dyn Scrollback) {
        if self.prompt_at_wrap && !(self.cur.pending_wrap && self.modes.contains(Modes::AUTOWRAP)) {
            self.place_prompt(true);
        }
        let c = self.charsets.map(c);
        let width = if (c as u32) < 0x7f {
            1
        } else {
            match c.width() {
                Some(w) => w,
                None => return,
            }
        };
        if width == 0 {
            self.combine(c, sink);
            return;
        }
        if (self.join_next || c >= FIRST_FLAG) && self.joined(c, sink) {
            return;
        }
        let autowrap = self.modes.contains(Modes::AUTOWRAP);
        if self.cur.pending_wrap && autowrap {
            self.wrap_line(sink);
        }
        if width == 2 && self.cur.x + 1 >= self.cols {
            if self.cols < 2 {
                return;
            }
            if autowrap {
                // The last column becomes padding, a blank in the style of its left
                // neighbour (reflow makes the same, FR-VT-13), unless it is the tail of a
                // wide character standing there.
                let (y, cols) = (self.cur.y, self.cols);
                let grid = self.grid_mut();
                let row = grid.vrow_mut(y);
                if row[cols - 1].kind() != CellKind::WideTail {
                    row[cols - 1] = Cell::blank(row[cols - 2].style());
                    grid.vflags_mut(y).set(RowFlags::SPILL, true);
                    // The padding may have taken the row's last character.
                    self.unlink_if_bare(y);
                }
                self.wrap_line(sink);
            } else {
                self.cur.x = self.cols - 2;
            }
        }
        if self.modes.contains(Modes::INSERT) {
            self.insert_chars(width);
        }
        let (x, y, cols) = (self.cur.x, self.cur.y, self.cols);
        if x == 0 && self.rewritten.is_some() {
            self.starts_row(y);
        }
        let pen = self.cur.pen;
        let row = self.grid_mut().vrow_mut(y);
        clear_wide_overlap(row, x, width);
        let cell = Cell::new(c, pen.id).with_link(pen.link);
        if width == 2 {
            row[x] = cell.with_kind(CellKind::Wide);
            row[x + 1] = Cell::blank(pen.id).with_kind(CellKind::WideTail).with_link(pen.link);
        } else {
            row[x] = cell;
        }
        self.mark_dirty(y);
        self.last_cell = Some((x, y));
        self.last_char = Some(c);
        let next = x + width;
        if next >= cols {
            self.last_column(y);
            self.cur.x = cols - 1;
            self.cur.pending_wrap = autowrap;
        } else {
            self.cur.x = next;
        }
    }

    /// Prints a run of printable ASCII (0x20..=0x7E) exactly as `print` would one by one,
    /// a row segment at a time in the common case: ASCII charset, autowrap on, no insert.
    fn print_ascii(&mut self, run: &[u8], sink: &mut dyn Scrollback) {
        if self.prompt_at_wrap && !self.cur.pending_wrap {
            self.place_prompt(true);
        }
        let plain = self.charsets.g[self.charsets.gl] == Charset::Ascii
            && self.modes.contains(Modes::AUTOWRAP)
            && !self.modes.contains(Modes::INSERT);
        if !plain {
            for &b in run {
                self.print(b as char, sink);
            }
            return;
        }
        let mut rest = run;
        if self.join_next {
            // The character joins the previous cluster; print settles that.
            self.print(rest[0] as char, sink);
            rest = &rest[1..];
        }
        while !rest.is_empty() {
            if self.cur.pending_wrap {
                self.wrap_line(sink);
            }
            let (x, y, cols) = (self.cur.x, self.cur.y, self.cols);
            let n = rest.len().min(cols - x);
            if x == 0 && self.rewritten.is_some() {
                self.starts_row(y);
            }
            let pen = self.cur.pen;
            let base = Cell::blank(pen.id).with_link(pen.link).raw();
            // Up to the cell after the run: the edge of a wide character may be cleared there.
            let row = self.grid_mut().vrow_mut_upto(y, x + n + 1);
            // What print's clear_wide_overlap does over the run comes down to its edges:
            // a wide character cut at the start loses its head, one cut at the end its tail.
            if row[x].kind() == CellKind::WideTail && x > 0 {
                row[x - 1] = Cell::blank(row[x - 1].style());
            }
            let last = x + n - 1;
            if row[last].kind() == CellKind::Wide && last + 1 < cols {
                row[last + 1] = Cell::blank(row[last + 1].style());
            }
            for (cell, &b) in row[x..x + n].iter_mut().zip(&rest[..n]) {
                *cell = Cell::from_raw(base | u64::from(b));
            }
            self.mark_dirty(y);
            self.last_cell = Some((last, y));
            self.last_char = Some(rest[n - 1] as char);
            if x + n >= cols {
                self.last_column(y);
                self.cur.x = cols - 1;
                self.cur.pending_wrap = true;
            } else {
                self.cur.x = x + n;
            }
            rest = &rest[n..];
        }
    }

    /// Text in the last column of row `y`: no padding and no fill there any more. A row that went
    /// on into the next may do so still: fish draws the first row of a long command again and
    /// leaves the others.
    fn last_column(&mut self, y: usize) {
        let flags = self.grid_mut().vflags_mut(y);
        flags.set(RowFlags::SPILL.union(RowFlags::FILL), false);
        if flags.contains(RowFlags::WRAPPED) {
            self.rewritten = Some(y);
        }
    }

    /// FR-VT-13: text at the start of row `y`, not by a wrap: the row above, written over to its
    /// end, is a line of its own.
    #[cold]
    #[inline(never)]
    fn starts_row(&mut self, y: usize) {
        if self.rewritten.is_some_and(|r| r + 1 == y) {
            self.rewritten = None;
            self.grid_mut().vflags_mut(y - 1).set(RowFlags::WRAPPED.union(RowFlags::SPILL), false);
            self.mark_dirty(y - 1);
        }
    }

    /// `c` went into the cluster printed last. With nothing to join (a joiner at the start of a
    /// line, a full table) it is printed. Out of `print`, the hot path: rare, and large.
    #[cold]
    #[inline(never)]
    fn joined(&mut self, c: char, sink: &mut dyn Scrollback) -> bool {
        (std::mem::take(&mut self.join_next) && self.combine(c, sink)) || (c >= FIRST_FLAG && self.join_emoji(c, sink))
    }

    /// FR-VT-9: the second letter of a flag, or a skin tone, goes into the cell before it, which
    /// then takes two columns. False when it is to be printed by itself.
    fn join_emoji(&mut self, c: char, sink: &mut dyn Scrollback) -> bool {
        let Some((x, y)) = self.last_cell.filter(|&(x, y)| x < self.cols && y < self.rows) else { return false };
        let cell = self.grid().vrow(y)[x];
        let (first, alone) = match cell.grapheme_index() {
            Some(g) => (self.graphemes.get(g).chars().next(), false),
            None => (cell.char(), true),
        };
        let Some(first) = first else { return false };
        let widens = match crate::find::joins(first, alone, c) {
            None => return false,
            Some(_) if cell.kind() == CellKind::Wide => false,
            Some(widens) => widens,
        };
        if !widens {
            return cell.kind() == CellKind::Wide && self.combine(c, sink);
        }
        // The column after it, where the cursor is, becomes its second half.
        let room = (self.cur.x, self.cur.y) == (x + 1, y) && !self.cur.pending_wrap;
        if !room || self.modes.contains(Modes::INSERT) || !self.combine(c, sink) {
            return false;
        }
        let cols = self.cols;
        let row = self.grid_mut().vrow_mut(y);
        clear_wide_overlap(row, x + 1, 1);
        let head = row[x];
        row[x] = head.with_kind(CellKind::Wide);
        row[x + 1] = Cell::blank(head.style()).with_kind(CellKind::WideTail).with_link(head.link());
        if x + 2 >= cols {
            self.last_column(y);
            self.cur.x = cols - 1;
            self.cur.pending_wrap = self.modes.contains(Modes::AUTOWRAP);
        } else {
            self.cur.x = x + 2;
        }
        true
    }

    /// Adds `c` to the cluster printed last; false when there is none, or it takes no more.
    fn combine(&mut self, c: char, sink: &mut dyn Scrollback) -> bool {
        self.join_next = c == '\u{200D}';
        let Some((x, y)) = self.last_cell else { return false };
        if x >= self.cols || y >= self.rows {
            return false;
        }
        let cell = self.grid().vrow(y)[x];
        if cell.is_empty() {
            return false;
        }
        let mut s = std::mem::take(&mut self.scratch);
        s.clear();
        match cell.grapheme_index() {
            Some(g) => s.push_str(self.graphemes.get(g)),
            None => s.push(cell.char().unwrap_or(' ')),
        }
        if s.len() + c.len_utf8() > MAX_CLUSTER_BYTES {
            self.scratch = s;
            return false; // runaway sequence of combining marks: keep the cluster as it is
        }
        s.push(c);
        let index = self.intern_grapheme(&s, sink);
        self.scratch = s;
        if let Some(index) = index {
            // Interning may have compacted the tables and renumbered every cell: re-read it.
            let cell = self.grid().vrow(y)[x];
            self.grid_mut().vrow_mut(y)[x] = cell.with_grapheme(index);
            self.mark_dirty(y);
        }
        index.is_some()
    }

    fn wrap_line(&mut self, sink: &mut dyn Scrollback) {
        let y = self.cur.y;
        self.rewritten = None;
        // The line goes on: its row has no end to fill (FR-VT-13).
        let flags = self.grid_mut().vflags_mut(y);
        flags.set(RowFlags::WRAPPED, true);
        flags.set(RowFlags::FILL, false);
        let ends = flags.intersection(RowFlags::WRAPPED.union(RowFlags::SPILL));
        self.cur.x = 0;
        self.linefeed(sink);
        // On the last row of the screen, below a region: the cursor stayed, and the text goes on
        // over the row itself.
        if self.cur.y == y && y != self.scroll_bottom {
            self.grid_mut().vflags_mut(y).set(RowFlags::WRAPPED.union(RowFlags::SPILL), false);
        }
        // At the bottom of a region that scrolls in place the row went up without its marks:
        // what it went on into usually stays below the region (`Grid::region_up`). This line
        // goes on in the row the region opened. The whole screen's rows keep their marks.
        if y == self.scroll_bottom && (self.scroll_top > 0 || y + 1 < self.rows) {
            self.grid_mut().vflags_mut(y - 1).set(ends, true);
        }
        self.place_prompt(true);
    }

    /// The prompt row of OSC 133;A is the cursor's row (FR-HIS-8). `event`: tell a new one.
    fn mark_prompt(&mut self, event: bool) {
        let y = self.cur.y;
        let f = self.grid_mut().vflags_mut(y);
        // A prompt drawn again on its row (a redraw) is the same prompt.
        let new = !f.contains(RowFlags::PROMPT) || f.contains(RowFlags::DONE);
        f.set(RowFlags::COMMAND, false);
        f.set(RowFlags::PROMPT, true);
        let grid = self.grid_mut();
        let top = grid.lines() - grid.rows();
        grid.set_current(top + y);
        // The row's cells may not change: its mark must reach the window anyway.
        self.mark_dirty(y);
        if new && event {
            self.events.push(Event::Prompt);
        }
    }

    /// The latest prompt of this screen is no longer the one C and D mark. Nothing to send:
    /// the window does not see CURRENT.
    fn clear_current(&mut self) {
        self.grid_mut().clear_current();
    }

    /// The current prompt of a snapshot without the flag (an older format): the newest prompt
    /// row of the primary screen.
    pub(crate) fn guess_current_prompt(&mut self) {
        let lines = self.primary.lines();
        if let Some(l) = (0..lines).rev().find(|&l| self.primary.flags(l).contains(RowFlags::PROMPT)) {
            self.primary.set_current(l);
        }
    }

    /// Makes primary line `l` the current prompt (a snapshot of format 3 named it).
    pub(crate) fn set_current_line(&mut self, l: usize) {
        if l < self.primary.lines() && self.primary.flags(l).contains(RowFlags::PROMPT) {
            self.primary.set_current(l);
        }
    }

    /// OSC 133;C and D: the command of the current prompt of this screen started or ended.
    /// Told only when its mark changed: there is no current prompt (its A never came, it was
    /// erased or went to the warm tier), or it was told already.
    fn mark_command(&mut self, end: Option<bool>) -> bool {
        match self.grid_mut().mark_current(end) {
            None => false,
            Some(row) => {
                if let Some(y) = row {
                    self.mark_dirty(y);
                }
                true
            }
        }
    }

    /// A prompt waiting for its row (`prompt_at_wrap`) gets the cursor's row: its first
    /// character goes there (`after_wrap`: the line has just wrapped), or the cursor left
    /// the end of the row before any did. Told already when its A came.
    #[inline]
    fn place_prompt(&mut self, after_wrap: bool) {
        if self.prompt_at_wrap && (after_wrap || !self.cur.pending_wrap) {
            self.prompt_at_wrap = false;
            self.mark_prompt(false);
        }
    }

    fn repeat(&mut self, n: usize, sink: &mut dyn Scrollback) {
        if let Some(c) = self.last_char {
            // A screen of it at most: eight bytes of output are not to scroll the history away.
            for _ in 0..n.min(MAX_REPEAT).min(self.cols * self.rows) {
                self.print(c, sink);
            }
        }
    }

    // ---- scrolling ----

    fn linefeed(&mut self, sink: &mut dyn Scrollback) {
        self.cur.pending_wrap = false;
        if self.cur.y == self.scroll_bottom {
            self.scroll_up(1, sink);
        } else if self.cur.y + 1 < self.rows {
            self.cur.y += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.cur.pending_wrap = false;
        if self.cur.y == self.scroll_top {
            self.scroll_down(1);
        } else if self.cur.y > 0 {
            self.cur.y -= 1;
        }
    }

    fn scroll_up(&mut self, n: usize, sink: &mut dyn Scrollback) {
        self.rewritten = None;
        let (top, bottom) = (self.scroll_top, self.scroll_bottom);
        let n = n.min(bottom + 1 - top);
        let fill = self.cur.pen.erase;
        let rows = self.rows;
        // FR-VT-17: a region from the first row on the main screen scrolls into the history,
        // as the whole screen does (apt's progress on the last row; Alacritty and Ghostty).
        if top == 0 && (bottom == rows - 1 || self.alt.is_none()) {
            let State { primary, alt, styles, graphemes, links, .. } = self;
            let grid = alt.as_mut().unwrap_or(primary);
            let mut evict = |abs: u64, cells: &[Cell], flags: RowFlags, used: usize| {
                sink.evict(EvictedRow { abs, cells, used, flags, styles, graphemes, links });
            };
            if bottom == rows - 1 {
                for _ in 0..n {
                    grid.push_line(fill, &mut evict);
                }
            } else {
                for _ in 0..n {
                    grid.push_line_above(bottom, fill, &mut evict);
                }
                // The rows below the region stayed: n rows further from the history's start.
                self.output_moved(bottom + 1 - n, rows - 1, n, false);
            }
            self.dirty_all();
        } else {
            self.grid_mut().region_up(top, bottom, n, fill);
            self.mark_dirty_range(top, bottom);
            self.output_moved(top, bottom, n, true);
        }
    }

    fn scroll_down(&mut self, n: usize) {
        self.rewritten = None;
        let (top, bottom) = (self.scroll_top, self.scroll_bottom);
        let fill = self.cur.pen.erase;
        self.grid_mut().region_down(top, bottom, n, fill);
        self.mark_dirty_range(top, bottom);
        self.output_moved(top, bottom, n, false);
    }

    /// FR-HIS-8: rows `top..=bottom` of the screen moved `n` up (or down) without going to the
    /// history (a scroll region, IL, DL): where a command's output begins and ends goes with its
    /// text. Rows pushed out of the region are gone, and so is the output on them.
    #[inline]
    fn output_moved(&mut self, top: usize, bottom: usize, n: usize, up: bool) {
        if self.alt.is_some() {
            return;
        }
        let base = self.primary.first_abs() + self.primary.history_len() as u64;
        let (lo, hi) = (base + top as u64, base + bottom as u64);
        // The usual case, at the cost of a few compares a line: nothing tracked moves. Outside
        // the region nothing does; going up, a start at its top stays there (a long output
        // scrolling in a region keeps its start there). The running command's start stays at
        // the top going down too: a row it inserts there (IL, RI: a log above a status line) is
        // its own output.
        let stays = |abs: u64| abs < lo || abs > hi || (up && abs == lo);
        let last_stays = |end: u64, from: u64| end == from || end - 1 < lo || end - 1 > hi;
        if self.output_row.is_none_or(|r| r == lo || stays(r))
            && self.last_output.is_none_or(|(f, e)| stays(f) && last_stays(e, f))
        {
            return;
        }
        self.output_shift(top, bottom, n, up, base);
    }

    #[cold]
    #[inline(never)]
    fn output_shift(&mut self, top: usize, bottom: usize, n: usize, up: bool, base: u64) {
        let n = n.min(bottom + 1 - top);
        // Where a row now is: unmoved outside the region; `None` when pushed out of it.
        let goes = |abs: u64| -> Option<Option<u64>> {
            let y = abs.checked_sub(base).map(|y| y as usize).filter(|&y| (top..=bottom).contains(&y))?;
            let m = if up { y.checked_sub(n).filter(|&m| m >= top) } else { Some(y + n).filter(|&m| m <= bottom) };
            Some(m.map(|m| base + m as u64))
        };
        // A start pushed out: the output left begins after the rows gone (the region's top
        // going up; below the region going down).
        let start = |abs: u64| match goes(abs) {
            None => abs,
            Some(m) => m.unwrap_or(base + if up { top } else { bottom + 1 } as u64),
        };
        if let Some(r) = self.output_row.filter(|&r| r != base + top as u64) {
            self.output_row = Some(start(r));
        }
        if let Some((from, end)) = self.last_output {
            let f = start(from);
            // The end (past its last row): a last row pushed out leaves the output up to the
            // region's top going up, up to its bottom going down.
            let e = match (end > from).then(|| goes(end - 1)).flatten() {
                None if end > from => end,
                None => f,
                Some(Some(m)) => m + 1,
                Some(None) => base + if up { top } else { bottom + 1 } as u64,
            };
            self.last_output = Some((f.min(e), e));
        }
    }

    fn insert_lines(&mut self, n: usize) {
        self.rewritten = None;
        let y = self.cur.y;
        if y < self.scroll_top || y > self.scroll_bottom {
            return;
        }
        let (bottom, fill) = (self.scroll_bottom, self.cur.pen.erase);
        self.grid_mut().region_down(y, bottom, n, fill);
        self.mark_dirty_range(y, bottom);
        self.output_moved(y, bottom, n, false);
        self.cur.x = 0;
        self.cur.pending_wrap = false;
    }

    fn delete_lines(&mut self, n: usize) {
        self.rewritten = None;
        let y = self.cur.y;
        if y < self.scroll_top || y > self.scroll_bottom {
            return;
        }
        let (bottom, fill) = (self.scroll_bottom, self.cur.pen.erase);
        self.grid_mut().region_up(y, bottom, n, fill);
        self.mark_dirty_range(y, bottom);
        self.output_moved(y, bottom, n, true);
        self.cur.x = 0;
        self.cur.pending_wrap = false;
    }

    // ---- editing ----

    fn fill_row(&mut self, y: usize, from: usize, to: usize, fill: Cell) {
        if from >= to {
            return;
        }
        let cols = self.cols;
        let grid = self.grid_mut();
        let row = grid.vrow_mut(y);
        if from > 0 && row[from].kind() == CellKind::WideTail {
            row[from - 1] = Cell::blank(row[from - 1].style());
        }
        if to < cols && row[to].kind() == CellKind::WideTail {
            row[to] = Cell::blank(row[to].style());
        }
        row[from..to].fill(fill);
        if to == cols {
            let flags = grid.vflags_mut(y);
            flags.set(RowFlags::WRAPPED.union(RowFlags::SPILL), false);
            // Erased to the end with a background: a fill (FR-VT-13).
            flags.set(RowFlags::FILL, fill != Cell::EMPTY);
        }
        self.unlink_if_bare(y);
        self.mark_dirty(y);
    }

    /// A row left without text is no longer the rest of the line above (ED 2 under a
    /// wrapped line in history, EL or DCH over the end of one): reflow must not join them
    /// (FR-VT-13). The look stops at the first character.
    fn unlink_if_bare(&mut self, y: usize) {
        let grid = self.grid_mut();
        if grid.vrow(y).iter().all(|c| c.is_empty() && c.kind() == CellKind::Narrow)
            && let Some(f) = grid.flags_above_mut(y)
        {
            f.set(RowFlags::WRAPPED.union(RowFlags::SPILL), false);
        }
    }

    fn insert_chars(&mut self, n: usize) {
        let (x, y, cols, fill) = (self.cur.x, self.cur.y, self.cols, self.cur.pen.erase);
        let n = n.min(cols - x);
        let row = self.grid_mut().vrow_mut(y);
        if row[x].kind() == CellKind::WideTail && x > 0 {
            // The tail would be shifted away from its head: drop the whole character.
            row[x - 1] = Cell::blank(row[x - 1].style());
            row[x] = Cell::blank(row[x].style());
        }
        row.copy_within(x..cols - n, x + n);
        row[x..x + n].fill(fill);
        if row[cols - 1].kind() == CellKind::Wide {
            row[cols - 1] = Cell::blank(row[cols - 1].style());
        }
        // Text shifted into the last column is no padding.
        self.grid_mut().vflags_mut(y).set(RowFlags::SPILL, false);
        self.unlink_if_bare(y);
        self.mark_dirty(y);
        self.cur.pending_wrap = false;
    }

    fn delete_chars(&mut self, n: usize) {
        let (x, y, cols, fill) = (self.cur.x, self.cur.y, self.cols, self.cur.pen.erase);
        let n = n.min(cols - x);
        let row = self.grid_mut().vrow_mut(y);
        if row[x].kind() == CellKind::WideTail && x > 0 {
            row[x - 1] = Cell::blank(row[x - 1].style());
        }
        row.copy_within(x + n..cols, x);
        row[cols - n..].fill(fill);
        if row[x].kind() == CellKind::WideTail {
            row[x] = Cell::blank(row[x].style());
        }
        // The freed end is erased: a fill when it has a background (FR-VT-13).
        self.grid_mut().vflags_mut(y).set(RowFlags::FILL, n > 0 && fill != Cell::EMPTY);
        self.unlink_if_bare(y);
        self.mark_dirty(y);
        self.cur.pending_wrap = false;
    }

    fn erase_chars(&mut self, n: usize) {
        let (x, y) = (self.cur.x, self.cur.y);
        let to = (x + n).min(self.cols);
        let fill = self.cur.pen.erase;
        self.fill_row(y, x, to, fill);
        self.cur.pending_wrap = false;
    }

    fn erase_line(&mut self, mode: u16) {
        let (x, y, cols, fill) = (self.cur.x, self.cur.y, self.cols, self.cur.pen.erase);
        match mode {
            0 => self.fill_row(y, x, cols, fill),
            1 => self.fill_row(y, 0, x + 1, fill),
            2 => self.fill_row(y, 0, cols, fill),
            _ => {}
        }
        self.cur.pending_wrap = false;
    }

    fn erase_display(&mut self, mode: u16, sink: &mut dyn Scrollback) {
        let (x, y, cols, rows, fill) = (self.cur.x, self.cur.y, self.cols, self.rows, self.cur.pen.erase);
        if self.held {
            // FR-SES-12: the saved rows of a tab that just woke.
            match mode {
                2 => self.lift_screen(sink),
                0 if (x, y) == (0, 0) => self.lift_screen(sink),
                3 => return,
                _ => {}
            }
        }
        match mode {
            // A row erased whole loses its command marks (FR-HIS-8): what is printed there
            // next is another command. The cursor's row keeps them unless all is erased: a
            // shell redraws its prompt with ED 0.
            0 => {
                self.fill_row(y, x, cols, fill);
                for r in y + 1..rows {
                    self.fill_row(r, 0, cols, fill);
                }
                self.forget_prompts(y + 1..rows);
                self.output_erased(y, x);
            }
            1 => {
                for r in 0..y {
                    self.fill_row(r, 0, cols, fill);
                }
                self.forget_prompts(0..y);
                self.fill_row(y, 0, x + 1, fill);
            }
            2 => {
                for r in 0..rows {
                    self.fill_row(r, 0, cols, fill);
                }
                self.forget_prompts(0..rows);
                self.output_erased(0, 0);
            }
            3 if self.alt.is_none() => {
                self.primary.clear_history();
                sink.clear_history();
                self.events.push(Event::ScrollbackCleared);
            }
            _ => {}
        }
        self.cur.pending_wrap = false;
    }

    /// Screen row `y` is no longer the row of a command (FR-HIS-8). True when it was a
    /// prompt's.
    fn forget_marks(&mut self, y: usize) -> bool {
        let f = self.grid_mut().vflags_mut(y);
        let prompt = f.contains(RowFlags::PROMPT);
        if f.intersection(RowFlags::COMMAND) != RowFlags::default() {
            f.set(RowFlags::COMMAND, false);
            self.mark_dirty(y);
        }
        prompt
    }

    /// Rows `rows` of the screen were erased whole: their prompts are gone (FR-HIS-8). The
    /// current prompt among them: they were the newest, and its command gets no mark. Else
    /// they were older ones (a shell drew its prompt at the top and erased the rest).
    fn forget_prompts(&mut self, rows: std::ops::Range<usize>) {
        let (mut count, mut newest) = (0, false);
        for y in rows {
            newest |= self.grid_mut().vflags_mut(y).contains(RowFlags::CURRENT);
            count += usize::from(self.forget_marks(y));
        }
        if count > 0 {
            self.events.push(Event::PromptsErased { count, newest });
        }
    }

    fn screen_alignment(&mut self) {
        let e = Cell::new('E', StyleId::DEFAULT);
        for y in 0..self.rows {
            self.fill_row(y, 0, self.cols, e);
        }
        self.forget_prompts(0..self.rows);
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.cur.x = 0;
        self.cur.y = 0;
        self.cur.pending_wrap = false;
    }

    // ---- cursor ----

    fn origin_bounds(&self) -> (usize, usize) {
        if self.modes.contains(Modes::ORIGIN) { (self.scroll_top, self.scroll_bottom) } else { (0, self.rows - 1) }
    }

    fn goto(&mut self, x: usize, y: usize) {
        let (top, bottom) = self.origin_bounds();
        self.cur.y = (top + y).min(bottom);
        self.cur.x = x.min(self.cols - 1);
        self.cur.pending_wrap = false;
    }

    fn set_x(&mut self, x: usize) {
        self.cur.x = x.min(self.cols - 1);
        self.cur.pending_wrap = false;
    }

    fn set_y(&mut self, y: usize) {
        let x = self.cur.x;
        self.goto(x, y);
    }

    fn move_up(&mut self, n: usize) {
        let top = if self.cur.y >= self.scroll_top { self.scroll_top } else { 0 };
        self.cur.y = self.cur.y.saturating_sub(n).max(top);
        self.cur.pending_wrap = false;
    }

    fn move_down(&mut self, n: usize) {
        let bottom = if self.cur.y <= self.scroll_bottom { self.scroll_bottom } else { self.rows - 1 };
        self.cur.y = (self.cur.y + n).min(bottom);
        self.cur.pending_wrap = false;
    }

    fn move_right(&mut self, n: usize) {
        self.cur.x = (self.cur.x + n).min(self.cols - 1);
        self.cur.pending_wrap = false;
    }

    fn move_left(&mut self, n: usize) {
        self.cur.x = self.cur.x.saturating_sub(n);
        self.cur.pending_wrap = false;
    }

    fn tab_forward(&mut self) {
        let next = (self.cur.x + 1..self.cols).find(|&x| self.tabs[x]);
        self.cur.x = next.unwrap_or(self.cols - 1);
        self.cur.pending_wrap = false;
    }

    fn tab_backward(&mut self) {
        let prev = (0..self.cur.x).rev().find(|&x| self.tabs[x]);
        self.cur.x = prev.unwrap_or(0);
        self.cur.pending_wrap = false;
    }

    fn clear_tabs(&mut self, mode: u16) {
        match mode {
            0 => self.tabs[self.cur.x] = false,
            3 => self.tabs.fill(false),
            _ => {}
        }
    }

    fn save_cursor(&mut self) {
        let saved = Saved { cursor: self.cur, origin: self.modes.contains(Modes::ORIGIN), charsets: self.charsets };
        if self.alt.is_some() {
            self.saved_alt = Some(saved);
        } else {
            self.saved_primary = Some(saved);
        }
    }

    fn restore_cursor(&mut self) {
        let saved = if self.alt.is_some() { self.saved_alt } else { self.saved_primary };
        match saved {
            Some(s) => {
                self.cur = s.cursor;
                self.cur.x = self.cur.x.min(self.cols - 1);
                self.cur.y = self.cur.y.min(self.rows - 1);
                self.modes.set(Modes::ORIGIN, s.origin);
                if s.origin {
                    // Margins may have moved since the save; origin mode keeps the cursor inside them.
                    self.cur.y = self.cur.y.clamp(self.scroll_top, self.scroll_bottom);
                }
                self.charsets = s.charsets;
            }
            None => {
                self.cur = Cursor { pen: self.default_pen(), ..Cursor::default() };
                self.modes.set(Modes::ORIGIN, false);
                self.charsets = Charsets::default();
            }
        }
    }

    fn default_pen(&self) -> Pen {
        Pen::default()
    }

    fn set_scroll_region(&mut self, top: u16, bottom: u16) {
        let top = usize::from(top.max(1)) - 1;
        let bottom = usize::from(bottom).min(self.rows).max(1) - 1;
        if top < bottom {
            self.scroll_top = top;
            self.scroll_bottom = bottom;
            self.goto(0, 0);
        }
    }

    // ---- screens and modes ----

    fn enter_alt(&mut self) {
        self.rewritten = None;
        if self.alt.is_some() {
            return;
        }
        self.alt = Some(Grid::new(self.cols, self.rows, 0));
        self.modes.set(Modes::ALT_SCREEN, true);
        self.dirty_all();
    }

    fn exit_alt(&mut self) {
        self.rewritten = None;
        if self.alt.take().is_none() {
            return;
        }
        self.saved_alt = None;
        self.modes.set(Modes::ALT_SCREEN, false);
        self.dirty_all();
    }

    fn set_dec_mode(&mut self, n: u16, on: bool) {
        match n {
            6 => {
                self.modes.set(Modes::ORIGIN, on);
                self.goto(0, 0);
            }
            47 | 1047 => {
                if on {
                    if self.alt.is_none() {
                        self.alt_saved = false;
                    }
                    self.enter_alt();
                } else {
                    self.exit_alt();
                }
            }
            1048 => {
                if on {
                    self.save_cursor();
                } else {
                    self.restore_cursor();
                }
            }
            1049 => {
                if on {
                    if self.alt.is_none() {
                        self.save_cursor();
                        self.alt_saved = true;
                    }
                    self.enter_alt();
                } else if self.alt.is_some() {
                    self.exit_alt();
                    self.restore_cursor();
                }
            }
            _ => {
                if let Some(m) = dec_mode(n) {
                    self.modes.set(m, on);
                }
                if n == 12 {
                    self.modes.set(Modes::CURSOR_STEADY, !on);
                }
            }
        }
    }

    fn report_mode(&mut self, n: u16, private: bool) {
        let m = if private { dec_mode(n) } else { ansi_mode(n) };
        let v = match m {
            Some(m) if self.modes.contains(m) => 1,
            Some(_) => 2,
            None => 0,
        };
        let q = if private { "?" } else { "" };
        let _ = write!(self.responses, "\x1b[{q}{n};{v}$y");
    }

    fn soft_reset(&mut self) {
        for m in [Modes::INSERT, Modes::ORIGIN, Modes::APP_CURSOR, Modes::APP_KEYPAD] {
            self.modes.set(m, false);
        }
        self.modes.set(Modes::AUTOWRAP, true);
        self.modes.set(Modes::CURSOR_VISIBLE, true);
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.cur.pen = self.default_pen();
        self.cur.pending_wrap = false;
        self.charsets = Charsets::default();
        self.saved_primary = None;
        self.alt_saved = false;
        self.saved_alt = None;
    }

    fn full_reset(&mut self) {
        self.exit_alt();
        self.soft_reset();
        self.modes = Modes::initial();
        self.cursor_shape = CursorShape::Block;
        self.tabs = default_tabs(self.cols);
        self.kitty = [KittyStack::default(); 2];
        for y in 0..self.rows {
            self.fill_row(y, 0, self.cols, Cell::EMPTY);
        }
        self.forget_prompts(0..self.rows);
        if std::mem::take(&mut self.prompt_at_wrap) {
            // Its A came, its row never did.
            self.events.push(Event::PromptsErased { count: 1, newest: true });
        }
        self.cur = Cursor::default();
        self.last_char = None;
        self.dirty_all();
        self.output_erased(0, 0);
        // FR-TAB-17: `reset` after a program that was killed.
        self.tell_progress(Progress::None);
    }

    /// A run of them is its last word: a flood fills no queue. An error or a pause without a
    /// share stays where the program was, so the one that said where stays before it.
    fn tell_progress(&mut self, p: Progress) {
        let bare = |p: &Progress| matches!(p, Progress::Error(None) | Progress::Paused(None));
        while self.events.last().is_some_and(|e| matches!(e, Event::Progress(last) if !bare(&p) || bare(last))) {
            self.events.pop();
        }
        self.events.push(Event::Progress(p));
    }

    /// FR-HIS-8: the screen was erased from row `y`, column `x` on (ED 0 and 2, RIS). A command
    /// running (`clear` in it): what it prints next may start there, above where its output
    /// began. None running (Ctrl+L at the prompt): the erased rows of the last output are gone.
    fn output_erased(&mut self, y: usize, x: usize) {
        if self.alt.is_some() {
            return;
        }
        let at = self.primary.first_abs() + (self.primary.history_len() + y) as u64;
        match (self.output_row, self.last_output) {
            (Some(r), _) => self.output_row = Some(r.min(at)),
            (None, Some((from, end))) => {
                let kept = at + u64::from(x > 0);
                let end = end.min(kept);
                self.last_output = Some((from.min(end), end));
            }
            (None, None) => {}
        }
    }

    fn resize(&mut self, cols: usize, rows: usize, sink: &mut dyn Scrollback) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        let spot = |c: &Cursor| Spot { row: c.y, x: c.x, pending: c.pending_wrap };
        let put = |c: &mut Cursor, s: Spot| {
            (c.x, c.y, c.pending_wrap) = (s.x, s.row, s.pending);
        };
        // The cursor of the primary screen and its DECSC; behind the alternate screen
        // the primary cursor is the one saved on the way in.
        let (primary_cur, primary_saved) = match &self.alt {
            None => (spot(&self.cur), self.saved_primary.as_ref().map(|s| spot(&s.cursor))),
            // Entered without saving the cursor (?47h, ?1047h, DECSTR inside; a DECSC from
            // before says nothing then): the rows up to the last with text stay, as the cursor
            // would have been below them.
            Some(_) => {
                let below_text = || {
                    let y = self.primary.last_text_row().map_or(0, |y| y + 1).min(self.rows - 1);
                    Spot { row: y, x: 0, pending: false }
                };
                let saved = self.saved_primary.as_ref().filter(|_| self.alt_saved);
                (saved.map_or_else(below_text, |s| spot(&s.cursor)), None)
            }
        };
        let State { primary, alt, styles, graphemes, links, output_row, last_output, .. } = self;
        let mut evict = |abs: u64, cells: &[Cell], flags: RowFlags, used: usize| {
            sink.evict(EvictedRow { abs, cells, used, flags, styles, graphemes, links });
        };
        // FR-VT-13: a new width lays the primary screen and its hot history out again; the
        // alternate screen is cut (its program draws it anew on SIGWINCH).
        let (new_cur, new_saved) = if cols != self.cols {
            // FR-HIS-8: where a command's output begins and ends follows its text.
            let mut follow: [(u64, bool); 3] = [(u64::MAX, false); 3];
            if let Some(r) = *output_row {
                follow[0] = (r, false);
            }
            if let Some((from, end)) = *last_output {
                follow[1] = (from, false);
                follow[2] = (end.saturating_sub(1).max(from), true);
            }
            let moved = primary.reflow(cols, rows, primary_cur, primary_saved, &mut follow, &mut evict);
            if output_row.is_some() {
                *output_row = Some(follow[0].0);
            }
            if let Some((from, end)) = *last_output {
                // An empty output stays empty; another ends after the row its last cell went to.
                *last_output = Some((follow[1].0, if end > from { follow[2].0 + 1 } else { follow[1].0 }));
            }
            moved
        } else {
            let y = primary.resize(cols, rows, primary_cur.row, &mut evict);
            let clamp = |s: Spot| Spot { x: s.x.min(cols - 1), pending: false, ..s };
            (
                Spot { row: y, ..clamp(primary_cur) },
                primary_saved.map(|s| Spot { row: s.row.min(rows - 1), ..clamp(s) }),
            )
        };
        match alt {
            Some(a) => {
                let y = a.resize(cols, rows, self.cur.y, &mut |_, _, _, _| {});
                self.cur.y = y;
                self.cur.x = self.cur.x.min(cols - 1);
                self.cur.pending_wrap = false;
                if let Some(s) = self.saved_primary.as_mut() {
                    put(&mut s.cursor, new_cur);
                }
            }
            None => {
                put(&mut self.cur, new_cur);
                if let (Some(s), Some(n)) = (self.saved_primary.as_mut(), new_saved) {
                    put(&mut s.cursor, n);
                }
            }
        }
        self.cols = cols;
        self.rows = rows;
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        let old = self.tabs.len();
        self.tabs.resize(cols, false);
        for (x, stop) in self.tabs.iter_mut().enumerate().skip(old) {
            *stop = x % 8 == 0;
        }
        self.dirty = vec![!0; rows.div_ceil(64)];
        self.last_cell = None;
        self.rewritten = None;
    }

    // ---- tables ----

    fn set_pen_style(&mut self, style: Style, sink: &mut dyn Scrollback) {
        if style == self.cur.pen.style {
            return;
        }
        let old_bg = self.cur.pen.style.bg;
        self.cur.pen.style = style;
        self.cur.pen.id = self.intern_style(style, sink);
        // SGR that changes only the foreground or attributes keeps the erase style: no
        // second lookup (one per coloured cell). Checked against the table, so an erase
        // that once fell back to the default for want of room is looked up again.
        if style.bg == old_bg && self.styles.get(self.cur.pen.erase.style()).bg == style.bg {
            return;
        }
        let erase = Style { bg: style.bg, ..Style::default() };
        let erase_id = if erase == Style::default() { StyleId::DEFAULT } else { self.intern_style(erase, sink) };
        self.cur.pen.erase = Cell::blank(erase_id);
    }

    /// Interns a style. When the table is full even after compaction, half of hot
    /// history moves to the scrollback sink (the warm tier stores styles by value),
    /// so very colourful output cannot make every new style trigger a compaction.
    fn intern_style(&mut self, style: Style, sink: &mut dyn Scrollback) -> StyleId {
        if let Some(id) = self.styles.intern(style) {
            return id;
        }
        if !self.relieve_tables(sink) {
            return StyleId::DEFAULT;
        }
        self.styles.intern(style).unwrap_or(StyleId::DEFAULT)
    }

    fn intern_grapheme(&mut self, s: &str, sink: &mut dyn Scrollback) -> Option<u32> {
        if let Some(i) = self.graphemes.intern(s) {
            return Some(i);
        }
        if !self.relieve_tables(sink) {
            return None;
        }
        self.graphemes.intern(s)
    }

    fn intern_link(&mut self, link: Link, sink: &mut dyn Scrollback) -> u16 {
        if let Some(i) = self.links.intern(link.clone()) {
            return i;
        }
        if !self.relieve_tables(sink) {
            return 0;
        }
        self.links.intern(link).unwrap_or(0)
    }

    /// Called when a table is full: compacts all tables, and if one is still crowded
    /// (the live cells reference too many entries), moves half of hot history to the
    /// scrollback sink, where rows are stored by value, and compacts again. This keeps
    /// tables within budget and stops every new entry from triggering a compaction.
    ///
    /// Returns false without doing anything while the cooldown after a compaction
    /// that left the tables crowded lasts; the caller then drops the new entry.
    fn relieve_tables(&mut self, sink: &mut dyn Scrollback) -> bool {
        if self.compaction_cooldown > 0 {
            self.compaction_cooldown -= 1;
            return false;
        }
        self.compact_tables();
        if self.tables_crowded() {
            let k = self.primary.history_len().div_ceil(2);
            let State { primary, styles, graphemes, links, .. } = self;
            primary.drop_oldest(k, &mut |abs, cells, flags, used| {
                sink.evict(EvictedRow { abs, cells, used, flags, styles, graphemes, links });
            });
            self.compact_tables();
        }
        if self.tables_crowded() {
            // The live cells alone fill the budget (a screen of distinct entries):
            // skip compactions for a while instead of scanning on every character.
            self.compaction_cooldown = COMPACTION_COOLDOWN;
        }
        true
    }

    fn tables_crowded(&self) -> bool {
        self.styles.crowded() || self.graphemes.crowded() || self.links.crowded()
    }

    fn pens_mut(&mut self) -> [Option<&mut Pen>; 3] {
        [
            Some(&mut self.cur.pen),
            self.saved_primary.as_mut().map(|s| &mut s.cursor.pen),
            self.saved_alt.as_mut().map(|s| &mut s.cursor.pen),
        ]
    }

    /// Drops styles, graphemes and links that no cell or pen references, and renumbers cells.
    fn compact_tables(&mut self) {
        self.compactions += 1;
        let mut used_s = vec![false; self.styles.len()];
        let mut used_g = vec![false; self.graphemes.len()];
        let mut used_l = vec![false; self.links.len()];
        let mut mark = |c: Cell| {
            used_s[c.style().0 as usize] = true;
            used_l[c.link() as usize] = true;
            if let Some(g) = c.grapheme_index() {
                used_g[g as usize] = true;
            }
        };
        self.primary.for_each_cell(&mut mark);
        if let Some(a) = &self.alt {
            a.for_each_cell(&mut mark);
        }
        for pen in self.pens_mut().into_iter().flatten() {
            let (id, erase, link) = (pen.id, pen.erase, pen.link);
            mark(Cell::blank(id).with_link(link));
            mark(erase);
        }
        let rs = self.styles.compact(&used_s);
        let rg = self.graphemes.compact(&used_g);
        let rl = self.links.compact(&used_l);
        let remap = |c: Cell| -> Cell {
            let mut c = c.with_style(StyleId(rs[c.style().0 as usize])).with_link(rl[c.link() as usize]);
            if let Some(g) = c.grapheme_index() {
                c = c.with_grapheme(rg[g as usize]);
            }
            c
        };
        self.primary.for_each_cell_mut(|c| *c = remap(*c));
        if let Some(a) = &mut self.alt {
            a.for_each_cell_mut(|c| *c = remap(*c));
        }
        for pen in self.pens_mut().into_iter().flatten() {
            pen.id = StyleId(rs[pen.id.0 as usize]);
            pen.erase = remap(pen.erase);
            pen.link = rl[pen.link as usize];
        }
        self.dirty_all();
    }

    // ---- dispatch ----

    fn execute(&mut self, byte: u8, sink: &mut dyn Scrollback) {
        self.last_cell = None;
        self.join_next = false;
        match byte {
            0x07 => self.events.push(Event::Bell),
            0x08 => self.move_left(1),
            0x09 => self.tab_forward(),
            0x0A..=0x0C => {
                self.linefeed(sink);
                if self.modes.contains(Modes::LINEFEED_NEWLINE) {
                    self.cur.x = 0;
                }
            }
            0x0D => {
                self.cur.x = 0;
                self.cur.pending_wrap = false;
            }
            0x0E => self.charsets.gl = 1,
            0x0F => self.charsets.gl = 0,
            0x84 => self.linefeed(sink),
            0x85 => {
                self.linefeed(sink);
                self.cur.x = 0;
            }
            0x88 => self.tabs[self.cur.x] = true,
            0x8D => self.reverse_index(),
            _ => {}
        }
    }

    fn esc(&mut self, intermediates: &[u8], byte: u8, sink: &mut dyn Scrollback) {
        self.last_cell = None;
        self.join_next = false;
        match (intermediates, byte) {
            ([], b'7') => self.save_cursor(),
            ([], b'8') => self.restore_cursor(),
            ([b'#'], b'8') => self.screen_alignment(),
            ([], b'D') => self.linefeed(sink),
            ([], b'E') => {
                self.linefeed(sink);
                self.cur.x = 0;
            }
            ([], b'H') => self.tabs[self.cur.x] = true,
            ([], b'M') => self.reverse_index(),
            ([], b'c') => {
                self.lift_screen(sink);
                self.full_reset();
            }
            ([], b'=') => self.modes.set(Modes::APP_KEYPAD, true),
            ([], b'>') => self.modes.set(Modes::APP_KEYPAD, false),
            ([b'('], b) => {
                if let Some(cs) = Charset::from_final(b) {
                    self.charsets.g[0] = cs;
                }
            }
            ([b')'], b) => {
                if let Some(cs) = Charset::from_final(b) {
                    self.charsets.g[1] = cs;
                }
            }
            _ => {}
        }
    }

    fn csi(&mut self, params: &Params, inter: &[u8], action: char, sink: &mut dyn Scrollback) {
        self.last_cell = None;
        self.join_next = false;
        let n = |d: u16| usize::from(arg(params, 0, d));
        match (inter, action) {
            ([], '@') => self.insert_chars(n(1)),
            ([], 'A') => self.move_up(n(1)),
            ([], 'B' | 'e') => self.move_down(n(1)),
            ([], 'C' | 'a') => self.move_right(n(1)),
            ([], 'D') => self.move_left(n(1)),
            ([], 'E') => {
                self.move_down(n(1));
                self.cur.x = 0;
            }
            ([], 'F') => {
                self.move_up(n(1));
                self.cur.x = 0;
            }
            ([], 'G' | '`') => self.set_x(n(1) - 1),
            ([], 'H' | 'f') => self.goto(usize::from(arg(params, 1, 1)) - 1, n(1) - 1),
            ([], 'I') => {
                for _ in 0..n(1).min(self.cols) {
                    self.tab_forward();
                }
            }
            ([] | [b'?'], 'J') => self.erase_display(arg(params, 0, 0), sink),
            ([] | [b'?'], 'K') => self.erase_line(arg(params, 0, 0)),
            ([], 'L') => self.insert_lines(n(1)),
            ([], 'M') => self.delete_lines(n(1)),
            ([], 'P') => self.delete_chars(n(1)),
            ([], 'S') => self.scroll_up(n(1), sink),
            ([], 'T') => self.scroll_down(n(1)),
            ([], 'X') => self.erase_chars(n(1)),
            ([], 'Z') => {
                for _ in 0..n(1).min(self.cols) {
                    self.tab_backward();
                }
            }
            ([], 'b') => self.repeat(n(1), sink),
            ([], 'c') if arg(params, 0, 0) == 0 => self.reply(b"\x1b[?62;22c"),
            ([b'>'], 'c') if arg(params, 0, 0) == 0 => self.reply(b"\x1b[>1;10;0c"),
            ([], 'd') => self.set_y(n(1) - 1),
            ([], 'g') => self.clear_tabs(arg(params, 0, 0)),
            ([], 'h' | 'l') => {
                for p in params.iter() {
                    if let Some(m) = ansi_mode(p[0]) {
                        self.modes.set(m, action == 'h');
                    }
                }
            }
            ([b'?'], 'h' | 'l') => {
                for p in params.iter() {
                    self.set_dec_mode(p[0], action == 'h');
                }
            }
            ([], 'm') => {
                let mut style = self.cur.pen.style;
                sgr::apply(&mut style, params);
                self.set_pen_style(style, sink);
            }
            ([], 'n') => match arg(params, 0, 0) {
                5 => self.reply(b"\x1b[0n"),
                6 => {
                    let (top, _) = self.origin_bounds();
                    let (x, y) = (self.cur.x + 1, self.cur.y - top + 1);
                    let _ = write!(self.responses, "\x1b[{y};{x}R");
                }
                _ => {}
            },
            ([], 'r') => self.set_scroll_region(arg(params, 0, 1), arg(params, 1, self.rows as u16)),
            ([], 's') => self.save_cursor(),
            ([], 'u') => self.restore_cursor(),
            ([b'?'], 'u') => {
                let f = self.kitty().current;
                let _ = write!(self.responses, "\x1b[?{f}u");
            }
            ([b'>'], 'u') => {
                let f = arg(params, 0, 0) as u8;
                self.kitty_mut().push(f);
            }
            ([b'<'], 'u') => self.kitty_mut().pop(n(1)),
            ([b'='], 'u') => {
                let f = arg(params, 0, 0) as u8;
                let k = self.kitty_mut();
                match arg(params, 1, 1) {
                    1 => k.current = f,
                    2 => k.current |= f,
                    3 => k.current &= !f,
                    _ => {}
                }
            }
            ([b' '], 'q') => {
                // None: 0, the user's default; Some(blink): what the program asks for.
                let (shape, blink) = match arg(params, 0, 0) {
                    0 => (CursorShape::Block, None),
                    1 => (CursorShape::Block, Some(true)),
                    2 => (CursorShape::Block, Some(false)),
                    3 => (CursorShape::Underline, Some(true)),
                    4 => (CursorShape::Underline, Some(false)),
                    5 => (CursorShape::Bar, Some(true)),
                    6 => (CursorShape::Bar, Some(false)),
                    _ => return,
                };
                self.cursor_shape = shape;
                self.modes.set(Modes::CURSOR_BLINK, blink == Some(true));
                self.modes.set(Modes::CURSOR_STEADY, blink == Some(false));
            }
            ([b'>'], 'q') => {
                let _ = write!(self.responses, "\x1bP>|Ferma {VERSION}\x1b\\");
            }
            ([b'$'], 'p') => self.report_mode(arg(params, 0, 0), false),
            ([b'?', b'$'], 'p') => self.report_mode(arg(params, 0, 0), true),
            ([b'!'], 'p') => self.soft_reset(),
            _ => {}
        }
    }

    fn osc(&mut self, params: &[&[u8]], bell_terminated: bool, sink: &mut dyn Scrollback) {
        let total: usize = params.iter().map(|p| p.len() + 1).sum();
        if total >= OSC_BUFFER {
            return; // truncated by the parser: the payload is incomplete
        }
        let Some(&cmd) = params.first() else { return };
        match cmd {
            b"0" | b"2" => self.events.push(Event::Title(osc::join(&params[1..]))),
            b"7" => {
                if let Some((host, path)) = osc::file_url(&osc::join(&params[1..])) {
                    self.events.push(Event::WorkingDirectory { path, host });
                }
            }
            b"8" => {
                let uri = if params.len() > 2 { osc::join(&params[2..]) } else { String::new() };
                if uri.is_empty() {
                    self.cur.pen.link = 0;
                } else {
                    let id = params.get(1).and_then(|p| p.split(|&b| b == b':').find_map(|kv| kv.strip_prefix(b"id=")));
                    // The parser keeps so many parts between ";" and drops the rest without a word:
                    // half an address is no address.
                    if params.len() >= OSC_PARTS
                        || uri.len() > MAX_URI_BYTES
                        || id.is_some_and(|i| i.len() > MAX_LINK_ID_BYTES)
                    {
                        self.cur.pen.link = 0; // oversized link: show the text without it
                    } else {
                        let link = Link { id: id.map(|i| String::from_utf8_lossy(i).into()), uri: uri.into() };
                        self.cur.pen.link = self.intern_link(link, sink);
                    }
                }
            }
            b"9" => {
                // OSC 9;4 is ConEmu progress, not a notification (FR-TAB-17).
                if params.get(1) == Some(&&b"4"[..]) {
                    if let Some(p) = osc::progress(&params[2..]) {
                        self.tell_progress(p);
                    }
                } else if params.len() > 1 {
                    self.events.push(Event::Notification { title: String::new(), body: osc::join(&params[1..]) });
                }
            }
            b"777" => {
                if params.get(1).is_some_and(|p| *p == b"notify") {
                    let title = params.get(2).map(|t| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
                    let body = if params.len() > 3 { osc::join(&params[3..]) } else { String::new() };
                    self.events.push(Event::Notification { title, body });
                }
            }
            // FR-HIS-8: shell integration marks a prompt (A), the start of the command's
            // output (C) and its end with the exit code (D); B (end of prompt) is not needed.
            b"133" => match params.get(1).and_then(|p| p.first()) {
                Some(b'A') => {
                    self.place_prompt(false);
                    if self.cur.pending_wrap && self.modes.contains(Modes::AUTOWRAP) {
                        // Output filled its last row: the prompt starts on the next one. An A
                        // again before any character is the same prompt.
                        if !self.prompt_at_wrap {
                            self.prompt_at_wrap = true;
                            self.clear_current();
                            self.events.push(Event::Prompt);
                        }
                    } else {
                        self.mark_prompt(true);
                    }
                }
                Some(b'C') => {
                    // A prompt that printed nothing yet: it is here.
                    self.place_prompt(true);
                    // Where its output begins: the cursor's row now (the line after the command
                    // typed). Also when its prompt has no mark (redrawn after Ctrl+L without an
                    // A). Every C: one whose D never came (exec zsh, a nested shell) gives way.
                    if !self.modes.contains(Modes::ALT_SCREEN) {
                        let row = self.primary.history_len() + self.cur.y;
                        self.output_row = Some(self.primary.first_abs() + row as u64);
                        self.command_starts += 1;
                    }
                    if self.mark_command(None) {
                        self.events.push(Event::CommandStart);
                    }
                }
                Some(b'D') => {
                    self.place_prompt(true);
                    let code =
                        params.get(2).and_then(|p| std::str::from_utf8(p).ok()).and_then(|s| s.parse::<i32>().ok());
                    // Its output: from its C to the cursor now (its row too when the output did
                    // not end the line). Also when its prompt went to the history with a long
                    // output, and so gets no mark.
                    if !self.modes.contains(Modes::ALT_SCREEN)
                        && let Some(from) = self.output_row.take()
                    {
                        let row = self.primary.first_abs() + (self.primary.history_len() + self.cur.y) as u64;
                        let end = row + u64::from(self.cur.x > 0);
                        self.last_output = Some((from, end.max(from)));
                    }
                    if self.mark_command(Some(code.is_some_and(|c| c != 0))) {
                        self.events.push(Event::CommandEnd(code));
                    }
                }
                _ => {}
            },
            b"52" => {
                // Reading the clipboard is never allowed (NFR-SEC-3).
                if let Some(data) = params.get(2).filter(|d| **d != b"?")
                    && let Some(bytes) = osc::base64_decode(data)
                {
                    self.events.push(Event::ClipboardWrite(bytes));
                }
            }
            b"10" | b"11" | b"12" => {
                // Each further part is for the next number: `10;?;?` asks for the text and the
                // background.
                let colors = [self.config.foreground, self.config.background, self.config.cursor];
                let from = usize::from(cmd[1] - b'0');
                let end = if bell_terminated { "\x07" } else { "\x1b\\" };
                for (i, _) in params[1..].iter().enumerate().filter(|(_, p)| **p == b"?") {
                    let Some([r, g, b]) = colors.get(from + i) else { break };
                    let num = 10 + from + i;
                    let _ = write!(self.responses, "\x1b]{num};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}");
                }
            }
            _ => {}
        }
    }
}

/// Parts of an OSC between ";" the parser keeps (`vte`, MAX_OSC_PARAMS).
const OSC_PARTS: usize = 16;
/// The first character `State::join_emoji` looks at: the letters of flags, then the skin tones.
const FIRST_FLAG: char = '\u{1F1E6}';

/// Clears the halves of wide characters that writing `width` cells at `x` would split.
#[inline]
fn clear_wide_overlap(row: &mut [Cell], x: usize, width: usize) {
    if row[x].kind() == CellKind::WideTail && x > 0 {
        row[x - 1] = Cell::blank(row[x - 1].style());
    }
    let last = (x + width).min(row.len()) - 1;
    if row[last].kind() == CellKind::Wide && last + 1 < row.len() {
        row[last + 1] = Cell::blank(row[last + 1].style());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Color;

    /// A screen full of distinct clusters keeps the grapheme table at its budget;
    /// refused inserts must not each pay for a full compaction.
    #[test]
    fn saturated_tables_do_not_compact_on_every_character() {
        let mut t = Terminal::new(200, 60, Config { max_history: 0, ..Config::default() });
        let marks = ['\u{300}', '\u{301}', '\u{302}', '\u{303}', '\u{304}', '\u{306}', '\u{307}', '\u{308}'];
        let mut s = String::new();
        let n = 100_000u32;
        for i in 0..n {
            s.push('a');
            for k in 0..6 {
                s.push(marks[((i >> (3 * k)) & 7) as usize]);
            }
            // Pad to 63 bytes: 12 000 cells of these far exceed the table budget.
            for _ in 0..25 {
                s.push('\u{30A}');
            }
        }
        t.advance(s.as_bytes(), &mut NoScrollback);
        // At most one compaction (a scan of the live cells) per KiB of input: linear cost.
        let budget = (s.len() / 1024) as u64;
        assert!(t.st.compactions <= budget, "{} compactions for {n} clusters, budget {budget}", t.st.compactions);
        assert!(t.graphemes().heap_bytes() <= 512 * 1024);
    }

    /// A combining mark that triggers compaction must not leave the cell with ids
    /// from before the renumbering.
    #[test]
    fn combine_rereads_cell_after_compaction() {
        let mut t = Terminal::new(10, 2, Config { max_history: 0, ..Config::default() });
        // Dead styles before the live one, so compaction renumbers it.
        for i in 0..100u8 {
            t.st.styles.intern(Style { fg: Color::rgb(i, 0, 0), ..Style::default() }).unwrap();
        }
        t.advance("\x1b[38;5;1me\u{301}".as_bytes(), &mut NoScrollback);
        let before = t.row(0)[0].style();
        assert!(before.0 > 100);
        // Fill the grapheme table with dead clusters until it refuses new ones.
        let mut n = 0u32;
        while t.st.graphemes.intern(&format!("x{n:0>40}")).is_some() {
            n += 1;
        }
        for b in b'!'..=b'~' {
            let _ = t.st.graphemes.intern(std::str::from_utf8(&[b]).unwrap());
        }
        assert!(t.st.graphemes.intern("e\u{301}\u{302}").is_none(), "the table has no room left");
        // The next combining mark must compact, then re-read the renumbered cell.
        t.advance("\u{302}".as_bytes(), &mut NoScrollback);
        let cell = t.row(0)[0];
        assert_ne!(cell.style(), before, "style ids were renumbered");
        assert_eq!(t.styles().get(cell.style()).fg, Color::indexed(1));
        assert_eq!(t.graphemes().get(cell.grapheme_index().unwrap()), "e\u{301}\u{302}");
    }
}
