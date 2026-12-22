//! History tiers of a session (docs/memory-model.md, section 6).
//!
//! Rows leaving hot history are encoded compactly ([`row`]) and collected into
//! blocks of about 64 KiB. Full blocks are compressed with lz4 and kept in
//! memory (warm tier). Over the warm budget the oldest blocks go to a worker
//! thread that recompresses them with zstd and appends them to segment files
//! (cold tier). Over the cold budget whole segments are deleted, oldest first.
//! Reading back is synchronous and goes through a small cache of decoded blocks
//! that keeps the offset of every row, so reading a row costs O(1).

mod keep;
pub mod row;
pub mod search;

pub use keep::{
    Outcome, SAVED_FORMAT, SCREEN_FILE, SaveDone, Ticket, checksum, drop_oldest_segment, finish_wipes, read_state,
    unpack,
};

use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use ferma_core::{EvictedRow, RowFlags, Scrollback};

/// Raw bytes collected before a block is compressed.
pub const BLOCK_BYTES: usize = 64 * 1024;
/// Warm blocks are held in buffers of whole pages, reused through a small pool:
/// the allocator does not churn (a block allocated here and freed on the history
/// thread left freed memory counted in the footprint), and the warm budget counts
/// what is held, at most one page more than the compressed size.
const PAGE: usize = 16 * 1024;
/// Page counts with a pool: up to the largest lz4 output of a full block.
const POOL_CLASSES: usize = 5;
/// Spare buffers kept, in bytes: enough for every write the history thread can
/// report at once (its queue holds 32 blocks), so a steady stream allocates no
/// block buffers. Spare memory is not history: the warm budgets do not count it.
const POOL_BYTES: usize = 33 * POOL_CLASSES * PAGE;
/// Blocks and deletions the history thread has waiting at most, and the places after them that
/// only states take: a flood in any tab would never let one in.
const QUEUE: usize = 32;
const RESERVE: usize = 4;
/// What the name of a folder being deleted starts with.
pub const GONE: &str = "gone-";
/// And of one being emptied: its pinned tab was cleared and stays.
pub const WIPED: &str = "wiped-";
/// Largest segment file; smaller when the cold budget is small (a quarter of it).
const SEGMENT_MAX: u64 = 64 * 1024 * 1024;
const SEGMENT_MIN: u64 = 256 * 1024;
const HEADER: &[u8; 8] = b"FRMH\x02\x00\x00\x00";
/// u32 compressed length | u32 crc32 | u64 first row | u32 rows | u32 raw length.
const BLOCK_HEADER: usize = 4 + 4 + 8 + 4 + 4;
/// A block never decompresses to more than this (a hostile header cannot ask for more).
const RAW_MAX: usize = 64 * 1024 * 1024;
/// Decoded blocks kept for scrolling (section 6.3).
const CACHE_BLOCKS: usize = 4;
/// Cold blocks indexed per session and gigabyte of its disk budget: the index lives in
/// memory (32 B each), so it has its own bound besides that budget.
pub(crate) const MAX_COLD_BLOCKS: usize = 64 * 1024;
/// State handed to a new fermad (FR-SES-10).
const STATE_MAGIC: &[u8; 4] = b"FRMY";
pub const STATE_FORMAT: u8 = 3;
/// Text shown for rows whose block is lost (NFR-REL-6).
pub const LOST_ROW: &str = "\x1b[2m[part of the history is unavailable]\x1b[0m";
/// The first row of a pinned tab's history whose oldest lines were removed (FR-HIS-9).
pub const TRIMMED_ROW: &str = "\x1b[2m───── older lines removed · history limit ─────\x1b[0m";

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
    /// Shared with the history thread while the block is on its way to disk.
    lz4: Arc<Vec<u8>>,
}

impl Warm {
    /// Memory the block holds (its buffer), what the warm budget counts.
    fn size(&self) -> usize {
        self.lz4.capacity()
    }
}

#[derive(Clone, Copy, Debug)]
struct Cold {
    first: u64,
    rows: u32,
    raw_len: u32,
    segment: u32,
    offset: u64,
    len: u32,
}

/// Work for the history thread.
enum Job {
    /// Recompress and append a block; the result comes back as `Written`.
    Write {
        owner: u64,
        generation: u32,
        dir: Arc<Path>,
        segment: u32,
        first: u64,
        rows: u32,
        raw_len: u32,
        lz4: Arc<Vec<u8>>,
        /// The block is listed in its segment's index (a pinned tab, FR-HIS-9).
        index: bool,
        /// Refused when a block of the same attempt failed before it.
        attempt: u32,
    },
    /// Delete a session's files (FR-HIS-5) or one segment.
    Remove(PathBuf),
    /// A session's folder goes to another place (`History::keep`, `unkeep`).
    Move(keep::Move),
    /// What was erased goes without waiting for a state to take its place (`History::erase_now`).
    Erase { dir: PathBuf, before: u32 },
    /// The state of a pinned tab (`Worker::save`).
    Save { ticket: Ticket, dir: PathBuf, state: Vec<u8> },
    /// A file of fermad's own (`Worker::put`).
    Put { serial: u64, path: PathBuf, bytes: Vec<u8> },
}

/// Result of a write, picked up by the owning session.
pub struct Written {
    owner: u64,
    generation: u32,
    entry: Option<Cold>,
    first: u64,
    rows: u32,
    /// Why the write failed, and whether the disk was full.
    error: Option<(String, bool)>,
    /// Of which attempt it was: one that is over says nothing of the disk now.
    attempt: Option<u32>,
}

/// What the window tells the user about a history (NFR-REL-5), once per event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Warning {
    /// Writing to disk failed (`full`: no space or no quota left); the history stays in
    /// memory within the warm budget until [`History::retry_disk`].
    DiskFailed { error: String, full: bool },
    /// The disk could not keep up with the output: the oldest rows were dropped.
    DiskBehind,
}

/// State shared between sessions and the history thread.
#[derive(Default)]
struct Shared {
    done: Vec<Written>,
    /// Ends of `Worker::save` and `Worker::put`.
    saves: Vec<SaveDone>,
    /// Current generation of every live session. A write of an older generation
    /// (the session was cleared) or of a session that is gone is skipped, so it
    /// cannot bring deleted files back (FR-IN-9, FR-HIS-5).
    live: HashMap<u64, u32>,
    /// Deletions that did not fit in the full queue; done before the next write.
    removals: Vec<PathBuf>,
    /// Folders of pinned tabs that are open: one cleared stays, empty. No folder at all means
    /// the tab was closed (`ferma-daemon`, the start).
    folders: HashMap<u64, PathBuf>,
}

/// The history thread, shared by all sessions of a daemon.
#[derive(Clone)]
pub struct Worker {
    tx: SyncSender<Job>,
    shared: Arc<Mutex<Shared>>,
    /// Jobs queued and not done yet; a hand-over waits for none (FR-SES-10).
    pending: Arc<std::sync::atomic::AtomicUsize>,
}

