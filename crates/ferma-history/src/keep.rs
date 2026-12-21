//! The history of a pinned tab on disk (FR-HIS-9, ADR-0021): it goes to disk block by block
//! as it comes, each segment with its index beside it (`seg000000.ix`), and the session's
//! folder outlives the session. What the files do not hold (the screen, the hot rows, the
//! block being filled) is the saved state, one file replaced whole.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::TrySendError;

use crate::{BLOCK_HEADER, Budgets, Cold, HEADER, History, Job, O_NOFOLLOW, RAW_MAX, Worker, private_dir};

/// The saved state of a pinned tab, in its folder.
pub const SCREEN_FILE: &str = "screen.state";
const SCREEN_MAGIC: &[u8; 4] = b"FRMT";
/// Format of the saved files; one this version does not know is left alone.
pub const SAVED_FORMAT: u8 = 1;
/// A saved state never decompresses to more than this.
const STATE_MAX: usize = 256 * 1024 * 1024;
/// An entry of a segment's index: first row, rows, raw length, segment, offset, length.
const ENTRY: usize = 32;

/// Where the files of a history are: while a folder is on its way to another place (the
/// history thread moves it after the writes before it), a block may still be in the old one.
#[derive(Clone)]
pub(crate) struct Dirs {
    pub dir: Arc<Path>,
    pub old: Option<Arc<Path>>,
}

impl Dirs {
    pub fn open(&self, segment: u32) -> io::Result<File> {
        let name = segment_name(segment);
        match (File::open(self.dir.join(&name)), &self.old) {
            (Err(e), Some(old)) if e.kind() == io::ErrorKind::NotFound => {
                // Moved between the two looks: in its new place now.
                File::open(old.join(&name)).or_else(|_| File::open(self.dir.join(&name)))
            }
            (r, _) => r,
        }
    }
}

pub(crate) fn segment_name(segment: u32) -> String {
    format!("seg{segment:06}.fz")
}

pub(crate) fn index_name(segment: u32) -> String {
    format!("seg{segment:06}.ix")
}

/// Which life of a history a job belongs to: one cleared or gone since is not written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub(crate) owner: u64,
    pub(crate) generation: u32,
    pub serial: u64,
    /// Segments before this one hold nothing of it: erased, they go once the state is there.
    pub(crate) before: u32,
    /// The state on disk is an erased one (`erase_waits`).
    pub(crate) erased: bool,
}

/// How a saved file went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// Its history was cleared or closed meanwhile: nothing was written.
    Skipped,
    Failed {
        error: String,
        full: bool,
    },
}

/// The end of a `Worker::save` or `Worker::put`, told through `Worker::results`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveDone {
    pub owner: u64,
    pub serial: u64,
    pub outcome: Outcome,
    /// The state that could not be written, for another try, and the life of the history it
    /// tells of (`History::is_current`).
    pub state: Option<(Ticket, Vec<u8>)>,
}

impl Worker {
    /// Queues a job without waiting; it comes back when the history thread is behind (try
    /// again after it wakes the loop) or gone.
    fn offer(&self, job: Job) -> Result<(), Job> {
        match self.tx.try_send(job) {
            Ok(()) => {
                self.pending.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                Ok(())
            }
            Err(TrySendError::Full(job) | TrySendError::Disconnected(job)) => Err(job),
        }
    }

