//! Search through the history (FR-HIS-6) in a thread of its own: fermad keeps its loop.
//!
//! [`History::search_source`] takes what the search reads without copying blocks: the cold
//! index, the warm blocks (shared buffers) and the block being built; fermad adds the hot
//! tier and the screen encoded the same way. [`Source::scan`] goes from the newest rows to
//! the oldest, block by block. A fast scan of each block for the bytes of the query's first
//! character (memchr's memmem) picks the lines worth matching; only those are decoded into
//! characters. A line wrapped over the edge of a block is joined with its rest.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferma_core::find::{Needle, fold_bytes, row_chars};
use memchr::memmem::Finder;

use crate::{BLOCK_HEADER, Cold};

/// Row flag of the encoded form: the row's line goes on in the next row.
const WRAPPED: u8 = crate::row::WRAPPED;

/// A match: the row and cell where it starts, its length in cells (it may go on over the
/// rows the line wraps into).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub row: u64,
    pub col: u32,
    pub len: u32,
}

enum Data {
    Raw(Arc<Vec<u8>>),
    Lz4 { lz4: Arc<Vec<u8>>, raw_len: u32 },
    Cold(Cold),
}

struct Part {
    first: u64,
    rows: u32,
    data: Data,
}

/// What a search reads, taken on fermad's thread and read on the search's.
pub struct Source {
    dirs: crate::keep::Dirs,
    parts: Vec<Part>,
    /// Which numbers the rows have here (`History::numbered_anew`).
    pub numbering: u32,
}

/// How a write of the history as text ended (FR-HIS-7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// Lines written.
    pub lines: u64,
    /// Blocks that could not be read (deleted under the budget, damaged).
    pub lost: u32,
    /// Stopped before the newest row (the window that asked went away).
    pub stopped: bool,
}

/// How a scan ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scanned {
    /// Stopped before the oldest row (a newer query, the session closed).
    pub stopped: bool,
    /// Blocks that could not be read (deleted under the budget, damaged).
    pub lost: u32,
}

/// One row of a line held over a block edge: its absolute number and encoded bytes.
struct LineRow {
    abs: u64,
    bytes: Vec<u8>,
}

/// Rows of a line held over to the older blocks: the head of the newer ones. Its matches
/// from `skip_from` on were told already (a long line is matched as it grows, see `bound`).
#[derive(Default)]
struct Carry {
    rows: Vec<LineRow>,
    skip_from: Option<u64>,
}

/// A line held over grows with every block it spans (output without a newline: minified
/// JSON, a progress bar on one line); past this many rows its newer part is matched at once.
const CARRY_ROWS: usize = 1024;
/// Rows kept at its start when it is: the part older blocks join.
const CARRY_KEEP: usize = 64;

/// Buffers a scan reuses from block to block (the block itself is in another).
#[derive(Default)]
struct Work {
    /// Matches still wanted with their places; past them only `counted` grows.
    keep: usize,
    counted: u64,
    rows: Vec<(u32, u32, u8)>,
    /// The block's text: escapes out, folded as the query is; where each row starts in it.
    text: Vec<u8>,
    row_at: Vec<u32>,
    cand: Vec<u32>,
    chars: Vec<(char, u8)>,
    starts: Vec<(u32, u64)>,
    folded: Vec<(char, u32, u32)>,
    hits: Vec<Hit>,
}

impl crate::History {
    /// What a search reads (FR-HIS-6): blocks are shared, not copied; the block being built
    /// (under 64 KiB) is.
    pub fn search_source(&self) -> Source {
        let mut parts: Vec<Part> = Vec::with_capacity(self.cold.len() + self.moving.len() + self.warm.len() + 1);
        for c in &self.cold {
            parts.push(Part { first: c.first, rows: c.rows, data: Data::Cold(*c) });
        }
        for w in self.moving.iter().chain(self.warm.iter()) {
            parts.push(Part {
                first: w.first,
                rows: w.rows,
                data: Data::Lz4 { lz4: w.lz4.clone(), raw_len: w.raw_len },
            });
        }
        if !self.building_offsets.is_empty() {
            parts.push(Part {
                first: self.building_first,
                rows: self.building_offsets.len() as u32,
                data: Data::Raw(Arc::new(self.building.clone())),
            });
        }
        // Rows older than the first still kept are gone.
        parts.retain(|p| p.first + p.rows as u64 > self.first);
        parts.sort_by_key(|p| p.first);
        Source { dirs: self.dirs.clone(), parts, numbering: self.numbering() }
    }
}