impl Worker {
    /// Starts the thread. `wake` is called after each finished write so the I/O
    /// loop can collect results (a mio Waker in fermad).
    pub fn start(wake: Box<dyn Fn() + Send>) -> Worker {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(QUEUE + 1 + RESERVE);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let out = Arc::clone(&shared);
        let pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let done = Arc::clone(&pending);
        #[cfg(test)]
        test_dirs::started(&pending);
        std::thread::Builder::new()
            .name("ferma-history".into())
            .spawn(move || run_worker(rx, out, wake, done))
            .expect("history thread");
        Worker { tx, shared, pending }
    }

    /// No job queued or running and no deletion waiting: the files are as the
    /// sessions know them.
    pub fn idle(&self) -> bool {
        self.pending.load(std::sync::atomic::Ordering::Acquire) == 0 && self.lock().removals.is_empty()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// No place for a block or a deletion: `QUEUE` wait, and one is being done.
    fn is_full(&self) -> bool {
        self.pending.load(std::sync::atomic::Ordering::Acquire) > QUEUE
    }

    fn take(&self, owner: u64) -> Vec<Written> {
        let mut s = self.lock();
        let (mine, rest): (Vec<Written>, Vec<Written>) = s.done.drain(..).partition(|w| w.owner == owner);
        s.done = rest;
        mine
    }

    /// Writes of `owner` older than `generation` are skipped from now on.
    fn set_live(&self, owner: u64, generation: Option<u32>) {
        let mut s = self.lock();
        match generation {
            Some(g) => {
                s.live.insert(owner, g);
            }
            None => {
                s.live.remove(&owner);
                s.folders.remove(&owner);
                s.done.retain(|w| w.owner != owner);
            }
        }
    }

    /// Deletes files on the history thread, after the write it is busy with. When
    /// its queue is full the deletion waits in `removals` (never blocks the I/O thread).
    fn remove(&self, path: PathBuf) {
        let job = Job::Remove(path);
        match if self.is_full() { Err(TrySendError::Full(job)) } else { self.tx.try_send(job) } {
            Ok(()) => {
                self.pending.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }
            Err(TrySendError::Full(Job::Remove(p))) => {
                let mut s = self.lock();
                // Once is enough (a flood of `clear` in a pinned tab).
                if !s.removals.contains(&p) {
                    s.removals.push(p);
                }
            }
            Err(TrySendError::Disconnected(Job::Remove(p))) => remove_path(&p),
            Err(_) => unreachable!("a remove job comes back as a remove job"),
        }
    }
}

/// A folder takes another name first: one half deleted when fermad is killed is never taken
/// for the folder of a pinned tab.
fn remove_path(path: &Path) {
    if !path.is_dir() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let gone = path.with_file_name(format!("{GONE}{name}"));
    let _ = std::fs::remove_dir_all(&gone);
    let at = if std::fs::rename(path, &gone).is_ok() { &gone } else { path };
    let _ = std::fs::remove_dir_all(at);
}

/// What the history thread keeps between blocks: the zstd context and the
/// buffers for the raw and the recompressed block.
struct Recompress {
    zstd: Option<zstd::bulk::Compressor<'static>>,
    raw: Vec<u8>,
    z: Vec<u8>,
}

impl Recompress {
    fn new() -> Recompress {
        Recompress { zstd: None, raw: Vec::new(), z: Vec::new() }
    }

    /// The block decompressed from lz4 and compressed with zstd, in `self.z`.
    fn run(&mut self, lz4: &[u8], raw_len: u32) -> io::Result<&[u8]> {
        self.raw.resize(raw_len as usize, 0);
        let n = lz4_flex::block::decompress_into(lz4, &mut self.raw).map_err(io::Error::other)?;
        if n != raw_len as usize {
            return Err(io::Error::other("block decompressed to another length"));
        }
        let zstd = match &mut self.zstd {
            Some(c) => c,
            None => self.zstd.insert(zstd::bulk::Compressor::new(3)?),
        };
        self.z.clear();
        self.z.reserve(zstd::zstd_safe::compress_bound(self.raw.len()));
        zstd.compress_to_buffer(&self.raw[..], &mut self.z)?;
        // A huge row made a huge block: its buffers do not stay.
        if self.raw.capacity() > BLOCK_BYTES * 4 {
            self.raw = Vec::new();
        }
        Ok(&self.z)
    }
}

/// The segment being written, kept open from block to block, with its index when it has one.
struct Open {
    path: PathBuf,
    file: File,
    index: Option<File>,
}

/// ENOSPC and EDQUOT (macOS numbers): the user can free space.
fn disk_full(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(28 | 69))
}

/// Counts a job as done when the iteration that took it ends, `continue` included. Whoever
/// found no room (`Worker::has_room`) hears that there is some.
struct JobDone<'a>(&'a std::sync::atomic::AtomicUsize, &'a (dyn Fn() + Send));

impl Drop for JobDone<'_> {
    fn drop(&mut self) {
        if self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) > QUEUE + RESERVE {
            (self.1)();
        }
    }
}

