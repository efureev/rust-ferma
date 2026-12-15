use std::time::{Duration, Instant};

use ferma_core::{Config, Terminal};

use super::*;

fn temp_dir(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("ferma-history-{}-{name}-{n}", std::process::id()))
}

/// A terminal with one row of hot history, so almost every line ends up in `h`
/// (with no hot history at all the core keeps nothing, as for the alternate screen).
fn feed(h: &mut History, lines: std::ops::Range<usize>) {
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    for i in lines {
        let line = format!("\x1b[3{}mline {i:06}\x1b[0m tail\r\n", i % 8);
        t.advance(line.as_bytes(), h);
    }
}

fn text(h: &mut History, abs: u64) -> String {
    h.row(abs).map(|(_, b)| row::row_text(&b)).unwrap_or_default()
}

fn settle(h: &mut History) {
    let end = Instant::now() + Duration::from_secs(10);
    while !h.moving.is_empty() {
        assert!(Instant::now() < end, "the worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
        h.collect();
    }
}

#[test]
fn rows_come_back_from_warm_blocks() {
    // FR-HIS-2: transitions between tiers are invisible.
    let mut h = History::new(1, temp_dir("warm"), Budgets::default(), None);
    feed(&mut h, 0..5000);
    let (first, end) = h.range();
    assert_eq!(first, 0);
    assert!(end >= 4998, "{end}");
    assert_eq!(text(&mut h, 0), "line 000000 tail");
    assert_eq!(text(&mut h, 4321), "line 004321 tail");
    assert!(h.warm.len() > 1, "several blocks were sealed");
}

#[test]
fn styles_survive_the_round_trip() {
    let mut h = History::new(1, temp_dir("style"), Budgets::default(), None);
    feed(&mut h, 0..10);
    let (_, bytes) = h.row(3).unwrap();
    let mut t = Terminal::new(40, 1, Config::default());
    t.advance(&bytes, &mut ferma_core::NoScrollback);
    let st = t.styles().get(t.row(0)[0].style());
    assert_eq!(st.fg, ferma_core::Color::indexed(3));
    assert_eq!(t.visible_text(), "line 000003 tail");
}

#[test]
fn over_the_warm_budget_blocks_go_to_disk_and_back() {
    let dir = temp_dir("cold");
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1024 * 1024 * 1024, disk: true };
    let mut h = History::new(7, dir.clone(), budgets, Some(worker));
    feed(&mut h, 0..60_000);
    settle(&mut h);
    assert!(!h.cold.is_empty(), "blocks were written");
    assert!(h.warm_bytes <= 64 * 1024 + 64 * 1024, "warm tier {} over budget", h.warm_bytes);
    assert_eq!(text(&mut h, 5), "line 000005 tail");
    assert_eq!(text(&mut h, 59_000), "line 059000 tail");
    assert!(dir.join("seg000000.fz").exists());
    drop(h);
    // FR-HIS-5: the files go with the session.
    let end = Instant::now() + Duration::from_secs(5);
    while dir.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!dir.exists(), "files left behind");
}

#[test]
fn a_failed_disk_is_reported_and_tried_again() {
    // NFR-REL-5: the write fails (here a folder that cannot be created), the history stays
    // in memory and says so once; after the user fixes it, a retry writes to disk again.
    use std::os::unix::fs::PermissionsExt;
    let parent = temp_dir("readonly");
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o500)).unwrap();
    let dir = parent.join("h");
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut h = History::new(12, dir.clone(), budgets, Some(worker));
    feed(&mut h, 0..30_000);
    settle(&mut h);
    match h.warning.take() {
        Some(Warning::DiskFailed { error, full }) => assert!(!full && !error.is_empty(), "{error}"),
        w => panic!("expected a disk failure, got {w:?}"),
    }
    assert!(!h.disk_enabled() && h.cold.is_empty());
    assert_eq!(text(&mut h, 5), "line 000005 tail", "the rows stay in memory");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    h.retry_disk();
    feed(&mut h, 30_000..60_000);
    settle(&mut h);
    assert!(h.disk_enabled() && !h.cold.is_empty(), "blocks go to disk again");
    assert!(h.warning.is_none(), "{:?}", h.warning);
    drop(h);
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn a_retry_does_not_turn_on_a_disk_turned_off_by_choice() {
    // Review round 8: "Try the disk again" turned disk history on for tabs started with
    // disk = false (FR-HIS-4).
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: false };
    let mut h = History::new(13, temp_dir("bychoice"), budgets, Some(worker));
    h.retry_disk();
    assert!(!h.disk_enabled());
}

#[test]
fn a_damaged_block_reads_as_unavailable() {
    // NFR-REL-6.
    let dir = temp_dir("damaged");
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1024 * 1024 * 1024, disk: true };
    let mut h = History::new(8, dir.clone(), budgets, Some(worker));
    feed(&mut h, 0..30_000);
    settle(&mut h);
    let c = h.cold[0];
    let path = dir.join("seg000000.fz");
    let mut data = std::fs::read(&path).unwrap();
    data[(c.offset as usize) + BLOCK_HEADER + 10] ^= 0xff;
    std::fs::write(&path, data).unwrap();
    h.cache.clear();
    assert_eq!(h.row(c.first + 1).unwrap().1, LOST_ROW.as_bytes());
    let later = h.cold[1].first + 1;
    assert_eq!(text(&mut h, later), format!("line {later:06} tail"), "other blocks still read");
}