    /// Queues a job that must keep its place among the others: waits for room, at most the one
    /// job the thread is busy with.
    pub(crate) fn insist(&self, job: Job) {
        if self.tx.send(job).is_ok() {
            self.pending.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
    }

    /// `save` and `put` would be taken now. When not, the thread wakes the loop once they are.
    pub fn has_room(&self) -> bool {
        self.pending.load(std::sync::atomic::Ordering::Acquire) <= crate::QUEUE + crate::RESERVE
    }

    /// The state of a pinned tab into its folder: compressed and written on the history
    /// thread, after the blocks queued before it; the old one stays until the new one is whole.
    /// The state comes back when the thread has no room for it yet.
    pub fn save(&self, ticket: Ticket, dir: &Path, state: Vec<u8>) -> Result<(), Vec<u8>> {
        self.offer(Job::Save { ticket, dir: dir.to_path_buf(), state }).map_err(|job| match job {
            Job::Save { state, .. } => state,
            _ => Vec::new(),
        })
    }

    /// A small file of fermad's own (the list of pinned tabs), replaced whole; its end comes
    /// with owner 0.
    pub fn put(&self, serial: u64, path: &Path, bytes: Vec<u8>) -> bool {
        self.offer(Job::Put { serial, path: path.to_path_buf(), bytes }).is_ok()
    }

    /// Ends of `save` and `put` since the last call.
    pub fn results(&self) -> Vec<SaveDone> {
        std::mem::take(&mut self.lock().saves)
    }

    /// Deletes the folder of a pinned tab that was closed asleep: no history of it is open, so
    /// nothing is on its way there. An open one goes with `History::forget`.
    pub fn discard(&self, dir: &Path) {
        self.remove(dir.to_path_buf());
    }
}

impl History {
    /// The tab is pinned: its files move to `dir`, stay there when the session goes, and every
    /// full block goes to disk at once (the warm tier is only room for a slow disk).
    pub fn keep(&mut self, dir: PathBuf) {
        self.kept = true;
        self.reach_back();
        self.relocate(dir, true);
        self.claim_folder();
        self.enforce();
    }

    /// Unpinned: an ordinary history again, its files in `dir` until the session goes.
    pub fn unkeep(&mut self, dir: PathBuf) {
        self.kept = false;
        self.claim_folder();
        self.trimmed = false;
        self.relocate(dir, false);
    }

    /// The folder of a pinned tab is there as long as the tab is, cleared or not.
    fn claim_folder(&self) {
        if let Some(w) = &self.worker {
            let mut s = w.lock();
            if self.kept {
                s.folders.insert(self.owner, self.dirs.dir.to_path_buf());
            } else {
                s.folders.remove(&self.owner);
            }
        }
    }

    fn relocate(&mut self, dir: PathBuf, index: bool) {
        let from = std::mem::replace(&mut self.dirs.dir, Arc::from(dir));
        if let Some(w) = &self.worker
            && self.on_disk
        {
            self.dirs.old = Some(from.clone());
            w.insist(Job::Move(Move {
                owner: self.owner,
                generation: self.generation,
                from: from.to_path_buf(),
                to: self.dirs.dir.to_path_buf(),
                index,
                known: if index { self.cold.iter().copied().collect() } else { Vec::new() },
            }));
        }
    }

    /// The tab is closed for good: its files go, and what is still queued for them is dropped.
    pub fn forget(mut self) {
        self.kept = false;
        self.claim_folder();
        // A new life: the blocks and states queued in the old one are skipped.
        self.clear();
        // The folder may hold a state this history was not told of.
        self.on_disk = true;
    }

    /// Deletes the files of this history, in the old folder too: a move that failed left them
    /// there.
    pub(crate) fn remove_files(&mut self) {
        if let Some(w) = &self.worker {
            w.remove(self.dirs.dir.to_path_buf());
            if let Some(old) = self.dirs.old.take() {
                w.remove(old.to_path_buf());
            }
        }
    }

    pub fn is_kept(&self) -> bool {
        self.kept
    }

    /// A kept history handed over by another fermad (FR-SES-10): its files are in place.
    pub fn still_kept(&mut self) {
        self.kept = true;
        self.on_disk = true;
        self.claim_folder();
        self.enforce();
    }

    /// The number `Worker::results` knows it by.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    /// The life of this history now, for `Worker::save`.
    pub fn ticket(&self, serial: u64) -> Ticket {
        Ticket {
            owner: self.owner,
            generation: self.generation,
            serial,
            before: self.first_segment,
            erased: self.erased,
        }
    }

    /// Nothing was cleared since `ticket` was taken: what it goes with may still be written.
    pub fn is_current(&self, ticket: &Ticket) -> bool {
        (ticket.owner, ticket.generation) == (self.owner, self.generation)
    }

