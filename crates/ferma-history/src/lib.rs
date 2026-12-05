//! History tiers of a session (docs/memory-model.md, section 6).
//!
//! Rows leaving hot history are encoded compactly ([`row`]) and collected into
//! blocks of about 64 KiB. Full blocks are compressed with lz4 and kept in
//! memory (warm tier). Over the warm budget the oldest blocks go to a worker
//! thread that recompresses them with zstd and appends them to segment files
//! (cold tier). Over the cold budget whole segments are deleted, oldest first.
//! Reading back is synchronous and goes through a small cache of decoded blocks.

pub mod row;

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use ferma_core::{EvictedRow, Scrollback};

/// Raw bytes collected before a block is compressed.
pub const BLOCK_BYTES: usize = 64 * 1024;
/// A segment file is closed and a new one started past this size.
const SEGMENT_BYTES: u64 = 64 * 1024 * 1024;
const HEADER: &[u8; 8] = b"FRMH\x01\x00\x00\x00";
const BLOCK_HEADER: usize = 4 + 4 + 8 + 4;
/// Decoded blocks kept for scrolling (section 6.3).
const CACHE_BLOCKS: usize = 4;
/// Text shown for rows whose block is lost (NFR-REL-6).
pub const LOST_ROW: &str = "\x1b[2m[part of the history is unavailable]\x1b[0m";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budgets {
    pub warm: usize,
    pub cold: u64,
    /// FR-HIS-4: without disk the oldest warm blocks are dropped.
    pub disk: bool,
}

impl Default for Budgets {
    fn default() -> Self {
        Budgets { warm: 8 * 1024 * 1024, cold: 1024 * 1024 * 1024, disk: true }
    }
}

struct Warm {
    first: u64,
    rows: u32,
    raw_len: u32,
    lz4: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
struct Cold {
    first: u64,
    rows: u32,
    segment: u32,
    offset: u64,
    len: u32,
}

/// Work for the history thread.
enum Job {
    /// Recompress and append a block; the result comes back as `Written`.
    Write { owner: u64, dir: PathBuf, segment: u32, first: u64, rows: u32, raw_len: u32, lz4: Vec<u8> },
    /// Delete a session's files (FR-HIS-5) or one segment.
    Remove(PathBuf),
}

/// Result of a write, picked up by the owning session.
pub struct Written {
    owner: u64,
    entry: Option<Cold>,
    first: u64,
    rows: u32,
    error: Option<String>,
}

/// The history thread, shared by all sessions of a daemon.
#[derive(Clone)]
pub struct Worker {
    tx: SyncSender<Job>,
    done: Arc<Mutex<Vec<Written>>>,
}

impl Worker {
    /// Starts the thread. `wake` is called after each finished write so the I/O
    /// loop can collect results (a mio Waker in fermad).
    pub fn start(wake: Box<dyn Fn() + Send>) -> Worker {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(32);
        let done = Arc::new(Mutex::new(Vec::new()));
        let out = Arc::clone(&done);
        std::thread::Builder::new()
            .name("ferma-history".into())
            .spawn(move || run_worker(rx, out, wake))
            .expect("history thread");
        Worker { tx, done }
    }

    /// Results for `owner`, removed from the shared list.
    fn take(&self, owner: u64) -> Vec<Written> {
        let mut all = self.done.lock().unwrap();
        let (mine, rest): (Vec<Written>, Vec<Written>) = all.drain(..).partition(|w| w.owner == owner);
        *all = rest;
        mine
    }

