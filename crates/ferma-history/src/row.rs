//! Compact row encoding: UTF-8 text with the minimal SGR and OSC 8 sequences
//! between cells whose style or link differs; trailing blanks are dropped.
//! Rows are decoded by replaying them through `ferma_core::Terminal`, so the
//! format is just terminal output and needs no decoder of its own for display.

use ferma_core::{Attrs, CellKind, Color, ColorKind, EvictedRow, RowFlags, Style, StyleId, UnderlineStyle};

/// Row flag: the row continues on the next one (soft wrap).
pub const WRAPPED: u8 = 1;

fn color(out: &mut Vec<u8>, c: Color, base: u8) {
    use std::io::Write;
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

fn sgr(out: &mut Vec<u8>, s: &Style) {
    use std::io::Write;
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

/// Whether the character of cell `i`, one that may join, would go into the cell before when the row
/// is printed again (a skin tone, a letter of a flag, an emoji after a joiner, put there by a cursor
/// move): an SGR between them keeps them apart (FR-VT-9).
#[cold]
#[inline(never)]
fn stands_apart(row: &EvictedRow<'_>, i: usize) -> bool {
    // The first character, whether it is alone, whether the next one joins it whatever it is.
    let head = |i: usize| {
        let cell = row.cells[i];
        match cell.grapheme_index().map(|g| row.graphemes.get(g)) {
            Some(text) => text.chars().next().map(|c| (c, false, text.ends_with('\u{200D}'))),
            None => cell.char().map(|c| (c, true, false)),
        }
    };
    let Some(mut before) = i.checked_sub(1) else { return false };
    if row.cells[before].kind() == CellKind::WideTail {
        before = before.saturating_sub(1);
    }
    let (Some((c, ..)), Some((first, alone, joiner))) = (head(i), head(before)) else { return false };
    joiner || ferma_core::find::joins(first, alone, c).is_some()
}

/// Appends one encoded row: varint length, flags, bytes.
pub fn encode_row(row: &EvictedRow<'_>, out: &mut Vec<u8>, scratch: &mut Vec<u8>) {
    scratch.clear();
    // The blank a wide character that did not fit left at the end of a wrapped row is no
    // part of the line (FR-VT-13): copied, it would be a space before that character.
    let spill = RowFlags::WRAPPED.union(RowFlags::SPILL);
    let cells = if row.flags.contains(spill) { &row.cells[..row.cells.len().saturating_sub(1)] } else { row.cells };
    // Past `used` every cell is empty: no need to look there.
    let cells = &cells[..row.used.min(cells.len())];
    // Cells up to the last one that shows something (text, background, link).
    let visible = |c: &ferma_core::Cell| !c.is_empty() || c.style() != StyleId::DEFAULT || c.link() != 0;
    let end = cells.iter().rposition(visible).map_or(0, |i| i + 1);
    let mut style = StyleId::DEFAULT;
    let mut link = 0u16;
    scratch.reserve(end);
    // The bits a plain ASCII cell has in the current style and link: anything else in
    // them (another style or link, a wide kind, a cluster, a code point of 0x80 or more,
    // an empty cell) takes the full way below.
    let plain = |style: StyleId, link: u16| {
        let mask = !0x7F_u64;
        let want = ferma_core::Cell::blank(style).with_link(link).raw();
        (mask, want)
    };
    let (mut mask, mut want) = plain(style, link);
    let mut left = cells[..end].iter();
    while let Some(&cell) = left.next() {
        let raw = cell.raw();
        if raw & mask == want && raw & 0x7F != 0 {
            scratch.push(raw as u8);
            continue;
        }
        if cell.kind() == CellKind::WideTail {
            continue;
        }
        if cell.style() != style || cell.may_join() && stands_apart(row, end - left.len() - 1) {
            style = cell.style();
            sgr(scratch, row.styles.get(style));
            (mask, want) = plain(style, link);
        }
        if cell.link() != link {
            link = cell.link();
            (mask, want) = plain(style, link);
            scratch.extend_from_slice(b"\x1b]8;");
            if let Some(l) = row.links.get(link) {
                if let Some(id) = &l.id {
                    scratch.extend_from_slice(b"id=");
                    scratch.extend_from_slice(id.as_bytes());
                }
                scratch.push(b';');
                scratch.extend_from_slice(l.uri.as_bytes());
            } else {
                scratch.push(b';');
            }
            scratch.extend_from_slice(b"\x1b\\");
        }
        match cell.grapheme_index() {
            Some(g) => scratch.extend_from_slice(row.graphemes.get(g).as_bytes()),
            None => {
                let mut b = [0u8; 4];
                scratch.extend_from_slice(cell.char().unwrap_or(' ').encode_utf8(&mut b).as_bytes());
            }
        }
    }
    if link != 0 {
        scratch.extend_from_slice(b"\x1b]8;;\x1b\\");
    }
    if style != StyleId::DEFAULT {
        scratch.extend_from_slice(b"\x1b[0m");
    }
    let mut n = scratch.len() as u64 + 1;
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
    out.push(row.flags.raw());
    out.extend_from_slice(scratch);
}

/// Splits a raw block into rows: (flags, bytes).
pub fn rows(block: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        if at >= block.len() {
            return None;
        }
        let mut n = 0u64;
        let mut shift = 0;
        loop {
            let b = *block.get(at)?;
            at += 1;
            n |= ((b & 0x7f) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 || shift > 56 {
                break;
            }
        }
        let len = n as usize;
        if len == 0 || at + len > block.len() {
            at = block.len();
            return None;
        }
        let flags = block[at];
        let bytes = &block[at + 1..at + len];
        at += len;
        Some((flags, bytes))
    })
}

/// Plain text of an encoded row: escape sequences removed.
pub fn row_text(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'[' => {
                    i += 2;
                    while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                        i += 1;
                    }
                    i += 1;
                }
                b']' => {
                    i += 2;
                    while i < bytes.len() && !(bytes[i] == 0x1b || bytes[i] == 0x07) {
                        i += 1;
                    }
                    i += if bytes.get(i) == Some(&0x1b) { 2 } else { 1 };
                }
                _ => i += 2,
            }
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use ferma_core::{Config, Scrollback, Terminal};

    use super::*;

    /// `encode_row` before its fast way for plain ASCII cells: every cell takes the
    /// full way. The fast way must give the same bytes.
    fn reference(row: &EvictedRow<'_>, out: &mut Vec<u8>, scratch: &mut Vec<u8>) {
        scratch.clear();
        // The padding a wide character left at the end of a wrapped row is no part of it
        // (flags 0b11: wrapped, padding; FR-VT-13).
        let cells = if row.flags.raw() & 0b11 == 0b11 { &row.cells[..row.cells.len() - 1] } else { row.cells };
        // Cells up to the last one that shows something (text, background, link).
        let visible = |c: &ferma_core::Cell| !c.is_empty() || c.style() != StyleId::DEFAULT || c.link() != 0;
        let end = cells.iter().rposition(visible).map_or(0, |i| i + 1);
        let mut style = StyleId::DEFAULT;
        let mut link = 0u16;
        for &cell in &cells[..end] {
            if cell.kind() == CellKind::WideTail {
                continue;
            }
            if cell.style() != style {
                style = cell.style();
                sgr(scratch, row.styles.get(style));
            }
            if cell.link() != link {
                link = cell.link();
                scratch.extend_from_slice(b"\x1b]8;");
                if let Some(l) = row.links.get(link) {
                    if let Some(id) = &l.id {
                        scratch.extend_from_slice(b"id=");
                        scratch.extend_from_slice(id.as_bytes());
                    }
                    scratch.push(b';');
                    scratch.extend_from_slice(l.uri.as_bytes());
                } else {
                    scratch.push(b';');
                }
                scratch.extend_from_slice(b"\x1b\\");
            }
            match cell.grapheme_index() {
                Some(g) => scratch.extend_from_slice(row.graphemes.get(g).as_bytes()),
                None => {
                    let mut b = [0u8; 4];
                    scratch.extend_from_slice(cell.char().unwrap_or(' ').encode_utf8(&mut b).as_bytes());
                }
            }
        }
        if link != 0 {
            scratch.extend_from_slice(b"\x1b]8;;\x1b\\");
        }
        if style != StyleId::DEFAULT {
            scratch.extend_from_slice(b"\x1b[0m");
        }
        let mut n = scratch.len() as u64 + 1;
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(b);
                break;
            }
            out.push(b | 0x80);
        }
        out.push(row.flags.raw());
        out.extend_from_slice(scratch);
    }

    /// Encodes every evicted row both ways.
    struct Both {
        rows: usize,
        fast: Vec<u8>,
        slow: Vec<u8>,
        scratch: Vec<u8>,
    }

    impl Scrollback for Both {
        fn evict(&mut self, r: EvictedRow<'_>) {
            self.rows += 1;
            let (at_fast, at_slow) = (self.fast.len(), self.slow.len());
            encode_row(&r, &mut self.fast, &mut self.scratch);
            reference(&r, &mut self.slow, &mut self.scratch);
            assert_eq!(self.fast[at_fast..], self.slow[at_slow..], "row {} {:?}", r.abs, r.text());
        }
    }

    #[test]
    fn the_fast_way_encodes_rows_as_the_full_way() {
        // FR-HIS-2: what history keeps of a row does not depend on how it was encoded.
        let pieces: &[&[u8]] = &[
            b"plain text ",
            b"x",
            b"  ",
            b"\x1b[1;31m",
            b"\x1b[38;2;10;20;30;48;5;200m",
            b"\x1b[4:3m",
            b"\x1b[0m",
            b"\x1b[7m",
            b"\x1b]8;id=a;https://example.com/a\x1b\\",
            b"\x1b]8;;https://example.com/b\x07",
            b"\x1b]8;;\x1b\\",
            "\u{4e16}\u{754c}".as_bytes(),
            "e\u{301}".as_bytes(),
            "\u{1f600}".as_bytes(),
            "\u{e9}t\u{e9}".as_bytes(),
            b"\t",
            b"\x7f",
            b"\x1b[3G",
            b"\x1b[K",
            b"\x1b[2@",
            b"\x1b[4h",
            b"\x1b[4l",
            b"\x1b(0lqk\x1b(B",
            b"\r\n",
            b"\r\n",
            b"\n",
        ];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut both = Both { rows: 0, fast: Vec::new(), slow: Vec::new(), scratch: Vec::new() };
        for cols in [7, 20, 80] {
            let mut t = Terminal::new(cols, 3, Config { max_history: 1, ..Config::default() });
            for _ in 0..20_000 {
                let p = pieces[(next() % pieces.len() as u64) as usize];
                t.advance(p, &mut both);
            }
        }
        assert!(both.rows > 1000, "{} rows", both.rows);
    }
}