impl Source {
    /// Rows newer than all the others (the hot tier and the screen), encoded as the history
    /// encodes them (`row::encode_row`).
    pub fn push_raw(&mut self, first: u64, rows: u32, raw: Vec<u8>) {
        if rows > 0 {
            self.parts.push(Part { first, rows, data: Data::Raw(Arc::new(raw)) });
        }
    }

    /// Rows the scan covers.
    pub fn rows(&self) -> u64 {
        self.parts.iter().map(|p| p.rows as u64).sum()
    }

    /// Matches from the newest rows to the oldest: `out` takes each block's (empty ones too),
    /// in order within the block, and how many more it counted without their places: after `keep`
    /// matches with places only the count goes on (a window shows "3 of 120,000" and steps
    /// through the newest). Stops when `stop` is set.
    pub fn scan(&self, needle: &Needle, keep: usize, stop: &AtomicBool, out: &mut dyn FnMut(&[Hit], u64)) -> Scanned {
        let mut w = Work { keep, ..Work::default() };
        let (mut buf, mut z) = (Vec::new(), Vec::new());
        let mut open: Option<(u32, File)> = None;
        let mut dec = zstd::bulk::Decompressor::new().ok();
        // The head of the newer block: rows that may go on a line begun in this one.
        let mut carry: Option<Carry> = None;
        let mut done = Scanned::default();
        let piece = needle.piece();
        let finder = (!piece.is_empty()).then(|| Finder::new(&piece));
        // Without a piece: the first character in every form it can take.
        let forms_bytes = if finder.is_none() { needle.first_forms() } else { Vec::new() };
        let forms: Vec<Finder<'_>> = forms_bytes.iter().map(Finder::new).collect();
        // The whole query a byte scan can find: its matches need no characters compared.
        let exact = needle.piece_is_all() && finder.is_some();
        // A piece that leaves a letter out (é of "ms é") may be in nearly every line: such a
        // line must also hold the letter in one of its forms.
        let rare_bytes = if finder.is_some() && !exact { needle.rare_forms() } else { Vec::new() };
        let rare: Vec<Finder<'_>> = rare_bytes.iter().map(Finder::new).collect();
        for p in self.parts.iter().rev() {
            if stop.load(Ordering::Relaxed) {
                done.stopped = true;
                return done;
            }
            let raw: &[u8] = match &p.data {
                Data::Raw(r) => r,
                Data::Lz4 { lz4, raw_len } => {
                    buf.resize(*raw_len as usize, 0);
                    match lz4_flex::block::decompress_into(lz4, &mut buf) {
                        Ok(n) => &buf[..n],
                        Err(_) => &[],
                    }
                }
                Data::Cold(c) => match read_cold(&self.dirs, c, &mut open, &mut z, &mut buf, dec.as_mut()) {
                    Ok(()) => &buf,
                    Err(_) => &[],
                },
            };
            if raw.is_empty() {
                // A lost block: no line goes on over it.
                done.lost += 1;
                flush(&mut carry, needle, &mut w, out);
                continue;
            }
            let left = begin(&mut w);
            scan_part(raw, p.first, needle, finder.as_ref().map(|f| (f, exact)), &forms, &rare, &mut carry, &mut w);
            emit_kept(&mut w, left, out);
        }
        flush(&mut carry, needle, &mut w, out);
        done
    }
}