    /// A state of this history was given to `Worker::save`: clearing it deletes that file too.
    pub fn saved(&mut self) {
        self.on_disk = true;
        self.erased = false;
    }

    /// What is on disk was erased and only waits for the next state (`clear_later`).
    pub fn erase_waits(&self) -> bool {
        self.erased
    }

    /// Told by the fermad before this one.
    pub fn set_erase_waits(&mut self, on: bool) {
        self.erased = on && self.kept;
    }

    /// No state comes any more (`history.disk = false`): what waits for one goes now, after
    /// whatever is queued before. The thread is sure to do it: its place is waited for.
    pub fn erase_now(&mut self) {
        if let Some(w) = self.worker.as_ref().filter(|_| std::mem::take(&mut self.erased)) {
            w.insist(Job::Erase { dir: self.dirs.dir.to_path_buf(), before: self.first_segment });
        }
    }

    /// That state could not be written: it waits for another.
    pub fn not_saved(&mut self, ticket: &Ticket) {
        self.erased |= ticket.erased && self.is_current(ticket);
    }

    /// While `on`, ED 3 leaves the files until the next saved state (`clear_later`).
    pub fn set_redraws(&mut self, on: bool) {
        self.redraws = on;
    }

    /// `history.disk` changed (FR-HIS-4), or the disk is tried again after a failure: off,
    /// nothing more is written and what is on disk stays; on again, the history goes on there,
    /// with what it had.
    pub fn set_disk(&mut self, on: bool) {
        self.budgets.disk = on;
        self.disk_failed = false;
        if on {
            self.reach_back();
            self.next_attempt();
            self.enforce();
        }
    }

    /// Writing starts again with the oldest block in memory: not before every one queued
    /// behind the one that failed is back.
    pub(crate) fn next_attempt(&mut self) {
        self.attempt = self.attempt.wrapping_add(1);
        self.regroup = !self.moving.is_empty();
    }

    /// Rows dropped from memory (the disk was full, behind, or off) put everything before them out
    /// of reach, on disk as it is: back it comes, up to one row in their place.
    pub(crate) fn reach_back(&mut self) {
        self.take_results();
        let here = self.moving.iter().chain(&self.warm).map(|b| b.first).min();
        let here = here.unwrap_or_else(|| self.building_first_or_end());
        // The prompts before the dropped rows have other numbers from now on.
        let first = self.first;
        self.prompts.retain(|&p| p >= first);
        close_gaps(&mut self.cold, here);
        if let Some(c) = self.cold.front().filter(|c| c.first < first) {
            self.first = c.first;
            self.numbered = (self.numbered.0.wrapping_add(1), self.numbered.1.max(first));
        }
        self.cache.clear();
    }

    /// Which numbers the rows have: they change when older ones come back.
    pub fn numbering(&self) -> u32 {
        self.numbered.0
    }

    /// What was known of rows before this one when `numbering` said `then` is of others now.
    pub fn numbered_anew(&self, then: u32) -> u64 {
        if then == self.numbered.0 { 0 } else { self.numbered.1 }
    }

    /// After a panic while a row was taken in (ADR-0007): the block being filled may hold half
    /// of it and goes; everything before it is whole. The number of the next row.
    pub fn keep_whole(&mut self) -> u64 {
        self.take_results();
        self.building.clear();
        self.building_offsets.clear();
        let warm = self.warm.iter().chain(&self.moving).map(|b| b.first + b.rows as u64);
        let cold = self.cold.back().map(|c| c.first + c.rows as u64);
        self.end = warm.chain(cold).max().unwrap_or(self.first);
        let end = self.end;
        self.prompts.retain(|&p| p < end);
        self.cache.clear();
        end
    }

    /// The disk budget of this history from now on (the settings changed).
    pub fn set_cold_budget(&mut self, bytes: u64) {
        self.budgets.cold = bytes;
        self.trim_cold();
    }