fn run_worker(
    rx: Receiver<Job>,
    shared: Arc<Mutex<Shared>>,
    wake: Box<dyn Fn() + Send>,
    pending: Arc<std::sync::atomic::AtomicUsize>,
) {
    let mut open: Option<Open> = None;
    // Segments of pinned tabs written since their last save: forced to disk before the next.
    let mut unsynced: Vec<PathBuf> = Vec::new();
    // Files a failed write left longer than what is whole in them.
    let mut cuts: Vec<(PathBuf, u64)> = Vec::new();
    // The attempt of a history that met a failure: nothing more of it is written.
    let mut failed: HashMap<u64, u32> = HashMap::new();
    // Folders that did not come to their new place yet: before anything else of theirs is written
    // there, they are moved again.
    let mut moves: Vec<keep::Move> = Vec::new();
    let mut work = Recompress::new();
    let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
    let delete = |path: &Path| {
        if lock().folders.values().any(|f| f == path) {
            keep::wipe(path);
        } else {
            remove_path(path);
        }
    };
    // Deletions queued while the channel was full; they go before any later write.
    let removals = |open: &mut Option<Open>| {
        let paths = std::mem::take(&mut lock().removals);
        for p in paths {
            if open.as_ref().is_some_and(|o| o.path.starts_with(&p)) {
                *open = None;
            }
            delete(&p);
        }
    };
    // The folder of `owner` comes to its place, if it did not yet.
    let arrive = |moves: &mut Vec<keep::Move>, unsynced: &mut Vec<PathBuf>, cuts: &mut Vec<_>, owner: u64| {
        let live = lock();
        moves.retain(|m| live.live.get(&m.owner) == Some(&m.generation));
        drop(live);
        let Some(i) = moves.iter().position(|m| m.owner == owner) else { return Ok(()) };
        let from = moves[i].from.clone();
        cut_back(cuts, |p| p.starts_with(&from))?;
        let segments = moves[i].go()?;
        unsynced.extend(segments);
        moves.swap_remove(i);
        Ok::<(), io::Error>(())
    };
    while let Ok(job) = rx.recv() {
        let _done = JobDone(&pending, &*wake);
        removals(&mut open);
        match job {
            Job::Write { owner, generation, dir, segment, first, rows, raw_len, lz4, index, attempt } => {
                let current = |s: &Shared| s.live.get(&owner) == Some(&generation);
                if !current(&lock()) {
                    // The session was cleared or closed after queueing this block.
                    continue;
                }
                let path = dir.join(keep::segment_name(segment));
                let refused = failed.get(&owner) == Some(&attempt);
                let result = if refused { Err(io::Error::other("a block before it was not written")) } else { Ok(()) }
                    .and_then(|()| arrive(&mut moves, &mut unsynced, &mut cuts, owner))
                    .and_then(|()| cut_back(&mut cuts, |p| p.with_extension("fz") == path))
                    .and_then(|()| append_block(&mut open, &mut work, &path, first, rows, raw_len, &lz4, &mut cuts))
                    .and_then(|(offset, len)| {
                        let c = Cold { first, rows, raw_len, segment, offset, len };
                        if index {
                            append_index(open.as_mut(), &dir, &c, &mut cuts)?;
                            if !unsynced.contains(&path) {
                                unsynced.push(path.clone());
                            }
                        }
                        Ok(c)
                    });
                if result.is_err() && !refused {
                    // The next write looks at the file afresh.
                    open = None;
                    let live = lock();
                    failed.retain(|o, _| live.live.contains_key(o));
                    failed.insert(owner, attempt);
                }
                // Before the result goes out: the session takes the buffer back for reuse.
                drop(lz4);
                if work.z.capacity() > BLOCK_BYTES * 4 {
                    work.z = Vec::new();
                }
                let w = match result {
                    Ok(entry) => Written {
                        owner,
                        generation,
                        entry: Some(entry),
                        first,
                        rows,
                        error: None,
                        attempt: Some(attempt),
                    },
                    Err(e) => {
                        let error = Some((e.to_string(), disk_full(&e)));
                        Written { owner, generation, entry: None, first, rows, error, attempt: Some(attempt) }
                    }
                };
                {
                    let mut s = lock();
                    if current(&s) {
                        s.done.push(w);
                    }
                }
                // Cleared or closed during the write: the block may have recreated
                // the folder; the deletion queued meanwhile removes it right away.
                removals(&mut open);
                wake();
            }
            Job::Remove(path) => {
                if open.as_ref().is_some_and(|o| o.path.starts_with(&path)) {
                    open = None;
                }
                unsynced.retain(|p| !p.starts_with(&path));
                cuts.retain(|c| !c.0.starts_with(&path));
                delete(&path);
            }
            Job::Erase { dir, before } => {
                keep::erase(&dir, before);
                for m in moves.iter().filter(|m| m.to == dir) {
                    keep::erase(&m.from, before);
                }
            }
            Job::Move(mut m) => {
                let (owner, generation) = (m.owner, m.generation);
                if open.as_ref().is_some_and(|o| o.path.starts_with(&m.from)) {
                    open = None;
                }
                // One before it did not get there (pinned on a full disk, now unpinned): the
                // files go from where they are.
                if let Some(i) = moves.iter().position(|x| x.owner == owner) {
                    m.from = moves.swap_remove(i).from;
                }
                if lock().live.get(&owner) != Some(&generation) {
                    // Cleared or closed meanwhile: its files would come back in the new place.
                    remove_path(&m.from);
                    continue;
                }
                unsynced.retain(|p| !p.starts_with(&m.from));
                moves.push(m);
                match arrive(&mut moves, &mut unsynced, &mut cuts, owner) {
                    Ok(()) => {}
                    Err(e) => {
                        let error = Some((e.to_string(), disk_full(&e)));
                        lock().done.push(Written {
                            owner,
                            generation,
                            entry: None,
                            first: 0,
                            rows: 0,
                            error,
                            attempt: None,
                        });
                    }
                }
                wake();
            }
            Job::Save { ticket, dir, state } => {
                let current = |s: &Shared| s.live.get(&ticket.owner) == Some(&ticket.generation);
                let outcome = if current(&lock()) {
                    // The blocks first: a state never tells of rows the disk does not have.
                    // All of this tab's: another one may have written since, or a new segment begun.
                    match arrive(&mut moves, &mut unsynced, &mut cuts, ticket.owner)
                        .and_then(|()| keep::sync_segments(&mut unsynced, &dir))
                        .and_then(|()| keep::pack(&state))
                        .and_then(|b| keep::put_state(&dir, &ticket, &b))
                    {
                        Ok(()) => {
                            // What was erased before this state stayed only until now.
                            keep::remove_segments(&dir, ticket.before);
                            Outcome::Done
                        }
                        Err(e) => Outcome::Failed { full: disk_full(&e), error: e.to_string() },
                    }
                } else {
                    Outcome::Skipped
                };
                let state = matches!(outcome, Outcome::Failed { .. }).then_some((ticket, state));
                lock().saves.push(SaveDone { owner: ticket.owner, serial: ticket.serial, outcome, state });
                // Cleared while it was written: the deletion queued meanwhile takes it away.
                removals(&mut open);
                wake();
            }
            Job::Put { serial, path, bytes } => {
                let outcome = match keep::replace_file(&path, &bytes) {
                    Ok(()) => Outcome::Done,
                    Err(e) => Outcome::Failed { full: disk_full(&e), error: e.to_string() },
                };
                lock().saves.push(SaveDone { owner: 0, serial, outcome, state: None });
                wake();
            }
        }
    }
}

/// Takes off what failed writes left at the end of the files `which` names: blocks after it
/// would be out of reach of whoever goes through the segment block by block. Not at the moment
/// of the failure: a full APFS refuses to shorten a file as well.
fn cut_back(cuts: &mut Vec<(PathBuf, u64)>, which: impl Fn(&Path) -> bool) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    while let Some(i) = cuts.iter().position(|c| which(&c.0)) {
        let (path, len) = &cuts[i];
        match OpenOptions::new().write(true).custom_flags(O_NOFOLLOW).open(path) {
            Ok(f) => f.set_len(*len)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        cuts.swap_remove(i);
    }
    Ok(())
}

/// Lists a block in the index of the segment just written.
fn append_index(open: Option<&mut Open>, dir: &Path, c: &Cold, cuts: &mut Vec<(PathBuf, u64)>) -> io::Result<()> {
    let Some(open) = open else { return Ok(()) };
    if open.index.is_none() {
        use std::os::unix::fs::OpenOptionsExt;
        let f = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(O_NOFOLLOW)
            .open(dir.join(keep::index_name(c.segment)))?;
        open.index = Some(f);
    }
    let Some(f) = open.index.as_mut() else { return Ok(()) };
    let whole = f.metadata()?.len();
    f.write_all(&keep::entry(c)).inspect_err(|_| {
        // The block is written again: neither half of it stays.
        cuts.push((dir.join(keep::index_name(c.segment)), whole));
        cuts.push((open.path.clone(), c.offset));
    })
}

