//! Screen updates (`ScreenFull` and `ScreenDiff` in docs/architecture.md, 5.2)
//! and the client-side mirror that applies them.
//!
//! Layout of the payload:
//! session u32 | flags u8 (1 full, 2 reset tables) | cols u16 | rows u16 |
//! cursor x u16, y u16, flags u8 (1 visible, 2 blinking), shape u8 | modes u32 | kitty u8 |
//! history u64 | offset u64 | first absolute row u64 |
//! style base u32, count u32, 16 bytes each |
//! grapheme base u32, count u32, (u16 len, UTF-8) each |
//! link base u32, count u32, (u16 uri len, uri, u16 id len or 0xFFFF, id) each |
//! row count u16, (y u16, flags u8, cols x 8 bytes cells) each.

use ferma_core::{Attrs, Cell, Color, CursorShape, CursorView, Link, Modes, RowFlags, Style, StyleId, Terminal};

use crate::msg::SCREEN_TYPE;
use crate::wire::*;

/// Largest screen accepted in an update (the daemon clamps sizes to the same).
pub const MAX_COLS: u16 = 1000;
pub const MAX_ROWS: u16 = 500;

const FULL: u8 = 1;
const RESET_TABLES: u8 = 2;
const STYLE_BYTES: usize = 16;

/// What a client already holds of the session tables (see `Terminal::table_epoch`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableMark {
    valid: bool,
    epoch: u64,
    styles: u32,
    graphemes: u32,
    links: u32,
}

impl TableMark {
    /// Forget everything: the next update sends the tables from the start.
    pub fn reset(&mut self) {
        self.valid = false;
    }
}

/// The row of the view at `y` when the view is scrolled `offset` rows back.
pub fn view_row(term: &Terminal, offset: usize, y: usize) -> (&[Cell], RowFlags) {
    let h = term.history_len();
    let offset = offset.min(h);
    let logical = h - offset + y;
    if logical < h {
        // History rows carry only the marks of commands (FR-HIS-8): the window draws them.
        (term.history_row(logical), term.history_row_flags(logical).intersection(RowFlags::MARKS))
    } else {
        (term.row(logical - h), term.row_flags(logical - h))
    }
}

/// What the client is told about the view: rows above the screen in all tiers,
/// how far it is scrolled back, and the absolute number of the oldest row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewInfo {
    pub history: usize,
    pub offset: usize,
    pub first_abs: u64,
    /// Modes and kitty flags of the live session: a view of deep history is drawn
    /// from a scratch screen, but keys and pastes still go to the live program.
    pub modes: Modes,
    pub kitty: u8,
}

impl ViewInfo {
    /// Only the terminal's own (hot) history.
    pub fn hot(term: &Terminal, offset: usize) -> ViewInfo {
        ViewInfo {
            history: term.history_len(),
            offset: offset.min(term.history_len()),
            first_abs: term.first_abs_row(),
            modes: term.modes(),
            kitty: term.kitty_keyboard_flags(),
        }
    }
}