    /// Blocks indexed at most: more with a larger budget, or a log, whose blocks are small on
    /// disk, would not gain by it.
    pub fn max_blocks(&self) -> usize {
        crate::MAX_COLD_BLOCKS * usize::try_from((self.budgets.cold >> 30).max(1)).unwrap_or(1)
    }

    /// How near the history on disk is to losing its oldest lines: 1 at the limit.
    pub fn fullness(&self) -> f64 {
        let size = self.cold_bytes as f64 / (self.budgets.cold as f64).max(1.0);
        size.max(self.cold.len() as f64 / self.max_blocks() as f64)
    }

    /// Lines were removed for the limit since the last clear: the history starts with a row
    /// that says so.
    pub fn trimmed(&self) -> bool {
        self.trimmed
    }

    pub fn set_trimmed(&mut self, on: bool) {
        self.trimmed = on && self.kept;
    }

    /// What the files do not hold for certain: as `hand_over`, without the cold index (the
    /// segments have theirs).
    pub fn save_state(&mut self) -> Vec<u8> {
        self.collect();
        self.encode_state(false)
    }

    /// A history saved by an earlier run: `state` from `save_state` and the segments in `dir`.
    /// Blocks newer than the state (fermad was killed before the next save) are cut off: their
    /// rows are in the state's screen. None for a state this version cannot read.
    pub fn open(owner: u64, dir: PathBuf, budgets: Budgets, worker: Option<Worker>, state: &[u8]) -> Option<History> {
        // Its blocks in memory stay there until the cold ones are in place.
        let mut h = History::decode_state(owner, dir, budgets, worker, state)?;
        h.kept = true;
        h.on_disk = true;
        h.claim_folder();
        let until = h.warm.front().map_or(h.building_first_or_end(), |b| b.first);
        let Found { mut cold, segment, bytes, limits } = read_indexes(&h.dirs.dir, h.first_segment, until, &h.limits);
        h.limits = limits;
        // Rows that never reached the disk. What the state says of prompts is of its own rows.
        let saved = h.first;
        h.prompts.retain(|&p| p >= saved);
        close_gaps(&mut cold, until);
        let first = cold.front().map_or(until, |c: &Cold| c.first);
        h.trimmed = first > h.first;
        h.first = first;
        h.cold_bytes = cold.iter().map(|c| c.len as u64 + BLOCK_HEADER as u64).sum();
        h.first_segment = cold.front().map_or(segment, |c| c.segment);
        h.cold = cold;
        h.segment = segment;
        h.segment_bytes = bytes;
        h.trim_cold();
        h.enforce();
        Some(h)
    }

    /// What the segments in `dir` hold, when there is no state to go with them (it is damaged,
    /// NFR-REL-6): the rows on disk, and nothing after them.
    pub fn recover(owner: u64, dir: PathBuf, budgets: Budgets, worker: Option<Worker>) -> History {
        let mut h = History::new(owner, dir, budgets, worker);
        h.kept = true;
        h.on_disk = true;
        h.claim_folder();
        let Found { mut cold, segment, bytes, limits } = read_indexes(&h.dirs.dir, 0, u64::MAX, &[]);
        h.limits = limits;
        close_gaps(&mut cold, u64::MAX);
        if let (Some(a), Some(b)) = (cold.front(), cold.back()) {
            (h.first, h.end) = (a.first, b.first + b.rows as u64);
            h.first_segment = a.segment;
        }
        h.cold_bytes = cold.iter().map(|c| c.len as u64 + BLOCK_HEADER as u64).sum();
        h.cold = cold;
        (h.segment, h.segment_bytes) = (segment, bytes);
        h.trim_cold();
        h
    }