impl Source {
    /// FR-HIS-7: every row as plain text, oldest first, into `out`: escape sequences out, a
    /// line wrapped over the edge of the screen (or of a block) joined back, spaces at the end
    /// of a line and the empty lines at the end left out. Block by block, buffers reused: the
    /// history is never in memory whole. Stops when `stop` is set.
    pub fn write_text(&self, out: &mut dyn io::Write, stop: &AtomicBool) -> io::Result<Written> {
        let (mut buf, mut z) = (Vec::new(), Vec::new());
        let mut open: Option<(u32, File)> = None;
        let mut dec = zstd::bulk::Decompressor::new().ok();
        let mut rows = Vec::new();
        let mut done = Written::default();
        let mut line = Line { out, begun: false, spaces: String::new(), blank: 0, lines: 0 };
        for p in &self.parts {
            if stop.load(Ordering::Relaxed) {
                done.stopped = true;
                return Ok(done);
            }
            let raw: &[u8] = match &p.data {
                Data::Raw(r) => r,
                Data::Lz4 { lz4, raw_len } => {
                    buf.resize(*raw_len as usize, 0);
                    match lz4_flex::block::decompress_into(lz4, &mut buf) {
                        Ok(n) => &buf[..n],
                        Err(_) => &[],
                    }
                }
                Data::Cold(c) => match read_cold(&self.dirs, c, &mut open, &mut z, &mut buf, dec.as_mut()) {
                    Ok(()) => &buf,
                    Err(_) => &[],
                },
            };
            if raw.is_empty() {
                // A lost block: the line it ends is not joined with what comes after.
                done.lost += 1;
                line.break_off()?;
                continue;
            }
            block_rows(raw, &mut rows);
            for r in &rows {
                line.add(&crate::row::row_text(&raw[r.0 as usize..r.1 as usize]))?;
                if r.2 & WRAPPED == 0 {
                    line.end()?;
                }
            }
        }
        line.break_off()?;
        line.out.flush()?;
        done.lines = line.lines;
        Ok(done)
    }
}

/// A line on its way into the file of `write_text`, row by row: one line may be all of the
/// history (a file without a newline), and only the spaces it may end with wait.
struct Line<'a> {
    out: &'a mut dyn io::Write,
    /// Text of it is out.
    begun: bool,
    /// What may be the spaces at its end.
    spaces: String,
    /// Empty lines held back: written only when text comes after them.
    blank: u64,
    lines: u64,
}

/// More spaces than this in a row are text.
const SPACES_MOST: usize = 1 << 20;

impl Line<'_> {
    fn add(&mut self, row: &str) -> io::Result<()> {
        let text = row.trim_end();
        if !text.is_empty() || self.spaces.len() > SPACES_MOST {
            for _ in 0..std::mem::take(&mut self.blank) {
                self.out.write_all(b"\n")?;
                self.lines += 1;
            }
            self.begun = true;
            self.out.write_all(self.spaces.as_bytes())?;
            self.spaces.clear();
            self.out.write_all(text.as_bytes())?;
        }
        self.spaces.push_str(&row[text.len()..]);
        Ok(())
    }

    fn end(&mut self) -> io::Result<()> {
        self.spaces.clear();
        if !std::mem::take(&mut self.begun) {
            self.blank += 1;
            return Ok(());
        }
        self.lines += 1;
        self.out.write_all(b"\n")
    }

    /// Nothing more of it comes: the history ends here, or a lost block.
    fn break_off(&mut self) -> io::Result<()> {
        if self.begun || !self.spaces.is_empty() { self.end() } else { Ok(()) }
    }
}

/// Matches a line held over from a newer block on its own: nothing older goes on into it.
fn flush(carry: &mut Option<Carry>, needle: &Needle, w: &mut Work, out: &mut dyn FnMut(&[Hit], u64)) {
    if let Some(line) = carry.take() {
        let left = begin(w);
        match_line(line.rows.iter().map(|r| (r.abs, r.bytes.as_slice())), needle, line.skip_from, w);
        emit_kept(w, left, out);
    }
}

/// Before a block: places for all its matches while any are still wanted (a block is
/// matched oldest row first, and the ones kept are its newest).
fn begin(w: &mut Work) -> usize {
    let left = w.keep;
    if left > 0 {
        w.keep = usize::MAX;
    }
    left
}