    fn remove(&self, path: PathBuf) {
        let _ = self.tx.send(Job::Remove(path));
    }
}

fn run_worker(rx: Receiver<Job>, done: Arc<Mutex<Vec<Written>>>, wake: Box<dyn Fn() + Send>) {
    let mut open: Option<(PathBuf, File)> = None;
    while let Ok(job) = rx.recv() {
        match job {
            Job::Write { owner, dir, segment, first, rows, raw_len, lz4 } => {
                let path = dir.join(format!("seg{segment:06}.fz"));
                let result = append_block(&mut open, &path, first, rows, raw_len, &lz4);
                let w = match result {
                    Ok((offset, len)) => Written {
                        owner,
                        entry: Some(Cold { first, rows, segment, offset, len }),
                        first,
                        rows,
                        error: None,
                    },
                    Err(e) => Written { owner, entry: None, first, rows, error: Some(e.to_string()) },
                };
                done.lock().unwrap().push(w);
                wake();
            }
            Job::Remove(path) => {
                if open.as_ref().is_some_and(|(p, _)| p.starts_with(&path)) {
                    open = None;
                }
                let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            }
        }
    }
}

fn append_block(
    open: &mut Option<(PathBuf, File)>,
    path: &Path,
    first: u64,
    rows: u32,
    raw_len: u32,
    lz4: &[u8],
) -> io::Result<(u64, u32)> {
    let raw = lz4_flex::block::decompress(lz4, raw_len as usize).map_err(io::Error::other)?;
    let z = zstd::bulk::compress(&raw, 3)?;
    if open.as_ref().is_none_or(|(p, _)| p != path) {
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        use std::os::unix::fs::OpenOptionsExt;
        // Readable only by the user; never through a symlink planted in the folder.
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .mode(0o600)
            .custom_flags(libc_o_nofollow())
            .open(path)?;
        if f.metadata()?.len() == 0 {
            f.write_all(HEADER)?;
        }
        *open = Some((path.to_path_buf(), f));
    }
    let (_, f) = open.as_mut().unwrap();
    let offset = f.seek(SeekFrom::End(0))?;
    let mut head = Vec::with_capacity(BLOCK_HEADER);
    head.extend_from_slice(&(z.len() as u32).to_le_bytes());
    head.extend_from_slice(&crc32fast::hash(&z).to_le_bytes());
    head.extend_from_slice(&first.to_le_bytes());
    head.extend_from_slice(&rows.to_le_bytes());
    f.write_all(&head)?;
    f.write_all(&z)?;
    Ok((offset, z.len() as u32))
}

const fn libc_o_nofollow() -> i32 {
    // O_NOFOLLOW on macOS and the BSDs.
    0x0100
}

/// Creates `dir` and its missing parents with mode 0700 and checks that the
/// final folder belongs to this user and is not a symlink.
fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    // A real directory, owned by the owner of $HOME (the daemon's user).
    let home_uid = std::env::var_os("HOME").and_then(|h| std::fs::metadata(h).ok()).map(|m| m.uid());
    if !meta.file_type().is_dir() || home_uid.is_some_and(|u| u != meta.uid()) {
        return Err(io::Error::other(format!("{} is not a private folder of this user", dir.display())));
    }
    Ok(())
}

fn read_block(dir: &Path, c: &Cold, raw_cap: usize) -> io::Result<Vec<u8>> {
    let mut f = File::open(dir.join(format!("seg{:06}.fz", c.segment)))?;
    f.seek(SeekFrom::Start(c.offset))?;
    let mut head = [0u8; BLOCK_HEADER];
    f.read_exact(&mut head)?;
    let len = u32::from_le_bytes(head[0..4].try_into().unwrap());
    let crc = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let first = u64::from_le_bytes(head[8..16].try_into().unwrap());
    if len != c.len || first != c.first {
        return Err(io::Error::other("block header does not match the index"));
    }
    let mut z = vec![0u8; len as usize];
    f.read_exact(&mut z)?;
    if crc32fast::hash(&z) != crc {
        return Err(io::Error::other("checksum mismatch"));
    }
    zstd::bulk::decompress(&z, raw_cap)
}

/// History of one session below the hot tier.
pub struct History {
    owner: u64,
    budgets: Budgets,
    dir: PathBuf,
    worker: Option<Worker>,
    /// Rows being collected into the next block.
    building: Vec<u8>,
    building_first: u64,
    building_rows: u32,
    scratch: Vec<u8>,
    warm: VecDeque<Warm>,
    warm_bytes: usize,
    /// Blocks handed to the worker and not written yet (still readable).
    moving: VecDeque<Warm>,
    cold: VecDeque<Cold>,
    cold_bytes: u64,
    segment: u32,
    segment_bytes: u64,
    /// First absolute row still available; everything older is gone.
    first: u64,
    /// One past the last row stored here.
    end: u64,
    /// Decoded blocks: (first row, rows, raw bytes).
    cache: VecDeque<(u64, u64, Arc<Vec<u8>>)>,
    pub warning: Option<String>,
}

