//! Row storage of one screen: a ring of rows in fixed-size chunks.
//!
//! Logical row 0 is the oldest kept row; the last `rows` logical rows are the visible
//! screen, the ones before them are hot history. Chunks are added while history grows
//! up to `max_history`; after that the ring rotates and the oldest row is evicted.

use crate::cell::{Cell, CellKind};

/// Rows per allocation chunk.
pub(crate) const CHUNK_ROWS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowFlags(u8);

impl RowFlags {
    /// The row continues on the next one (soft wrap).
    pub const WRAPPED: RowFlags = RowFlags(1);

    #[inline]
    pub const fn raw(self) -> u8 {
        self.0
    }

    #[inline]
    pub const fn from_raw(raw: u8) -> RowFlags {
        RowFlags(raw)
    }

    #[inline]
    pub const fn contains(self, other: RowFlags) -> bool {
        self.0 & other.0 == other.0
    }

    #[inline]
    pub(crate) fn set(&mut self, other: RowFlags, on: bool) {
        if on {
            self.0 |= other.0;
        } else {
            self.0 &= !other.0;
        }
    }
}

/// Receives rows leaving the grid: absolute row number, cells, flags.
pub(crate) type Evict<'a> = &'a mut dyn FnMut(u64, &[Cell], RowFlags);

/// Hot history of one screen never holds more than this many bytes of cells,
/// whatever `history.hot_rows` says: rows are fewer when the screen is wide
/// (invariant 4, ADR-0006). 2000 rows of 1000 columns still fit.
pub(crate) const HOT_MAX_BYTES: usize = 16 << 20;

pub(crate) struct Grid {
    cols: usize,
    rows: usize,
    /// History rows asked for; `max_history` is what fits in `HOT_MAX_BYTES`.
    want_history: usize,
    max_history: usize,
    chunks: Vec<Box<[Cell]>>,
    flags: Vec<RowFlags>,
    /// Physical slot of logical row 0.
    start: usize,
    /// Logical rows in use: history + visible.
    len: usize,
    /// Absolute number of logical row 0.
    first_abs: u64,
}

impl Grid {
    fn history_for(want: usize, cols: usize) -> usize {
        want.min(HOT_MAX_BYTES / (cols.max(1) * std::mem::size_of::<Cell>()))
    }

    pub(crate) fn new(cols: usize, rows: usize, max_history: usize) -> Self {
        Self::with_len(cols, rows, max_history, rows, 0)
    }

    fn with_len(cols: usize, rows: usize, max_history: usize, len: usize, first_abs: u64) -> Self {
        let n = len.div_ceil(CHUNK_ROWS).max(1);
        let chunks = (0..n).map(|_| vec![Cell::EMPTY; CHUNK_ROWS * cols].into_boxed_slice()).collect();
        Grid {
            cols,
            rows,
            want_history: max_history,
            max_history: Self::history_for(max_history, cols),
            chunks,
            flags: vec![RowFlags::default(); n * CHUNK_ROWS],
            start: 0,
            len,
            first_abs,
        }
    }

    #[inline]
    fn cap(&self) -> usize {
        self.chunks.len() * CHUNK_ROWS
    }

    #[inline]
    fn phys(&self, logical: usize) -> usize {
        let p = self.start + logical;
        if p >= self.cap() { p - self.cap() } else { p }
    }

    #[inline]
    pub(crate) fn row(&self, logical: usize) -> &[Cell] {
        let p = self.phys(logical);
        let o = (p % CHUNK_ROWS) * self.cols;
        &self.chunks[p / CHUNK_ROWS][o..o + self.cols]
    }

    #[inline]
    pub(crate) fn row_mut(&mut self, logical: usize) -> &mut [Cell] {
        let p = self.phys(logical);
        let o = (p % CHUNK_ROWS) * self.cols;
        let cols = self.cols;
        &mut self.chunks[p / CHUNK_ROWS][o..o + cols]
    }

    #[inline]
    pub(crate) fn flags(&self, logical: usize) -> RowFlags {
        self.flags[self.phys(logical)]
    }

    #[inline]
    pub(crate) fn flags_mut(&mut self, logical: usize) -> &mut RowFlags {
        let p = self.phys(logical);
        &mut self.flags[p]
    }

    #[inline]
    pub(crate) fn history_len(&self) -> usize {
        self.len - self.rows
    }

    #[inline]
    pub(crate) fn first_abs(&self) -> u64 {
        self.first_abs
    }

    /// Numbers the rows from `abs` on (a restored terminal continues the old numbering).
    pub(crate) fn set_first_abs(&mut self, abs: u64) {
        self.first_abs = abs;
    }

    #[inline]
    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    #[inline]
    pub(crate) fn vrow(&self, y: usize) -> &[Cell] {
        self.row(self.len - self.rows + y)
    }