/// Appends one `Screen` frame with the given view rows of `term`.
///
/// Rows come from `term` scrolled back by `source_offset` (0 when `term` is a
/// scratch screen built from deeper history); the header carries `view`.
#[allow(clippy::too_many_arguments)]
pub fn encode_screen(
    out: &mut Vec<u8>,
    session: u32,
    term: &Terminal,
    source_offset: usize,
    view: ViewInfo,
    rows: impl Iterator<Item = usize>,
    full: bool,
    mark: &mut TableMark,
) {
    let offset = source_offset;
    let start = begin_frame(out, SCREEN_TYPE);
    // A mark ahead of the tables (a terminal replaced after a panic) also starts over.
    let behind = term.styles().len() < mark.styles as usize
        || term.graphemes().len() < mark.graphemes as usize
        || term.links().len() < mark.links as usize;
    let reset = full || !mark.valid || mark.epoch != term.table_epoch() || behind;
    if reset {
        *mark = TableMark { valid: true, epoch: term.table_epoch(), ..TableMark::default() };
    }
    put_u32(out, session);
    put_u8(out, if full { FULL } else { 0 } | if reset { RESET_TABLES } else { 0 });
    let (cols, nrows) = (term.cols(), term.rows());
    put_u16(out, cols as u16);
    put_u16(out, nrows as u16);
    let c = term.cursor();
    let offset = offset.min(term.history_len());
    // Scrolled back: the cursor row moves down by the offset; off screen when past the bottom.
    let cy = c.y + view.offset;
    let visible = c.visible && cy < nrows;
    put_u16(out, c.x as u16);
    put_u16(out, cy.min(nrows - 1) as u16);
    put_u8(out, visible as u8 | (c.blinking as u8) << 1);
    put_u8(
        out,
        match c.shape {
            CursorShape::Block => 0,
            CursorShape::Underline => 1,
            CursorShape::Bar => 2,
        },
    );
    put_u32(out, view.modes.raw());
    put_u8(out, view.kitty);
    put_u64(out, view.history as u64);
    put_u64(out, view.offset as u64);
    put_u64(out, view.first_abs);

    let styles = term.styles();
    put_u32(out, mark.styles);
    put_u32(out, styles.len() as u32 - mark.styles);
    for i in mark.styles as usize..styles.len() {
        let s = styles.get(StyleId(i as u16));
        put_u32(out, s.fg.raw());
        put_u32(out, s.bg.raw());
        put_u32(out, s.underline_color.raw());
        put_u16(out, s.attrs.raw());
        put_u16(out, 0);
    }
    mark.styles = styles.len() as u32;

    let g = term.graphemes();
    put_u32(out, mark.graphemes);
    put_u32(out, g.len() as u32 - mark.graphemes);
    for i in mark.graphemes as usize..g.len() {
        put_short_str(out, g.get(i as u32));
    }
    mark.graphemes = g.len() as u32;

    let links = term.links();
    put_u32(out, mark.links);
    put_u32(out, links.len() as u32 - mark.links);
    for i in mark.links as usize..links.len() {
        match links.get(i as u16) {
            Some(l) => {
                put_short_str(out, &l.uri);
                match &l.id {
                    Some(id) => put_short_str(out, id),
                    None => put_u16(out, u16::MAX),
                }
            }
            None => {
                put_u16(out, 0);
                put_u16(out, u16::MAX);
            }
        }
    }
    mark.links = links.len() as u32;

    let count_at = out.len();
    put_u16(out, 0);
    let mut count = 0u16;
    let mut emit = |out: &mut Vec<u8>, y: usize| {
        let (cells, flags) = view_row(term, offset, y);
        put_u16(out, y as u16);
        put_u8(out, flags.raw());
        for c in cells {
            put_u64(out, c.raw());
        }
        count += 1;
    };
    if full {
        for y in 0..nrows {
            emit(out, y);
        }
    } else {
        for y in rows.filter(|&y| y < nrows) {
            emit(out, y);
        }
    }
    out[count_at..count_at + 2].copy_from_slice(&count.to_le_bytes());
    end_frame(out, start);
}

/// A decoded screen update borrowing the frame.
#[derive(Clone, Copy, Debug)]
pub struct ScreenUpdate<'a> {
    raw: &'a [u8],
    pub session: u32,
    pub full: bool,
    pub reset_tables: bool,
    pub cols: u16,
    pub rows: u16,
    pub cursor: CursorView,
    pub modes: Modes,
    pub kitty_flags: u8,
    pub history: u64,
    pub offset: u64,
    /// Absolute number of the oldest hot history row; with `history` and `offset`
    /// it gives the absolute row of every view row (selection, `Copy`).
    pub first_abs: u64,
    style_base: u32,
    styles: &'a [u8],
    grapheme_base: u32,
    grapheme_count: u32,
    graphemes: &'a [u8],
    link_base: u32,
    link_count: u32,
    links: &'a [u8],
    row_count: u16,
    row_data: &'a [u8],
}