/// Hands a block's matches out: the newest `left` with their places, the rest counted.
fn emit_kept(w: &mut Work, left: usize, out: &mut dyn FnMut(&[Hit], u64)) {
    if left > 0 {
        // Oldest first: a long line's start, matched last (`bound`), is older than the rest.
        w.hits.sort_unstable_by_key(|h| (h.row, h.col));
        let n = w.hits.len();
        if n > left {
            w.counted += (n - left) as u64;
            w.hits.drain(..n - left);
        }
        w.keep = left - w.hits.len();
    }
    emit(w, out);
}

/// Hands a block's matches out; after a block without any too (an empty call), so that
/// the taker can send on what it holds on time while the scan goes through blocks with none.
fn emit(w: &mut Work, out: &mut dyn FnMut(&[Hit], u64)) {
    out(&w.hits, w.counted);
    w.hits.clear();
    w.counted = 0;
}

/// Reads and decompresses a cold block into `raw`, keeping its segment open for the next.
fn read_cold(
    dirs: &crate::keep::Dirs,
    c: &Cold,
    open: &mut Option<(u32, File)>,
    z: &mut Vec<u8>,
    raw: &mut Vec<u8>,
    dec: Option<&mut zstd::bulk::Decompressor<'static>>,
) -> io::Result<()> {
    if open.as_ref().is_none_or(|(s, _)| *s != c.segment) {
        *open = Some((c.segment, dirs.open(c.segment)?));
    }
    let (_, f) = open.as_mut().unwrap();
    f.seek(SeekFrom::Start(c.offset))?;
    let mut head = [0u8; BLOCK_HEADER];
    f.read_exact(&mut head)?;
    let (len, crc, raw_len) = crate::check_head(&head, c)?;
    z.resize(len as usize, 0);
    f.read_exact(z)?;
    if crc32fast::hash(z) != crc {
        return Err(io::Error::other("checksum mismatch"));
    }
    raw.clear();
    raw.reserve(raw_len as usize);
    let dec = dec.ok_or_else(|| io::Error::other("no zstd decompressor"))?;
    let n = dec.decompress_to_buffer(z.as_slice(), raw)?;
    if n != raw_len as usize {
        return Err(io::Error::other("block shorter than its header says"));
    }
    Ok(())
}