#[allow(clippy::too_many_arguments)]
fn append_block(
    open: &mut Option<Open>,
    work: &mut Recompress,
    path: &Path,
    first: u64,
    rows: u32,
    raw_len: u32,
    lz4: &[u8],
    cuts: &mut Vec<(PathBuf, u64)>,
) -> io::Result<(u64, u32)> {
    let z = work.run(lz4, raw_len)?;
    // Deleted by somebody else since (the limit of all tabs, the user): what goes into it is lost.
    let gone = |f: &File| f.metadata().is_ok_and(|m| std::os::unix::fs::MetadataExt::nlink(&m) == 0);
    if open.as_ref().is_none_or(|o| o.path != path || gone(&o.file)) {
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        use std::os::unix::fs::OpenOptionsExt;
        // Readable only by the user; never through a symlink planted in the folder.
        let mut f =
            OpenOptions::new().create(true).append(true).read(true).mode(0o600).custom_flags(O_NOFOLLOW).open(path)?;
        if f.metadata()?.len() == 0 {
            f.write_all(HEADER).inspect_err(|_| cuts.push((path.to_path_buf(), 0)))?;
        }
        *open = Some(Open { path: path.to_path_buf(), file: f, index: None });
    }
    let f = &mut open.as_mut().unwrap().file;
    let offset = f.seek(SeekFrom::End(0))?;
    let mut head = [0u8; BLOCK_HEADER];
    head[0..4].copy_from_slice(&(z.len() as u32).to_le_bytes());
    head[4..8].copy_from_slice(&crc32fast::hash(z).to_le_bytes());
    head[8..16].copy_from_slice(&first.to_le_bytes());
    head[16..20].copy_from_slice(&rows.to_le_bytes());
    head[20..24].copy_from_slice(&raw_len.to_le_bytes());
    let written = f.write_all(&head).and_then(|()| {
        #[cfg(test)]
        keep_tests::fail_here(path, first)?;
        f.write_all(z)
    });
    written.inspect_err(|_| cuts.push((path.to_path_buf(), offset)))?;
    Ok((offset, z.len() as u32))
}

/// O_NOFOLLOW on macOS and the BSDs.
const O_NOFOLLOW: i32 = 0x0100;

/// Creates `dir` and its missing parents with mode 0700 and checks that the
/// final folder is a real directory owned by the owner of $HOME.
fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    let home_uid = std::env::var_os("HOME").and_then(|h| std::fs::metadata(h).ok()).map(|m| m.uid());
    if !meta.file_type().is_dir() || home_uid.is_some_and(|u| u != meta.uid()) {
        return Err(io::Error::other(format!("{} is not a private folder of this user", dir.display())));
    }
    Ok(())
}

/// The length, checksum and raw length of block `c` from its header, when it is the one the
/// index means. Not its first row: that moves up when rows after it are lost (`close_gaps`).
fn check_head(head: &[u8; BLOCK_HEADER], c: &Cold) -> io::Result<(u32, u32, u32)> {
    let u32_at = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
    let (len, crc, rows, raw_len) = (u32_at(0), u32_at(4), u32_at(16), u32_at(20));
    if len != c.len || rows != c.rows || raw_len != c.raw_len || raw_len as usize > RAW_MAX {
        return Err(io::Error::other("block header does not match the index"));
    }
    Ok((len, crc, raw_len))
}

fn read_block(dirs: &keep::Dirs, c: &Cold) -> io::Result<Vec<u8>> {
    let mut f = dirs.open(c.segment)?;
    f.seek(SeekFrom::Start(c.offset))?;
    let mut head = [0u8; BLOCK_HEADER];
    f.read_exact(&mut head)?;
    let (len, crc, raw_len) = check_head(&head, c)?;
    let mut z = vec![0u8; len as usize];
    f.read_exact(&mut z)?;
    if crc32fast::hash(&z) != crc {
        return Err(io::Error::other("checksum mismatch"));
    }
    zstd::bulk::decompress(&z, raw_len as usize)
}

/// Start offset of every row in a raw block.
fn row_offsets(raw: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < raw.len() {
        out.push(at as u32);
        let (mut n, mut shift, mut i) = (0u64, 0, at);
        loop {
            let Some(&b) = raw.get(i) else { return out };
            i += 1;
            n |= ((b & 0x7f) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 || shift > 56 {
                break;
            }
        }
        if n == 0 {
            break;
        }
        at = i + n as usize;
    }
    out
}

struct StateReader<'a>(&'a [u8]);

impl<'a> StateReader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

struct Cached {
    first: u64,
    rows: u64,
    raw: Vec<u8>,
    offsets: Vec<u32>,
}

/// History of one session below the hot tier.
pub struct History {
    owner: u64,
    budgets: Budgets,
    /// Shared with the jobs of the history thread.
    dirs: keep::Dirs,
    /// The tab is pinned (FR-HIS-9): the files outlive the session (`keep`).
    kept: bool,
    /// Its program erases the history with every frame (`redraws`).
    redraws: bool,
    /// Segments with blocks after their end that are not ours: a full disk would not cut them.
    limits: Vec<keep::Limit>,
    /// Blocks are written in the order of their rows. After one that failed the thread refuses
    /// those queued behind it; they are written once more in the next attempt, which starts when
    /// all of them have come back (`regroup`).
    attempt: u32,
    regroup: bool,
    /// The state on disk was erased (`clear_later`).
    erased: bool,
    /// The oldest lines of a kept history were removed for the limit.
    trimmed: bool,
    worker: Option<Worker>,
    /// Changes on clear and restart: results of older writes are ignored.
    generation: u32,
    building: Vec<u8>,
    building_offsets: Vec<u32>,
    building_first: u64,
    scratch: Vec<u8>,
    /// Room for the largest lz4 output of a block.
    lz4_scratch: Vec<u8>,
    /// Spare block buffers by page count (index 0: one page).
    pool: [Vec<Vec<u8>>; POOL_CLASSES],
    /// A block was sealed since the last trim: buffers of written blocks go to the
    /// pool only then, so a quiet session does not fill it again.
    streaming: bool,
    warm: VecDeque<Warm>,
    warm_bytes: usize,
    /// Blocks handed to the worker and not written yet (still readable).
    moving: VecDeque<Warm>,
    cold: VecDeque<Cold>,
    cold_bytes: u64,
    segment: u32,
    segment_bytes: u64,
    /// Segments below this number are deleted: late writes into them are lost rows.
    first_segment: u32,
    /// First absolute row still available; everything older is gone.
    first: u64,
    /// Rows here where a shell prompt starts (FR-HIS-8), in order: Cmd+↑ reaches a command
    /// on disk without reading it. Eight bytes a command; those older than `first` go.
    prompts: VecDeque<u64>,
    /// One past the last row stored here.
    end: u64,
    cache: VecDeque<Cached>,
    /// Blocks were handed to the worker since the last clear: files may exist.
    on_disk: bool,
    /// What the window should be told; fermad takes it after each pass.
    pub warning: Option<Warning>,
    /// The disk is off because a write failed, not by choice: a retry may turn it on.
    disk_failed: bool,
    /// How many times older rows came back under other numbers, and the row before which that
    /// was (`reach_back`).
    numbered: (u32, u64),
}

