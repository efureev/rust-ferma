//! Snapshot of a terminal for handing a session to a new `fermad` (FR-SES-10).
//!
//! The screens travel as terminal output — text, SGR, OSC 8, cursor moves — so a newer
//! core replays them whatever its cells look like inside; the rest of the state is a
//! short versioned header. `Terminal::restore` feeds the output to a fresh terminal and
//! sets the rest. Lost on the way: a sequence half-parsed at the moment of the snapshot
//! (the daemon snapshots between reads, see `Terminal::at_rest`) and the link of an
//! erased cell.

use std::io::Write;

use unicode_width::UnicodeWidthChar;

use super::{Config, CursorShape, Modes};
use super::{Cursor, KittyStack, Saved, Scrollback, State, Terminal};
use crate::cell::{Cell, CellKind};
use crate::charset::{Charset, Charsets};
use crate::grid::{Grid, RowFlags};
use crate::style::{Attrs, Color, ColorKind, Style, StyleId, UnderlineStyle};

const MAGIC: &[u8; 4] = b"FRMS";
/// Version of the snapshot layout; a newer core reads every older one. 2: the state of the
/// command marks (FR-HIS-8) at the end; 3: with the row of the current prompt (now a flag of
/// the row, which travels with the flags: written empty, read from older writers).
pub const SNAPSHOT_FORMAT: u8 = 3;
const FORMAT: u8 = SNAPSHOT_FORMAT;

/// SGR that sets exactly `style`, starting from a reset.
pub(crate) fn write_sgr(out: &mut Vec<u8>, s: &Style) {
    out.extend_from_slice(b"\x1b[0");
    for (flag, code) in [
        (Attrs::BOLD, 1),
        (Attrs::DIM, 2),
        (Attrs::ITALIC, 3),
        (Attrs::BLINK, 5),
        (Attrs::INVERSE, 7),
        (Attrs::HIDDEN, 8),
        (Attrs::STRIKE, 9),
    ] {
        if s.attrs.contains(flag) {
            let _ = write!(out, ";{code}");
        }
    }
    match s.attrs.underline() {
        UnderlineStyle::None => {}
        UnderlineStyle::Single => out.extend_from_slice(b";4"),
        UnderlineStyle::Double => out.extend_from_slice(b";4:2"),
        UnderlineStyle::Curly => out.extend_from_slice(b";4:3"),
        UnderlineStyle::Dotted => out.extend_from_slice(b";4:4"),
        UnderlineStyle::Dashed => out.extend_from_slice(b";4:5"),
    }
    color(out, s.fg, 3);
    color(out, s.bg, 4);
    if s.underline_color != Color::DEFAULT {
        color(out, s.underline_color, 5);
    }
    out.push(b'm');
}

fn color(out: &mut Vec<u8>, c: Color, base: u8) {
    match c.kind() {
        ColorKind::Default => {}
        ColorKind::Indexed(i) => {
            let _ = write!(out, ";{base}8;5;{i}");
        }
        ColorKind::Rgb(r, g, b) => {
            let _ = write!(out, ";{base}8;2;{r};{g};{b}");
        }
    }
}

fn write_link(out: &mut Vec<u8>, st: &State, link: u16) {
    out.extend_from_slice(b"\x1b]8;");
    if let Some(l) = st.links.get(link).filter(|_| link != 0) {
        if let Some(id) = &l.id {
            out.extend_from_slice(b"id=");
            out.extend_from_slice(id.as_bytes());
        }
        out.push(b';');
        out.extend_from_slice(l.uri.as_bytes());
    } else {
        out.push(b';');
    }
    out.extend_from_slice(b"\x1b\\");
}

/// Blank cells whose style erasing cannot make (more than a background): row, column,
/// count, style. Restored by hand after the output is replayed.
type Patches = Vec<(usize, usize, usize, StyleId)>;

/// Erasing (BCE) leaves blanks with the background of the pen and nothing else.
fn erasable(s: &Style) -> bool {
    s.fg == Color::DEFAULT && s.underline_color == Color::DEFAULT && s.attrs.raw() == 0
}

