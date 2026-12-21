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
    /// A wide character did not fit in the last column and went to the next row: the
    /// last cell is padding, not part of the line (FR-VT-13).
    pub const SPILL: RowFlags = RowFlags(2);
    /// The row was erased or scrolled in with a background colour (BCE): the blanks after
    /// its text are a fill to the end of the row at any width, not text (FR-VT-13).
    pub const FILL: RowFlags = RowFlags(4);
    /// A shell prompt starts on this row (OSC 133;A, FR-HIS-8).
    pub const PROMPT: RowFlags = RowFlags(8);
    /// On a prompt row: the command typed after it ended (OSC 133;D).
    pub const DONE: RowFlags = RowFlags(16);
    /// On a prompt row: that command ended with a non-zero code.
    pub const FAILED: RowFlags = RowFlags(32);
    /// On a prompt row: a command typed after it started (OSC 133;C) and has not ended.
    pub const RUNNING: RowFlags = RowFlags(64);
    /// The prompt of the latest OSC 133;A of this screen: the one C and D mark. A flag of
    /// its row, so it goes with the row when lines scroll in a region, are inserted or
    /// deleted, or are laid out again.
    pub const CURRENT: RowFlags = RowFlags(128);
    /// The marks of a command: they belong to the first row of a line and go with it
    /// through a reflow, the history tiers and a hand-over.
    pub const MARKS: RowFlags = RowFlags(8 | 16 | 32 | 64);
    /// What a view of the history shows or joins its rows by: the marks of commands, and the wraps
    /// of a line (a link or a match over the edge of the window is one).
    pub const VIEW: RowFlags = RowFlags::MARKS.union(RowFlags::WRAPPED).union(RowFlags::SPILL);
    /// The marks and CURRENT: what goes with a prompt's line and goes when it is erased.
    pub(crate) const COMMAND: RowFlags = RowFlags(8 | 16 | 32 | 64 | 128);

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
    #[must_use]
    pub const fn union(self, other: RowFlags) -> RowFlags {
        RowFlags(self.0 | other.0)
    }

    /// Only the bits also in `other`.
    #[inline]
    #[must_use]
    pub const fn intersection(self, other: RowFlags) -> RowFlags {
        RowFlags(self.0 & other.0)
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

/// A character or a part of one, not a blank (whatever its background).
fn is_text(c: Cell) -> bool {
    !c.is_empty() || c.kind() != CellKind::Narrow
}

/// A cursor carried through a reflow: a logical row (history + screen), its column, and
/// whether the last column was written and the next printable wraps first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub(crate) row: usize,
    pub(crate) x: usize,
    pub(crate) pending: bool,
}