impl History {
    /// `dir` holds the session's segment files (created on first write).
    pub fn new(owner: u64, dir: PathBuf, budgets: Budgets, worker: Option<Worker>) -> History {
        if let Some(w) = &worker {
            w.set_live(owner, Some(0));
        }
        History {
            owner,
            budgets,
            dirs: keep::Dirs { dir: Arc::from(dir), old: None },
            kept: false,
            trimmed: false,
            worker,
            generation: 0,
            building: Vec::new(),
            building_offsets: Vec::new(),
            building_first: 0,
            scratch: Vec::new(),
            lz4_scratch: Vec::new(),
            pool: Default::default(),
            streaming: false,
            warm: VecDeque::new(),
            warm_bytes: 0,
            moving: VecDeque::new(),
            cold: VecDeque::new(),
            cold_bytes: 0,
            segment: 0,
            segment_bytes: 0,
            first_segment: 0,
            first: 0,
            end: 0,
            prompts: VecDeque::new(),
            cache: VecDeque::new(),
            on_disk: false,
            redraws: false,
            limits: Vec::new(),
            attempt: 0,
            regroup: false,
            erased: false,
            warning: None,
            disk_failed: false,
            numbered: (0, 0),
        }
    }

    /// Everything a new fermad needs to go on with this history (FR-SES-10): the cold
    /// index, the warm blocks (with those on their way to disk: the history thread does
    /// not survive the exec) and the block being built. The files stay where they are.
    pub fn hand_over(&mut self) -> Vec<u8> {
        self.take_results();
        self.encode_state(true)
    }

    /// `whole`: with the cold index. The blocks on their way to disk are there in any case: the
    /// disk may refuse one of them and take what is written after it.
    fn encode_state(&self, whole: bool) -> Vec<u8> {
        let mut blocks: Vec<&Warm> = self.moving.iter().chain(self.warm.iter()).collect();
        blocks.sort_by_key(|b| b.first);
        let mut out = Vec::new();
        out.extend_from_slice(STATE_MAGIC);
        out.push(STATE_FORMAT);
        out.extend_from_slice(&self.generation.to_le_bytes());
        for v in [self.first, self.end, self.segment_bytes, self.cold_bytes] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.segment.to_le_bytes());
        out.extend_from_slice(&self.first_segment.to_le_bytes());
        out.push(u8::from(self.on_disk));
        let cold = if whole { self.cold.len() } else { 0 };
        out.extend_from_slice(&(cold as u32).to_le_bytes());
        for c in self.cold.iter().take(cold) {
            out.extend_from_slice(&c.first.to_le_bytes());
            out.extend_from_slice(&c.rows.to_le_bytes());
            out.extend_from_slice(&c.raw_len.to_le_bytes());
            out.extend_from_slice(&c.segment.to_le_bytes());
            out.extend_from_slice(&c.offset.to_le_bytes());
            out.extend_from_slice(&c.len.to_le_bytes());
        }
        out.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
        for b in blocks {
            out.extend_from_slice(&b.first.to_le_bytes());
            out.extend_from_slice(&b.rows.to_le_bytes());
            out.extend_from_slice(&b.raw_len.to_le_bytes());
            out.extend_from_slice(&(b.lz4.len() as u32).to_le_bytes());
            out.extend_from_slice(&b.lz4);
        }
        out.extend_from_slice(&self.building_first.to_le_bytes());
        out.extend_from_slice(&(self.building_offsets.len() as u32).to_le_bytes());
        for o in &self.building_offsets {
            out.extend_from_slice(&o.to_le_bytes());
        }
        out.extend_from_slice(&(self.building.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.building);
        // Format 2: the prompt rows (FR-HIS-8).
        out.extend_from_slice(&(self.prompts.len() as u32).to_le_bytes());
        for p in &self.prompts {
            out.extend_from_slice(&p.to_le_bytes());
        }
        // Format 3: how far the segments that could not be shortened are ours.
        let limits: Vec<&keep::Limit> = self.limits.iter().filter(|l| l.segment >= self.first_segment).collect();
        out.extend_from_slice(&(limits.len() as u32).to_le_bytes());
        for l in limits {
            out.extend_from_slice(&l.segment.to_le_bytes());
            out.extend_from_slice(&l.len.to_le_bytes());
        }
        out
    }

    /// The history handed over by [`History::hand_over`]; None for a state this
    /// version cannot read (the session then goes on with empty history).
    pub fn take_over(
        owner: u64,
        dir: PathBuf,
        budgets: Budgets,
        worker: Option<Worker>,
        state: &[u8],
    ) -> Option<History> {
        let mut h = History::decode_state(owner, dir, budgets, worker, state)?;
        // Over the budget of this version: the oldest blocks go to disk now.
        h.enforce();
        Some(h)
    }

    fn decode_state(
        owner: u64,
        dir: PathBuf,
        budgets: Budgets,
        worker: Option<Worker>,
        state: &[u8],
    ) -> Option<History> {
        let mut r = StateReader(state);
        if r.take(4)? != STATE_MAGIC {
            return None;
        }
        // Format 1 (fermad before FR-HIS-8) has no prompt rows: the history reads the same.
        let format = r.u8()?;
        if !(1..=STATE_FORMAT).contains(&format) {
            return None;
        }
        let generation = r.u32()?;
        let (first, end, segment_bytes, cold_bytes) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
        let (segment, first_segment) = (r.u32()?, r.u32()?);
        let on_disk = r.u8()? != 0;
        let mut cold = VecDeque::new();
        for _ in 0..r.u32()? {
            let (first, rows, raw_len, segment, offset, len) =
                (r.u64()?, r.u32()?, r.u32()?, r.u32()?, r.u64()?, r.u32()?);
            cold.push_back(Cold { first, rows, raw_len, segment, offset, len });
        }
        let mut warm = VecDeque::new();
        let mut warm_bytes = 0;
        for _ in 0..r.u32()? {
            let (first, rows, raw_len) = (r.u64()?, r.u32()?, r.u32()?);
            let n = r.u32()? as usize;
            let bytes = r.take(n)?;
            let mut buf = Vec::with_capacity(n.div_ceil(PAGE).max(1) * PAGE);
            buf.extend_from_slice(bytes);
            warm_bytes += buf.capacity();
            warm.push_back(Warm { first, rows, raw_len, lz4: Arc::new(buf) });
        }
        let building_first = r.u64()?;
        let offsets = (0..r.u32()?).map(|_| r.u32()).collect::<Option<Vec<u32>>>()?;
        let n = r.u32()? as usize;
        let building = r.take(n)?.to_vec();
        let prompts = if format >= 2 {
            (0..r.u32()?).map(|_| r.u64()).collect::<Option<VecDeque<u64>>>()?
        } else {
            VecDeque::new()
        };
        let limits = if format >= 3 {
            (0..r.u32()?).map(|_| Some(keep::Limit { segment: r.u32()?, len: r.u64()? })).collect::<Option<_>>()?
        } else {
            Vec::new()
        };
        let mut h = History::new(owner, dir, budgets, worker);
        h.limits = limits;
        h.prompts = prompts;
        let keep = h.max_prompts();
        if h.prompts.len() > keep {
            h.prompts.drain(..h.prompts.len() - keep);
            // What an older fermad kept beyond the limit is not held on to.
            h.prompts.shrink_to_fit();
        }
        if let Some(w) = &h.worker {
            w.set_live(owner, Some(generation));
        }
        h.generation = generation;
        h.first = first;
        h.end = end;
        h.segment = segment;
        h.segment_bytes = segment_bytes;
        h.first_segment = first_segment;
        h.cold = cold;
        h.cold_bytes = cold_bytes;
        h.on_disk = on_disk;
        h.warm = warm;
        h.warm_bytes = warm_bytes;
        h.building_first = building_first;
        h.building_offsets = offsets;
        h.building = building;
        Some(h)
    }