impl History {
    /// `dir` holds the session's segment files (created on first write).
    pub fn new(owner: u64, dir: PathBuf, budgets: Budgets, worker: Option<Worker>) -> History {
        History {
            owner,
            budgets,
            dir,
            worker,
            building: Vec::new(),
            building_first: 0,
            building_rows: 0,
            scratch: Vec::new(),
            warm: VecDeque::new(),
            warm_bytes: 0,
            moving: VecDeque::new(),
            cold: VecDeque::new(),
            cold_bytes: 0,
            segment: 0,
            segment_bytes: 0,
            first: 0,
            end: 0,
            cache: VecDeque::new(),
            warning: None,
        }
    }

    /// Rows available here: `first..end` in absolute numbers.
    pub fn range(&self) -> (u64, u64) {
        (self.first, self.end)
    }

    pub fn warm_bytes(&self) -> usize {
        self.warm_bytes + self.building.capacity() + self.moving.iter().map(|b| b.lz4.len()).sum::<usize>()
    }

    pub fn cold_bytes(&self) -> u64 {
        self.cold_bytes
    }

    fn seal(&mut self) {
        if self.building_rows == 0 {
            return;
        }
        let lz4 = lz4_flex::block::compress(&self.building);
        self.warm_bytes += lz4.len();
        self.warm.push_back(Warm {
            first: self.building_first,
            rows: self.building_rows,
            raw_len: self.building.len() as u32,
            lz4,
        });
        self.building.clear();
        self.building_rows = 0;
        self.enforce();
    }

    /// Moves or drops the oldest warm blocks while over the warm budget. Stops when
    /// the history thread is busy: the block stays warm and the next seal retries.
    fn enforce(&mut self) {
        while self.warm_bytes > self.budgets.warm && self.warm.len() > 1 {
            let b = self.warm.pop_front().unwrap();
            self.warm_bytes -= b.lz4.len();
            if !self.spill(b) {
                break;
            }
        }
    }

    /// False when the block could not be handed over (queue full) and went back.
    fn spill(&mut self, b: Warm) -> bool {
        let worker = self.worker.as_ref().filter(|_| self.budgets.disk);
        let Some(worker) = worker else {
            // No disk: the rows are gone (FR-HIS-4).
            self.first = self.first.max(b.first + b.rows as u64);
            return true;
        };
        if self.segment_bytes > SEGMENT_BYTES {
            self.segment += 1;
            self.segment_bytes = 0;
        }
        let job = Job::Write {
            owner: self.owner,
            dir: self.dir.clone(),
            segment: self.segment,
            first: b.first,
            rows: b.rows,
            raw_len: b.raw_len,
            lz4: b.lz4.clone(),
        };
        match worker.tx.try_send(job) {
            Ok(()) => {
                self.segment_bytes += b.lz4.len() as u64;
                self.moving.push_back(b);
                true
            }
            Err(TrySendError::Full(_)) => {
                // The disk is behind: keep the block warm a little longer rather than
                // block the I/O thread; the caller stops trying for now.
                self.warm_bytes += b.lz4.len();
                self.warm.push_front(b);
                false
            }
            Err(TrySendError::Disconnected(_)) => {
                self.first = self.first.max(b.first + b.rows as u64);
                true
            }
        }
    }

    /// Collects finished writes from the worker. Call when the worker woke the loop.
    pub fn collect(&mut self) {
        let Some(worker) = &self.worker else { return };
        for w in worker.take(self.owner) {
            let pos = self.moving.iter().position(|b| b.first == w.first && b.rows == w.rows);
            let moved = pos.and_then(|i| self.moving.remove(i));
            match (w.entry, w.error) {
                (Some(entry), _) => {
                    self.cold_bytes += entry.len as u64 + BLOCK_HEADER as u64;
                    self.cold.push_back(entry);
                }
                (None, err) => {
                    // NFR-REL-5: the disk failed; stop writing and keep what fits in memory.
                    self.budgets.disk = false;
                    self.warning = Some(format!("history is kept in memory only: {}", err.unwrap_or_default()));
                    if let Some(b) = moved {
                        self.first = self.first.max(b.first + b.rows as u64);
                    }
                }
            }
        }
        self.trim_cold();
    }