/// Receives rows leaving the grid: absolute row number, cells, flags.
/// The last argument is how many cells from the start may hold something: those after it
/// are `Cell::EMPTY`, and a reader may stop there.
pub(crate) type Evict<'a> = &'a mut dyn FnMut(u64, &[Cell], RowFlags, usize);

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
    /// Flags of each storage slot: they move with the row's cells.
    flags: Vec<RowFlags>,
    /// Storage slot of each ring position. Rows move by moving these numbers, not their
    /// cells: scrolling inside a region (DECSTBM, IL, DL) rotates a few u32 instead of
    /// copying every row of the region, as Alacritty and Ghostty move row pointers.
    slots: Vec<u32>,
    /// Of each storage slot: the cells from this column on are `Cell::EMPTY` (an upper bound,
    /// as Alacritty's `occ`). Clearing a row and reading it into history stop there instead of
    /// going through every column: a short line costs what its text costs.
    used: Vec<u32>,
    /// Some slot is not at its own position: until a region first scrolls, a row's slot is
    /// its position and the hot path does not read `slots` (output that never sets a region
    /// pays nothing for it).
    permuted: bool,
    /// Ring position of logical row 0.
    start: usize,
    /// Logical rows in use: history + visible.
    len: usize,
    /// Absolute number of logical row 0.
    first_abs: u64,
    /// FR-HIS-8: the storage slot of the current prompt. Flags belong to slots, so it stays
    /// right when rows move (a region scrolls, lines are inserted); a slot used again for
    /// another row has lost the flag. Looked for once after the grid was built.
    current_slot: Option<u32>,
    current_unknown: bool,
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
        let slots = (0..(n * CHUNK_ROWS) as u32).collect();
        Grid {
            cols,
            rows,
            want_history: max_history,
            max_history: Self::history_for(max_history, cols),
            chunks,
            flags: vec![RowFlags::default(); n * CHUNK_ROWS],
            slots,
            used: vec![0; n * CHUNK_ROWS],
            permuted: false,
            start: 0,
            len,
            first_abs,
            current_slot: None,
            current_unknown: true,
        }
    }

    #[inline]
    fn cap(&self) -> usize {
        self.chunks.len() * CHUNK_ROWS
    }

    /// Ring position of a logical row.
    #[inline]
    fn pos(&self, logical: usize) -> usize {
        let p = self.start + logical;
        if p >= self.cap() { p - self.cap() } else { p }
    }

    /// Storage slot of a logical row.
    #[inline]
    fn slot(&self, logical: usize) -> usize {
        let p = self.pos(logical);
        if self.permuted { self.slots[p] as usize } else { p }
    }

    #[inline]
    pub(crate) fn row(&self, logical: usize) -> &[Cell] {
        let s = self.slot(logical);
        let o = (s % CHUNK_ROWS) * self.cols;
        &self.chunks[s / CHUNK_ROWS][o..o + self.cols]
    }

    /// The whole row, for any change: all of it counts as used afterwards.
    #[inline]
    pub(crate) fn row_mut(&mut self, logical: usize) -> &mut [Cell] {
        let cols = self.cols;
        self.row_mut_upto(logical, cols)
    }

    /// The whole row, for a change to cells before `end` only.
    #[inline]
    pub(crate) fn row_mut_upto(&mut self, logical: usize, end: usize) -> &mut [Cell] {
        let s = self.slot(logical);
        let o = (s % CHUNK_ROWS) * self.cols;
        let cols = self.cols;
        let u = &mut self.used[s];
        *u = (*u).max(end.min(cols) as u32);
        &mut self.chunks[s / CHUNK_ROWS][o..o + cols]
    }

    /// How many cells of a row from the start may hold something.
    #[inline]
    pub(crate) fn used(&self, logical: usize) -> usize {
        let u = self.used[self.slot(logical)] as usize;
        debug_assert!(
            self.row(logical)[u..].iter().all(|c| *c == Cell::EMPTY),
            "a cell past the used part was written"
        );
        u
    }

    #[inline]
    pub(crate) fn flags(&self, logical: usize) -> RowFlags {
        self.flags[self.slot(logical)]
    }

    #[inline]
    pub(crate) fn flags_mut(&mut self, logical: usize) -> &mut RowFlags {
        let s = self.slot(logical);
        &mut self.flags[s]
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
    pub(crate) fn vrow_mut_upto(&mut self, y: usize, end: usize) -> &mut [Cell] {
        let l = self.len - self.rows + y;
        self.row_mut_upto(l, end)
    }

    #[inline]
    pub(crate) fn vflags_mut(&mut self, y: usize) -> &mut RowFlags {
        let l = self.len - self.rows + y;
        self.flags_mut(l)
    }

    /// The last visible row with text (not only blanks with a background), if any.
    pub(crate) fn last_text_row(&self) -> Option<usize> {
        (0..self.rows).rev().find(|&y| self.vrow(y).iter().any(|c| is_text(*c)))
    }

    /// Flags of the row just above visible row `y`: the last history row above row 0.
    pub(crate) fn flags_above_mut(&mut self, y: usize) -> Option<&mut RowFlags> {
        let l = self.len - self.rows + y;
        if l == 0 { None } else { Some(self.flags_mut(l - 1)) }
    }

    /// The command typed after the current prompt started (`end` None, OSC 133;C: RUNNING)
    /// or ended (`Some(failed)`, OSC 133;D: DONE, and FAILED when it failed). None when
    /// nothing changed; else the screen row marked, when it is on the screen: it must be sent
    /// again.
    pub(crate) fn mark_current(&mut self, end: Option<bool>) -> Option<Option<usize>> {
        let s = self.current_slot()?;
        let f = &mut self.flags[s];
        if !f.contains(RowFlags::PROMPT)
            || f.contains(RowFlags::DONE)
            || (end.is_none() && f.contains(RowFlags::RUNNING))
        {
            return None;
        }
        f.set(RowFlags::RUNNING, end.is_none());
        if let Some(failed) = end {
            f.set(RowFlags::DONE, true);
            f.set(RowFlags::FAILED, failed);
        }
        let top = self.len - self.rows;
        Some((0..self.rows).find(|&y| self.slot(top + y) == s))
    }

    /// The command of the current prompt was cut off with its program (FR-SES-12): it runs no
    /// more, and no mark of another shell is about it.
    pub(crate) fn stop_current(&mut self) {
        if let Some(s) = self.current_slot() {
            self.flags[s].set(RowFlags::RUNNING, false);
        }
        self.clear_current();
    }

    /// Lines of hot history and screen.
    pub(crate) fn lines(&self) -> usize {
        self.len
    }

    /// The storage slot of the current prompt (CURRENT), if it is still in the grid.
    fn current_slot(&mut self) -> Option<usize> {
        if std::mem::take(&mut self.current_unknown) {
            self.current_slot =
                (0..self.len).rev().find(|&l| self.flags(l).contains(RowFlags::CURRENT)).map(|l| self.slot(l) as u32);
        }
        let s = self.current_slot? as usize;
        if self.flags[s].contains(RowFlags::CURRENT) {
            Some(s)
        } else {
            self.current_slot = None;
            None
        }
    }

    /// Flags were set wholesale (a restore): the current prompt is looked for again.
    pub(crate) fn look_for_current(&mut self) {
        self.current_unknown = true;
    }

    /// Line `l` holds the current prompt now.
    pub(crate) fn set_current(&mut self, l: usize) {
        self.clear_current();
        let s = self.slot(l);
        self.flags[s].set(RowFlags::CURRENT, true);
        self.current_slot = Some(s as u32);
    }

    /// No prompt is current any more.
    pub(crate) fn clear_current(&mut self) {
        if let Some(s) = self.current_slot() {
            self.flags[s].set(RowFlags::CURRENT, false);
        }
        self.current_slot = None;
    }

    #[inline]
    pub(crate) fn vflags(&self, y: usize) -> RowFlags {
        self.flags(self.len - self.rows + y)
    }

    /// Bytes held by cell storage (for budgets and stats).
    pub(crate) fn heap_bytes(&self) -> usize {
        self.chunks.len() * CHUNK_ROWS * (self.cols * std::mem::size_of::<Cell>() + 1 + 4 + 4)
    }

    fn clear_row(&mut self, logical: usize, fill: Cell) {
        // One slot lookup for both: this runs for every line that scrolls.
        let s = self.slot(logical);
        let o = (s % CHUNK_ROWS) * self.cols;
        if fill == Cell::EMPTY {
            // Past `used` the cells are empty already (checked in debug builds: the fuzzers
            // run there).
            let u = self.used[s] as usize;
            debug_assert!(
                self.chunks[s / CHUNK_ROWS][o + u..o + self.cols].iter().all(|c| *c == Cell::EMPTY),
                "a cell past the used part of a row was written"
            );
            self.chunks[s / CHUNK_ROWS][o..o + u].fill(fill);
            self.used[s] = 0;
            self.flags[s] = RowFlags::default();
        } else {
            let cols = self.cols;
            self.chunks[s / CHUNK_ROWS][o..o + cols].fill(fill);
            self.used[s] = cols as u32;
            self.flags[s] = RowFlags::FILL;
        }
    }

    /// Rotates the rows of logical `first..=last` left by `n` (the first `n` rows go to the end)
    /// by moving their slot numbers. No allocation; a region that wraps around the ring is
    /// turned by three reversals.
    fn rotate_rows_left(&mut self, first: usize, last: usize, n: usize) {
        let len = last + 1 - first;
        let n = n % len;
        if n == 0 {
            return;
        }
        self.permuted = true;
        let (a, b) = (self.pos(first), self.pos(last));
        if a <= b {
            self.slots[a..=b].rotate_left(n);
            return;
        }
        self.reverse_rows(first, first + n - 1);
        self.reverse_rows(first + n, last);
        self.reverse_rows(first, last);
    }

    fn reverse_rows(&mut self, mut i: usize, mut j: usize) {
        while i < j {
            let (pi, pj) = (self.pos(i), self.pos(j));
            self.slots.swap(pi, pj);
            i += 1;
            j -= 1;
        }
    }

    /// Scrolls the whole screen up by one row. The top visible row becomes history;
    /// when history is full the oldest row goes to `evict` (if history is kept at all).
    pub(crate) fn push_line(&mut self, fill: Cell, evict: Evict<'_>) {
        if self.len < self.rows + self.max_history {
            if self.len == self.cap() {
                debug_assert_eq!(self.start, 0, "the ring grows only before it first rotates");
                self.chunks.push(vec![Cell::EMPTY; CHUNK_ROWS * self.cols].into_boxed_slice());
                let old = self.slots.len() as u32;
                self.slots.extend(old..old + CHUNK_ROWS as u32);
                self.used.resize(self.cap(), 0);
                self.flags.resize(self.cap(), RowFlags::default());
            }
            self.len += 1;
        } else {
            let s = self.slot(0);
            if self.max_history > 0 {
                evict(self.first_abs, self.row(0), self.flags[s], self.used(0));
            }
            // FR-HIS-8: the row is gone; its slot waits empty until the ring comes round, and
            // must not still say it holds the current prompt.
            self.flags[s].set(RowFlags::CURRENT, false);
            self.start += 1;
            if self.start == self.cap() {
                self.start = 0;
            }
            self.first_abs += 1;
        }
        let last = self.len - 1;
        self.clear_row(last, fill);
    }

    /// FR-VT-17: scrolls visible rows `0..=bottom` up by one into the history, as `push_line`
    /// does the whole screen; the rows below `bottom` stay where they are.
    pub(crate) fn push_line_above(&mut self, bottom: usize, fill: Cell, evict: Evict<'_>) {
        self.push_line(fill, evict);
        // The rows below went up with the screen: they come back down, and the row cleared at
        // the end comes to the region's bottom. Usually one row (a progress line): swapped by
        // slot number, without a rotation's calls. The flags stay, as `push_line` keeps them: a
        // line wrapped at the region's bottom goes on in the row cleared there (FR-VT-13).
        let base = self.len - self.rows;
        self.permuted = true;
        for y in (bottom + 1..self.rows).rev() {
            let (a, b) = (self.pos(base + y), self.pos(base + y - 1));
            self.slots.swap(a, b);
        }
    }

    /// Moves visible rows `top+n..=bottom` up by `n` and clears the freed rows. The row
    /// above the region and the last row moved lose what they went on into (FR-VT-13).
    pub(crate) fn region_up(&mut self, top: usize, bottom: usize, n: usize, fill: Cell) {
        let n = n.min(bottom + 1 - top);
        let base = self.len - self.rows;
        let ends = RowFlags::WRAPPED.union(RowFlags::SPILL);
        if let Some(f) = self.flags_above_mut(top) {
            f.set(ends, false);
        }
        if n <= bottom - top {
            self.flags_mut(base + bottom).set(ends, false);
        }
        // The rows scrolled out come round to the bottom and are cleared there.
        self.rotate_rows_left(base + top, base + bottom, n);
        for y in bottom + 1 - n..=bottom {
            self.clear_row(base + y, fill);
        }
    }

    /// Moves visible rows `top..=bottom-n` down by `n` and clears the freed rows. The row
    /// above the region and the last row moved lose what they went on into (FR-VT-13).
    pub(crate) fn region_down(&mut self, top: usize, bottom: usize, n: usize, fill: Cell) {
        let n = n.min(bottom + 1 - top);
        let base = self.len - self.rows;
        let ends = RowFlags::WRAPPED.union(RowFlags::SPILL);
        if let Some(f) = self.flags_above_mut(top) {
            f.set(ends, false);
        }
        if n <= bottom - top {
            self.flags_mut(base + bottom - n).set(ends, false);
        }
        let len = bottom + 1 - top;
        self.rotate_rows_left(base + top, base + bottom, len - n);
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
            evict(self.first_abs + i as u64, self.row(i), self.flags(i), self.used(i));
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
            let gone = old_rows - rows;
            // Blank rows below the cursor first; then, where there is a history, rows go up into it
            // while the cursor stays on the screen; text below the cursor only when there is no
            // other way (a menu a shell drew under its line).
            let blank = (0..below)
                .take_while(|k| self.row(self.len - 1 - k).iter().all(|c| *c == Cell::EMPTY))
                .count()
                .min(gone);
            let up = if self.want_history > 0 { (gone - blank).min(cursor_y) } else { 0 };
            len -= (gone - up).min(below);
        } else if rows > old_rows {
            let grow = rows - old_rows;
            len += grow - grow.min(self.history_len());
        }
        let keep = Self::history_for(self.want_history, cols);
        let keep_start = len.saturating_sub(rows + keep);
        if keep > 0 {
            for i in 0..keep_start.min(self.len) {
                evict(self.first_abs + i as u64, self.row(i), self.flags(i), self.used(i));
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

    /// The cells of logical row `i` that belong to its line: a wrapped row without its
    /// spill padding; the line's last row up to its last non-empty cell. When that row is
    /// filled to its end with one blank after the text (erased or scrolled in with a
    /// background colour), the fill is returned apart: it reaches the end of the row at
    /// any width instead of being text that wraps. Only a row marked FILL has one (a blank
    /// of the same look may be half of a wide character), and it is the run of blanks like
    /// the last cell.
    fn line_cells(&self, i: usize, last: bool) -> (&[Cell], Option<Cell>) {
        let row = self.row(i);
        if !last {
            // Padding only while the next row still starts with the wide character that
            // could not fit: erased or overwritten, it leaves a plain blank behind.
            let spill = self.flags(i).contains(RowFlags::SPILL) && self.row(i + 1)[0].kind() == CellKind::Wide;
            return (if spill { &row[..self.cols - 1] } else { row }, None);
        }
        let used = row.iter().rposition(|c| *c != Cell::EMPTY).map_or(0, |p| p + 1);
        let last_cell = row[self.cols - 1];
        if self.flags(i).contains(RowFlags::FILL)
            && used == self.cols
            && last_cell.is_empty()
            && last_cell.kind() == CellKind::Narrow
        {
            // The fill is the run of blanks like the last one; whatever is before it stays.
            let start = row.iter().rposition(|c| *c != last_cell).map_or(0, |p| p + 1);
            return (&row[..start], Some(last_cell));
        }
        (&row[..used], None)
    }

    /// Lays logical rows `0..=end` out again at `cols` columns, line by line (rows joined
    /// by WRAPPED), and hands every new row to `emit` in order. Each of `spots` (logical
    /// rows of this grid) moves with the cell it is on; only the first (the cursor) past the
    /// end of its text adds rows to its line, the others stop at the line's last row (a
    /// saved cursor left far right must not put a blank row into the output). Returns the
    /// number of rows made.
    fn rewrap(&self, cols: usize, end: usize, spots: &mut [Spot], emit: &mut dyn FnMut(&[Cell], RowFlags)) -> usize {
        let mut row = vec![Cell::EMPTY; cols];
        let mut made = 0usize;
        let mut flush = |row: &mut [Cell], flags: RowFlags, made: &mut usize| {
            emit(row, flags);
            row.fill(Cell::EMPTY);
            *made += 1;
        };
        // Where the spots are now; `spots` gets where they go.
        let old = spots.to_vec();
        // The spots of the current line as cell indices; whether each was placed.
        let mut at: Vec<Option<(usize, bool)>> = vec![None; spots.len()];
        let mut found = vec![false; spots.len()];
        let mut row_marks: Vec<(usize, RowFlags)> = Vec::new();
        let mut start = 0;
        while start <= end {
            let mut stop = start;
            while stop < end && self.flags(stop).contains(RowFlags::WRAPPED) {
                stop += 1;
            }
            let mut len = 0;
            // The marks of a command (FR-HIS-8) go with the first cell of their row: a prompt
            // that started on a row continuing a wrapped line ends up where its text does.
            row_marks.clear();
            for r in start..=stop {
                for (i, s) in old.iter().enumerate() {
                    if s.row == r {
                        at[i] = Some((len + s.x, s.pending));
                    }
                }
                let m = self.flags(r).intersection(RowFlags::COMMAND);
                if m != RowFlags::default() {
                    row_marks.push((len, m));
                }
                len += self.line_cells(r, r == stop).0.len();
            }
            let fill = self.line_cells(stop, true).1;
            let (mut marks, mut next_mark) = (RowFlags::default(), 0usize);
            // Lay the cells out; `line_row` counts the rows of this line made so far.
            let (mut x, mut line_row, mut k) = (0usize, 0usize, 0usize);
            let mut skip_tail = false;
            for r in start..=stop {
                for &c in self.line_cells(r, r == stop).0 {
                    let index = k;
                    k += 1;
                    match c.kind() {
                        CellKind::WideTail if skip_tail => {
                            skip_tail = false;
                            continue;
                        }
                        CellKind::Wide if cols < 2 => {
                            skip_tail = true;
                            continue;
                        }
                        CellKind::Wide if x + 1 == cols => {
                            // Padding as print makes it: a blank in the style of its left neighbour.
                            row[x] = Cell::blank(row[x - 1].style());
                            let f = RowFlags::WRAPPED.union(RowFlags::SPILL).union(std::mem::take(&mut marks));
                            flush(&mut row, f, &mut made);
                            x = 0;
                            line_row += 1;
                        }
                        _ if x == cols => {
                            flush(&mut row, RowFlags::WRAPPED.union(std::mem::take(&mut marks)), &mut made);
                            x = 0;
                            line_row += 1;
                        }
                        _ => {}
                    }
                    while let Some(&(at_cell, m)) = row_marks.get(next_mark)
                        && at_cell <= index
                    {
                        marks = marks.union(m);
                        next_mark += 1;
                    }
                    for (i, a) in at.iter().enumerate() {
                        if let Some((cell, pending)) = *a
                            && cell == index
                        {
                            found[i] = true;
                            spots[i] = Spot { row: made, x, pending };
                            if pending {
                                // Right after this cell: on it with the flag at the end of
                                // the row, otherwise on the next column.
                                let width = if c.kind() == CellKind::Wide { 2 } else { 1 };
                                if x + width < cols {
                                    spots[i] = Spot { row: made, x: x + width, pending: false };
                                } else {
                                    spots[i].x = cols - 1;
                                }
                            }
                        }
                    }
                    row[x] = c;
                    x += 1;
                }
            }
            // Marks of rows without cells of their own: on the row after the text.
            for &(_, m) in &row_marks[next_mark..] {
                marks = marks.union(m);
            }
            // Text up to the very end of a row leaves its fill a row of its own.
            let fill_row = fill.is_some() && x == cols && len > 0;
            // Spots past the text (a cursor after the prompt, over a fill): as many columns on.
            let mut rows_needed = line_row + usize::from(fill_row);
            for (i, a) in at.iter_mut().enumerate() {
                if let Some((cell, pending)) = a.take() {
                    if cell == len && !pending && x == cols && len > 0 && !fill_row {
                        // Right after text that fills the row: waiting to wrap, as after
                        // printing it.
                        spots[i] = Spot { row: made, x: cols - 1, pending: true };
                    } else if cell >= len {
                        let lin = line_row * cols + x + (cell - len) + usize::from(pending);
                        let (r, cx) = (lin / cols, lin % cols);
                        if i == 0 {
                            spots[i] = Spot { row: made + r - line_row, x: cx, pending: false };
                            rows_needed = rows_needed.max(r);
                        } else if r > line_row {
                            spots[i] = Spot { row: made, x: x.min(cols - 1), pending: false };
                        } else {
                            spots[i] = Spot { row: made, x: cx, pending: false };
                        }
                    } else if !found[i] {
                        // On a character that does not fit at all (wide in one column).
                        spots[i] = Spot { row: made, x: x.min(cols - 1), pending: false };
                    }
                }
                found[i] = false;
            }
            while line_row < rows_needed {
                if let Some(f) = fill {
                    row[x.min(cols)..].fill(f);
                }
                flush(&mut row, RowFlags::WRAPPED.union(std::mem::take(&mut marks)), &mut made);
                x = 0;
                line_row += 1;
            }
            let mut flags = marks;
            if let Some(f) = fill {
                row[x.min(cols)..].fill(f);
                flags = flags.union(RowFlags::FILL);
            }
            flush(&mut row, flags, &mut made);
            start = stop + 1;
        }
        made
    }

    /// Changes the size and lays wrapped lines out again at the new width (FR-VT-13):
    /// rows joined by WRAPPED become one line and are cut anew. `cursor` and `saved` are
    /// on visible rows and follow their text; the cursor keeps its row on the screen when it
    /// can (at the bottom it stays at the bottom, after `clear` at the top), growing pulls
    /// rows back from history as `resize` does. Rows past the hot history limit go to
    /// `evict`, numbered on from the rows evicted before. Returns both on visible rows.
    /// `follow`: absolute rows that go with their text (the start of the row, or its last cell
    /// with `true`), renumbered as the rows are; those not in this grid stay as they are.
    pub(crate) fn reflow(
        &mut self,
        cols: usize,
        rows: usize,
        cursor: Spot,
        saved: Option<Spot>,
        follow: &mut [(u64, bool)],
        evict: Evict<'_>,
    ) -> (Spot, Option<Spot>) {
        let hist = self.history_len();
        let cursor_y = cursor.row.min(self.rows - 1);
        let to_logical = |s: Spot| Spot { row: hist + s.row.min(self.rows - 1), x: s.x.min(self.cols - 1), ..s };
        let last_text = (0..self.len).rev().find(|&i| self.row(i).iter().any(|c| *c != Cell::EMPTY)).unwrap_or(0);
        // The cursor, the first cell of the old screen, the last row with text, the saved
        // cursor.
        let anchor = Spot { row: hist, x: 0, pending: false };
        // The tail is the last character, not a blank with a background: rows erased with a
        // colour below the cursor are no text to keep in view.
        let text_row = (0..self.len).rev().find(|&i| self.row(i).iter().any(|c| is_text(*c))).unwrap_or(0);
        let tail_x = self.row(text_row).iter().rposition(|c| is_text(*c)).unwrap_or(0);
        let tail = Spot { row: text_row, x: tail_x, pending: false };
        let mut spots = vec![to_logical(cursor), anchor, tail];
        spots.extend(saved.map(to_logical));
        // The rows to follow that are in this grid, after the others.
        let base = spots.len();
        let in_grid = |abs: u64| abs.checked_sub(self.first_abs).map(|i| i as usize).filter(|&i| i < self.len);
        let followed: Vec<Option<usize>> = follow.iter().map(|&(abs, _)| in_grid(abs)).collect();
        for (&(_, last), i) in follow.iter().zip(&followed) {
            if let Some(i) = *i {
                spots.push(Spot { row: i, x: if last { self.cols - 1 } else { 0 }, pending: false });
            }
        }
        let end = spots.iter().map(|s| s.row).fold(last_text, usize::max);
        // First pass: how many rows, and where the cursor lands.
        let made = self.rewrap(cols, end, &mut spots, &mut |_, _| {});
        // Row `r` of the new layout is absolute row `first_abs + r`, evicted or kept.
        let mut k = base;
        for (f, i) in follow.iter_mut().zip(&followed) {
            if i.is_some() {
                f.0 = self.first_abs + spots[k].row as u64;
                k += 1;
            }
        }
        let (c, a, t) = (spots[0].row, spots[1].row, spots[2].row);
        let grow = rows.saturating_sub(self.rows);
        // The screen starts where the old one did (with the row its first cell is now in),
        // unless that leaves rows free below while the cursor could keep its row (it was at
        // the bottom: history comes down, after `clear` it stays at the top); growing pulls
        // rows back as `resize` does. It goes down for text below the cursor (a cursor moved
        // up) as far as the cursor stays on it, and always far enough for the cursor. Rows
        // below the screen are dropped: what follows a cursor moved up may go with them.
        let keep_row = c - (cursor_y + grow).min(rows - 1).min(c);
        let top = keep_row.min(a).max((t + 1).saturating_sub(rows).min(c)).max((c + 1).saturating_sub(rows));
        // History keeps the cells it held, not its count of rows: a narrower width cuts the
        // same text into more rows, and they stay hot (and come back whole when it is wide
        // again) instead of going to the warm tier cut. Never more than before, and never
        // past HOT_MAX_BYTES (invariant 4).
        let held = hist * self.cols;
        let cap = HOT_MAX_BYTES / (cols * std::mem::size_of::<Cell>());
        let keep = Self::history_for(self.want_history, cols).max(held.div_ceil(cols).min(cap));
        let keep_start = top.saturating_sub(keep);
        let mut next =
            Grid::with_len(cols, rows, self.want_history, top + rows - keep_start, self.first_abs + keep_start as u64);
        // Second pass: the same rows, into the new ring or out to history.
        let mut spots2 = vec![to_logical(cursor), anchor, tail];
        spots2.extend(saved.map(to_logical));
        let mut i = 0usize;
        let first_abs = self.first_abs;
        self.rewrap(cols, end, &mut spots2, &mut |cells, flags| {
            if i < keep_start {
                if keep > 0 {
                    evict(first_abs + i as u64, cells, flags, cells.len());
                }
            } else if i < top + rows {
                let dst = i - keep_start;
                next.row_mut(dst).copy_from_slice(cells);
                *next.flags_mut(dst) = flags;
            }
            i += 1;
        });
        debug_assert_eq!(i, made);
        *self = next;
        let on_screen = |s: Spot| Spot { row: s.row.saturating_sub(top).min(rows - 1), ..s };
        (on_screen(spots[0]), spots.get(3).copied().map(on_screen))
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
            g.push_line(Cell::EMPTY, &mut |abs, cells, _, _| evicted.push((abs, text(cells))));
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
    fn regions_move_rows_like_a_plain_model_across_the_ring_seam() {
        // Scrolling inside a region moves slot numbers, not cells: check it against moving
        // the rows of a plain model, with history rotating the ring so that regions also
        // cross its seam (the rotation by reversals), and with full-screen scrolls between.
        let (cols, rows) = (3, 7);
        let mut g = Grid::new(cols, rows, 100);
        let mut model: Vec<String> = Vec::new();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        let mut next = 0u32;
        let mut label = || {
            next += 1;
            format!("{}", next % 1000)
        };
        for y in 0..rows {
            let s = label();
            put(&mut g, y, &s);
            model.push(s);
        }
        let mut seams = 0;
        for _ in 0..20_000 {
            match rnd(4) {
                0 => {
                    g.push_line(Cell::EMPTY, &mut |_, _, _, _| {});
                    model.remove(0);
                    let s = label();
                    put(&mut g, rows - 1, &s);
                    model.push(s);
                }
                op => {
                    let top = rnd(rows);
                    let bottom = top + rnd(rows - top);
                    let n = 1 + rnd(bottom + 1 - top);
                    let base = g.len - g.rows;
                    if g.pos(base + top) > g.pos(base + bottom) {
                        seams += 1;
                    }
                    if op == 1 {
                        g.region_up(top, bottom, n, Cell::EMPTY);
                        model[top..=bottom].rotate_left(n);
                        model[bottom + 1 - n..=bottom].iter_mut().for_each(String::clear);
                    } else {
                        g.region_down(top, bottom, n, Cell::EMPTY);
                        model[top..=bottom].rotate_right(n);
                        model[top..top + n].iter_mut().for_each(String::clear);
                    }
                    let y = rnd(rows);
                    if model[y].is_empty() {
                        let s = label();
                        put(&mut g, y, &s);
                        model[y] = s;
                    }
                }
            }
            let got: Vec<String> = (0..rows).map(|y| text(g.vrow(y))).collect();
            assert_eq!(got, model);
        }
        assert!(seams > 100, "regions crossed the ring seam {seams} times");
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
            g.push_line(Cell::EMPTY, &mut |_, _, _, _| {});
        }
        assert!(g.chunks.len() > 1);
        g.clear_history();
        assert_eq!(g.history_len(), 0);
        assert_eq!(g.chunks.len(), 1);
        assert_eq!(g.first_abs(), 500);
    }
}