/// The output that draws `rows` of `grid` (logical indices) as they are: rows follow
/// each other with CR LF (so the earlier ones scroll into history) or, for a screen
/// without history, each starts with a cursor move to its line.
fn write_rows(out: &mut Vec<u8>, st: &State, grid: &Grid, count: usize, sequential: bool) -> Patches {
    let mut patches = Patches::new();
    for i in 0..count {
        out.extend_from_slice(b"\x1b[0m\x1b]8;;\x1b\\");
        if sequential {
            if i > 0 {
                out.extend_from_slice(b"\r\n");
            }
        } else {
            let _ = write!(out, "\x1b[{};1H", i + 1);
        }
        let (mut style, mut link) = (StyleId::DEFAULT, 0u16);
        let mut skip = 0usize;
        // The last character printed was ZWJ: the next one would join its cell.
        let mut joins = false;
        // The first character of the cell before and whether it is alone there: a skin tone or a
        // letter of a flag in a cell of its own would go into it (FR-VT-9).
        let mut before: Option<(char, bool)> = None;
        let row = grid.row(i);
        let mut x = 0;
        while x < row.len() {
            let cell = row[x];
            let text = cell.grapheme_index().map(|g| st.graphemes.get(g));
            let ch = cell.char();
            if cell.kind() == CellKind::WideTail {
                // Covered by the wide character before it; a stray tail is skipped.
                if x == 0 || row[x - 1].kind() != CellKind::Wide {
                    skip += 1;
                }
                x += 1;
                continue;
            }
            if text.is_none() && ch.is_none() {
                if cell.style() == StyleId::DEFAULT {
                    skip += 1;
                    x += 1;
                    continue;
                }
                // Blanks erased with a background: as many as share the style.
                let n = row[x..].iter().take_while(|c| c.is_empty() && c.style() == cell.style()).count().max(1);
                if !erasable(st.styles.get(cell.style())) {
                    patches.push((i, x, n, cell.style()));
                    skip += n;
                    x += n;
                    continue;
                }
                if skip > 0 {
                    let _ = write!(out, "\x1b[{skip}C");
                    skip = 0;
                }
                if cell.style() != style {
                    style = cell.style();
                    write_sgr(out, st.styles.get(style));
                }
                let _ = write!(out, "\x1b[{n}X\x1b[{n}C");
                joins = false;
                before = None;
                x += n;
                continue;
            }
            if skip > 0 {
                let _ = write!(out, "\x1b[{skip}C");
                skip = 0;
                joins = false;
                before = None;
            }
            let first = text.and_then(|t| t.chars().next()).or(ch).unwrap_or(' ');
            joins |= before.is_some_and(|(b, alone)| crate::find::joins(b, alone, first).is_some());
            before = Some((first, text.is_none()));
            if cell.style() != style || joins || first.width() == Some(0) {
                // Any CSI ends joining; the same SGR again changes nothing else.
                style = cell.style();
                write_sgr(out, st.styles.get(style));
            }
            if cell.link() != link {
                link = cell.link();
                write_link(out, st, link);
            }
            joins = text.is_some_and(|t| t.ends_with('\u{200d}')) || ch == Some('\u{200d}');
            match text {
                Some(t) => out.extend_from_slice(t.as_bytes()),
                None => {
                    let mut b = [0u8; 4];
                    out.extend_from_slice(ch.unwrap_or(' ').encode_utf8(&mut b).as_bytes());
                }
            }
            x += 1;
        }
    }
    out.extend_from_slice(b"\x1b[0m\x1b]8;;\x1b\\");
    patches
}

fn put_patches(out: &mut Vec<u8>, st: &State, patches: &Patches) {
    out.extend_from_slice(&(patches.len() as u32).to_le_bytes());
    for &(row, col, n, style) in patches {
        out.extend_from_slice(&(row as u32).to_le_bytes());
        put_u16(out, col);
        put_u16(out, n);
        let mut sgr = Vec::new();
        write_sgr(&mut sgr, st.styles.get(style));
        put_bytes(out, &sgr);
    }
}