impl<'a> ScreenUpdate<'a> {
    pub(crate) fn decode(d: &mut Dec<'a>) -> Result<Self> {
        let raw = d.rest();
        *d = Dec::new(raw);
        let session = d.u32()?;
        let flags = d.u8()?;
        let (cols, rows) = (d.u16()?, d.u16()?);
        // The daemon never makes screens larger than this; a client must not be
        // talked into allocating more.
        if cols == 0 || rows == 0 || cols > MAX_COLS || rows > MAX_ROWS {
            return Err(ProtoError::BadValue);
        }
        let (x, y, cflags, shape) = (d.u16()?, d.u16()?, d.u8()?, d.u8()?);
        let cursor = CursorView {
            x: x.min(cols - 1) as usize,
            y: y.min(rows - 1) as usize,
            visible: cflags & 1 != 0,
            blinking: cflags & 2 != 0,
            shape: match shape {
                1 => CursorShape::Underline,
                2 => CursorShape::Bar,
                _ => CursorShape::Block,
            },
        };
        let modes = Modes::from_raw(d.u32()?);
        let kitty_flags = d.u8()?;
        let (history, offset, first_abs) = (d.u64()?, d.u64()?, d.u64()?);
        let style_base = d.u32()?;
        let style_count = d.u32()?;
        let styles = d.raw(style_count as usize * STYLE_BYTES)?;
        let grapheme_base = d.u32()?;
        let grapheme_count = d.u32()?;
        let g_start = d.rest();
        let mut gd = Dec::new(g_start);
        for _ in 0..grapheme_count {
            gd.short_str()?;
        }
        let g_len = g_start.len() - gd.rest().len();
        let graphemes = &g_start[..g_len];
        let mut d2 = Dec::new(&g_start[g_len..]);
        let link_base = d2.u32()?;
        let link_count = d2.u32()?;
        let l_start = d2.rest();
        let mut ld = Dec::new(l_start);
        for _ in 0..link_count {
            ld.short_str()?;
            let n = ld.u16()?;
            if n != u16::MAX {
                std::str::from_utf8(ld.raw(n as usize)?).map_err(|_| ProtoError::BadUtf8)?;
            }
        }
        let l_len = l_start.len() - ld.rest().len();
        let links = &l_start[..l_len];
        let mut d3 = Dec::new(&l_start[l_len..]);
        let row_count = d3.u16()?;
        let row_data = d3.rest();
        if row_data.len() != row_count as usize * (3 + cols as usize * 8) {
            return Err(ProtoError::Truncated);
        }
        Ok(ScreenUpdate {
            raw,
            session,
            full: flags & FULL != 0,
            reset_tables: flags & RESET_TABLES != 0,
            cols,
            rows,
            cursor,
            modes,
            kitty_flags,
            history,
            offset,
            first_abs,
            style_base,
            styles,
            grapheme_base,
            grapheme_count,
            graphemes,
            link_base,
            link_count,
            links,
            row_count,
            row_data,
        })
    }

    pub(crate) fn encode_raw(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.raw);
    }

    pub fn styles(&self) -> impl Iterator<Item = Style> + 'a {
        self.styles.as_chunks::<STYLE_BYTES>().0.iter().map(|b| Style {
            fg: Color::from_raw(u32::from_le_bytes(b[0..4].try_into().unwrap())),
            bg: Color::from_raw(u32::from_le_bytes(b[4..8].try_into().unwrap())),
            underline_color: Color::from_raw(u32::from_le_bytes(b[8..12].try_into().unwrap())),
            attrs: Attrs::from_raw(u16::from_le_bytes(b[12..14].try_into().unwrap())),
        })
    }

    pub fn graphemes(&self) -> impl Iterator<Item = &'a str> + 'a {
        let mut d = Dec::new(self.graphemes);
        (0..self.grapheme_count).map(move |_| d.short_str().unwrap_or(""))
    }

    pub fn links(&self) -> impl Iterator<Item = Link> + 'a {
        let mut d = Dec::new(self.links);
        (0..self.link_count).map(move |_| {
            let uri = d.short_str().unwrap_or("");
            let n = d.u16().unwrap_or(u16::MAX);
            let id =
                if n == u16::MAX { None } else { d.raw(n as usize).ok().and_then(|b| std::str::from_utf8(b).ok()) };
            Link { uri: uri.into(), id: id.map(Into::into) }
        })
    }

    /// Rows: (y, flags, cells as little-endian u64).
    pub fn rows_iter(&self) -> impl Iterator<Item = (usize, RowFlags, &'a [u8])> + 'a {
        let width = 3 + self.cols as usize * 8;
        self.row_data
            .chunks_exact(width)
            .map(|r| (u16::from_le_bytes([r[0], r[1]]) as usize, RowFlags::from_raw(r[2]), &r[3..]))
    }

    pub fn row_count(&self) -> usize {
        self.row_count as usize
    }
}

/// The client copy of one session screen: cells, tables, cursor, modes.
/// Its memory depends on the screen size and the tables, not on history (NFR-MEM-6).
#[derive(Default)]
pub struct Mirror {
    pub session: u32,
    pub cols: usize,
    pub rows: usize,
    cells: Vec<Cell>,
    flags: Vec<RowFlags>,
    pub styles: Vec<Style>,
    pub graphemes: Vec<Box<str>>,
    pub links: Vec<Link>,
    pub cursor: CursorView,
    pub modes: Modes,
    pub kitty_flags: u8,
    pub history: usize,
    pub offset: usize,
    pub first_abs: u64,
    /// Rows changed by the last applied updates; the renderer clears it.
    pub dirty: Vec<bool>,
}