    /// The nearest prompt row here before `abs` (FR-HIS-8).
    pub fn prompt_before(&self, abs: u64) -> Option<u64> {
        let i = self.prompts.partition_point(|&p| p < abs);
        i.checked_sub(1).map(|i| self.prompts[i]).filter(|&p| p >= self.first)
    }

    /// The nearest prompt row here after `abs`.
    pub fn prompt_after(&self, abs: u64) -> Option<u64> {
        let i = self.prompts.partition_point(|&p| p <= abs);
        self.prompts.get(i).copied().filter(|&p| p >= self.first)
    }

    /// The folder of this session's segment files.
    pub fn dir(&self) -> &Path {
        &self.dirs.dir
    }

    /// Rows available here: `first..end` in absolute numbers. A kept history whose oldest
    /// lines were removed starts with a row that says so.
    pub fn range(&self) -> (u64, u64) {
        (self.first - u64::from(self.says_trimmed()), self.end)
    }

    fn says_trimmed(&self) -> bool {
        self.trimmed && self.first > 0 && self.first < self.end
    }

    /// The most prompt rows the index keeps (FR-HIS-8): 8 bytes each, at most 1/64 of the warm
    /// budget (16 Ki prompts for 8 MB), at least 1024. The oldest go first: their rows stay,
    /// Cmd+↑ just does not reach them. Rows with a mark and nothing else are almost free once
    /// compressed, so without this the index would grow with output.
    fn max_prompts(&self) -> usize {
        (self.budgets.warm / 64 / std::mem::size_of::<u64>()).max(1024)
    }

    /// Bytes of memory held: warm blocks, blocks on their way to disk, the block
    /// being built, the cold index and the index of prompts (FR-HIS-8).
    pub fn warm_bytes(&self) -> usize {
        self.warm_bytes
            + self.building.capacity()
            + self.building_offsets.capacity() * 4
            + self.moving.iter().map(Warm::size).sum::<usize>()
            + self.cold.len() * std::mem::size_of::<Cold>()
            + self.prompts.capacity() * std::mem::size_of::<u64>()
    }

    /// Blocks handed to the history thread and not written yet.
    pub fn pending_writes(&self) -> usize {
        self.moving.len()
    }

    /// Bytes of spare buffers kept for a stream (freed by `trim`); not history,
    /// so not in `warm_bytes` and the warm budgets.
    pub fn spare_bytes(&self) -> usize {
        self.pool.iter().flatten().map(Vec::capacity).sum::<usize>() + self.lz4_scratch.capacity()
    }

    /// Bytes of sealed warm blocks only (what memory pressure can move to disk).
    pub fn warm_only_bytes(&self) -> usize {
        self.warm_bytes
    }

    pub fn cold_bytes(&self) -> u64 {
        self.cold_bytes
    }

    /// After a disk failure (NFR-REL-5): blocks go to disk again, the user having freed space
    /// or fixed the folder. Only when the history has a history thread at all.
    /// A history whose disk is off by choice (FR-HIS-4) stays off. True when it had failed.
    pub fn retry_disk(&mut self) -> bool {
        let failed = self.worker.is_some() && std::mem::take(&mut self.disk_failed);
        if failed {
            if self.kept {
                self.set_disk(true);
            } else {
                self.budgets.disk = true;
                // What was written before the failure is in reach again.
                self.reach_back();
                self.next_attempt();
            }
        }
        failed
    }

    /// History may go to disk (FR-HIS-4) and the disk has not failed.
    pub fn disk_enabled(&self) -> bool {
        self.budgets.disk && self.worker.is_some()
    }

    fn segment_limit(&self) -> u64 {
        (self.budgets.cold / 4).clamp(SEGMENT_MIN, SEGMENT_MAX)
    }

    fn seal(&mut self) {
        if self.building_offsets.is_empty() {
            return;
        }
        // Compressed into a reused buffer, then copied into whole pages from the
        // pool: the warm tier holds what the budget counts.
        let max = lz4_flex::block::get_maximum_output_size(self.building.len());
        if self.lz4_scratch.len() < max {
            self.lz4_scratch.resize(max, 0);
        }
        let n = lz4_flex::block::compress_into(&self.building, &mut self.lz4_scratch)
            .expect("the buffer has the maximum size lz4 can need");
        let pages = n.div_ceil(PAGE).max(1);
        let mut buf =
            self.pool.get_mut(pages - 1).and_then(Vec::pop).unwrap_or_else(|| Vec::with_capacity(pages * PAGE));
        buf.clear();
        buf.extend_from_slice(&self.lz4_scratch[..n]);
        let lz4 = Arc::new(buf);
        self.streaming = true;
        if self.lz4_scratch.len() > BLOCK_BYTES * 3 {
            self.lz4_scratch = Vec::new();
        }
        self.warm_bytes += lz4.capacity();
        self.warm.push_back(Warm {
            first: self.building_first,
            rows: self.building_offsets.len() as u32,
            raw_len: self.building.len() as u32,
            lz4,
        });
        self.building.clear();
        self.building_offsets.clear();
        if self.building.capacity() > BLOCK_BYTES * 2 {
            self.building = Vec::new();
        }
        self.enforce();
    }

    /// Moves or drops the oldest warm blocks while over the warm budget. When the
    /// history thread is busy the block stays warm; if the disk stalls for long
    /// (twice the budget), the oldest rows are dropped to keep memory bounded.
    fn enforce(&mut self) {
        // FR-HIS-9: a pinned tab keeps nothing back; while the disk is behind, the warm budget
        // is the room its blocks wait in.
        while self.kept && self.disk_enabled() {
            let Some(b) = self.warm.pop_front() else { break };
            self.warm_bytes -= b.size();
            if !self.spill(b) {
                break;
            }
        }
        while !self.spill_over() && self.warm_bytes > self.budgets.warm * 2 {
            let b = self.warm.pop_front().unwrap();
            self.warm_bytes -= b.size();
            self.first = self.first.max(b.first + b.rows as u64);
            self.recycle(b.lz4);
            self.warning = Some(Warning::DiskBehind);
        }
    }