/// The SGR and OSC 8 that make the pen of a cursor.
fn pen_bytes(st: &State, c: &Cursor) -> Vec<u8> {
    let mut out = Vec::new();
    write_sgr(&mut out, &c.pen.style);
    write_link(&mut out, st, c.pen.link);
    out
}

fn put_u16(out: &mut Vec<u8>, v: usize) {
    out.extend_from_slice(&(v.min(u16::MAX as usize) as u16).to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
}

fn charset_byte(c: Charset) -> u8 {
    match c {
        Charset::Ascii => 0,
        Charset::DecSpecial => 1,
    }
}

fn put_charsets(out: &mut Vec<u8>, c: &Charsets) {
    out.extend_from_slice(&[charset_byte(c.g[0]), charset_byte(c.g[1]), c.gl as u8]);
}

fn put_cursor(out: &mut Vec<u8>, st: &State, c: &Cursor) {
    put_u16(out, c.x);
    put_u16(out, c.y);
    out.push(u8::from(c.pending_wrap));
    put_bytes(out, &pen_bytes(st, c));
}

fn put_saved(out: &mut Vec<u8>, st: &State, s: &Option<Saved>) {
    match s {
        None => out.push(0),
        Some(s) => {
            out.push(1);
            put_cursor(out, st, &s.cursor);
            out.push(u8::from(s.origin));
            put_charsets(out, &s.charsets);
        }
    }
}

fn put_kitty(out: &mut Vec<u8>, k: &KittyStack) {
    out.push(k.current);
    out.push(k.len as u8);
    out.extend_from_slice(&k.stack);
}

impl Terminal {
    /// The parser holds no half-read sequence or character: a snapshot now loses nothing.
    pub fn at_rest(&self) -> bool {
        self.ground && self.carry_len == 0
    }

    /// Everything [`Terminal::restore`] needs to rebuild this terminal (FR-SES-10).
    pub fn snapshot(&self) -> Vec<u8> {
        let st = &self.st;
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(FORMAT);
        put_u16(&mut out, st.cols);
        put_u16(&mut out, st.rows);
        out.extend_from_slice(&st.primary.first_abs().to_le_bytes());
        // Primary screen with its hot history, oldest row first.
        let n = st.primary.history_len() + st.rows;
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend((0..n).map(|i| st.primary.flags(i).raw()));
        let mut content = Vec::new();
        let patches = write_rows(&mut content, st, &st.primary, n, true);
        put_bytes(&mut out, &content);
        put_patches(&mut out, st, &patches);
        match &st.alt {
            None => out.push(0),
            Some(alt) => {
                out.push(1);
                out.extend((0..st.rows).map(|i| alt.flags(i).raw()));
                let mut content = Vec::new();
                let patches = write_rows(&mut content, st, alt, st.rows, false);
                put_bytes(&mut out, &content);
                put_patches(&mut out, st, &patches);
            }
        }
        put_cursor(&mut out, st, &st.cur);
        put_saved(&mut out, st, &st.saved_primary);
        put_saved(&mut out, st, &st.saved_alt);
        out.extend_from_slice(&st.modes.raw().to_le_bytes());
        out.push(match st.cursor_shape {
            CursorShape::Block => 0,
            CursorShape::Underline => 1,
            CursorShape::Bar => 2,
        });
        put_u16(&mut out, st.scroll_top);
        put_u16(&mut out, st.scroll_bottom);
        put_u16(&mut out, st.tabs.len());
        out.extend(st.tabs.iter().map(|&t| u8::from(t)));
        put_charsets(&mut out, &st.charsets);
        put_kitty(&mut out, &st.kitty[0]);
        put_kitty(&mut out, &st.kitty[1]);
        out.extend_from_slice(&st.last_char.map_or(0, |c| c as u32).to_le_bytes());
        // Where a combining mark or a character after ZWJ would join.
        match st.last_cell {
            None => out.push(0),
            Some((x, y)) => {
                out.push(1);
                put_u16(&mut out, x);
                put_u16(&mut out, y);
            }
        }
        out.push(u8::from(st.join_next));
        // The held back start of a UTF-8 character.
        put_bytes(&mut out, &self.carry[..self.carry_len]);
        // Format 3: a prompt waiting for its row, and the row of the current prompt.
        out.push(u8::from(st.prompt_at_wrap));
        out.extend_from_slice(&u64::MAX.to_le_bytes());
        out
    }

    /// A terminal rebuilt from [`Terminal::snapshot`]; rows that do not fit the hot
    /// history of `config` go to `sink`. None for a snapshot this core cannot read.
    pub fn restore<S: Scrollback>(config: Config, snap: &[u8], sink: &mut S) -> Option<Terminal> {
        let mut r = Reader(snap);
        if r.take(4)? != MAGIC {
            return None;
        }
        let format = r.u8()?;
        if format == 0 || format > FORMAT {
            return None;
        }
        let (cols, rows) = (r.u16()?.max(1), r.u16()?.max(1));
        let first_abs = r.u64()?;
        let mut t = Terminal::new(cols, rows, config);
        t.st.primary.set_first_abs(first_abs);
        let n = r.u32()? as usize;
        let flags = r.take(n)?.to_vec();
        let content = r.bytes()?.to_vec();
        t.advance(&content, sink);
        let patches = r.patches()?;
        apply_patches(&mut t, false, n, &patches, sink);
        apply_flags(&mut t.st.primary, &flags);
        if r.u8()? == 1 {
            let flags = r.take(rows)?.to_vec();
            let content = r.bytes()?.to_vec();
            t.st.enter_alt();
            t.advance(&content, sink);
            let patches = r.patches()?;
            apply_patches(&mut t, true, rows, &patches, sink);
            if let Some(alt) = &mut t.st.alt {
                apply_flags(alt, &flags);
            }
        }
        let cur = r.cursor()?;
        let saved_primary = r.saved(&mut t, sink)?;
        let saved_alt = r.saved(&mut t, sink)?;
        let modes = Modes::from_raw(r.u32()?);
        let shape = match r.u8()? {
            1 => CursorShape::Underline,
            2 => CursorShape::Bar,
            _ => CursorShape::Block,
        };
        let (top, bottom) = (r.u16()?, r.u16()?);
        let tabs = r.u16()?;
        let tabs = r.take(tabs)?.iter().map(|&b| b != 0).collect::<Vec<bool>>();
        let charsets = r.charsets()?;
        let kitty = [r.kitty()?, r.kitty()?];
        let last_char = char::from_u32(r.u32()?).filter(|&c| c != '\0');
        let last_cell = if r.u8()? == 1 { Some((r.u16()?, r.u16()?)) } else { None };
        let join_next = r.u8()? != 0;
        let carry = r.bytes()?.to_vec();
        let marks = if format >= 2 { r.u8()? } else { 0 };
        let current = if format >= 3 { Some(r.u64()?) } else { None };

        // The pen goes last: the pens of the saved cursors were set on the way.
        let pen = {
            t.advance(&cur.1, sink);
            t.st.cur.pen
        };
        let st = &mut t.st;
        st.cur = Cursor { x: cur.0.0.min(cols - 1), y: cur.0.1.min(rows - 1), pending_wrap: cur.0.2, pen };
        st.saved_primary = saved_primary;
        st.saved_alt = saved_alt;
        st.modes = modes;
        st.modes.set(Modes::ALT_SCREEN, st.alt.is_some());
        st.cursor_shape = shape;
        if top < bottom && bottom < rows {
            st.scroll_top = top;
            st.scroll_bottom = bottom;
        }
        if tabs.len() == cols {
            st.tabs = tabs;
        }
        st.charsets = charsets;
        st.kitty = kitty;
        st.last_char = last_char;
        st.last_cell = last_cell.filter(|&(x, y)| x < cols && y < rows);
        st.join_next = join_next;
        st.prompt_at_wrap = marks & 1 != 0;
        let flagged = (0..st.primary.lines()).any(|l| st.primary.flags(l).contains(RowFlags::CURRENT));
        match current {
            // The flag came with the rows.
            _ if flagged => {}
            // A writer that kept the row by number.
            Some(abs) if abs != u64::MAX => {
                if let Some(l) = abs.checked_sub(st.primary.first_abs()) {
                    st.set_current_line(l as usize);
                }
            }
            Some(_) => {}
            // Format 2 knew when the prompt was erased (bit 1); else the newest prompt.
            None if marks & 2 != 0 => {}
            None => st.guess_current_prompt(),
        }
        st.responses.clear();
        st.events.clear();
        st.dirty_all();
        let k = carry.len().min(4);
        t.carry[..k].copy_from_slice(&carry[..k]);
        t.carry_len = k;
        Some(t)
    }
}

/// Sets the blanks listed by `put_patches`; `n` rows were written, aligned at the end
/// of the screen's rows as in `apply_flags`.
fn apply_patches<S: Scrollback>(t: &mut Terminal, alt: bool, n: usize, patches: &[RawPatch], sink: &mut S) {
    for (row, col, count, sgr) in patches {
        t.advance(sgr, sink);
        let id = t.st.cur.pen.id;
        let grid = if alt { t.st.alt.as_mut() } else { Some(&mut t.st.primary) };
        let Some(grid) = grid else { return };
        let len = grid.history_len() + grid.rows();
        let Some(logical) = (row + len).checked_sub(n).filter(|&l| l < len) else { continue };
        let cells = grid.row_mut(logical);
        let end = (col + count).min(cells.len());
        for c in cells.iter_mut().take(end).skip(*col) {
            *c = Cell::blank(id);
        }
    }
    t.advance(b"\x1b[0m", sink);
}

fn apply_flags(grid: &mut Grid, flags: &[u8]) {
    // Aligned at the end: rows evicted on the way (a smaller hot history) lose theirs.
    let len = grid.history_len() + grid.rows();
    let n = flags.len().min(len);
    for (i, &f) in flags[flags.len() - n..].iter().enumerate() {
        *grid.flags_mut(len - n + i) = RowFlags::from_raw(f);
    }
    // The current prompt came with the flags.
    grid.look_for_current();
}

/// A patch as read back: row, column, count, SGR of the style.
type RawPatch = (usize, usize, usize, Vec<u8>);

struct Reader<'a>(&'a [u8]);

