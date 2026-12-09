//! Cmd+F (FR-HIS-6): the find bar of a window and the matches it shows on the screen.
//!
//! fermad searches the whole history and steps through the matches; the window marks the
//! ones on the rows it shows itself, by the same rules (`ferma_core::find`): no message per
//! frame. The marks are worked out only while the bar is open.

use ferma_core::find::Needle;
use ferma_core::{CellKind, RowFlags, StyleId};
use ferma_proto::Mirror;

/// The match fermad stepped to: its row, cells and number counting from the newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Current {
    pub row: u64,
    pub col: u16,
    pub len: u16,
    pub index: u64,
}

/// The find bar of a window.
#[derive(Clone, Debug)]
pub struct Find {
    pub session: u32,
    /// The number of the query sent to fermad; answers to older ones are dropped.
    pub id: u32,
    pub text: String,
    /// Typing goes into the bar (else to the program, the marks staying).
    pub focused: bool,
    pub needle: Option<Needle>,
    pub total: u64,
    pub done: bool,
    pub current: Option<Current>,
    /// The first step of this query was asked: the view goes to the nearest match once.
    pub stepped: bool,
    /// What the bar says, made again when what it tells changes (not per frame).
    pub label: String,
}

impl Find {
    pub fn new(session: u32, text: String) -> Find {
        let mut f = Find {
            session,
            id: 0,
            text: String::new(),
            focused: true,
            needle: None,
            total: 0,
            done: false,
            current: None,
            stepped: false,
            label: String::new(),
        };
        f.set_text(text);
        f
    }

    /// A new query: what was found for the last one goes.
    pub fn set_text(&mut self, text: String) {
        self.needle = Needle::new(&text);
        self.text = text;
        self.total = 0;
        self.done = false;
        self.current = None;
        self.stepped = false;
        self.relabel();
    }

    /// The label again, after the count or the current match changed.
    pub fn relabel(&mut self) {
        self.label = self.what();
    }

    /// What the bar says after the query.
    fn what(&self) -> String {
        if self.needle.is_none() {
            return String::new();
        }
        let more = if self.done { "" } else { "+" };
        match (self.current, self.total) {
            (_, 0) if !self.done => "Searching…".into(),
            (_, 0) => "No matches".into(),
            (Some(c), n) => format!("{} of {}{more}", group(c.index), group(n)),
            (None, n) => format!("{}{more} found", group(n)),
        }
    }
}

/// 1234567 as "1,234,567".
fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A match on the screen, row by row: view row, first cell, one past the last, and
/// whether it is the current match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub y: usize,
    pub from: usize,
    pub to: usize,
    pub current: bool,
}

/// Buffers the marks reuse from frame to frame.
#[derive(Default)]
pub struct Scratch {
    line: Vec<(char, u8)>,
    folded: Vec<(char, u32, u32)>,
    /// Where each row of the line starts: (cell in the line, view row, cells of the row).
    rows: Vec<(u32, usize, u32)>,
    text: String,
}