    #[inline]
    pub(crate) fn vrow_mut(&mut self, y: usize) -> &mut [Cell] {
        let l = self.len - self.rows + y;
        self.row_mut(l)
    }

    #[inline]
    pub(crate) fn vflags_mut(&mut self, y: usize) -> &mut RowFlags {
        let l = self.len - self.rows + y;
        self.flags_mut(l)
    }

    #[inline]
    pub(crate) fn vflags(&self, y: usize) -> RowFlags {
        self.flags(self.len - self.rows + y)
    }

    /// Bytes held by cell storage (for budgets and stats).
    pub(crate) fn heap_bytes(&self) -> usize {
        self.chunks.len() * CHUNK_ROWS * (self.cols * std::mem::size_of::<Cell>() + 1)
    }

    fn clear_row(&mut self, logical: usize, fill: Cell) {
        self.row_mut(logical).fill(fill);
        *self.flags_mut(logical) = RowFlags::default();
    }

    fn copy_row(&mut self, src: usize, dst: usize) {
        let cols = self.cols;
        let (ps, pd) = (self.phys(src), self.phys(dst));
        let (cs, os) = (ps / CHUNK_ROWS, (ps % CHUNK_ROWS) * cols);
        let (cd, od) = (pd / CHUNK_ROWS, (pd % CHUNK_ROWS) * cols);
        if cs == cd {
            self.chunks[cs].copy_within(os..os + cols, od);
        } else if cs < cd {
            let (a, b) = self.chunks.split_at_mut(cd);
            b[0][od..od + cols].copy_from_slice(&a[cs][os..os + cols]);
        } else {
            let (a, b) = self.chunks.split_at_mut(cs);
            a[cd][od..od + cols].copy_from_slice(&b[0][os..os + cols]);
        }
        self.flags[pd] = self.flags[ps];
    }

    /// Scrolls the whole screen up by one row. The top visible row becomes history;
    /// when history is full the oldest row goes to `evict` (if history is kept at all).
    pub(crate) fn push_line(&mut self, fill: Cell, evict: Evict<'_>) {
        if self.len < self.rows + self.max_history {
            if self.len == self.cap() {
                debug_assert_eq!(self.start, 0, "the ring grows only before it first rotates");
                self.chunks.push(vec![Cell::EMPTY; CHUNK_ROWS * self.cols].into_boxed_slice());
                self.flags.resize(self.cap(), RowFlags::default());
            }
            self.len += 1;
        } else {
            if self.max_history > 0 {
                evict(self.first_abs, self.row(0), self.flags(0));
            }
            self.start += 1;
            if self.start == self.cap() {
                self.start = 0;
            }
            self.first_abs += 1;
        }
        let last = self.len - 1;
        self.clear_row(last, fill);
    }

    /// Moves visible rows `top+n..=bottom` up by `n` and clears the freed rows.
    pub(crate) fn region_up(&mut self, top: usize, bottom: usize, n: usize, fill: Cell) {
        let n = n.min(bottom + 1 - top);
        let base = self.len - self.rows;
        for y in top..bottom + 1 - n {
            self.copy_row(base + y + n, base + y);
        }
        for y in bottom + 1 - n..=bottom {
            self.clear_row(base + y, fill);
        }
    }

    /// Moves visible rows `top..=bottom-n` down by `n` and clears the freed rows.
    pub(crate) fn region_down(&mut self, top: usize, bottom: usize, n: usize, fill: Cell) {
        let n = n.min(bottom + 1 - top);
        let base = self.len - self.rows;
        for y in (top + n..=bottom).rev() {
            self.copy_row(base + y - n, base + y);
        }
        for y in top..top + n {
            self.clear_row(base + y, fill);
        }
    }

    /// Drops hot history, keeping only the visible rows. Frees the chunks.
    pub(crate) fn clear_history(&mut self) {
        let h = self.history_len();
        if h == 0 {
            return;
        }
        let mut next = Grid::with_len(self.cols, self.rows, self.want_history, self.rows, self.first_abs + h as u64);
        for y in 0..self.rows {
            next.row_mut(y).copy_from_slice(self.row(h + y));
            *next.flags_mut(y) = self.flags(h + y);
        }
        *self = next;
    }

    /// Moves the `k` oldest history rows to `evict` and rebuilds the ring without them,
    /// freeing their chunks.
    pub(crate) fn drop_oldest(&mut self, k: usize, evict: Evict<'_>) {
        let k = k.min(self.history_len());
        if k == 0 {
            return;
        }
        for i in 0..k {
            evict(self.first_abs + i as u64, self.row(i), self.flags(i));
        }
        let len = self.len - k;
        let mut next = Grid::with_len(self.cols, self.rows, self.want_history, len, self.first_abs + k as u64);
        for i in 0..len {
            next.row_mut(i).copy_from_slice(self.row(k + i));
            *next.flags_mut(i) = self.flags(k + i);
        }
        *self = next;
    }