/// Rows of an encoded block: (start of the bytes, end, flags).
fn block_rows(raw: &[u8], out: &mut Vec<(u32, u32, u8)>) {
    out.clear();
    let mut at = 0usize;
    while at < raw.len() {
        let (mut n, mut shift) = (0u64, 0);
        loop {
            let Some(&b) = raw.get(at) else { return };
            at += 1;
            n |= ((b & 0x7f) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 || shift > 56 {
                break;
            }
        }
        let len = n as usize;
        if len == 0 || at + len > raw.len() {
            return;
        }
        out.push(((at + 1) as u32, (at + len) as u32, raw[at]));
        at += len;
    }
}

/// One block, newest rows of the scan so far just after it: its lines are matched, its
/// first line is held over (a block before it may hold that line's start), and its last
/// line takes the line held over from the newer block when it wraps into it.
#[allow(clippy::too_many_arguments)]
fn scan_part(
    raw: &[u8],
    first: u64,
    needle: &Needle,
    finder: Option<(&Finder<'_>, bool)>,
    forms: &[Finder<'_>],
    rare: &[Finder<'_>],
    carry: &mut Option<Carry>,
    w: &mut Work,
) {
    let mut rows = std::mem::take(&mut w.rows);
    block_rows(raw, &mut rows);
    if rows.is_empty() {
        w.rows = rows;
        return;
    }
    // The block's text, and where in it the piece of the query stands: the lines worth
    // matching. Without a piece (a query of letters the byte fold does not know) every line.
    w.text.clear();
    w.row_at.clear();
    for r in &rows {
        w.row_at.push(w.text.len() as u32);
        fold_bytes(&raw[r.0 as usize..r.1 as usize], needle.folds(), &mut w.text);
        // Lines apart: a byte match over the end of one into the next is no match, and would
        // take the place of a true one at the start of the next (a query "--" after "a -").
        // A query holds no newline (Needle drops control characters).
        if r.2 & WRAPPED == 0 {
            w.text.push(b'\n');
        }
    }
    w.row_at.push(w.text.len() as u32);
    let mut cand = std::mem::take(&mut w.cand);
    cand.clear();
    match finder {
        Some((f, _)) => cand.extend(f.find_iter(&w.text).map(|i| i as u32)),
        None => {
            // Only letters the byte fold does not know: the first one in each of its forms.
            for f in forms {
                cand.extend(f.find_iter(&w.text).map(|i| i as u32));
            }
            cand.sort_unstable();
        }
    }
    let end = first + rows.len() as u64;
    let joins = rows.last().is_some_and(|r| r.2 & WRAPPED != 0)
        && carry.as_ref().is_some_and(|c| c.rows.first().is_some_and(|r| r.abs == end));
    // Lines: [start, stop) in rows.
    let mut start = 0usize;
    let mut head: Option<Carry> = None;
    let n = rows.len();
    let mut c = 0usize;
    while start < n {
        let mut stop = start;
        while stop < n && rows[stop].2 & WRAPPED != 0 {
            stop += 1;
        }
        let stop = (stop + 1).min(n);
        let last = stop == n;
        let owned = |a: usize, b: usize| -> Vec<LineRow> {
            (a..b)
                .map(|k| LineRow { abs: first + k as u64, bytes: raw[rows[k].0 as usize..rows[k].1 as usize].to_vec() })
                .collect()
        };
        if start == 0 {
            // The first line waits: an older block may hold its start. When it is also the
            // last and wraps into the held-over line, the two wait together.
            let mut h = Carry { rows: owned(start, stop), skip_from: None };
            if last && joins {
                let c = carry.take().unwrap_or_default();
                h.rows.extend(c.rows);
                h.skip_from = c.skip_from;
            }
            head = Some(h);
        } else if last && joins {
            let c = carry.take().unwrap_or_default();
            let mut line = owned(start, stop);
            line.extend(c.rows);
            match_line(line.iter().map(|r| (r.abs, r.bytes.as_slice())), needle, c.skip_from, w);
        } else {
            // Only a line with the piece of the query starting in it.
            let (a, b) = (w.row_at[start], w.row_at[stop]);
            while c < cand.len() && cand[c] < a {
                c += 1;
            }
            let has_rare = || rare.is_empty() || rare.iter().any(|f| f.find(&w.text[a as usize..b as usize]).is_some());
            if c < cand.len() && cand[c] < b && has_rare() {
                match finder {
                    Some((f, true)) => exact_line(f, first, start, a, b, w),
                    _ => match_line(
                        (start..stop).map(|k| (first + k as u64, &raw[rows[k].0 as usize..rows[k].1 as usize])),
                        needle,
                        None,
                        w,
                    ),
                }
            }
        }
        start = stop;
    }
    // The line held over from the newer block, when it did not join: on its own.
    if let Some(line) = carry.take() {
        match_line(line.rows.iter().map(|r| (r.abs, r.bytes.as_slice())), needle, line.skip_from, w);
    }
    *carry = head;
    if let Some(c) = carry.as_mut() {
        bound(c, needle, w);
    }
    w.rows = rows;
    w.cand = cand;
}

/// Matches of a query a byte scan finds whole, in the line of rows from `start` whose text
/// is `w.text[a..b]`: positions turn into cells, by bytes where the row is ASCII.
fn exact_line(f: &Finder<'_>, first: u64, start: usize, a: u32, b: u32, w: &mut Work) {
    if w.keep == 0 {
        w.counted += f.find_iter(&w.text[a as usize..b as usize]).count() as u64;
        return;
    }
    // Out of `w` while matches go into it.
    let (text, row_at) = (std::mem::take(&mut w.text), std::mem::take(&mut w.row_at));
    let line = &text[a as usize..b as usize];
    let len_bytes = f.needle().len();
    for at in f.find_iter(line) {
        let pos = a + at as u32;
        let k = row_at.partition_point(|&r| r <= pos).saturating_sub(1).max(start);
        let row0 = row_at[k] as usize;
        let cells_of = |s: &[u8]| -> u32 {
            if s.is_ascii() {
                s.len() as u32
            } else {
                // As row_chars counts them: a character after a zero-width joiner adds none.
                std::str::from_utf8(s).map_or(s.len() as u32, ferma_core::find::text_cells)
            }
        };
        let before = &text[row0..pos as usize];
        let col = if before.is_ascii() && text[pos as usize].is_ascii() {
            before.len() as u32
        } else {
            // A first character of no width (a combining mark, one after a joiner) starts on the
            // cell it joins, as Needle::find places it.
            let s = std::str::from_utf8(before).unwrap_or("");
            let first = std::str::from_utf8(&text[pos as usize..pos as usize + len_bytes])
                .ok()
                .and_then(|m| m.chars().next())
                .unwrap_or(' ');
            ferma_core::find::place(s, first)
        };
        // From the row's start: a character after a joiner before the match counts none.
        let len = (cells_of(&text[row0..pos as usize + len_bytes]).saturating_sub(col)).max(1);
        push(w, Hit { row: first + k as u64, col, len });
    }
    (w.text, w.row_at) = (text, row_at);
}

/// A match: kept with its place while places are wanted, else counted.
#[inline]
fn push(w: &mut Work, hit: Hit) {
    if w.keep > 0 {
        w.keep -= 1;
        w.hits.push(hit);
    } else {
        w.counted += 1;
    }
}

/// Keeps a held-over line within `CARRY_ROWS`: past it, the rows after its first
/// `CARRY_KEEP` are matched now (the line ends among them, nothing newer joins it), and
/// the line keeps its start and enough of those rows for a match that begins in the start
/// to end there; matches told now are not told again.
fn bound(c: &mut Carry, needle: &Needle, w: &mut Work) {
    if c.rows.len() <= CARRY_ROWS {
        return;
    }
    let rest = c.rows.split_off(CARRY_KEEP);
    match_line(rest.iter().map(|r| (r.abs, r.bytes.as_slice())), needle, c.skip_from, w);
    // A match is at most two cells a character long.
    let want = needle.chars().len() as u32 * 2;
    let mut cells = 0u32;
    let mut chars = Vec::new();
    c.skip_from = rest.first().map(|r| r.abs);
    for r in rest {
        if cells >= want {
            break;
        }
        chars.clear();
        row_chars(&r.bytes, &mut chars);
        cells += chars.iter().map(|x| x.1 as u32).sum::<u32>().max(1);
        c.rows.push(r);
    }
}

/// Matches one line given as its rows (absolute number, encoded bytes): hits go to
/// `w.hits` with the row and column each starts at.
fn match_line<'a>(rows: impl Iterator<Item = (u64, &'a [u8])>, needle: &Needle, skip_from: Option<u64>, w: &mut Work) {
    w.chars.clear();
    w.starts.clear();
    let mut cells = 0u32;
    for (abs, bytes) in rows {
        w.starts.push((cells, abs));
        let from = w.chars.len();
        row_chars(bytes, &mut w.chars);
        cells += w.chars[from..].iter().map(|c| c.1 as u32).sum::<u32>();
    }
    let (starts, hits, keep, counted) = (&w.starts, &mut w.hits, &mut w.keep, &mut w.counted);
    needle.find(&w.chars, &mut w.folded, |at, len| {
        let k = starts.partition_point(|s| s.0 <= at).saturating_sub(1);
        let (cell0, abs) = starts[k];
        // Told already, when the newer part of a long line was matched.
        if skip_from.is_some_and(|s| abs >= s) {
            return;
        }
        if *keep == 0 {
            *counted += 1;
            return;
        }
        *keep -= 1;
        hits.push(Hit { row: abs, col: at - cell0, len });
    });
}