impl Mirror {
    /// Applies an update. A diff for a screen of another size is rejected.
    pub fn apply(&mut self, u: &ScreenUpdate<'_>) -> Result<()> {
        let (cols, rows) = (u.cols as usize, u.rows as usize);
        if (cols, rows) != (self.cols, self.rows) || u.session != self.session {
            if !u.full {
                return Err(ProtoError::BadValue);
            }
            self.session = u.session;
            self.cols = cols;
            self.rows = rows;
            self.cells.clear();
            self.cells.resize(cols * rows, Cell::EMPTY);
            self.flags.clear();
            self.flags.resize(rows, RowFlags::default());
            self.dirty.clear();
            self.dirty.resize(rows, true);
        }
        if u.reset_tables {
            self.styles.clear();
            self.graphemes.clear();
            self.links.clear();
        }
        self.styles.truncate(u.style_base as usize);
        self.styles.extend(u.styles());
        self.graphemes.truncate(u.grapheme_base as usize);
        self.graphemes.extend(u.graphemes().map(Into::into));
        self.links.truncate(u.link_base as usize);
        self.links.extend(u.links());
        for (y, flags, data) in u.rows_iter() {
            if y >= rows {
                return Err(ProtoError::BadValue);
            }
            let row = &mut self.cells[y * cols..(y + 1) * cols];
            for (cell, b) in row.iter_mut().zip(data.as_chunks::<8>().0) {
                *cell = Cell::from_raw(u64::from_le_bytes(*b));
            }
            self.flags[y] = flags;
            self.dirty[y] = true;
        }
        if self.cursor != u.cursor {
            let old = self.cursor.y;
            if old < rows {
                self.dirty[old] = true;
            }
            self.dirty[u.cursor.y] = true;
        }
        self.cursor = u.cursor;
        self.modes = u.modes;
        self.kitty_flags = u.kitty_flags;
        self.history = u.history as usize;
        self.offset = u.offset as usize;
        self.first_abs = u.first_abs;
        Ok(())
    }

    pub fn row(&self, y: usize) -> &[Cell] {
        &self.cells[y * self.cols..(y + 1) * self.cols]
    }

    /// Absolute row number of view row `y`.
    pub fn abs_row(&self, y: usize) -> u64 {
        self.first_abs + (self.history - self.offset.min(self.history) + y) as u64
    }

    /// View row of an absolute row, if it is on screen.
    pub fn view_row(&self, abs: u64) -> Option<usize> {
        let top = self.abs_row(0);
        (abs >= top && abs < top + self.rows as u64).then(|| (abs - top) as usize)
    }

    pub fn row_flags(&self, y: usize) -> RowFlags {
        self.flags[y]
    }

    /// Style of a cell; unknown ids (a desynchronised table) fall back to the default.
    pub fn style(&self, cell: Cell) -> Style {
        self.styles.get(cell.style().0 as usize).copied().unwrap_or_default()
    }

    pub fn link(&self, cell: Cell) -> Option<&Link> {
        match cell.link() {
            0 => None,
            i => self.links.get(i as usize),
        }
    }

    /// Text of a cell: a character, a cluster or nothing.
    pub fn text(&self, cell: Cell, out: &mut String) {
        match cell.grapheme_index() {
            Some(g) => out.push_str(self.graphemes.get(g as usize).map_or("\u{FFFD}", |s| s)),
            None => {
                if let Some(c) = cell.char() {
                    out.push(c);
                }
            }
        }
    }

    pub fn row_text(&self, y: usize) -> String {
        let mut s = String::new();
        for &c in self.row(y) {
            if c.kind() == ferma_core::CellKind::WideTail {
                continue;
            }
            if c.is_empty() {
                s.push(' ');
            } else {
                self.text(c, &mut s);
            }
        }
        s.trim_end().to_string()
    }

    /// Heap bytes held, for stats.
    pub fn heap_bytes(&self) -> usize {
        self.cells.capacity() * 8
            + self.styles.capacity() * 16
            + self.graphemes.iter().map(|g| g.len() + 16).sum::<usize>()
    }
}