    /// Changes the size without reflow. Shrinking drops blank rows below the cursor first,
    /// then pushes top rows into history; growing pulls rows back from history.
    /// Returns the new cursor row.
    pub(crate) fn resize(&mut self, cols: usize, rows: usize, cursor_y: usize, evict: Evict<'_>) -> usize {
        let old_rows = self.rows;
        let cursor_y = cursor_y.min(old_rows - 1);
        let cur_logical = self.len - old_rows + cursor_y;
        let mut len = self.len;
        if rows < old_rows {
            let below = old_rows - 1 - cursor_y;
            len -= (old_rows - rows).min(below);
        } else if rows > old_rows {
            let grow = rows - old_rows;
            len += grow - grow.min(self.history_len());
        }
        let keep = Self::history_for(self.want_history, cols);
        let keep_start = len.saturating_sub(rows + keep);
        if keep > 0 {
            for i in 0..keep_start.min(self.len) {
                evict(self.first_abs + i as u64, self.row(i), self.flags(i));
            }
        }
        let mut next =
            Grid::with_len(cols, rows, self.want_history, len - keep_start, self.first_abs + keep_start as u64);
        let copy = cols.min(self.cols);
        for i in keep_start..len.min(self.len) {
            let dst = i - keep_start;
            let d = next.row_mut(dst);
            d[..copy].copy_from_slice(&self.row(i)[..copy]);
            if cols < self.cols && d[cols - 1].kind() == CellKind::Wide {
                d[cols - 1] = Cell::blank(d[cols - 1].style());
            }
            *next.flags_mut(dst) = self.flags(i);
        }
        *self = next;
        cur_logical - (len - rows)
    }

    pub(crate) fn for_each_cell(&self, mut f: impl FnMut(Cell)) {
        for chunk in &self.chunks {
            for &c in chunk.iter() {
                f(c);
            }
        }
    }

    pub(crate) fn for_each_cell_mut(&mut self, mut f: impl FnMut(&mut Cell)) {
        for chunk in &mut self.chunks {
            for c in chunk.iter_mut() {
                f(c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::StyleId;

    fn put(g: &mut Grid, y: usize, s: &str) {
        for (x, ch) in s.chars().enumerate() {
            g.vrow_mut(y)[x] = Cell::new(ch, StyleId::DEFAULT);
        }
    }

    fn text(cells: &[Cell]) -> String {
        cells.iter().map(|c| c.char().unwrap_or(' ')).collect::<String>().trim_end().to_string()
    }

    #[test]
    fn grows_by_chunks_then_rotates_and_evicts() {
        let mut g = Grid::new(4, 2, 100);
        let mut evicted = Vec::new();
        for i in 0..300u32 {
            put(&mut g, 1, &format!("{}", i % 10));
            g.push_line(Cell::EMPTY, &mut |abs, cells, _| evicted.push((abs, text(cells))));
        }
        assert_eq!(g.history_len(), 100);
        assert_eq!(g.chunks.len(), 2, "102 rows fit in two chunks of 64");
        assert_eq!(evicted.len(), 300 + 2 - 102);
        assert_eq!(evicted[0].0, 0);
        assert_eq!(evicted.last().unwrap().0 + 1, g.first_abs());
        // Rows are kept in order across the ring seam.
        let last_hist = text(g.row(g.history_len()));
        assert_eq!(last_hist, "9");
    }

    #[test]
    fn region_moves_rows() {
        let mut g = Grid::new(3, 4, 0);
        for (y, s) in ["a", "b", "c", "d"].iter().enumerate() {
            put(&mut g, y, s);
        }
        g.region_up(1, 2, 1, Cell::EMPTY);
        let rows: Vec<_> = (0..4).map(|y| text(g.vrow(y))).collect();
        assert_eq!(rows, ["a", "c", "", "d"]);
        g.region_down(0, 3, 2, Cell::EMPTY);
        let rows: Vec<_> = (0..4).map(|y| text(g.vrow(y))).collect();
        assert_eq!(rows, ["", "", "a", "c"]);
    }

    #[test]
    fn clear_history_frees_chunks() {
        let mut g = Grid::new(2, 2, 1000);
        for _ in 0..500 {
            g.push_line(Cell::EMPTY, &mut |_, _, _| {});
        }
        assert!(g.chunks.len() > 1);
        g.clear_history();
        assert_eq!(g.history_len(), 0);
        assert_eq!(g.chunks.len(), 1);
        assert_eq!(g.first_abs(), 500);
    }
}