type CursorRaw = ((usize, usize, bool), Vec<u8>);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u16(&mut self) -> Option<usize> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?) as usize)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    fn patches(&mut self) -> Option<Vec<RawPatch>> {
        let n = self.u32()? as usize;
        let mut out = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            let row = self.u32()? as usize;
            let (col, count) = (self.u16()?, self.u16()?);
            out.push((row, col, count, self.bytes()?.to_vec()));
        }
        Some(out)
    }

    fn charsets(&mut self) -> Option<Charsets> {
        let b = self.take(3)?;
        let cs = |v: u8| if v == 1 { Charset::DecSpecial } else { Charset::Ascii };
        Some(Charsets { g: [cs(b[0]), cs(b[1])], gl: usize::from(b[2] == 1) })
    }

    fn kitty(&mut self) -> Option<KittyStack> {
        let current = self.u8()?;
        let len = usize::from(self.u8()?).min(8);
        let stack = self.take(8)?.try_into().ok()?;
        Some(KittyStack { stack, len, current })
    }

    fn cursor(&mut self) -> Option<CursorRaw> {
        let (x, y, pending) = (self.u16()?, self.u16()?, self.u8()? != 0);
        Some(((x, y, pending), self.bytes()?.to_vec()))
    }

    fn saved<S: Scrollback>(&mut self, t: &mut Terminal, sink: &mut S) -> Option<Option<Saved>> {
        if self.u8()? == 0 {
            return Some(None);
        }
        let ((x, y, pending_wrap), pen) = self.cursor()?;
        let origin = self.u8()? != 0;
        let charsets = self.charsets()?;
        t.advance(&pen, sink);
        let pen = t.st.cur.pen;
        let (cols, rows) = (t.st.cols, t.st.rows);
        let cursor = Cursor { x: x.min(cols - 1), y: y.min(rows - 1), pending_wrap, pen };
        Some(Some(Saved { cursor, origin, charsets }))
    }
}

#[cfg(test)]
mod tests;