#[test]
fn over_the_cold_budget_the_oldest_rows_go() {
    // FR-HIS-3.
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 200 * 1024, disk: true };
    let mut h = History::new(9, temp_dir("trim"), budgets, Some(worker));
    feed(&mut h, 0..200_000);
    settle(&mut h);
    let (first, _) = h.range();
    assert!(first > 0, "nothing was dropped");
    assert!(h.cold_bytes() <= 200 * 1024, "cold {}", h.cold_bytes());
    assert_eq!(h.row(first.saturating_sub(1)), None);
}

#[test]
fn a_busy_history_thread_does_not_hang_the_caller() {
    // Security review: with the queue full, spilling must give up, not spin.
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let worker = Worker {
        tx,
        shared: Arc::new(Mutex::new(Shared::default())),
        pending: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    };
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut h = History::new(11, temp_dir("busy"), budgets, Some(worker));
    let started = Instant::now();
    feed(&mut h, 0..50_000);
    while h.spill_oldest() {}
    assert!(started.elapsed() < Duration::from_secs(10));
    // A stalled disk must not grow memory without bound (NFR-MEM-3, review):
    // past twice the warm budget the oldest rows go, and the user is told.
    assert!(h.warm_bytes <= 2 * 64 * 1024 + 64 * 1024, "warm {}", h.warm_bytes);
    assert!(h.warning.is_some());
    let (_, end) = h.range();
    assert_eq!(text(&mut h, end - 1), format!("line {:06} tail", end - 1), "recent rows stay");
    drop(rx);
}

#[test]
fn history_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("private");
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut h = History::new(12, dir.clone(), budgets, Some(worker));
    feed(&mut h, 0..30_000);
    settle(&mut h);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("seg000000.fz")), 0o600);
}

#[test]
fn without_disk_the_oldest_warm_rows_go() {
    // FR-HIS-4.
    let budgets = Budgets { warm: 64 * 1024, cold: 0, disk: false };
    let mut h = History::new(10, temp_dir("nodisk"), budgets, None);
    feed(&mut h, 0..100_000);
    let (first, end) = h.range();
    assert!(first > 0);
    assert!(h.warm_bytes <= 2 * 64 * 1024);
    assert_eq!(text(&mut h, end - 1), format!("line {:06} tail", end - 1));
}

fn feed_term(t: &mut Terminal, h: &mut History, prefix: &str, n: usize) {
    for i in 0..n {
        t.advance(format!("{prefix} {i:06}\r\n").as_bytes(), h);
    }
}

#[test]
fn rows_after_a_gap_keep_their_numbers() {
    // Review: ED 3 drops hot rows without evicting them; the next rows must not
    // be renumbered inside their block. A host that keeps its history across ED 3
    // (the sink below ignores clear_history) sees exactly that gap.
    struct KeepOnClear<'a>(&'a mut History);
    impl Scrollback for KeepOnClear<'_> {
        fn evict(&mut self, r: EvictedRow<'_>) {
            self.0.evict(r);
        }
    }
    let mut h = History::new(20, temp_dir("gap"), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 5, ..Config::default() });
    feed_term(&mut t, &mut h, "old", 100);
    t.advance(b"\x1b[3J", &mut KeepOnClear(&mut h));
    feed_term(&mut t, &mut h, "new", 50);
    let (first, end) = h.range();
    let start = (first..end).find(|&a| text(&mut h, a).starts_with("new")).expect("new rows");
    for (k, abs) in (start..end).enumerate() {
        assert_eq!(text(&mut h, abs), format!("new {k:06}"), "row {abs}");
    }
    assert_eq!(text(&mut h, first), "old 000000");
}

#[test]
fn writes_from_before_a_restart_are_ignored() {
    // Review: late results of old writes shadowed new rows with the same numbers.
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut h = History::new(21, temp_dir("restart"), budgets, Some(worker));
    feed(&mut h, 0..60_000);
    h.restart_at(0);
    feed(&mut h, 0..60_000);
    settle(&mut h);
    std::thread::sleep(Duration::from_millis(200));
    h.collect();
    let (first, end) = h.range();
    let lost = (first..end).filter(|&a| h.row(a).is_some_and(|(_, b)| b == LOST_ROW.as_bytes())).count();
    assert_eq!(lost, 0, "{lost} rows unavailable after the restart");
}

#[test]
fn a_huge_row_reads_back_from_disk() {
    // Review: blocks over 128 KiB raw became unreadable once cold.
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut h = History::new(22, temp_dir("huge"), budgets, Some(worker));
    let mut t = Terminal::new(1000, 2, Config { max_history: 1, ..Config::default() });
    let mut big = String::new();
    for i in 0..1000 {
        big.push_str(&format!("\x1b]8;;https://example.com/{i:04}/{}\x1b\\x", "p".repeat(100)));
    }
    t.advance(b"before\r\n", &mut h);
    t.advance(big.as_bytes(), &mut h);
    t.advance(b"\x1b]8;;\x1b\\\r\n", &mut h);
    feed_term(&mut t, &mut h, "after", 40_000);
    settle(&mut h);
    assert!(!h.cold.is_empty());
    h.cache.clear();
    let (first, _) = h.range();
    assert_eq!(text(&mut h, first), "before");
    assert_eq!(text(&mut h, first + 1).len(), 1000);
}