    /// Hands over what is above the warm budget, oldest first. False when the thread takes no
    /// more of it for now.
    fn spill_over(&mut self) -> bool {
        while self.warm_bytes > self.budgets.warm && self.warm.len() > 1 {
            let b = self.warm.pop_front().unwrap();
            self.warm_bytes -= b.size();
            if !self.spill(b) {
                return false;
            }
        }
        true
    }

    /// Frees the spare buffers kept for a stream: call when the output stopped or
    /// memory is short. They go back to the allocator, which hands them to other
    /// sessions or returns them to the system under memory pressure.
    pub fn trim(&mut self) {
        self.pool = Default::default();
        self.lz4_scratch = Vec::new();
        self.streaming = false;
    }

    /// Keeps the buffer of a block that is gone for the next one while a stream
    /// runs, unless the history thread still holds it or the pool is full.
    fn recycle(&mut self, lz4: Arc<Vec<u8>>) {
        if !self.streaming {
            return;
        }
        let Ok(buf) = Arc::try_unwrap(lz4) else { return };
        let pages = buf.capacity() / PAGE;
        let held: usize = self.pool.iter().flatten().map(Vec::capacity).sum();
        if buf.capacity() % PAGE == 0
            && held + buf.capacity() <= POOL_BYTES
            && let Some(pool) = pages.checked_sub(1).and_then(|i| self.pool.get_mut(i))
        {
            pool.push(buf);
        }
    }

    /// False when the block could not be handed over (queue full) and went back.
    fn spill(&mut self, b: Warm) -> bool {
        let worker = self.worker.as_ref().filter(|_| self.budgets.disk);
        let Some(worker) = worker else {
            // No disk: the rows are gone (FR-HIS-4).
            self.first = self.first.max(b.first + b.rows as u64);
            self.recycle(b.lz4);
            return true;
        };
        if self.regroup {
            self.warm_bytes += b.size();
            self.warm.push_front(b);
            return false;
        }
        if self.segment_bytes > self.segment_limit() {
            self.segment += 1;
            self.segment_bytes = 0;
        }
        let job = Job::Write {
            owner: self.owner,
            generation: self.generation,
            dir: Arc::clone(&self.dirs.dir),
            segment: self.segment,
            first: b.first,
            rows: b.rows,
            raw_len: b.raw_len,
            lz4: Arc::clone(&b.lz4),
            index: self.kept,
            attempt: self.attempt,
        };
        let sent = if worker.is_full() { Err(TrySendError::Full(job)) } else { worker.tx.try_send(job) };
        match sent {
            Ok(()) => {
                worker.pending.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                self.on_disk = true;
                self.segment_bytes += b.lz4.len() as u64;
                self.moving.push_back(b);
                true
            }
            Err(TrySendError::Full(_)) => {
                self.warm_bytes += b.size();
                self.warm.push_front(b);
                false
            }
            Err(TrySendError::Disconnected(_)) => {
                self.warm_bytes += b.size();
                self.warm.push_front(b);
                self.budgets.disk = false;
                false
            }
        }
    }

    /// Collects finished writes from the worker. Call when the worker woke the loop.
    pub fn collect(&mut self) {
        self.take_results();
        // The disk was behind and rows were dropped: what is on it from before them is in reach
        // again once nothing waits.
        let hidden = |h: &History| h.disk_enabled() && h.cold.front().is_some_and(|c| c.first < h.first);
        // The thread took some: those that waited go now, the output may have ended.
        if self.kept {
            self.enforce();
            if self.warm.is_empty() && hidden(self) {
                self.reach_back();
            }
        } else if self.disk_enabled() {
            self.spill_over();
            if self.moving.is_empty() && self.warm_bytes <= self.budgets.warm && hidden(self) {
                self.reach_back();
            }
        }
    }

    /// The same without giving the thread anything new to write: before a hand-over, which
    /// tells of the blocks still in memory and must not have them written meanwhile.
    pub fn take_results(&mut self) {
        let Some(worker) = &self.worker else { return };
        for w in worker.take(self.owner) {
            if w.generation != self.generation {
                // Written before a clear or restart: those rows no longer exist.
                continue;
            }
            let pos = self.moving.iter().position(|b| b.first == w.first && b.rows == w.rows);
            let mut moved = pos.and_then(|i| self.moving.remove(i));
            if w.entry.is_some()
                && let Some(b) = moved.take()
            {
                self.recycle(b.lz4);
            }
            match (w.entry, w.error) {
                (Some(entry), _) if entry.segment >= self.first_segment => {
                    self.cold_bytes += entry.len as u64 + BLOCK_HEADER as u64;
                    self.cold.push_back(entry);
                }
                (Some(entry), _) => {
                    // Landed in a segment deleted meanwhile (small cold budget).
                    self.first = self.first.max(entry.first + entry.rows as u64);
                }
                (None, err) => {
                    // NFR-REL-5: the disk failed. Stop writing; the block stays in memory. Told
                    // once: the blocks queued before the first failure fail one by one after it.
                    let now = w.attempt.is_none_or(|a| a == self.attempt);
                    if now && std::mem::replace(&mut self.budgets.disk, false) {
                        let (error, full) = err.unwrap_or_default();
                        self.warning = Some(Warning::DiskFailed { error, full });
                        self.disk_failed = true;
                    }
                    if let Some(b) = moved {
                        self.warm_bytes += b.size();
                        let at = self.warm.iter().position(|x| x.first > b.first).unwrap_or(self.warm.len());
                        self.warm.insert(at, b);
                    }
                }
            }
        }
        self.regroup &= !self.moving.is_empty();
        self.trim_cold();
    }

    /// Deletes whole segments, oldest first, while over the cold budget (FR-HIS-3)
    /// or the index bound.
    fn trim_cold(&mut self) {
        while (self.cold_bytes > self.budgets.cold || self.cold.len() > self.max_blocks()) && !self.cold.is_empty() {
            self.drop_oldest_segment();
        }
    }

    /// Deletes the oldest cold segment (also used for the cold budget of all sessions).
    /// Returns its size in bytes.
    pub fn drop_oldest_segment(&mut self) -> u64 {
        let Some(seg) = self.cold.front().map(|c| c.segment) else { return 0 };
        if seg >= self.segment {
            // The segment being written: further blocks go to the next one.
            self.segment = seg + 1;
            self.segment_bytes = 0;
        }
        let mut freed = 0;
        while self.cold.front().is_some_and(|c| c.segment == seg) {
            let c = self.cold.pop_front().unwrap();
            let size = c.len as u64 + BLOCK_HEADER as u64;
            self.cold_bytes -= size;
            freed += size;
            self.first = self.first.max(c.first + c.rows as u64);
        }
        self.first_segment = self.first_segment.max(seg + 1);
        self.cache.retain(|c| c.first >= self.first);
        if let Some(w) = &self.worker {
            w.remove(self.dirs.dir.join(keep::segment_name(seg)));
            if self.kept {
                w.remove(self.dirs.dir.join(keep::index_name(seg)));
            }
        }
        self.trimmed |= self.kept;
        freed
    }