    /// Deletes whole segments, oldest first, while over the cold budget (FR-HIS-3).
    fn trim_cold(&mut self) {
        while self.cold_bytes > self.budgets.cold && !self.cold.is_empty() {
            let seg = self.cold[0].segment;
            if seg == self.segment {
                // The current segment is still being written: start the next one.
                self.segment += 1;
                self.segment_bytes = 0;
            }
            while self.cold.front().is_some_and(|c| c.segment == seg) {
                let c = self.cold.pop_front().unwrap();
                self.cold_bytes -= c.len as u64 + BLOCK_HEADER as u64;
                self.first = self.first.max(c.first + c.rows as u64);
            }
            if let Some(w) = &self.worker {
                w.remove(self.dir.join(format!("seg{seg:06}.fz")));
            }
        }
    }

    /// Drops everything (Cmd+K, FR-IN-9) and deletes the files.
    pub fn clear(&mut self) {
        self.building.clear();
        self.building_rows = 0;
        self.warm.clear();
        self.warm_bytes = 0;
        self.moving.clear();
        self.cold.clear();
        self.cold_bytes = 0;
        self.cache.clear();
        self.first = self.end;
        if let Some(w) = &self.worker {
            w.remove(self.dir.clone());
        }
        self.segment += 1;
        self.segment_bytes = 0;
    }

    /// Forgets everything and continues numbering at `abs` (the screen was replaced).
    pub fn restart_at(&mut self, abs: u64) {
        self.clear();
        self.first = abs;
        self.end = abs;
    }

    /// Spills the oldest warm block (global warm budget, memory pressure). False
    /// when there is nothing to spill or the history thread is busy.
    pub fn spill_oldest(&mut self) -> bool {
        let Some(b) = self.warm.pop_front() else { return false };
        self.warm_bytes -= b.lz4.len();
        self.spill(b)
    }

    fn block_of(&mut self, abs: u64) -> Option<(u64, Arc<Vec<u8>>)> {
        if let Some((first, _, data)) = self.cache.iter().find(|(f, n, _)| *f <= abs && abs < *f + *n) {
            return Some((*first, Arc::clone(data)));
        }
        let warm = self.warm.iter().chain(self.moving.iter()).find(|b| b.first <= abs && abs < b.first + b.rows as u64);
        let (first, rows, raw) = if let Some(b) = warm {
            (b.first, b.rows, lz4_flex::block::decompress(&b.lz4, b.raw_len as usize).ok()?)
        } else {
            let c = *self.cold.iter().find(|c| c.first <= abs && abs < c.first + c.rows as u64)?;
            (c.first, c.rows, read_block(&self.dir, &c, BLOCK_BYTES * 2).ok()?)
        };
        let data = Arc::new(raw);
        if self.cache.len() >= CACHE_BLOCKS {
            self.cache.pop_front();
        }
        self.cache.push_back((first, rows as u64, Arc::clone(&data)));
        Some((first, data))
    }

    /// Encoded row `abs` (flags, bytes); a placeholder when it was lost.
    pub fn row(&mut self, abs: u64) -> Option<(u8, Vec<u8>)> {
        if abs < self.first || abs >= self.end {
            return None;
        }
        if abs >= self.building_first && self.building_rows > 0 {
            let i = (abs - self.building_first) as usize;
            return row::rows(&self.building).nth(i).map(|(f, b)| (f, b.to_vec()));
        }
        match self.block_of(abs) {
            Some((first, data)) => row::rows(&data).nth((abs - first) as usize).map(|(f, b)| (f, b.to_vec())),
            None => Some((0, LOST_ROW.as_bytes().to_vec())),
        }
    }
}

impl Scrollback for History {
    fn evict(&mut self, r: EvictedRow<'_>) {
        if self.building_rows == 0 {
            self.building_first = r.abs;
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        row::encode_row(&r, &mut self.building, &mut scratch);
        self.scratch = scratch;
        self.building_rows += 1;
        self.end = r.abs + 1;
        if self.building.len() >= BLOCK_BYTES {
            self.seal();
        }
    }
}

impl Drop for History {
    fn drop(&mut self) {
        // FR-HIS-5: files go with the session.
        if let Some(w) = &self.worker {
            w.remove(self.dir.clone());
        }
    }
}

/// `~/Library/Caches/Ferma/history` (docs/architecture.md, section 8). None
/// without a home folder: then history stays in memory (never a shared /tmp).
pub fn default_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute() && h.is_dir())?;
    Some(home.join("Library/Caches/Ferma/history"))
}

#[cfg(test)]
mod tests;