#[test]
fn a_small_cold_budget_keeps_rows_in_range_readable() {
    // Review: a budget under one segment deleted the segment being written.
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 512 * 1024, disk: true };
    let mut h = History::new(23, temp_dir("small"), budgets, Some(worker));
    feed(&mut h, 0..400_000);
    settle(&mut h);
    let (first, end) = h.range();
    assert!(first > 0);
    let lost = (first..end).filter(|&a| h.row(a).is_some_and(|(_, b)| b == LOST_ROW.as_bytes())).count();
    assert_eq!(lost, 0, "{lost} rows in range are unavailable");
}

/// A worker that stops after its first write until the returned guard is dropped.
pub(super) fn held_worker() -> (Worker, std::sync::MutexGuard<'static, ()>) {
    let gate: &'static Mutex<()> = Box::leak(Box::new(Mutex::new(())));
    let guard = gate.lock().unwrap();
    let worker = Worker::start(Box::new(move || drop(gate.lock())));
    (worker, guard)
}

/// Waits until the worker has done every job queued so far (the queue is FIFO).
fn drain(worker: &Worker) {
    let mark = temp_dir("mark");
    std::fs::write(&mark, b"").unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while worker.tx.try_send(Job::Remove(mark.clone())).is_err() {
        assert!(Instant::now() < end, "the worker is stuck");
        std::thread::sleep(Duration::from_millis(5));
    }
    while mark.exists() {
        assert!(Instant::now() < end, "the worker is stuck");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Another session's block goes to the worker first, so the worker has another
/// file open when it reaches the blocks of the session under test (as with many tabs).
fn other_session_first(worker: &Worker) -> History {
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut other = History::new(99, temp_dir("other"), budgets, Some(worker.clone()));
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    while other.moving.is_empty() {
        feed_term(&mut t, &mut other, "other", 500);
    }
    other
}

#[test]
fn clearing_while_the_worker_is_busy_leaves_no_files() {
    // FR-IN-9: blocks queued before Cmd+K must not bring the history back on disk.
    let dir = temp_dir("busy-clear");
    let (worker, guard) = held_worker();
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let _other = other_session_first(&worker);
    let mut h = History::new(21, dir.clone(), budgets, Some(worker.clone()));
    feed(&mut h, 0..400_000);
    assert!(h.moving.len() >= 32, "the worker queue is full ({} blocks)", h.moving.len());
    h.clear();
    drop(guard);
    drain(&worker);
    h.collect();
    assert!(!dir.exists(), "cleared history came back on disk");
    assert_eq!(h.cold_bytes(), 0);
}

#[test]
fn closing_while_the_worker_is_busy_leaves_no_files() {
    // FR-HIS-5: the files go with the session even when writes were still queued.
    let dir = temp_dir("busy-drop");
    let (worker, guard) = held_worker();
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let _other = other_session_first(&worker);
    let mut h = History::new(22, dir.clone(), budgets, Some(worker.clone()));
    feed(&mut h, 0..400_000);
    assert!(h.moving.len() >= 32, "the worker queue is full ({} blocks)", h.moving.len());
    drop(h);
    drop(guard);
    drain(&worker);
    assert!(!dir.exists(), "files of a closed session stayed");
    let s = worker.lock();
    assert!(s.done.iter().all(|w| w.owner != 22), "results of a closed session are kept");
    assert!(!s.live.contains_key(&22));
}

#[test]
fn clearing_empty_history_queues_no_work() {
    // Review: a flood of ED 3 must not fill the worker queue or delete on the I/O thread.
    let (worker, guard) = held_worker();
    let budgets = Budgets { warm: 64 * 1024, cold: 1 << 30, disk: true };
    let mut busy = History::new(23, temp_dir("busy-other"), budgets, Some(worker.clone()));
    feed(&mut busy, 0..400_000);
    assert!(busy.moving.len() >= 31, "the worker queue is full ({} blocks)", busy.moving.len());
    let mut h = History::new(24, temp_dir("empty-clear"), budgets, Some(worker.clone()));
    let started = Instant::now();
    for _ in 0..100_000 {
        h.clear();
    }
    assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    assert!(worker.lock().removals.is_empty(), "an empty history queued deletions");
    drop(guard);
}

#[test]
fn without_disk_spilling_drops_the_oldest_block() {
    // FR-HIS-4: the warm budget of all sessions holds for sessions without disk too.
    let budgets = Budgets { warm: 8 << 20, cold: 0, disk: false };
    let mut h = History::new(25, temp_dir("nodisk-spill"), budgets, None);
    feed(&mut h, 0..60_000);
    let before = h.warm_only_bytes();
    assert!(before > 0);
    assert!(h.spill_oldest(), "a block was dropped");
    assert!(h.warm_only_bytes() < before);
    let (first, end) = h.range();
    assert!(first > 0, "the oldest rows are gone");
    assert_eq!(text(&mut h, end - 1), format!("line {:06} tail", end - 1));
}

#[test]
fn ed3_clears_the_history_at_once_and_keeps_what_follows() {
    // Review round 2: ED 3 clears warm and cold rows when it is parsed, so rows
    // printed after it in the same read stay.
    let mut h = History::new(26, temp_dir("ed3"), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 5, ..Config::default() });
    let mut out = Vec::new();
    for i in 0..100 {
        out.extend_from_slice(format!("old {i:06}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\x1b[3J");
    for i in 0..50 {
        out.extend_from_slice(format!("new {i:06}\r\n").as_bytes());
    }
    t.advance(&out, &mut h);
    let (first, end) = h.range();
    // "old 000099" was on the screen when ED 3 came; the screen is not history.
    assert_eq!(text(&mut h, first), "old 000099");
    assert_eq!(text(&mut h, first + 1), "new 000000");
    assert!(text(&mut h, end - 1).starts_with("new"));
}

#[test]
fn written_blocks_give_their_buffers_back() {
    // NFR-MEM-4, invariant 1: a steady stream reuses the buffers of blocks that went
    // to disk instead of allocating new ones; the rows read back intact, the warm
    // tier counts whole pages and stays within a block of its budget (NFR-MEM-3).
    let dir = temp_dir("pool");
    let budgets = Budgets { warm: 4 * PAGE, ..Budgets::default() };
    let mut h = History::new(1, dir.clone(), budgets, Some(Worker::start(Box::new(|| {}))));
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    for i in 0..60_000 {
        t.advance(format!("\x1b[3{}mline {i:06}\x1b[0m tail\r\n", i % 8).as_bytes(), &mut h);
        if i % 500 == 0 {
            h.collect();
        }
    }
    settle(&mut h);
    assert!(h.cold.len() > 10, "blocks went to disk: {}", h.cold.len());
    assert!(h.pool.iter().any(|p| !p.is_empty()), "written blocks gave their buffers back");
    assert!(h.pool.iter().flatten().map(Vec::capacity).sum::<usize>() <= POOL_BYTES);
    assert_eq!(h.warm_only_bytes() % PAGE, 0, "the warm tier counts whole pages");
    assert!(h.warm_only_bytes() <= budgets.warm + POOL_CLASSES * PAGE, "{}", h.warm_only_bytes());
    let (first, end) = h.range();
    assert_eq!(first, 0);
    for abs in (first..end).step_by(37) {
        assert_eq!(text(&mut h, abs), format!("line {abs:06} tail"));
    }
    // A quiet stream gives the spare buffers back; the history stays readable.
    assert!(h.spare_bytes() > 0);
    h.trim();
    assert_eq!(h.spare_bytes(), 0);
    assert_eq!(text(&mut h, end - 1), format!("line {:06} tail", end - 1));
    // A cleared history holds no memory at all, spare buffers included.
    feed(&mut h, 0..10);
    h.clear();
    assert_eq!(h.warm_bytes(), 0);
    assert_eq!(h.spare_bytes(), 0);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn spare_buffers_are_not_history() {
    // Review: with the pool inside warm_bytes, a block moved out by the total warm
    // budget (FR-HIS-3) only moved into the pool, so the budget dropped three times
    // the history it meant to; and a quiet session filled its pool again.
    let budgets = Budgets { warm: 64 * PAGE, disk: false, ..Budgets::default() };
    let mut h = History::new(1, temp_dir("spare"), budgets, None);
    feed(&mut h, 0..40_000);
    let before = h.warm_bytes();
    let block = h.warm.front().unwrap().size();
    assert!(h.spill_oldest());
    assert_eq!(h.warm_bytes(), before - block, "the dropped block leaves the budget");
    h.trim();
    assert!(h.spill_oldest());
    assert_eq!(h.spare_bytes(), 0, "a quiet session keeps no spare buffers");
}

#[test]
fn clearing_an_empty_history_frees_spare_buffers() {
    // Review: clear() returned early when nothing was stored and kept the pool.
    let budgets = Budgets { warm: 64 * PAGE, disk: false, ..Budgets::default() };
    let mut h = History::new(1, temp_dir("clear-spare"), budgets, None);
    feed(&mut h, 0..20_000);
    h.seal();
    while h.spill_oldest() {}
    assert!(h.warm.is_empty() && h.building_offsets.is_empty());
    assert!(h.spare_bytes() > 0);
    h.clear();
    assert_eq!(h.spare_bytes(), 0);
}

#[test]
fn a_new_fermad_takes_the_history_over() {
    // FR-SES-10: cold blocks on disk, warm ones, blocks still on their way to disk and
    // the block being built all read back after the hand-over, and numbering goes on.
    let dir = temp_dir("handover");
    let budgets = Budgets { warm: 4 * PAGE, ..Budgets::default() };
    let mut h = History::new(7, dir.clone(), budgets, Some(Worker::start(Box::new(|| {}))));
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    let line = |i: u64| format!("\x1b[3{}mline {i:06}\x1b[0m tail\r\n", i % 8);
    for i in 0..40_000 {
        t.advance(line(i).as_bytes(), &mut h);
        if i % 500 == 0 {
            h.collect();
        }
    }
    settle(&mut h);
    // Some blocks stuck on their way to disk: the history thread is held.
    let (held, guard) = held_worker();
    h.worker = Some(held.clone());
    for i in 40_000..45_000 {
        t.advance(line(i).as_bytes(), &mut h);
    }
    assert!(!h.moving.is_empty() && !h.cold.is_empty() && !h.warm.is_empty() && !h.building_offsets.is_empty());
    let (first, end) = h.range();
    let state = h.hand_over();
    // As after exec: the old history is never dropped and its thread never finishes.
    std::mem::forget(h);
    std::mem::forget(guard);
    std::mem::forget(held);

    let mut n = History::take_over(7, dir.clone(), budgets, Some(Worker::start(Box::new(|| {}))), &state).unwrap();
    assert_eq!(n.range(), (first, end));
    for abs in (first..end).step_by(97).chain([end - 1]) {
        assert_eq!(text(&mut n, abs), format!("line {abs:06} tail"), "row {abs}");
    }
    // It goes on: new rows continue the numbering and reach the disk too.
    for i in 45_000..60_000 {
        t.advance(line(i).as_bytes(), &mut n);
        if i % 500 == 0 {
            n.collect();
        }
    }
    settle(&mut n);
    let (first2, end2) = n.range();
    assert_eq!(first2, first);
    assert!(end2 > end);
    for abs in [first, end - 1, end, end2 - 1] {
        assert_eq!(text(&mut n, abs), format!("line {abs:06} tail"), "row {abs}");
    }
    assert!(History::take_over(7, dir.clone(), budgets, None, b"FRMY\x09").is_none());
    drop(n);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_worker_is_idle_only_when_its_files_are_written() {
    // FR-SES-10 (review): a hand-over waits for this before exec, so when it says idle,
    // every block handed to it is on disk and every deletion done.
    let wait_idle = |w: &Worker| {
        let end = Instant::now() + Duration::from_secs(5);
        while !w.idle() {
            assert!(Instant::now() < end, "the worker stays busy");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let dir = temp_dir("idle");
    let worker = Worker::start(Box::new(|| {}));
    assert!(worker.idle());
    let budgets = Budgets { warm: 64 * 1024, cold: 1024 * 1024 * 1024, disk: true };
    let mut h = History::new(11, dir.clone(), budgets, Some(worker.clone()));
    feed(&mut h, 0..60_000);
    wait_idle(&worker);
    h.collect();
    assert!(h.moving.is_empty(), "{} blocks still being written", h.moving.len());
    drop(h);
    wait_idle(&worker);
    assert!(!dir.exists(), "the deletion is still to come");
}

/// Lines with a prompt mark (OSC 133;A) every `every` lines, as a shell with integration
/// prints them.
fn feed_prompts(t: &mut Terminal, h: &mut History, from: usize, to: usize, every: usize) {
    for i in from..to {
        let mark = if i % every == 0 { "\x1b]133;A\x07" } else { "" };
        t.advance(format!("{mark}line {i:06}\r\n").as_bytes(), h);
    }
}

#[test]
fn prompt_rows_are_found_in_every_tier_and_forgotten_with_their_rows() {
    // FR-HIS-8: Cmd+↑ reaches a prompt on disk without reading it; prompts of rows the
    // budget dropped are gone too.
    let budgets = Budgets { warm: 64 * 1024, cold: 0, disk: false };
    let mut h = History::new(11, temp_dir("prompts"), budgets, None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    feed_prompts(&mut t, &mut h, 0, 50, 10);
    assert_eq!(h.prompt_before(25), Some(20));
    assert_eq!(h.prompt_before(20), Some(10), "strictly before");
    assert_eq!(h.prompt_after(20), Some(30));
    assert_eq!(h.prompt_before(0), None);
    assert_eq!(h.prompt_after(40), None, "row 40 is not in the history yet");
    feed_prompts(&mut t, &mut h, 50, 200_000, 1000);
    let (first, _) = h.range();
    assert!(first > 1000, "the oldest rows went: {first}");
    let oldest = h.prompt_after(0).unwrap();
    assert!(oldest >= first && oldest.is_multiple_of(1000), "only prompts still here: {oldest}, first {first}");
    assert!(h.prompts.len() < 200, "the index forgot the dropped ones: {}", h.prompts.len());
    h.clear();
    assert_eq!(h.prompt_before(u64::MAX), None, "a cleared history has no prompts");
}

#[test]
fn prompt_rows_go_to_a_new_fermad_and_an_older_state_reads_without_them() {
    // FR-HIS-8, FR-SES-10.
    let dir = temp_dir("prompts-handover");
    let mut h = History::new(12, dir.clone(), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    feed_prompts(&mut t, &mut h, 0, 100, 7);
    let state = h.hand_over();
    let n = History::take_over(12, dir.clone(), Budgets::default(), None, &state).unwrap();
    assert_eq!(n.prompt_before(50), Some(49));
    assert_eq!(n.prompt_after(0), Some(7));
    // Format 1 is format 2 without the prompts at the end.
    let count = h.prompts.len();
    let mut old = state[..state.len() - 4 - 8 * count].to_vec();
    old[4] = 1;
    let o = History::take_over(12, dir, Budgets::default(), None, &old).unwrap();
    assert_eq!(o.range(), n.range(), "the history reads the same");
    assert_eq!(o.prompt_before(50), None, "without its prompts");
}

#[test]
fn the_index_of_prompts_stays_within_the_budget() {
    // Review: rows with a mark and nothing else compress to almost nothing, so the warm
    // budget held millions of them and the index grew to 268 MB.
    let budgets = Budgets { warm: 8 << 20, cold: 0, disk: false };
    let mut h = History::new(13, temp_dir("prompt-budget"), budgets, None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    let chunk = "\x1b]133;A\x07\n".repeat(10_000);
    for _ in 0..200 {
        t.advance(chunk.as_bytes(), &mut h);
    }
    assert!(h.prompts.len() <= (8 << 20) / 64 / 8, "{} prompts", h.prompts.len());
    assert!(
        h.warm_bytes() - h.warm_only_bytes() < 1 << 20,
        "{} bytes over the blocks",
        h.warm_bytes() - h.warm_only_bytes()
    );
    let (_, end) = h.range();
    assert_eq!(h.prompt_before(end), Some(end - 1), "the newest prompts are the ones kept");
}

#[test]
fn a_new_fermad_does_not_keep_more_prompts_than_its_budget() {
    // Review: take_over cut the index to the limit but kept its memory: 8.4 MB for a
    // 256 KB limit.
    let dir = temp_dir("prompt-shrink");
    let big = Budgets { warm: 1 << 30, cold: 0, disk: false };
    let mut h = History::new(14, dir.clone(), big, None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    let chunk = "\x1b]133;A\x07\n".repeat(10_000);
    for _ in 0..100 {
        t.advance(chunk.as_bytes(), &mut h);
    }
    assert!(h.prompts.len() > 900_000);
    let state = h.hand_over();
    let small = Budgets { warm: 16 << 20, cold: 0, disk: false };
    let n = History::take_over(14, dir, small, None, &state).unwrap();
    assert_eq!(n.prompts.len(), (16 << 20) / 64 / 8);
    assert!(
        n.warm_bytes() - n.warm_only_bytes() <= 2 * (16 << 20) / 64,
        "{} bytes",
        n.warm_bytes() - n.warm_only_bytes()
    );
}

// ---- search (FR-HIS-6) ----

fn search_all(h: &History, q: &str) -> (Vec<Vec<search::Hit>>, search::Scanned) {
    let needle = ferma_core::find::Needle::new(q).unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut batches = Vec::new();
    let done = h.search_source().scan(&needle, usize::MAX, &stop, &mut |hits, more| {
        assert_eq!(more, 0);
        if !hits.is_empty() {
            batches.push(hits.to_vec())
        }
    });
    (batches, done)
}

#[test]
fn search_finds_rows_in_every_tier_newest_first() {
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1024 * 1024 * 1024, disk: true };
    let mut h = History::new(9, temp_dir("search"), budgets, Some(worker));
    feed(&mut h, 0..60_000);
    settle(&mut h);
    assert!(!h.cold.is_empty() && !h.warm.is_empty() && !h.building_offsets.is_empty());
    for (q, row) in [("line 000005", 5u64), ("LINE 059000", 59_000), ("000777 TAIL", 777)] {
        let (batches, done) = search_all(&h, &q.to_lowercase());
        let hits: Vec<_> = batches.concat();
        assert_eq!(
            hits,
            [search::Hit { row, col: if q.starts_with("000") { 5 } else { 0 }, len: q.chars().count() as u32 }],
            "{q}"
        );
        assert_eq!(done, search::Scanned::default());
    }
    // Every row once, block by block from the newest; in order within a block.
    let (batches, _) = search_all(&h, "tail");
    let firsts: Vec<u64> = batches.iter().map(|b| b[0].row).collect();
    assert!(firsts.windows(2).all(|w| w[0] > w[1]), "newest blocks first");
    assert!(batches.iter().all(|b| b.windows(2).all(|w| w[0].row < w[1].row)));
    let (first, end) = h.range();
    assert_eq!(batches.iter().map(Vec::len).sum::<usize>() as u64, end - first);
}

#[test]
fn search_finds_a_word_broken_by_the_edge_of_the_window_and_of_a_block() {
    // Lines of 47 characters in 40 columns: "A" ends the first row, "B" begins the next.
    let mut h = History::new(1, temp_dir("search-wrap"), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    let n = 20_000;
    for i in 0..n {
        let line = format!("{:39}AB{i:06}\r\n", "");
        t.advance(line.as_bytes(), &mut h);
        // Now and then a one-row line, so block edges fall between rows of a line too.
        if i % 777 == 0 {
            t.advance(b"short\r\n", &mut h);
        }
    }
    let firsts: Vec<u64> = h.warm.iter().map(|b| b.first).collect();
    let split = firsts.iter().filter(|&&f| f > 0 && h.row(f - 1).is_some_and(|r| r.0 & row::WRAPPED != 0)).count();
    assert!(split > 0, "a line over the edge of a block");
    let (batches, _) = search_all(&h, "ab");
    let hits: Vec<_> = batches.concat();
    assert_eq!(hits.len(), (n - 1) as usize, "every line but the one still on the screen, over every edge");
    assert!(hits.iter().all(|x| x.col == 39 && x.len == 2));
    let (batches, _) = search_all(&h, "b001234");
    let hits: Vec<_> = batches.concat();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].col, hits[0].len), (0, 7));
    assert_eq!(text(&mut h, hits[0].row).trim(), "B001234");
}

#[test]
fn the_history_goes_into_a_file_as_text_oldest_first() {
    // FR-HIS-7: every tier, in order; escapes out; a line wrapped at the edge (and of a block)
    // joined back; trailing spaces and the empty lines at the end out.
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 64 * 1024, cold: 1024 * 1024 * 1024, disk: true };
    let mut h = History::new(9, temp_dir("write-text"), budgets, Some(worker));
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    for i in 0..60_000 {
        t.advance(format!("\x1b[3{}mline {i:06}\x1b[0m tail\r\n", i % 8).as_bytes(), &mut h);
    }
    t.advance(format!("{}AB end   \r\n\r\n\r\n", "x".repeat(39)).as_bytes(), &mut h);
    // Two more lines: "last" goes off the terminal's two rows into the history.
    t.advance(b"last\r\n\r\n\r\n", &mut h);
    settle(&mut h);
    assert!(!h.cold.is_empty() && !h.warm.is_empty());
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut out = Vec::new();
    let done = h.search_source().write_text(&mut out, &stop).unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[..60_000].iter().enumerate().all(|(i, l)| *l == format!("line {i:06} tail")));
    assert_eq!(lines[60_000], format!("{}AB end", "x".repeat(39)), "joined back, no trailing spaces");
    assert_eq!(lines[60_001..], ["", "", "last"], "empty lines kept between text, none at the end");
    assert_eq!(done, search::Written { lines: lines.len() as u64, lost: 0, stopped: false });
    assert!(!text.contains('\x1b'));
    // Stopped: nothing more.
    let stop = std::sync::atomic::AtomicBool::new(true);
    let mut out = Vec::new();
    assert!(h.search_source().write_text(&mut out, &stop).unwrap().stopped);
    assert!(out.is_empty());
}

#[test]
fn search_stops_when_told() {
    let mut h = History::new(1, temp_dir("search-stop"), Budgets::default(), None);
    feed(&mut h, 0..5000);
    let needle = ferma_core::find::Needle::new("tail").unwrap();
    let stop = std::sync::atomic::AtomicBool::new(true);
    let mut seen = 0;
    let done = h.search_source().scan(&needle, usize::MAX, &stop, &mut |hits, _| seen += hits.len());
    assert!(done.stopped);
    assert_eq!(seen, 0);
}

#[test]
fn search_finds_what_matching_every_line_finds() {
    // The byte scans pick lines and, for a query they find whole, the matches themselves:
    // the same as matching every line's characters, for queries of every kind.
    let mut h = History::new(1, temp_dir("search-ref"), Budgets::default(), None);
    let mut t = Terminal::new(30, 2, Config { max_history: 1, ..Config::default() });
    let words = [
        "Ошибка",
        "ошибка",
        "ERROR",
        "error",
        "Café",
        "café",
        "世界",
        "naïve",
        "e\x1b[31mrr\x1b[0mor",
        "Ёлка",
        "👨\u{200D}👩\u{200D}👧 er",
    ];
    for i in 0..4000usize {
        let w = words[i % words.len()];
        let pad = " ".repeat(i % 23);
        let line = format!("{pad}{w} x{i} {}\r\n", words[(i * 7) % words.len()]);
        t.advance(line.as_bytes(), &mut h);
    }
    let (first, end) = h.range();
    // The reference: every line of the history, rows joined where they wrap.
    let mut lines: Vec<Vec<(u64, Vec<u8>)>> = Vec::new();
    let mut cur: Vec<(u64, Vec<u8>)> = Vec::new();
    for abs in first..end {
        let (flags, bytes) = h.row(abs).unwrap();
        cur.push((abs, bytes));
        if flags & row::WRAPPED == 0 {
            lines.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    for q in
        ["ошибка", "Ошибка", "error", "ERROR", "café", "caf", "é", "世界", "界 x", "naïve", "ёлка", "x12", "a", "👩"]
    {
        let needle = ferma_core::find::Needle::new(q).unwrap();
        let mut want = Vec::new();
        for line in &lines {
            let mut chars = Vec::new();
            let mut starts = Vec::new();
            let mut cells = 0u32;
            for (abs, bytes) in line {
                starts.push((cells, *abs));
                let from = chars.len();
                ferma_core::find::row_chars(bytes, &mut chars);
                cells += chars[from..].iter().map(|c: &(char, u8)| c.1 as u32).sum::<u32>();
            }
            needle.find(&chars, &mut Vec::new(), |at, len| {
                let k = starts.partition_point(|s| s.0 <= at) - 1;
                want.push(search::Hit { row: starts[k].1, col: at - starts[k].0, len });
            });
        }
        let (batches, _) = search_all(&h, q);
        let mut got: Vec<_> = batches.concat();
        got.sort_by_key(|x| (x.row, x.col));
        assert_eq!(got.len(), want.len(), "{q}");
        assert_eq!(got, want, "{q}");
        assert!(!want.is_empty(), "{q} is in the history");
    }
}

#[test]
fn search_keeps_the_places_of_the_newest_matches_and_counts_the_rest() {
    let mut h = History::new(1, temp_dir("search-keep"), Budgets::default(), None);
    feed(&mut h, 0..5000);
    for q in ["tail", "line 0"] {
        let needle = ferma_core::find::Needle::new(q).unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (mut kept, mut counted) = (Vec::new(), 0u64);
        h.search_source().scan(&needle, 100, &stop, &mut |hits, more| {
            kept.extend_from_slice(hits);
            counted += more;
        });
        let (first, end) = h.range();
        assert_eq!(kept.len(), 100, "{q}");
        assert_eq!(kept.len() as u64 + counted, end - first, "{q}");
        // The newest: the rows just below the end.
        assert!(kept.iter().all(|x| x.row + 200 >= end), "{q}");
    }
}

#[test]
fn search_keeps_a_line_without_end_within_bounds_and_finds_all_of_it() {
    // A line of 800,000 characters (output without a newline) spans many blocks; held over
    // whole it would take as much memory as the history. Matched in parts as it grows: every
    // match once, also those over the places where it is cut.
    let mut h = History::new(1, temp_dir("search-long"), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    let n = 800_000usize;
    let line: String = "abcdefghij".repeat(n / 10);
    t.advance(line.as_bytes(), &mut h);
    t.advance(b"\r\nend\r\n", &mut h);
    assert!(h.warm.len() > 4, "the line spans many blocks");
    // "jab" stands over every edge of a row (40 cells: four times the pattern).
    let (batches, _) = search_all(&h, "jab");
    let hits: Vec<_> = batches.concat();
    let mut seen: Vec<_> = hits.iter().map(|x| (x.row, x.col)).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), hits.len(), "no match told twice");
    // Every row of the history is the line's; its end is still on the screen, out of this search.
    let (first, end) = h.range();
    let cells = (end - first) as usize * 40;
    let want = (9..n.min(cells) - 2).step_by(10).count();
    assert_eq!(hits.len(), want);
    assert!(hits.iter().all(|x| x.col % 10 == 9 && x.len == 3));
    assert!(hits.iter().filter(|x| x.col == 39).count() >= want / 4 - 1, "over the edges of rows too");
}

#[test]
fn search_finds_a_match_at_the_start_of_a_line_after_one_ending_like_the_query() {
    // Review: the byte scan ran over the text of a whole block, and a match over the end of
    // one line into the next took the place of the true one: "a -" then "-- b" found no "--".
    let mut h = History::new(1, temp_dir("search-straddle"), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 1, ..Config::default() });
    t.advance(b"a -\r\n-- b\r\nxe\r\nee\r\nend\r\n\r\n", &mut h);
    for (q, row, col) in [("--", 1u64, 0u32), ("ee", 3, 0)] {
        let (batches, _) = search_all(&h, q);
        let hits: Vec<_> = batches.concat();
        assert_eq!(hits.iter().map(|x| (x.row, x.col)).collect::<Vec<_>>(), [(row, col)], "{q}");
    }
}

#[test]
fn search_keeps_the_newest_places_of_a_long_line_in_a_narrow_window() {
    // Review: in 20 columns a line longer than 1024 rows was matched in parts, its start last,
    // after the newer lines of its block, and the places kept were not the newest. Lengths
    // and newer lines vary: where the edges of blocks fall decides which block holds what.
    for (tens, newer) in [(30_000, 5), (31_234, 2), (33_333, 40), (29_111, 1), (34_567, 12)] {
        let mut h = History::new(1, temp_dir("search-keep-long"), Budgets::default(), None);
        let mut t = Terminal::new(20, 2, Config { max_history: 1, ..Config::default() });
        t.advance("abcdefghij".repeat(tens).as_bytes(), &mut h);
        for _ in 0..newer {
            t.advance(b"\r\njab x", &mut h);
        }
        t.advance(b"\r\nend\r\n", &mut h);
        let needle = ferma_core::find::Needle::new("jab").unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let mut all = Vec::new();
        h.search_source().scan(&needle, usize::MAX, &stop, &mut |hits, _| all.extend_from_slice(hits));
        let mut kept = Vec::new();
        h.search_source().scan(&needle, 400, &stop, &mut |hits, _| kept.extend_from_slice(hits));
        all.sort_by_key(|x| std::cmp::Reverse((x.row, x.col)));
        kept.sort_by_key(|x| std::cmp::Reverse((x.row, x.col)));
        assert_eq!(kept, all[..400], "the 400 newest ({tens}, {newer})");
    }
}

#[test]
fn search_hands_every_block_out_even_without_matches() {
    // Review: fermad sends a batch from the scan's call, and blocks without matches made
    // none: matches found early waited for the end of the scan.
    let mut h = History::new(1, temp_dir("search-calls"), Budgets::default(), None);
    feed(&mut h, 0..20_000);
    let blocks = h.warm.len() + 1;
    let needle = ferma_core::find::Needle::new("000003 tail").unwrap();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut calls = 0;
    h.search_source().scan(&needle, usize::MAX, &stop, &mut |_, _| calls += 1);
    assert!(calls >= blocks, "{calls} calls for {blocks} blocks");
}