    fn building_first_or_end(&self) -> u64 {
        if self.building_offsets.is_empty() { self.end } else { self.building_first }
    }
}

/// Rows that never reached the disk (it was full, or off) leave one row that says so, not one
/// each: the blocks before them move up to it. `next`: the first row after all of these blocks.
/// The files keep the old numbers, and the same is found at every opening.
fn close_gaps(cold: &mut std::collections::VecDeque<Cold>, mut next: u64) {
    let mut shift = 0;
    for c in cold.iter_mut().rev() {
        let end = c.first + c.rows as u64 + shift;
        if next != u64::MAX && end + 1 < next {
            shift += next - 1 - end;
        }
        c.first += shift;
        next = c.first;
    }
}

/// Empties the folder of a pinned tab that was cleared. Nothing is made anew: a full disk has
/// no room for it. Under another name meanwhile: what is left by a crash is no tab's history.
pub(crate) fn wipe(dir: &Path) {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let aside = dir.with_file_name(format!("{}{name}", crate::WIPED));
    crate::remove_path(&aside);
    if std::fs::rename(dir, &aside).is_ok() {
        finish_wipe(&aside, dir);
    } else if dir.is_dir() {
        empty(dir);
    } else {
        // Nothing was written there yet.
        let _ = private_dir(dir);
    }
}

fn empty(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        crate::remove_path(&e.path());
    }
}

fn finish_wipe(aside: &Path, dir: &Path) {
    empty(aside);
    let _ = std::fs::rename(aside, dir);
}

/// At the start: folders of pinned tabs fermad was killed while it emptied them.
pub fn finish_wipes(root: &Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if let Some(name) = e.file_name().to_str().and_then(|n| n.strip_prefix(crate::WIPED)) {
            finish_wipe(&e.path(), &root.join(name));
        }
    }
}

/// Deletes the segments before `before`, with their indexes.
pub(crate) fn remove_segments(dir: &Path, before: u32) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if let Some(s) = segment_of(&e.file_name().to_string_lossy()).filter(|&s| s < before) {
            let _ = std::fs::remove_file(e.path());
            let _ = std::fs::remove_file(dir.join(index_name(s)));
        }
    }
}

/// How far a segment is ours: what follows is newer than the state and could not be cut off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Limit {
    pub segment: u32,
    pub len: u64,
}

/// What `read_indexes` found: the blocks, the segment to go on with and its size.
struct Found {
    cold: std::collections::VecDeque<Cold>,
    segment: u32,
    bytes: u64,
    limits: Vec<Limit>,
}

/// The blocks of the segments in `dir` from segment `from` on, oldest first, up to row `until`.
/// Whatever is newer, or does not follow, is cut from the files; segments before `from` were
/// erased. A full disk refuses to shorten a file: then the rest of it is passed over from now on
/// (`limits`), and the history goes on in a segment of its own.
fn read_indexes(dir: &Path, from: u32, until: u64, limits: &[Limit]) -> Found {
    remove_segments(dir, from);
    let mut segments: Vec<u32> = std::fs::read_dir(dir)
        .map(|d| d.flatten().filter_map(|e| segment_of(&e.file_name().to_string_lossy())).collect())
        .unwrap_or_default();
    segments.sort_unstable();
    let mut found = Found { cold: Default::default(), segment: from, bytes: 0, limits: Vec::new() };
    // The first row a block may start with, once one is there.
    let mut next = 0;
    let mut over = false;
    let top = segments.last().copied();
    for s in segments {
        let (fz, ix) = (dir.join(segment_name(s)), dir.join(index_name(s)));
        if over {
            // After the cut: none of it is wanted.
            let gone = remove(&fz);
            if !(remove(&ix) && gone) {
                found.limits.push(Limit { segment: s, len: 0 });
            }
            continue;
        }
        let len = std::fs::metadata(&fz).map_or(0, |m| m.len());
        let limit = limits.iter().find(|l| l.segment == s).map(|l| l.len);
        let ours = limit.map_or(len, |l| l.min(len));
        let listed = std::fs::read(&ix).unwrap_or_default();
        let mut blocks = parse_index(&listed, s, ours, limit.is_some());
        let mut rewrite = false;
        if blocks.is_none() {
            blocks = Some(scan_segment(&fz, s, HEADER.len() as u64, ours));
            rewrite = true;
        }
        let mut blocks = blocks.unwrap_or_default();
        // Blocks are written in the order of their rows: the first one that is newer than the
        // state ends what is wanted.
        if let Some(k) = blocks.iter().position(|b| b.first + b.rows as u64 > until) {
            blocks.truncate(k);
            over = true;
        }
        let end = blocks.last().map_or(HEADER.len() as u64, |b| b.offset + (BLOCK_HEADER + b.len as usize) as u64);
        let mut cut_off = end >= len || cut(&fz, end);
        if rewrite {
            cut_off &= write_index(&ix, &blocks).is_ok();
        } else if blocks.len() * ENTRY < listed.len() {
            cut_off &= cut(&ix, (blocks.len() * ENTRY) as u64);
        }
        if !cut_off {
            found.limits.push(Limit { segment: s, len: end });
        }
        // One written twice (an exec cut the thread off before anyone heard of it) counts once.
        blocks.retain(|b| {
            let new = b.first >= next;
            if new {
                next = b.first + b.rows as u64;
            }
            new
        });
        (found.segment, found.bytes) = (s, end);
        found.cold.extend(blocks);
    }
    if let Some(top) = top.filter(|_| found.limits.iter().any(|l| l.segment >= found.segment)) {
        (found.segment, found.bytes) = (top + 1, 0);
    }
    found
}

