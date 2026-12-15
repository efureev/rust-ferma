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
        self.relocate(dir, true);
        self.enforce();
    }

    /// Unpinned: an ordinary history again, its files in `dir` until the session goes.
    pub fn unkeep(&mut self, dir: PathBuf) {
        self.kept = false;
        self.trimmed = false;
        self.relocate(dir, false);
    }

    fn relocate(&mut self, dir: PathBuf, index: bool) {
        let from = std::mem::replace(&mut self.dirs.dir, Arc::from(dir));
        if let Some(w) = &self.worker
            && self.on_disk
        {
            self.dirs.old = Some(from.clone());
            w.insist(Job::Move {
                owner: self.owner,
                generation: self.generation,
                from: from.to_path_buf(),
                to: self.dirs.dir.to_path_buf(),
                index,
            });
        }
    }

    /// The tab is closed for good: its files go, and what is still queued for them is dropped.
    pub fn forget(mut self) {
        // A new life: the blocks and states queued in the old one are skipped.
        self.clear();
        self.kept = false;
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
        self.enforce();
    }

    /// The number `Worker::results` knows it by.
    pub fn owner(&self) -> u64 {
        self.owner
    }

    /// The life of this history now, for `Worker::save`.
    pub fn ticket(&self, serial: u64) -> Ticket {
        Ticket { owner: self.owner, generation: self.generation, serial }
    }

    /// A state of this history was given to `Worker::save`: clearing it deletes that file too.
    pub fn saved(&mut self) {
        self.on_disk = true;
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

    /// What the files do not hold: as `hand_over`, without the cold index (the segments have
    /// theirs) and the blocks on their way to disk (the thread writes them first).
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
        let until = h.warm.front().map_or(h.building_first_or_end(), |b| b.first);
        let (cold, segment, bytes) = read_indexes(&h.dirs.dir, until);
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
        let (cold, segment, bytes) = read_indexes(&h.dirs.dir, u64::MAX);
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

/// The blocks of the segments in `dir`, oldest first, up to row `until`; the segment to go on
/// with and its size. Whatever is newer, or does not follow, is cut from the files.
fn read_indexes(dir: &Path, until: u64) -> (std::collections::VecDeque<Cold>, u32, u64) {
    let mut segments: Vec<u32> = std::fs::read_dir(dir)
        .map(|d| d.flatten().filter_map(|e| segment_of(&e.file_name().to_string_lossy())).collect())
        .unwrap_or_default();
    segments.sort_unstable();
    let mut out = std::collections::VecDeque::new();
    let (mut last, mut size) = (0, 0);
    // The first row a block may start with, once one is there.
    let mut next = 0;
    let mut over = false;
    for s in segments {
        let (fz, ix) = (dir.join(segment_name(s)), dir.join(index_name(s)));
        if over {
            // After the cut: none of it is wanted.
            let _ = std::fs::remove_file(&fz);
            let _ = std::fs::remove_file(&ix);
            continue;
        }
        let len = std::fs::metadata(&fz).map_or(0, |m| m.len());
        let listed = std::fs::read(&ix).unwrap_or_default();
        let mut blocks = parse_index(&listed, s, len, next);
        let mut rewrite = false;
        if blocks.is_none() {
            blocks = Some(scan_segment(&fz, s, next));
            rewrite = true;
        }
        let mut blocks = blocks.unwrap_or_default();
        let all = blocks.len();
        blocks.retain(|b| b.first + b.rows as u64 <= until);
        over = blocks.len() < all;
        let end = blocks.last().map_or(HEADER.len() as u64, |b| b.offset + (BLOCK_HEADER + b.len as usize) as u64);
        if end < len {
            cut(&fz, end);
        }
        if rewrite {
            let _ = write_index(&ix, &blocks);
        } else if blocks.len() * ENTRY < listed.len() {
            cut(&ix, (blocks.len() * ENTRY) as u64);
        }
        if let Some(b) = blocks.last() {
            next = b.first + b.rows as u64;
        }
        (last, size) = (s, end);
        out.extend(blocks);
    }
    (out, last, size)
}

fn segment_of(name: &str) -> Option<u32> {
    name.strip_prefix("seg")?.strip_suffix(".fz")?.parse().ok()
}

fn cut(path: &Path, len: u64) {
    if let Ok(f) = OpenOptions::new().write(true).custom_flags(O_NOFOLLOW).open(path) {
        let _ = f.set_len(len);
    }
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
/// damaged, missing. Blocks after the last one listed are newer than the last save.
fn parse_index(listed: &[u8], segment: u32, len: u64, mut next: u64) -> Option<Vec<Cold>> {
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
        let end = c.offset.checked_add(BLOCK_HEADER as u64 + c.len as u64)?;
        if c.segment != segment || c.offset < offset || end > len || c.rows == 0 || c.first < next {
            return None;
        }
        (offset, next) = (end, c.first.checked_add(c.rows as u64)?);
        out.push(c);
    }
    // Half an entry: fermad was killed while it wrote it, or the file is damaged.
    if rest.is_empty() { Some(out) } else { None }
}

/// The blocks of a segment from their own headers: for a segment pinned with what it held, and
/// for a lost index. One small read a block.
fn scan_segment(path: &Path, segment: u32, mut next: u64) -> Vec<Cold> {
    let mut out = Vec::new();
    let Ok(mut f) = File::open(path) else { return out };
    let len = f.metadata().map_or(0, |m| m.len());
    let mut offset = HEADER.len() as u64;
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
        if c.len == 0 || end > len || c.rows == 0 || c.raw_len as usize > RAW_MAX || c.first < next {
            break;
        }
        (offset, next) = (end, c.first + c.rows as u64);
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

/// Moves a session's folder; `index`: its segments get their indexes (a tab was pinned),
/// otherwise they and the saved state go (unpinned).
pub(crate) fn move_dir(from: &Path, to: &Path, index: bool) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        private_dir(parent)?;
    }
    match std::fs::rename(from, to) {
        Ok(()) => {}
        // Nothing was written yet, or the folder was cleared.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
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
    for f in std::fs::read_dir(to)?.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if index {
            if let Some(s) = segment_of(&name) {
                write_index(&to.join(index_name(s)), &scan_segment(&f.path(), s, 0))?;
            }
        } else if name.ends_with(".ix") || name == SCREEN_FILE {
            let _ = std::fs::remove_file(f.path());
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