    /// Drops everything (Cmd+K, FR-IN-9, ED 3) and deletes the files.
    pub fn clear(&mut self) {
        if self.building_offsets.is_empty() && self.warm.is_empty() && self.moving.is_empty() && !self.on_disk {
            // Nothing to drop: a flood of ED 3 costs nothing here.
            self.first = self.end;
            self.trim();
            return;
        }
        // Nothing queued for the files is written any more.
        self.generation = self.generation.wrapping_add(1);
        if let Some(w) = &self.worker {
            w.set_live(self.owner, Some(self.generation));
        }
        self.drop_rows();
        if self.on_disk {
            self.remove_files();
        }
        (self.on_disk, self.erased) = (false, false);
    }

    /// The same, and the files stay until the next saved state takes their place: a crash
    /// before it brings the tab back as it was at the last one. For a program that erases and
    /// draws all again with every frame, whose files would be gone nearly all the time. What is
    /// queued for them is written as well: that state and its blocks belong together.
    pub(crate) fn clear_later(&mut self) {
        self.drop_rows();
        self.erased = self.on_disk;
    }

    fn drop_rows(&mut self) {
        // Freed, not kept: a cleared history holds no memory at all.
        self.building = Vec::new();
        self.building_offsets = Vec::new();
        self.trim();
        self.warm.clear();
        self.warm_bytes = 0;
        self.moving.clear();
        self.cold.clear();
        self.cold_bytes = 0;
        self.cache.clear();
        self.prompts = VecDeque::new();
        self.first = self.end;
        self.trimmed = false;
        self.segment += 1;
        self.first_segment = self.segment;
        self.segment_bytes = 0;
    }

    /// Forgets everything and continues numbering at `abs` (the screen was replaced).
    pub fn restart_at(&mut self, abs: u64) {
        self.clear();
        self.first = abs;
        self.end = abs;
    }

    /// Spills the oldest warm block (global warm budget, memory pressure); without
    /// disk the block is dropped (FR-HIS-4). False when there is nothing to spill
    /// or the history thread is busy.
    pub fn spill_oldest(&mut self) -> bool {
        if self.warm.is_empty() {
            return false;
        }
        let b = self.warm.pop_front().unwrap();
        self.warm_bytes -= b.size();
        self.spill(b)
    }

    fn cached(&mut self, abs: u64) -> Option<usize> {
        let i = self.cache.iter().position(|c| c.first <= abs && abs < c.first + c.rows)?;
        // Most recently used at the back (section 6.3).
        let c = self.cache.remove(i)?;
        self.cache.push_back(c);
        Some(self.cache.len() - 1)
    }

    fn load(&mut self, abs: u64) -> Option<usize> {
        if let Some(i) = self.cached(abs) {
            return Some(i);
        }
        let warm = self.warm.iter().chain(self.moving.iter()).find(|b| b.first <= abs && abs < b.first + b.rows as u64);
        let (first, rows, raw) = if let Some(b) = warm {
            (b.first, b.rows, lz4_flex::block::decompress(&b.lz4, b.raw_len as usize).ok()?)
        } else {
            let c = *self.cold.iter().find(|c| c.first <= abs && abs < c.first + c.rows as u64)?;
            (c.first, c.rows, read_block(&self.dirs, &c).ok()?)
        };
        let offsets = row_offsets(&raw);
        if self.cache.len() >= CACHE_BLOCKS {
            self.cache.pop_front();
        }
        self.cache.push_back(Cached { first, rows: rows as u64, raw, offsets });
        Some(self.cache.len() - 1)
    }

    /// Encoded row `abs` (flags, bytes); a placeholder when it was lost.
    pub fn row(&mut self, abs: u64) -> Option<(u8, Vec<u8>)> {
        if self.says_trimmed() && abs + 1 == self.first {
            return Some((0, TRIMMED_ROW.as_bytes().to_vec()));
        }
        if abs < self.first || abs >= self.end {
            return None;
        }
        if abs >= self.building_first && !self.building_offsets.is_empty() {
            let i = (abs - self.building_first) as usize;
            let at = *self.building_offsets.get(i)? as usize;
            return row::rows(&self.building[at..]).next().map(|(f, b)| (f, b.to_vec()));
        }
        match self.load(abs) {
            Some(ci) => {
                let c = &self.cache[ci];
                let at = *c.offsets.get((abs - c.first) as usize)? as usize;
                row::rows(&c.raw[at..]).next().map(|(f, b)| (f, b.to_vec()))
            }
            None => Some((0, LOST_ROW.as_bytes().to_vec())),
        }
    }
}

impl Scrollback for History {
    /// ED 3 (`clear` in a shell) clears all of the history, as in other terminals.
    fn clear_history(&mut self) {
        if self.redraws && self.kept {
            self.clear_later();
        } else {
            self.clear();
        }
    }

    fn evict(&mut self, r: EvictedRow<'_>) {
        // Rows must be contiguous within a block: after a gap (rows dropped by
        // the terminal) the next row starts a new block.
        if !self.building_offsets.is_empty() && r.abs != self.end {
            self.seal();
        }
        if self.warm.is_empty() && self.moving.is_empty() && self.cold.is_empty() && self.building_offsets.is_empty() {
            self.first = r.abs;
        }
        if self.building_offsets.is_empty() {
            self.building_first = r.abs;
        }
        self.building_offsets.push(self.building.len() as u32);
        // FR-HIS-8: a prompt row is remembered; those whose rows are gone are forgotten
        // here, as rows come (a quiet history keeps what it has).
        if r.flags.contains(RowFlags::PROMPT) {
            while self.prompts.front().is_some_and(|&p| p < self.first) || self.prompts.len() >= self.max_prompts() {
                self.prompts.pop_front();
            }
            self.prompts.push_back(r.abs);
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        row::encode_row(&r, &mut self.building, &mut scratch);
        self.scratch = scratch;
        self.end = r.abs + 1;
        if self.building.len() >= BLOCK_BYTES {
            self.seal();
        }
    }
}

impl Drop for History {
    fn drop(&mut self) {
        // FR-HIS-9: those of a pinned tab stay, and what is on its way to them still goes.
        if self.kept && !self.moving.is_empty() {
            return;
        }
        // FR-HIS-5: files go with the session; results for it are not needed.
        if let Some(w) = &self.worker {
            w.set_live(self.owner, None);
        }
        if self.on_disk && !self.kept {
            self.remove_files();
        }
    }
}

/// `~/Library/Caches/Ferma/history` (docs/architecture.md, section 8). None
/// without a home folder: then history stays in memory (never a shared /tmp).
pub fn default_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute() && h.is_dir())?;
    Some(home.join("Library/Caches/Ferma/history"))
}

/// Deletes what an earlier daemon left under `root` (it exited or crashed before
/// its worker removed the files). Call while holding the daemon lock.
pub fn remove_stale(root: &Path) {
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            remove_path(&e.path());
        }
    }
}

#[cfg(test)]
mod keep_tests;
#[cfg(test)]
mod test_dirs;
#[cfg(test)]
mod tests;
