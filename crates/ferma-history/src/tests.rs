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
    let worker = Worker { tx, done: Arc::new(Mutex::new(Vec::new())) };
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
    // be renumbered inside their block.
    let mut h = History::new(20, temp_dir("gap"), Budgets::default(), None);
    let mut t = Terminal::new(40, 2, Config { max_history: 5, ..Config::default() });
    feed_term(&mut t, &mut h, "old", 100);
    t.advance(b"\x1b[3J", &mut h);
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