/// True when there is no such file any more.
fn remove(path: &Path) -> bool {
    std::fs::remove_file(path).is_ok() || !path.exists()
}

fn segment_of(name: &str) -> Option<u32> {
    name.strip_prefix("seg")?.strip_suffix(".fz")?.parse().ok()
}

fn cut(path: &Path, len: u64) -> bool {
    #[cfg(test)]
    if crate::keep_tests::uncuttable(path) {
        return false;
    }
    OpenOptions::new().write(true).custom_flags(O_NOFOLLOW).open(path).and_then(|f| f.set_len(len)).is_ok()
}

use std::os::unix::fs::OpenOptionsExt;

pub(crate) fn entry(c: &Cold) -> [u8; ENTRY] {
    let mut e = [0; ENTRY];
    e[0..8].copy_from_slice(&c.first.to_le_bytes());
    e[8..12].copy_from_slice(&c.rows.to_le_bytes());
    e[12..16].copy_from_slice(&c.raw_len.to_le_bytes());
    e[16..20].copy_from_slice(&c.segment.to_le_bytes());
    e[20..28].copy_from_slice(&c.offset.to_le_bytes());
    e[28..32].copy_from_slice(&c.len.to_le_bytes());
    e
}

/// The blocks an index lists; None when it does not fit its segment of `len` bytes: cut short,
/// damaged, missing. `limited`: the segment goes on after `len`, and so may its index. Blocks after the last one listed are newer than the last save.
fn parse_index(listed: &[u8], segment: u32, len: u64, limited: bool) -> Option<Vec<Cold>> {
    if listed.is_empty() && len > HEADER.len() as u64 {
        return None;
    }
    let mut out = Vec::with_capacity(listed.len() / ENTRY);
    let mut offset = HEADER.len() as u64;
    let (entries, rest) = listed.as_chunks::<ENTRY>();
    for e in entries {
        let u32_at = |i: usize| u32::from_le_bytes(e[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_le_bytes(e[i..i + 8].try_into().unwrap());
        let c = Cold {
            first: u64_at(0),
            rows: u32_at(8),
            raw_len: u32_at(12),
            segment: u32_at(16),
            offset: u64_at(20),
            len: u32_at(28),
        };
        if limited && c.offset >= len {
            return Some(out);
        }
        let end = c.offset.checked_add(BLOCK_HEADER as u64 + c.len as u64)?;
        // Blocks stand one after another: a hole means some are not listed, and the headers tell.
        if c.segment != segment || c.offset != offset || end > len || c.rows == 0 {
            return None;
        }
        c.first.checked_add(c.rows as u64)?;
        offset = end;
        out.push(c);
    }
    // Half an entry: fermad was killed while it wrote it, or the file is damaged.
    if rest.is_empty() { Some(out) } else { None }
}

/// The blocks of a segment from their own headers, from `offset` on: for what a tab wrote last
/// before it was pinned, and for a lost index. `ours`: its bytes to look at. One small read a
/// block.
fn scan_segment(path: &Path, segment: u32, mut offset: u64, ours: u64) -> Vec<Cold> {
    let mut out = Vec::new();
    let Ok(mut f) = File::open(path) else { return out };
    let len = f.metadata().map_or(0, |m| m.len()).min(ours);
    let mut head = [0u8; BLOCK_HEADER];
    while offset + BLOCK_HEADER as u64 <= len {
        if f.seek(SeekFrom::Start(offset)).is_err() || f.read_exact(&mut head).is_err() {
            break;
        }
        let u32_at = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
        let c = Cold {
            first: u64::from_le_bytes(head[8..16].try_into().unwrap()),
            rows: u32_at(16),
            raw_len: u32_at(20),
            segment,
            offset,
            len: u32_at(0),
        };
        let end = offset + BLOCK_HEADER as u64 + c.len as u64;
        let sound = c.first.checked_add(c.rows as u64).is_some();
        if c.len == 0 || end > len || c.rows == 0 || c.raw_len as usize > RAW_MAX || !sound {
            break;
        }
        offset = end;
        out.push(c);
    }
    out
}

fn write_index(path: &Path, blocks: &[Cold]) -> io::Result<()> {
    let bytes: Vec<u8> = blocks.iter().flat_map(entry).collect();
    let mut f =
        OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).custom_flags(O_NOFOLLOW).open(path)?;
    f.write_all(&bytes)
}

/// A session's folder on its way to another place. Whatever stops it (a full disk) leaves it to
/// be done later: nothing of the session goes into the new folder before, where a segment of the
/// same number would hide the one that did not come.
pub(crate) struct Move {
    pub owner: u64,
    pub generation: u32,
    /// Where the files are: `to` once they came, their indexes perhaps still to be written.
    pub from: PathBuf,
    pub to: PathBuf,
    /// The segments get their indexes (a tab was pinned), otherwise they and the saved state go
    /// (unpinned).
    pub index: bool,
    /// The blocks the session knows of; those written since are found after them.
    pub known: Vec<Cold>,
}

impl Move {
    /// Moves the files, then sees to their indexes. The segments that were indexed.
    pub fn go(&mut self) -> io::Result<Vec<PathBuf>> {
        if self.from != self.to {
            move_files(&self.from, &self.to)?;
            self.from.clone_from(&self.to);
        }
        index_files(&self.to, self.index, &self.known)
    }
}

fn move_files(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        private_dir(parent)?;
    }
    #[cfg(test)]
    crate::keep_tests::fail_move_here(to)?;
    match std::fs::rename(from, to) {
        Ok(()) => {}
        // Nothing was written yet, or the folder was cleared.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        // Another disk (a home folder spread over two): copied, then removed.
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            private_dir(to)?;
            for f in std::fs::read_dir(from)?.flatten() {
                std::fs::copy(f.path(), to.join(f.file_name()))?;
            }
            std::fs::remove_dir_all(from)?;
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

fn index_files(to: &Path, index: bool, known: &[Cold]) -> io::Result<Vec<PathBuf>> {
    let mut segments = Vec::new();
    let files = match std::fs::read_dir(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(segments),
        files => files?,
    };
    for f in files.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if index {
            if let Some(s) = segment_of(&name) {
                let mut blocks: Vec<Cold> = known.iter().copied().filter(|c| c.segment == s).collect();
                let end =
                    blocks.last().map_or(HEADER.len() as u64, |c| c.offset + (BLOCK_HEADER + c.len as usize) as u64);
                // What is not ours in it (`Limit`) is listed too; the state says where that begins.
                blocks.extend(scan_segment(&f.path(), s, end, u64::MAX));
                write_index(&to.join(index_name(s)), &blocks)?;
                segments.push(f.path());
            }
        } else if name.ends_with(".ix") || name == SCREEN_FILE {
            let _ = std::fs::remove_file(f.path());
        }
    }
    Ok(segments)
}

/// Forces the segments in `dir` written since the last save to disk, with their indexes: a
/// state never tells of rows the disk does not have.
pub(crate) fn sync_segments(unsynced: &mut Vec<PathBuf>, dir: &Path) -> io::Result<()> {
    let (mine, rest): (Vec<PathBuf>, Vec<PathBuf>) = unsynced.drain(..).partition(|p| p.starts_with(dir));
    *unsynced = rest;
    for (i, fz) in mine.iter().enumerate() {
        let forced = [fz.clone(), fz.with_extension("ix")].iter().try_for_each(|p| match File::open(p) {
            Ok(f) => f.sync_data(),
            // Dropped for the limit since.
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        });
        if let Err(e) = forced {
            unsynced.extend_from_slice(&mine[i..]);
            return Err(e);
        }
    }
    Ok(())
}

/// A file replaced whole: written beside, forced to disk, then put in its place.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::other("a file without a folder"))?;
    private_dir(dir)?;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let written = (|| {
        #[cfg(test)]
        crate::keep_tests::fail_state_here(dir)?;
        let mut f = OpenOptions::new().create_new(true).write(true).mode(0o600).custom_flags(O_NOFOLLOW).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Deletes a state that was erased, with its segments: those before `before`.
pub(crate) fn erase(dir: &Path, before: u32) {
    let _ = std::fs::remove_file(dir.join(SCREEN_FILE));
    remove_segments(dir, before);
}

/// The state of a tab takes the place of the one before it. On a full disk one that was erased
/// goes first, with its segments: it was to go anyway, and leaves room.
pub(crate) fn put_state(dir: &Path, ticket: &Ticket, bytes: &[u8]) -> io::Result<()> {
    let file = dir.join(SCREEN_FILE);
    match replace_file(&file, bytes) {
        Err(e) if ticket.erased && crate::disk_full(&e) => {
            erase(dir, ticket.before);
            replace_file(&file, bytes)
        }
        r => r,
    }
}

/// `state` as its file holds it: magic, format, length, checksum, zstd.
pub(crate) fn pack(state: &[u8]) -> io::Result<Vec<u8>> {
    let z = zstd::bulk::compress(state, 3)?;
    let mut out = Vec::with_capacity(z.len() + 13);
    out.extend_from_slice(SCREEN_MAGIC);
    out.push(SAVED_FORMAT);
    out.extend_from_slice(&(state.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(&z).to_le_bytes());
    out.extend_from_slice(&z);
    Ok(out)
}

/// What `pack` made; None when it is damaged or of another format.
pub fn unpack(file: &[u8]) -> Option<Vec<u8>> {
    let rest = file.strip_prefix(SCREEN_MAGIC.as_slice())?;
    let (head, z) = rest.split_at_checked(9)?;
    let len = u32::from_le_bytes(head[1..5].try_into().ok()?) as usize;
    let crc = u32::from_le_bytes(head[5..9].try_into().ok()?);
    if head[0] != SAVED_FORMAT || len > STATE_MAX || crc32fast::hash(z) != crc {
        return None;
    }
    zstd::bulk::decompress(z, len).ok().filter(|s| s.len() == len)
}

/// Deletes the oldest segment in the folder of a tab that sleeps, with its index: the limit
/// of all tabs. How many bytes that gave; None when there is none.
pub fn drop_oldest_segment(dir: &Path) -> Option<u64> {
    let names = std::fs::read_dir(dir).ok()?.flatten();
    let oldest = names.filter_map(|e| segment_of(&e.file_name().to_string_lossy())).min()?;
    let file = dir.join(segment_name(oldest));
    let bytes = std::fs::metadata(&file).ok()?.len();
    std::fs::remove_file(&file).ok()?;
    let _ = std::fs::remove_file(dir.join(index_name(oldest)));
    Some(bytes)
}

/// The saved state in the folder of a pinned tab.
pub fn read_state(dir: &Path) -> Option<Vec<u8>> {
    unpack(&std::fs::read(dir.join(SCREEN_FILE)).ok()?)
}

/// CRC-32 of the list of pinned tabs, as of everything else on disk.
pub fn checksum(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}