/// The matches on the rows the mirror shows, in `out` by row. Rows wrapped into the next
/// are one line, as in the history; a line begun above the view is matched from its first
/// row on the screen.
pub fn visible(m: &Mirror, needle: &Needle, current: Option<Current>, s: &mut Scratch, out: &mut Vec<Span>) {
    out.clear();
    let mut y = 0;
    while y < m.rows {
        s.line.clear();
        s.rows.clear();
        let mut cells = 0u32;
        loop {
            let flags = m.row_flags(y);
            let wrapped = flags.contains(RowFlags::WRAPPED);
            let row = m.row(y);
            // The row's text as the history encodes it (row::encode_row): a wrapped row's
            // padding before a wide character is no text, and a row ends at its last cell that
            // shows something (text, a background, a link), wrapped or not.
            let mut end = row.len();
            if wrapped && flags.contains(RowFlags::SPILL) {
                end = end.saturating_sub(1);
            }
            let shows = |c: &ferma_core::Cell| !c.is_empty() || c.style() != StyleId::DEFAULT || c.link() != 0;
            end = row[..end].iter().rposition(shows).map_or(0, |i| i + 1);
            let start = cells;
            for &c in &row[..end] {
                match c.kind() {
                    CellKind::WideTail => continue,
                    _ if c.is_empty() => s.line.push((' ', 1)),
                    kind => {
                        let w = if kind == CellKind::Wide { 2 } else { 1 };
                        s.text.clear();
                        m.text(c, &mut s.text);
                        let mut first = true;
                        for ch in s.text.chars() {
                            s.line.push((ch, if first { w } else { 0 }));
                            first = false;
                        }
                        if first {
                            s.line.push((' ', w));
                        }
                    }
                }
                cells += if c.kind() == CellKind::Wide { 2 } else { 1 };
            }
            s.rows.push((start, y, cells - start));
            y += 1;
            if !wrapped || y >= m.rows {
                break;
            }
        }
        let (rows, cur) = (&s.rows, current);
        needle.find(&s.line, &mut s.folded, |at, len| {
            let k = rows.partition_point(|r| r.0 <= at).saturating_sub(1);
            let (row_start, vy, _) = rows[k];
            let is_current = cur.is_some_and(|c| c.row == m.abs_row(vy) && c.col as u32 == at - row_start);
            // Over the rows the line wraps into.
            let (mut k, mut at, mut left) = (k, at, len);
            while left > 0 && k < rows.len() {
                let (row_start, vy, row_cells) = rows[k];
                let from = at - row_start;
                let to = (from + left).min(row_cells);
                if to > from {
                    out.push(Span { y: vy, from: from as usize, to: to as usize, current: is_current });
                }
                left -= (to - from).min(left);
                at = row_start + row_cells;
                k += 1;
                if to < row_cells {
                    break;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferma_core::{Config, Terminal};

    fn mirror(cols: usize, rows: usize, text: &str) -> Mirror {
        let mut t = Terminal::new(cols, rows, Config::default());
        t.advance(text.as_bytes(), &mut ferma_core::NoScrollback);
        let mut out = Vec::new();
        let mut mark = ferma_proto::TableMark::default();
        ferma_proto::encode_screen(&mut out, 1, &t, 0, ferma_proto::ViewInfo::hot(&t, 0), 0..rows, true, &mut mark);
        let mut r = ferma_proto::FrameReader::default();
        r.read_from(&mut &out[..]).unwrap();
        let (ty, p) = r.next_frame().unwrap().unwrap();
        let mut m = Mirror::default();
        if let ferma_proto::Msg::Screen(u) = ferma_proto::Msg::decode(ty, p).unwrap() {
            m.apply(&u).unwrap();
        }
        m
    }

    fn spans(m: &Mirror, q: &str, current: Option<Current>) -> Vec<Span> {
        let mut out = Vec::new();
        visible(m, &Needle::new(q).unwrap(), current, &mut Scratch::default(), &mut out);
        out
    }

    #[test]
    fn matches_on_the_screen_in_any_case_and_over_a_wrap() {
        let m = mirror(10, 4, "Error one\r\nan ERROR and errors\r\n");
        let s = spans(&m, "error", None);
        let at: Vec<_> = s.iter().map(|x| (x.y, x.from, x.to)).collect();
        // "an ERROR a" | "nd errors": the second line wraps after ten cells.
        assert_eq!(at, [(0, 0, 5), (1, 3, 8), (2, 3, 8)]);
        let m = mirror(10, 4, "0123456789ab\r\n");
        let s = spans(&m, "89ab", None);
        let at: Vec<_> = s.iter().map(|x| (x.y, x.from, x.to)).collect();
        assert_eq!(at, [(0, 8, 10), (1, 0, 2)], "over the edge of the row");
    }

    #[test]
    fn the_current_match_is_marked_on_every_row_it_covers() {
        let m = mirror(10, 4, "0123456789ab 89ab\r\n");
        let cur = Current { row: m.abs_row(0), col: 8, len: 4, index: 1 };
        let s = spans(&m, "89ab", Some(cur));
        assert_eq!(s.iter().filter(|x| x.current).count(), 2);
        assert!(!s.last().unwrap().current);
    }

    #[test]
    fn the_end_of_a_row_is_where_the_history_ends_it() {
        // A coloured tail (EL with a background) is text, as the history keeps it.
        let m = mirror(20, 2, "\x1b[44m error here\x1b[K\x1b[0m\r\n");
        let s = spans(&m, "here ", None);
        assert_eq!(s.iter().map(|x| (x.y, x.from)).collect::<Vec<_>>(), [(0, 7)]);
        // Empty cells before a wide character that wrapped are no text there either.
        let m = mirror(9, 3, "ab\t界cd\r\n");
        let s = spans(&m, "b界", None);
        assert_eq!(
            s.iter().map(|x| (x.y, x.from, x.to)).collect::<Vec<_>>(),
            [(0, 1, 2), (1, 0, 2)],
            "joined over the empty cells"
        );
        assert!(spans(&m, "b ", None).is_empty());
    }

    #[test]
    fn wide_characters_take_two_cells() {
        let m = mirror(20, 2, "世界 hello 界\r\n");
        let s = spans(&m, "界", None);
        let at: Vec<_> = s.iter().map(|x| (x.from, x.to)).collect();
        assert_eq!(at, [(2, 4), (11, 13)]);
    }

    #[test]
    fn the_bar_says_how_many_and_which() {
        let mut f = Find::new(1, "err".into());
        assert_eq!(f.label, "Searching…");
        f.total = 1234567;
        f.relabel();
        assert_eq!(f.label, "1,234,567+ found");
        f.done = true;
        f.current = Some(Current { row: 1, col: 0, len: 3, index: 3 });
        f.relabel();
        assert_eq!(f.label, "3 of 1,234,567");
        f.set_text(String::new());
        assert_eq!(f.label, "");
        let mut f = Find::new(1, "x".into());
        f.done = true;
        f.relabel();
        assert_eq!(f.label, "No matches");
    }
}
