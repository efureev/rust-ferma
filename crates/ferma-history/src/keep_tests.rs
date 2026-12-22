//! FR-HIS-9: the history of a pinned tab, kept on disk between runs.

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use ferma_core::{Config, Terminal};

use super::*;
use crate::test_dirs::temp_dir;

/// A session: a terminal with ten rows of hot history over a history.
struct Tab {
    t: Terminal,
    h: History,
    w: Worker,
    owner: u64,
}

/// Folders whose blocks fail to be written after their headers, as on a full disk.
static FULL: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// No room for a state in this folder while its first segment is there.
static NO_ROOM: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn fail_state_here(dir: &Path) -> std::io::Result<()> {
    if NO_ROOM.lock().unwrap().iter().any(|d| d == dir) && dir.join("seg000000.fz").exists() {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    Ok(())
}

/// Folders a full disk does not let another folder be renamed to.
static NO_MOVE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn fail_move_here(to: &Path) -> std::io::Result<()> {
    if NO_MOVE.lock().unwrap().iter().any(|d| d == to) { Err(std::io::ErrorKind::StorageFull.into()) } else { Ok(()) }
}

/// Folders where only the block with this row fails, once.
static ONE_FAILS: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

/// Folders whose files a full disk refuses to shorten.
static UNCUTTABLE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn uncuttable(path: &Path) -> bool {
    UNCUTTABLE.lock().unwrap().iter().any(|d| path.starts_with(d))
}

/// Folders on a disk that takes nothing until they go from here.
static STALLED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn fail_here(path: &Path, first: u64) -> std::io::Result<()> {
    while STALLED.lock().unwrap().iter().any(|d| path.starts_with(d)) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut one = ONE_FAILS.lock().unwrap();
    let hit = one.iter().position(|(d, row)| path.starts_with(d) && first >= *row);
    if hit.map(|i| one.swap_remove(i)).is_some() || FULL.lock().unwrap().iter().any(|d| path.starts_with(d)) {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    Ok(())
}

fn budgets() -> Budgets {
    Budgets { warm: 1 << 20, cold: 1 << 30, disk: true }
}

fn config() -> Config {
    Config { max_history: 10, ..Config::default() }
}

impl Tab {
    fn new(owner: u64, dir: &Path) -> Tab {
        let w = Worker::start(Box::new(|| {}));
        let h = History::new(owner, dir.to_path_buf(), budgets(), Some(w.clone()));
        Tab { t: Terminal::new(40, 4, config()), h, w, owner }
    }

    fn feed(&mut self, lines: std::ops::Range<usize>) {
        for i in lines {
            self.t.advance(format!("line {i:06}\r\n").as_bytes(), &mut self.h);
            self.t.drain_events().for_each(drop);
            if i % 2000 == 0 {
                self.h.collect();
            }
        }
    }

    fn idle(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while !self.w.idle() || self.h.pending_writes() > 0 {
            assert!(Instant::now() < end, "the history thread did not finish");
            std::thread::sleep(Duration::from_millis(2));
            self.h.collect();
        }
    }

    /// The state as fermad saves it: the screen and what the files do not hold.
    fn state(&mut self) -> (Vec<u8>, Vec<u8>) {
        (self.t.snapshot(), self.h.save_state())
    }

    /// What a new run makes of `state` and the files in `dir`.
    fn load(owner: u64, dir: &Path, state: &(Vec<u8>, Vec<u8>), budgets: Budgets) -> Tab {
        let w = Worker::start(Box::new(|| {}));
        let mut h = History::open(owner, dir.to_path_buf(), budgets, Some(w.clone()), &state.1).expect("a history");
        let t = Terminal::restore(config(), &state.0, &mut h).expect("a screen");
        Tab { t, h, w, owner }
    }

    fn open(owner: u64, dir: &Path, state: &(Vec<u8>, Vec<u8>)) -> Tab {
        Tab::load(owner, dir, state, budgets())
    }

    /// Every row the history and the hot rows hold, oldest first.
    fn rows(&mut self) -> Vec<String> {
        let (first, end) = self.h.range();
        let mut out: Vec<String> =
            (first..end).map(|a| self.h.row(a).map(|(_, b)| row::row_text(&b)).unwrap_or_default()).collect();
        for i in 0..self.t.history_len() {
            let mut s = String::new();
            ferma_core::cells_to_text(self.t.history_row(i), self.t.graphemes(), &mut s);
            out.push(s.trim_end().to_string());
        }
        out
    }
}

fn expect_lines(rows: &[String], lines: std::ops::Range<usize>) {
    let want: Vec<String> = lines.map(|i| format!("line {i:06}")).collect();
    let at = rows.iter().zip(&want).position(|(a, b)| a != b);
    assert_eq!(at, None, "the first difference: {:?}", at.map(|i| (&rows[i], &want[i])));
    assert!(rows.len() <= want.len(), "{} rows of {}", rows.len(), want.len());
}

fn files(dir: &Path, ext: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.retain(|n| n.ends_with(ext));
    v.sort();
    v
}

#[test]
fn a_kept_history_moves_its_files_and_goes_to_disk_at_once() {
    let (cache, pinned) = (temp_dir("cache"), temp_dir("pinned").join("p1"));
    let mut tab = Tab::new(1, &cache);
    tab.h.budgets.warm = 64 * 1024;
    tab.feed(0..40_000);
    tab.idle();
    assert!(!files(&cache, ".fz").is_empty(), "some of it went to disk the ordinary way");
    let before = tab.rows();
    tab.h.keep(pinned.clone());
    // Read back while the move may still be on its way.
    assert_eq!(tab.rows(), before);
    tab.idle();
    assert!(!cache.exists(), "the folder moved");
    assert_eq!(files(&pinned, ".fz").len(), files(&pinned, ".ix").len());
    assert_eq!(tab.h.warm_only_bytes(), 0, "no block waits in memory");
    tab.feed(40_000..80_000);
    tab.idle();
    assert_eq!(tab.h.warm_only_bytes(), 0);
    expect_lines(&tab.rows(), 0..80_000);
    // FR-HIS-9: closing the program leaves the files.
    drop(tab);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!files(&pinned, ".fz").is_empty(), "the files stay when the session goes");
    let mode = std::fs::metadata(&pinned).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "NFR-SEC-2");
    for f in files(&pinned, "") {
        assert_eq!(std::fs::metadata(pinned.join(&f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
    }
    std::fs::remove_dir_all(&pinned).unwrap();
}

#[test]
fn a_saved_history_comes_back_whole() {
    let dir = temp_dir("whole").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..30_000);
    let state = tab.state();
    tab.idle();
    let before = tab.rows();
    drop(tab);
    let mut back = Tab::load(2, &dir, &state, budgets());
    assert_eq!(back.rows(), before);
    expect_lines(&back.rows(), 0..30_000);
    // It goes on: the next rows follow, in a new life and the one after it.
    back.feed(30_000..60_000);
    let state = back.state();
    back.idle();
    drop(back);
    let mut again = Tab::load(3, &dir, &state, budgets());
    expect_lines(&again.rows(), 0..60_000);
    assert!(again.owner == 3 && again.rows().len() > 59_000);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn blocks_written_after_the_saved_state_are_cut_off() {
    // NFR-REL-8, kill -9 between a block and the next save: no row twice, none out of order.
    let dir = temp_dir("stale").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    let state = tab.state();
    let at_save = tab.rows();
    tab.feed(20_000..50_000);
    tab.idle();
    drop(tab);
    let mut back = Tab::load(2, &dir, &state, budgets());
    assert_eq!(back.rows(), at_save);
    // Other output in the new life, then one more run.
    for i in 20_000..45_000 {
        back.t.advance(format!("other {i:06}\r\n").as_bytes(), &mut back.h);
    }
    let state = back.state();
    back.idle();
    let before = back.rows();
    drop(back);
    let mut again = Tab::load(3, &dir, &state, budgets());
    assert_eq!(again.rows(), before);
    assert!(!again.rows().iter().any(|r| r.contains("unavailable")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn looking_at_a_saved_history_writes_nothing() {
    // FR-SES-12: opened, looked at, closed: the files are as before.
    let dir = temp_dir("look").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let state = tab.state();
    tab.idle();
    drop(tab);
    let stamp = |d: &Path| -> Vec<(String, u64, std::time::SystemTime)> {
        files(d, "")
            .into_iter()
            .map(|f| {
                let m = std::fs::metadata(d.join(&f)).unwrap();
                (f, m.len(), m.modified().unwrap())
            })
            .collect()
    };
    let before = stamp(&dir);
    let mut back = Tab::load(2, &dir, &state, budgets());
    assert!(back.rows().len() > 19_000);
    drop(back);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(stamp(&dir), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_lost_or_damaged_index_is_made_again_from_the_blocks() {
    for damage in ["gone", "cut", "noise"] {
        let dir = temp_dir(damage).join("p");
        let mut tab = Tab::new(1, &temp_dir("unused"));
        tab.h.keep(dir.clone());
        tab.feed(0..20_000);
        tab.idle();
        let state = tab.state();
        tab.idle();
        drop(tab);
        let ix = dir.join(&files(&dir, ".ix")[0]);
        match damage {
            "gone" => std::fs::remove_file(&ix).unwrap(),
            "cut" => std::fs::File::options().write(true).open(&ix).unwrap().set_len(45).unwrap(),
            _ => std::fs::write(&ix, vec![0xA5; 320]).unwrap(),
        }
        let mut back = Tab::load(2, &dir, &state, budgets());
        expect_lines(&back.rows(), 0..20_000);
        assert!(back.rows().len() > 19_000, "{damage}: {}", back.rows().len());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_damaged_state_is_no_history() {
    let dir = temp_dir("badstate");
    for bad in [&b""[..], b"FRMY", b"nonsense of some length that is no state at all"] {
        assert!(History::open(1, dir.clone(), budgets(), None, bad).is_none());
    }
}

#[test]
fn over_its_limit_a_kept_history_says_that_older_lines_are_gone() {
    let dir = temp_dir("limit").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.set_cold_budget(1 << 20);
    tab.h.keep(dir.clone());
    assert_eq!(tab.h.fullness(), 0.0);
    // Text that does not compress, so that the limit is near soon.
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut seen_near = false;
    for _ in 0..60_000 {
        let mut s = String::new();
        for _ in 0..4 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            s.push_str(&format!("{x:08x}").chars().take(9).collect::<String>());
        }
        tab.t.advance(format!("{s}\r\n").as_bytes(), &mut tab.h);
        if tab.h.pending_writes() > 0 {
            // Block by block: a few at once are a tenth of so small a limit.
            tab.idle();
        }
        seen_near |= tab.h.fullness() >= 0.9 && !tab.h.trimmed();
    }
    tab.idle();
    assert!(seen_near, "the limit is told of before it is reached");
    assert!(tab.h.trimmed() && tab.h.cold_bytes() <= 1 << 20, "{}", tab.h.cold_bytes());
    let (first, _) = tab.h.range();
    let (_, top) = tab.h.row(first).unwrap();
    assert!(row::row_text(&top).contains("older lines removed"), "{}", row::row_text(&top));
    assert!(!row::row_text(&tab.h.row(first + 1).unwrap().1).contains("removed"), "one line only");
    assert_eq!(files(&dir, ".fz").len(), files(&dir, ".ix").len(), "a segment goes with its index");
    // Across a run too, and gone with the history.
    let state = tab.state();
    tab.idle();
    drop(tab);
    let mut back = Tab::load(2, &dir, &state, Budgets { cold: 1 << 20, ..budgets() });
    back.h.set_trimmed(true);
    let (first, _) = back.h.range();
    assert!(row::row_text(&back.h.row(first).unwrap().1).contains("older lines removed"));
    back.h.clear();
    assert!(!back.h.trimmed());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_higher_limit_lifts_the_bound_on_blocks_too() {
    // FR-HIS-9: logs reach the number of blocks before the size; a setting that lifts only
    // the size would not help them.
    let mut h = History::new(1, temp_dir("bound"), budgets(), None);
    let one = h.max_blocks();
    h.set_cold_budget(4 << 30);
    assert_eq!(h.max_blocks(), one * 4);
    h.set_cold_budget(1 << 20);
    assert_eq!(h.max_blocks(), one, "never less than for one gigabyte");
}

#[test]
fn clearing_takes_the_files_and_the_saved_state_away() {
    // FR-IN-9, FR-HIS-9: Cmd+K and `clear`, on disk at once.
    let dir = temp_dir("clear").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    assert!(tab.w.save(tab.h.ticket(7), &dir, b"the state".to_vec()).is_ok());
    tab.h.saved();
    tab.idle();
    assert_eq!(std::fs::read(dir.join(SCREEN_FILE)).map(|b| !b.is_empty()).ok(), Some(true));
    tab.h.clear();
    tab.idle();
    // The folder itself stays: without one the tab counts as closed at the next start.
    assert!(dir.is_dir() && files(&dir, "").is_empty(), "nothing of it is left: {:?}", files(&dir, ""));
    // A state saved before the clear and written after it would bring the erased back.
    let stale = tab.h.ticket(8);
    tab.feed(20_000..21_000);
    assert!(tab.w.save(stale, &dir, b"old".to_vec()).is_ok());
    // As fermad does at once: the deletion comes after a state the thread is busy with.
    tab.h.saved();
    tab.h.clear();
    tab.idle();
    assert!(!dir.join(SCREEN_FILE).exists(), "{:?}", tab.w.results());
    // Closed: the folder too, also one cleared a moment ago.
    tab.feed(21_000..22_000);
    tab.h.clear();
    tab.h.forget();
    while !tab.w.idle() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!dir.exists());
    assert!(std::fs::read_dir(dir.parent().unwrap()).unwrap().next().is_none(), "nor under another name");
}

#[test]
fn a_state_is_saved_whole_or_not_at_all() {
    let dir = temp_dir("save").join("p");
    let w = Worker::start(Box::new(|| {}));
    let h = History::new(5, dir.clone(), budgets(), Some(w.clone()));
    let wait = |w: &Worker| {
        let end = Instant::now() + Duration::from_secs(5);
        while !w.idle() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        }
        w.results()
    };
    let body = b"state ".repeat(1000);
    assert!(w.save(h.ticket(1), &dir, body.clone()).is_ok());
    let r = wait(&w);
    assert_eq!((r[0].owner, r[0].serial, r[0].outcome.clone()), (5, 1, Outcome::Done), "{r:?}");
    let on_disk = std::fs::read(dir.join(SCREEN_FILE)).unwrap();
    assert!(on_disk.len() < body.len() / 2, "compressed: {}", on_disk.len());
    assert_eq!(read_state(&dir).unwrap(), body);
    assert_eq!(files(&dir, "").len(), 1, "no temporary file is left");
    // The folder cannot be written: the old state stays, and the failure is told.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert!(w.save(h.ticket(2), &dir, b"new".to_vec()).is_ok());
    let r = wait(&w);
    assert!(matches!(&r[0].outcome, Outcome::Failed { full: false, error } if !error.is_empty()), "{r:?}");
    assert_eq!(read_state(&dir).unwrap(), body);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Damaged: no state, not garbage.
    let mut bad = on_disk.clone();
    let mid = bad.len() / 2;
    bad[mid] ^= 0x40;
    std::fs::write(dir.join(SCREEN_FILE), &bad).unwrap();
    assert!(read_state(&dir).is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unpinned_the_files_go_back_and_with_the_session() {
    let (cache, pinned) = (temp_dir("back"), temp_dir("pinned2").join("p1"));
    let mut tab = Tab::new(1, &cache);
    tab.h.keep(pinned.clone());
    tab.feed(0..20_000);
    assert!(tab.w.save(tab.h.ticket(1), &pinned, b"state".to_vec()).is_ok());
    tab.h.saved();
    tab.idle();
    let before = tab.rows();
    tab.h.unkeep(cache.clone());
    assert_eq!(tab.rows(), before);
    tab.idle();
    assert!(!pinned.exists());
    assert_eq!(files(&cache, ".ix").len() + files(&cache, SCREEN_FILE).len(), 0, "only the blocks");
    assert_eq!(tab.rows(), before);
    let w = tab.w.clone();
    drop(tab);
    let end = Instant::now() + Duration::from_secs(5);
    while (!w.idle() || cache.exists()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!cache.exists(), "FR-HIS-5");
}

/// A folder nothing can be written into, with a place in it that therefore cannot be made.
fn locked_place(name: &str) -> (PathBuf, PathBuf) {
    let parent = temp_dir(name);
    std::fs::create_dir_all(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o500)).unwrap();
    (parent.clone(), parent.join("p"))
}

#[test]
fn what_is_erased_goes_from_the_old_folder_too_when_the_move_failed() {
    // FR-IN-9, FR-HIS-9: Cmd+K after a pin whose folder could not be moved.
    let cache = temp_dir("cache3");
    let (parent, pinned) = locked_place("locked");
    let mut tab = Tab::new(1, &cache);
    tab.h.budgets.warm = 64 * 1024;
    tab.feed(0..40_000);
    tab.idle();
    tab.h.keep(pinned);
    tab.idle();
    assert!(!files(&cache, ".fz").is_empty(), "the move failed: the files are where they were");
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskFailed { .. })), "and it is told");
    expect_lines(&tab.rows()[..100], 0..100);
    tab.h.clear();
    tab.idle();
    assert_eq!(files(&cache, ""), Vec::<String>::new(), "nothing erased is left");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _ = std::fs::remove_dir_all(parent);
}

#[test]
fn an_unpinned_history_that_could_not_move_back_goes_with_its_session() {
    let pinned = temp_dir("stuck").join("p");
    let (parent, cache) = locked_place("locked2");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(pinned.clone());
    tab.feed(0..20_000);
    tab.idle();
    tab.h.unkeep(cache);
    tab.idle();
    assert!(!files(&pinned, ".fz").is_empty(), "the move failed");
    let w = tab.w.clone();
    drop(tab);
    let end = Instant::now() + Duration::from_secs(5);
    while (!w.idle() || pinned.exists()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!pinned.exists(), "FR-HIS-5: {:?}", files(&pinned, ""));
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _ = std::fs::remove_dir_all(parent);
}

#[test]
fn a_forgotten_history_is_not_brought_back_by_what_was_queued() {
    // FR-TAB-15: a pinned tab closed while its blocks and its state are on their way to disk.
    for round in 0..20 {
        let dir = temp_dir("forget").join("p");
        let mut tab = Tab::new(round + 1, &temp_dir("unused"));
        tab.h.keep(dir.clone());
        for i in 0..40_000 {
            tab.t.advance(format!("line {i:06}\r\n").as_bytes(), &mut tab.h);
        }
        assert!(tab.h.pending_writes() > 0, "the queue is not empty");
        let _ = tab.w.save(tab.h.ticket(1), &dir, vec![7; 1 << 20]);
        let Tab { h, w, .. } = tab;
        h.forget();
        let end = Instant::now() + Duration::from_secs(10);
        while !w.idle() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!dir.exists(), "round {round}: {:?}", files(&dir, ""));
    }
}

#[test]
fn without_a_state_the_rows_on_disk_come_back() {
    // NFR-REL-6: the saved screen is damaged.
    let dir = temp_dir("recover").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let on_disk = tab.h.cold.back().map(|c| c.first + c.rows as u64).unwrap();
    drop(tab);
    let mut h = History::recover(2, dir.clone(), budgets(), None);
    assert_eq!(h.range(), (0, on_disk));
    assert_eq!(h.row(5).map(|r| row::row_text(&r.1)).unwrap(), "line 000005");
    let before = bytes_of(&dir);
    let freed = drop_oldest_segment(&dir).unwrap();
    assert!(freed > 0 && bytes_of(&dir) < before && files(&dir, ".ix").is_empty());
    assert!(drop_oldest_segment(&dir).is_none());
    assert_eq!(History::recover(3, dir.clone(), budgets(), None).range(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

fn bytes_of(dir: &Path) -> u64 {
    files(dir, "").iter().map(|f| std::fs::metadata(dir.join(f)).unwrap().len()).sum()
}

#[test]
fn a_hand_over_gives_the_history_thread_nothing_more_to_write() {
    // Review: the blocks that waited in memory were queued while the state was made, and the
    // next fermad wrote them once more: rows twice in the segment.
    let dir = temp_dir("handover").join("p");
    let (w, guard) = super::tests::held_worker();
    let mut h = History::new(1, temp_dir("unused"), budgets(), Some(w.clone()));
    h.keep(dir.clone());
    let mut tab = Tab { t: Terminal::new(40, 4, config()), h, w, owner: 1 };
    // The thread is busy with something else: the queue fills and the rest waits in memory.
    for i in 0..300_000 {
        tab.t.advance(format!("line {i:06}\r\n").as_bytes(), &mut tab.h);
    }
    drop(guard);
    while !tab.w.idle() {
        std::thread::sleep(Duration::from_millis(1));
    }
    tab.h.take_results();
    let waiting = tab.h.warm_only_bytes();
    assert!(waiting > 0, "blocks wait for room");
    let state = (tab.t.snapshot(), tab.h.hand_over());
    assert!(tab.w.idle() && tab.h.pending_writes() == 0 && tab.h.warm_only_bytes() == waiting);
    // The same files, the next fermad.
    let w = Worker::start(Box::new(|| {}));
    let mut h = History::take_over(2, dir.clone(), budgets(), Some(w.clone()), &state.1).unwrap();
    h.still_kept();
    let t = Terminal::restore(config(), &state.0, &mut h).unwrap();
    let mut next = Tab { t, h, w, owner: 2 };
    next.feed(300_000..330_000);
    let saved = next.state();
    next.idle();
    let mut back = Tab::open(3, &dir, &saved);
    expect_lines(&back.rows(), 0..330_000);
    assert!(back.rows().len() > 329_000);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_block_written_twice_costs_nothing_after_it() {
    // An exec can cut the history thread off after a write nobody heard of: the next fermad
    // writes that block again.
    for index in [true, false] {
        let dir = temp_dir("twice").join("p");
        let mut tab = Tab::new(1, &temp_dir("unused"));
        tab.h.keep(dir.clone());
        tab.feed(0..20_000);
        tab.idle();
        let last = *tab.h.cold.back().unwrap();
        let (fz, ix) = (dir.join(&files(&dir, ".fz")[0]), dir.join(&files(&dir, ".ix")[0]));
        let mut bytes = std::fs::read(&fz).unwrap();
        let at = bytes.len() as u64;
        let copy = bytes[last.offset as usize..].to_vec();
        bytes.extend_from_slice(&copy);
        std::fs::write(&fz, bytes).unwrap();
        let mut list = std::fs::read(&ix).unwrap();
        list.extend_from_slice(&crate::keep::entry(&Cold { offset: at, ..last }));
        std::fs::write(&ix, list).unwrap();
        drop(tab);
        // The tab goes on after it, in the same segment.
        let w = Worker::start(Box::new(|| {}));
        let mut h = History::recover(2, dir.clone(), budgets(), Some(w.clone()));
        let mut t = Terminal::new(40, 4, config());
        let from = h.range().1;
        t.start_rows_at(from);
        let mut tab =
            Tab { t, h: std::mem::replace(&mut h, History::new(9, temp_dir("x"), budgets(), None)), w, owner: 2 };
        tab.feed(from as usize..from as usize + 20_000);
        let saved = tab.state();
        tab.idle();
        drop(tab);
        if !index {
            std::fs::remove_file(&ix).unwrap();
        }
        let mut back = Tab::open(3, &dir, &saved);
        let rows = back.rows();
        assert!(rows.len() > from as usize + 19_000, "index {index}: {}", rows.len());
        expect_lines(&rows, 0..from as usize + 20_000);
        let once = |h: &History| h.cold.iter().zip(h.cold.iter().skip(1)).all(|(a, b)| a.first < b.first);
        assert!(once(&back.h), "index {index}: a block counts twice");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_save_has_room_in_the_queue_during_a_flood() {
    // Review, NFR-PERF-15: blocks filled the queue, and the state was made again and again.
    // Round 5, NFR-PERF-16: those of an ordinary tab beside it as well, and Cmd+Q never ended.
    for pinned in [true, false] {
        let dir = temp_dir("room").join("p");
        let (w, guard) = super::tests::held_worker();
        let mut h = History::new(1, temp_dir("ordinary"), budgets(), Some(w.clone()));
        if pinned {
            h.keep(dir.clone());
        }
        let mut tab = Tab { t: Terminal::new(40, 4, config()), h, w, owner: 1 };
        // The disk is slow: the queue is as full as the blocks make it.
        for i in 0..400_000 {
            tab.t.advance(format!("line {i:06}\r\n").as_bytes(), &mut tab.h);
        }
        assert!(tab.h.pending_writes() > QUEUE && tab.h.warm_only_bytes() > 0, "blocks wait for room");
        let states = History::new(2, dir.clone(), budgets(), Some(tab.w.clone()));
        for k in 0..RESERVE as u64 - 1 {
            assert!(tab.w.has_room());
            assert!(tab.w.save(states.ticket(k), &dir, b"state".to_vec()).is_ok());
        }
        assert!(tab.w.has_room() && tab.w.put(9, &dir.join("list"), b"list".to_vec()));
        // As many as it says, and then it says no.
        assert!(!tab.w.has_room());
        drop(guard);
        tab.idle();
        assert!(tab.w.has_room() && tab.w.results().iter().all(|r| r.outcome == Outcome::Done));
        expect_lines(&tab.rows(), 0..400_000);
        drop((states, tab));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}

#[test]
fn a_failed_save_gives_its_state_back() {
    let (parent, place) = locked_place("gives-back");
    let w = Worker::start(Box::new(|| {}));
    let h = History::new(5, place.clone(), budgets(), Some(w.clone()));
    assert!(w.save(h.ticket(1), &place, b"the only copy".to_vec()).is_ok());
    while !w.idle() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let r = w.results();
    assert!(matches!(r[0].outcome, Outcome::Failed { .. }));
    let (ticket, state) = r[0].state.as_ref().unwrap();
    assert!(h.is_current(ticket) && state == b"the only copy");
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _ = std::fs::remove_dir_all(parent);
}

/// The numbers of the lines in `rows`, and how many rows say that some are missing.
fn lines_and_holes(rows: &[String]) -> (Vec<usize>, usize) {
    let n = rows.iter().filter_map(|r| r.strip_prefix("line ")?.parse().ok()).collect();
    (n, rows.iter().filter(|r| r.contains("unavailable")).count())
}

#[test]
fn the_disk_turned_off_and_on_keeps_what_was_saved() {
    // FR-HIS-4 on a pinned tab, and Try Again after a full disk (NFR-REL-5).
    let dir = temp_dir("off").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let size = bytes_of(&dir);
    tab.h.set_disk(false);
    tab.feed(20_000..40_000);
    tab.idle();
    assert_eq!(bytes_of(&dir), size, "nothing more is written");
    expect_lines(&tab.rows(), 0..40_000);
    // On again within the memory budget: all of it goes on.
    tab.h.set_disk(true);
    tab.feed(40_000..60_000);
    tab.idle();
    expect_lines(&tab.rows(), 0..60_000);
    // Off for longer than memory holds, twice: what was saved stays, one row for each gap.
    for (from, holes) in [(60_000, 1), (460_000, 2)] {
        tab.h.set_disk(false);
        tab.feed(from..from + 350_000);
        tab.h.set_disk(true);
        tab.feed(from + 350_000..from + 400_000);
        tab.idle();
        let rows = tab.rows();
        let (n, unavailable) = lines_and_holes(&rows);
        assert_eq!((unavailable, n.len() + holes), (holes, rows.len()));
        // All but what was still in memory when the disk went.
        let wrong = n[..50_000].iter().enumerate().find(|(i, l)| i != *l);
        assert_eq!(wrong, None, "what was saved before: {:?}", tab.h.range());
        assert!(n.windows(2).filter(|p| p[1] != p[0] + 1).count() == holes && n[n.len() - 1] > from + 399_000);
        let prompts: Vec<_> = std::iter::successors(tab.h.prompt_after(0), |&p| tab.h.prompt_after(p)).collect();
        assert!(prompts.is_sorted());
        // Cmd+F and Save History read the same rows.
        let (mut text, stop) = (Vec::new(), std::sync::atomic::AtomicBool::new(false));
        let written = tab.h.search_source().write_text(&mut text, &stop).unwrap();
        assert_eq!(written.lost, 0);
        let text: Vec<&str> = std::str::from_utf8(&text).unwrap().lines().collect();
        assert_eq!(
            text[..n.len() - 10],
            rows.iter().filter(|r| r.starts_with("line")).collect::<Vec<_>>()[..n.len() - 10]
        );
        // The same after a quit, and in the next fermad, where the files still have the old numbers.
        let saved = tab.state();
        tab.idle();
        let range = tab.h.range();
        let other = dir.with_file_name("copy");
        copy(&dir, &other);
        let mut back = Tab::open(2, &other, &saved);
        assert_eq!(back.h.range(), range);
        assert_eq!(back.rows(), rows);
        drop(back);
        std::fs::remove_dir_all(other).unwrap();
        let w = Worker::start(Box::new(|| {}));
        let h = History::take_over(1, dir.clone(), budgets(), Some(w.clone()), &tab.h.hand_over()).unwrap();
        let old = std::mem::replace(&mut tab.h, h);
        tab.h.still_kept();
        // As after an exec: nothing of the old one runs.
        std::mem::forget(old);
        tab.w = w;
        assert_eq!(tab.rows(), rows);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap().flatten() {
        std::fs::copy(f.path(), to.join(f.file_name())).unwrap();
    }
}

#[test]
fn after_a_panic_the_whole_blocks_stay() {
    // ADR-0007: what was being filled may be half a row; the rest is whole.
    let dir = temp_dir("panic").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let end = tab.h.keep_whole();
    assert!(end > 15_000 && tab.h.range() == (0, end), "{end} {:?}", tab.h.range());
    tab.t = Terminal::new(40, 4, config());
    tab.t.start_rows_at(end);
    tab.feed(50_000..70_000);
    let rows = tab.rows();
    assert_eq!(rows[end as usize - 1], format!("line {:06}", end - 1));
    assert_eq!(rows[end as usize], "line 050000", "the next row follows at once");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn half_a_block_left_by_a_full_disk_hides_nothing_after_it() {
    // Review, round 3: its header was written and its body was not; the index made when the tab
    // is pinned ended there.
    for pinned_first in [false, true] {
        let dir = temp_dir("half");
        let w = Worker::start(Box::new(|| {}));
        let h = History::new(1, dir.join("cache"), Budgets { warm: 256 << 10, ..budgets() }, Some(w.clone()));
        let mut tab = Tab { t: Terminal::new(40, 4, config()), h, w, owner: 1 };
        if pinned_first {
            tab.h.keep(dir.join("p0"));
        }
        tab.feed(0..80_000);
        tab.idle();
        assert!(tab.h.cold_bytes() > 0);
        FULL.lock().unwrap().push(dir.clone());
        tab.feed(80_000..90_000);
        tab.idle();
        assert!(!tab.h.disk_enabled(), "told: {} B in memory", tab.h.warm_only_bytes());
        FULL.lock().unwrap().retain(|d| *d != dir);
        tab.h.retry_disk();
        tab.feed(90_000..150_000);
        if pinned_first {
            tab.h.unkeep(dir.join("cache2"));
        }
        // Some of it on its way while the folder moves.
        tab.h.keep(dir.join("p"));
        tab.feed(150_000..200_000);
        let saved = tab.state();
        tab.idle();
        let rows = tab.rows();
        drop(tab);
        let mut back = Tab::open(2, &dir.join("p"), &saved);
        assert_eq!(back.rows(), rows);
        // What the memory of an ordinary tab had no room for while the disk was full is one gap,
        // if any: that depends on how soon it hears of the failure.
        let (n, holes) = lines_and_holes(&rows);
        assert!(holes <= usize::from(!pinned_first), "{holes} gaps");
        // The last three lines are on the screen.
        assert_eq!((n[0], n[n.len() - 1]), (0, 199_996));
        assert_eq!(n.windows(2).filter(|p| p[1] != p[0] + 1).count(), holes);
        assert!(n.len() > 180_000, "{}", n.len());
        // The index can be made again from the segments alone.
        drop(back);
        for f in files(&dir.join("p"), ".ix") {
            std::fs::remove_file(dir.join("p").join(f)).unwrap();
        }
        assert_eq!(Tab::open(3, &dir.join("p"), &saved).rows(), rows);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn erased_again_and_again_the_last_state_stays_until_the_next() {
    // Review, round 3, NFR-REL-8: an agent erases the history with every frame.
    let dir = temp_dir("redraws").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    let save = |tab: &mut Tab, serial: u64| {
        let (t, h) = tab.state();
        let mut both = (t.len() as u32).to_le_bytes().to_vec();
        both.extend([t, h].concat());
        assert!(tab.w.save(tab.h.ticket(serial), &dir, both).is_ok());
        tab.h.saved();
    };
    let read = |dir: &Path| {
        let both = read_state(dir).unwrap();
        let n = u32::from_le_bytes(both[..4].try_into().unwrap()) as usize;
        (both[4..4 + n].to_vec(), both[4 + n..].to_vec())
    };
    tab.feed(0..30_000);
    tab.h.set_redraws(true);
    save(&mut tab, 1);
    // Erased while blocks and the state are still on their way, and drawn again, twice.
    for k in [40_000, 80_000] {
        tab.t.advance(b"\x1b[2J\x1b[3J\x1b[H", &mut tab.h);
        assert_eq!(tab.rows().iter().filter(|r| r.starts_with("line")).count(), 0);
        tab.feed(k..k + 30_000);
    }
    tab.idle();
    // Killed now: the state saved last, whole.
    let killed = dir.with_file_name("killed");
    copy(&dir, &killed);
    let mut back = Tab::open(2, &killed, &read(&killed));
    expect_lines(&back.rows(), 0..30_000);
    drop(back);
    // The next state takes its place: nothing of the erased is left.
    let erased = files(&dir, ".fz");
    save(&mut tab, 2);
    tab.idle();
    assert!(files(&dir, ".fz").iter().all(|f| !erased[..1].contains(f)), "{erased:?}");
    // Killed between the two: what the new state does not know of is not brought back.
    let between = dir.with_file_name("between");
    copy(&killed, &between);
    copy(&dir, &between);
    let mut back = Tab::open(3, &between, &read(&between));
    expect_lines(&back.rows(), 80_000..110_000);
    assert_eq!(files(&between, ".fz"), files(&dir, ".fz"));
    drop(back);
    // Cmd+K deletes at once, also what only waited.
    tab.t.advance(b"\x1b[2J\x1b[3J\x1b[H", &mut tab.h);
    save(&mut tab, 3);
    tab.h.clear();
    while !tab.w.idle() {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(files(&dir, "").is_empty(), "{:?}", files(&dir, ""));
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn a_cleared_folder_is_emptied_and_not_made_anew() {
    // Review, round 3: a full disk had no room for a new one, and the tab counted as closed.
    use std::os::unix::fs::MetadataExt;
    let root = temp_dir("wipe");
    let dir = root.join("p1");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let before = std::fs::metadata(&dir).unwrap().ino();
    tab.h.clear();
    tab.idle();
    assert_eq!(std::fs::metadata(&dir).unwrap().ino(), before);
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1, "and nothing beside it");
    // fermad killed in the middle of it: finished at the start.
    let aside = root.join(format!("{WIPED}p2"));
    std::fs::create_dir(&aside).unwrap();
    std::fs::write(aside.join(SCREEN_FILE), b"erased").unwrap();
    finish_wipes(&root);
    assert!(files(&root.join("p2"), "").is_empty() && root.join("p2").is_dir() && !aside.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn on_a_full_disk_the_erased_makes_room_for_the_next_state() {
    // FR-IN-9: what was erased waits for a state that has no room. It goes first then; what was
    // not erased stays as it is.
    for erased in [true, false] {
        let dir = temp_dir("room-for-state").join("p");
        let mut tab = Tab::new(1, &temp_dir("unused"));
        tab.h.keep(dir.clone());
        tab.feed(0..30_000);
        assert!(tab.w.save(tab.h.ticket(1), &dir, b"the first".to_vec()).is_ok());
        tab.h.saved();
        tab.idle();
        tab.w.results();
        tab.h.set_redraws(true);
        if erased {
            tab.t.advance(b"\x1b[2J\x1b[3J\x1b[H", &mut tab.h);
            assert!(tab.h.erase_waits());
        }
        tab.feed(30_000..60_000);
        NO_ROOM.lock().unwrap().push(dir.clone());
        assert!(tab.w.save(tab.h.ticket(2), &dir, b"the second".to_vec()).is_ok());
        tab.h.saved();
        tab.idle();
        let failed = matches!(tab.w.results()[0].outcome, Outcome::Failed { .. });
        NO_ROOM.lock().unwrap().retain(|d| *d != dir);
        assert_eq!(failed, !erased);
        let state = read_state(&dir).unwrap();
        assert_eq!(state, if erased { &b"the second"[..] } else { b"the first" });
        assert_eq!(dir.join("seg000000.fz").exists(), !erased);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn what_was_erased_goes_when_asked_after_what_is_queued() {
    // Review: turning the disk off counted on one more state, which may never be written.
    let dir = temp_dir("erase-now").join("p");
    let (w, guard) = super::tests::held_worker();
    let mut h = History::new(1, temp_dir("unused"), budgets(), Some(w.clone()));
    h.keep(dir.clone());
    let mut tab = Tab { t: Terminal::new(40, 4, config()), h, w, owner: 1 };
    tab.feed(0..20_000);
    assert!(tab.w.save(tab.h.ticket(1), &dir, b"to be erased".to_vec()).is_ok());
    tab.h.saved();
    tab.h.set_redraws(true);
    tab.t.advance(b"\x1b[2J\x1b[3J\x1b[H", &mut tab.h);
    tab.feed(20_000..40_000);
    // The state before the erasing is still queued: it must not come after the deletion.
    tab.h.erase_now();
    assert!(!tab.h.erase_waits());
    drop(guard);
    tab.idle();
    assert!(!dir.join(SCREEN_FILE).exists() && !dir.join("seg000000.fz").exists());
    // What came after the erasing is whole.
    let (n, holes) = lines_and_holes(&tab.rows());
    assert_eq!((n[0], n[n.len() - 1], holes), (20_000, 39_996, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_erased_counts_as_there_until_the_thread_says_otherwise() {
    // Review: a save on its way was taken for one that happened.
    let dir = temp_dir("erasing").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    assert!(tab.w.save(tab.h.ticket(1), &dir, b"erased".to_vec()).is_ok());
    tab.h.saved();
    assert!(!tab.h.erase_waits());
    tab.h.set_redraws(true);
    tab.t.advance(b"\x1b[2J\x1b[3J\x1b[H", &mut tab.h);
    tab.idle();
    tab.w.results();
    // The next state cannot be written: a folder stands in its place.
    std::fs::create_dir_all(dir.join("screen.tmp/x")).unwrap();
    assert!(tab.w.save(tab.h.ticket(2), &dir, b"new".to_vec()).is_ok());
    tab.h.saved();
    assert!(!tab.h.erase_waits());
    tab.idle();
    let r = tab.w.results();
    let Some((ticket, _)) = &r[0].state else { panic!("{r:?}") };
    tab.h.not_saved(ticket);
    assert!(tab.h.erase_waits() && read_state(&dir).unwrap() == b"erased");
    // No other comes: it goes by itself, once.
    tab.h.erase_now();
    tab.idle();
    assert!(read_state(&dir).is_none() && !tab.h.erase_waits());
    // Cleared at once since: that result says nothing of the new life.
    tab.h.clear();
    tab.h.not_saved(ticket);
    assert!(!tab.h.erase_waits());
    // The folder is being emptied under another name meanwhile.
    tab.idle();
    std::fs::remove_dir_all(dir).unwrap();
}

/// Lines with a mark, so that those of two lives with the same numbers are told apart.
fn marked(tab: &mut Tab, mark: &str, lines: std::ops::Range<usize>) {
    for i in lines {
        tab.t.advance(format!("{mark} {i:06}\r\n").as_bytes(), &mut tab.h);
        if i % 2000 == 0 {
            tab.h.collect();
        }
    }
}

#[test]
fn what_a_full_disk_would_not_cut_off_never_comes_back() {
    // Review, round 4: fermad was killed and started again while the disk was full. The blocks
    // newer than the state stayed in the segment, and the new ones after them were taken for
    // the same written twice.
    for way in ["quit", "update", "pinned again", "twice"] {
        let root = temp_dir("uncut");
        let mut dir = root.join("p");
        let mut tab = Tab::new(1, &temp_dir("unused"));
        tab.h.keep(dir.clone());
        marked(&mut tab, "kept", 0..30_000);
        let saved = tab.state();
        marked(&mut tab, "lost", 30_000..90_000);
        tab.idle();
        // Killed: nothing of it runs any more.
        std::mem::forget(tab);
        UNCUTTABLE.lock().unwrap().push(root.clone());
        let mut tab = Tab::open(2, &dir, &saved);
        if way == "twice" {
            // And killed once more before anything was saved.
            marked(&mut tab, "lost", 30_000..70_000);
            tab.idle();
            std::mem::forget(tab);
            tab = Tab::open(3, &dir, &saved);
        }
        marked(&mut tab, "new", 30_000..50_000);
        if way == "update" {
            while !tab.w.idle() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let state = tab.h.hand_over();
            let w = Worker::start(Box::new(|| {}));
            let h = History::take_over(2, dir.clone(), budgets(), Some(w.clone()), &state).unwrap();
            std::mem::forget(std::mem::replace(&mut tab.h, h));
            tab.h.still_kept();
            tab.w = w;
        }
        // Room again.
        UNCUTTABLE.lock().unwrap().retain(|d| *d != root);
        marked(&mut tab, "new", 50_000..80_000);
        if way == "pinned again" {
            tab.h.unkeep(root.join("cache"));
            dir = root.join("again");
            tab.h.keep(dir.clone());
        }
        let saved = tab.state();
        tab.idle();
        let rows = tab.rows();
        let count = |m: &str| rows.iter().filter(|r| r.starts_with(m)).count();
        assert_eq!((count("kept"), count("lost")), (30_000, 0), "{way}");
        assert_eq!(count("new") + 3, 50_000, "{way}: the last three are on the screen");
        drop(tab);
        assert!(Tab::open(4, &dir, &saved).rows() == rows, "{way}: after the next start");
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn after_a_block_that_failed_none_is_written_before_it() {
    // Review, round 4: a nearly full disk refuses one block and takes the next. Out of order in
    // the file, what came after the failed one was cut off at the next start, or it was.
    for (retry, slow) in [(false, false), (true, false), (true, true)] {
        let dir = temp_dir("order").join("p");
        let mut tab = Tab::new(1, &temp_dir("unused"));
        tab.h.keep(dir.clone());
        tab.feed(0..20_000);
        ONE_FAILS.lock().unwrap().push((dir.clone(), 30_000));
        // All in the queue before the thread says that one failed.
        for i in 20_000..80_000 {
            tab.t.advance(format!("line {i:06}\r\n").as_bytes(), &mut tab.h);
        }
        let end = Instant::now() + Duration::from_secs(10);
        while tab.h.disk_enabled() {
            assert!(Instant::now() < end, "it never failed");
            tab.h.take_results();
        }
        if !slow {
            tab.idle();
        }
        if retry {
            // Also while those behind it are still on their way back.
            tab.h.retry_disk();
        }
        tab.feed(80_000..120_000);
        if retry {
            tab.idle();
        }
        let saved = tab.state();
        while !tab.w.idle() {
            std::thread::sleep(Duration::from_millis(1));
        }
        tab.h.take_results();
        assert!(tab.h.cold.iter().zip(tab.h.cold.iter().skip(1)).all(|(a, b)| a.first < b.first));
        let rows = tab.rows();
        expect_lines(&rows, 0..120_000);
        assert_eq!(rows.len(), 119_997);
        drop(tab);
        assert!(Tab::open(2, &dir, &saved).rows() == rows, "retry {retry}, slow {slow}: after the next start");
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }
}

/// A history whose thread is this test: what it is given to write, and what it answers.
struct Hand {
    jobs: std::sync::mpsc::Receiver<Job>,
    worker: Worker,
}

impl Hand {
    fn new() -> Hand {
        let (tx, jobs) = std::sync::mpsc::sync_channel(QUEUE);
        let pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        Hand { jobs, worker: Worker { tx, shared: Default::default(), pending } }
    }

    /// The first rows of the blocks given since.
    fn given(&self) -> Vec<(u64, u32)> {
        let mut out = Vec::new();
        while let Ok(job) = self.jobs.try_recv() {
            self.worker.pending.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
            if let Job::Write { first, rows, .. } = job {
                out.push((first, rows));
            }
        }
        out
    }

    fn refuse(&self, (first, rows): (u64, u32)) {
        let error = Some(("No space left".to_string(), true));
        self.worker.lock().done.push(Written {
            owner: 1,
            generation: 0,
            entry: None,
            first,
            rows,
            error,
            attempt: Some(0),
        });
    }
}

#[test]
fn writing_starts_again_only_when_every_block_is_back() {
    // Review, round 4: Try Again while blocks behind the failed one are still on their way back.
    let hand = Hand::new();
    let mut h = History::new(1, temp_dir("hand"), budgets(), Some(hand.worker.clone()));
    h.keep(temp_dir("hand").join("p"));
    let mut tab = Tab { t: Terminal::new(40, 4, config()), h, w: hand.worker.clone(), owner: 1 };
    let lines = |tab: &mut Tab, r: std::ops::Range<usize>| {
        r.for_each(|i| tab.t.advance(format!("line {i:06}\r\n").as_bytes(), &mut tab.h));
    };
    lines(&mut tab, 0..20_000);
    let given = hand.given();
    assert!(given.len() >= 3, "{given:?}");
    // A state made now holds them all: none is known to be on disk.
    let saved = tab.state();
    let mut back = Tab::open(2, &temp_dir("nothing-there"), &saved);
    expect_lines(&back.rows(), 0..20_000);
    assert_eq!(back.rows().len(), 19_997);
    // One fails; the user tries again before the others are back.
    hand.refuse(given[0]);
    tab.h.take_results();
    assert!(!tab.h.disk_enabled());
    tab.h.retry_disk();
    lines(&mut tab, 20_000..30_000);
    assert_eq!(hand.given(), [], "not before the others");
    for &b in &given[1..] {
        hand.refuse(b);
    }
    tab.h.collect();
    // The failure of the old ones says nothing of the new attempt.
    let again = hand.given();
    assert!(again.starts_with(&given) && again.len() > given.len(), "{again:?}");
    assert!(again.is_sorted() && tab.h.disk_enabled());
}

// ---- found by the sixth review ----

#[test]
fn a_disk_that_fell_behind_hides_nothing_that_is_on_it() {
    // NFR-REL-5: what the disk could not take in time is lost, and what was there before it is
    // not: it was out of reach until the next start of fermad.
    let dir = temp_dir("behind").join("p");
    let mut tab = Tab::new(1, &temp_dir("unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let mut holes = 0;
    for from in [20_000, 1_020_000] {
        let before = tab.h.numbering();
        STALLED.lock().unwrap().push(dir.clone());
        tab.feed(from..from + 900_000);
        assert!(matches!(tab.h.warning.take(), Some(Warning::DiskBehind)));
        let first = tab.h.range().0;
        assert!(!tab.rows().iter().any(|r| r == "line 000000"));
        STALLED.lock().unwrap().retain(|d| *d != dir);
        // The output goes on meanwhile.
        tab.feed(from + 900_000..from + 1_000_000);
        tab.idle();
        let rows = tab.rows();
        let (n, unavailable) = lines_and_holes(&rows);
        assert!(unavailable > holes, "{unavailable}");
        holes = unavailable;
        assert_eq!(n.windows(2).filter(|p| p[1] != p[0] + 1).count(), holes);
        assert!(n[..20_000].iter().enumerate().all(|(i, l)| i == *l) && n[n.len() - 1] > from + 999_000);
        // A match found before it may be another row now: not from the mark on (more rows go
        // while the disk catches up, so that is no lower than it was), nor one found since.
        let mark = tab.h.numbered_anew(before);
        let row = tab.h.row(mark).map(|(_, b)| row::row_text(&b)).unwrap_or_default();
        assert!(mark >= first && row == format!("line {mark:06}"), "{mark} {first} {row}");
        assert_eq!(tab.h.numbered_anew(tab.h.numbering()), 0);
        // The same in the next run.
        let saved = tab.state();
        tab.idle();
        let other = dir.with_file_name("copy");
        copy(&dir, &other);
        let mut back = Tab::open(2, &other, &saved);
        assert_eq!(back.h.range(), tab.h.range());
        assert!(back.rows() == rows);
        drop(back);
        std::fs::remove_dir_all(other).unwrap();
    }
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

// ---- review of the whole project, 2026-12-22 ----

/// The rows hold lines `0..n`, but for the few that fell out of the little memory a history has in
/// these tests while the disk took nothing: one row says so in their place.
fn nearly_all(rows: &[String], n: usize) {
    let (lines, lost) = lines_and_holes(rows);
    assert!(lines.first() == Some(&0) && lost <= 1, "from {:?}, {lost} holes", lines.first());
    assert!(lines.len() > n * 9 / 10 && lines.last().is_some_and(|&l| l + 10 > n), "{} of {n}", lines.len());
}

#[test]
fn a_pin_on_a_full_disk_loses_nothing_of_the_history() {
    // FR-HIS-9, NFR-REL-5: the folder could not be moved and was never moved again: after Try
    // Again new blocks went to the new place, under the names of the old ones, and hid them.
    let cache = temp_dir("full-pin");
    let pinned = temp_dir("full-pin-new").join("p");
    let mut tab = Tab::new(1, &cache);
    tab.h.budgets.warm = 64 * 1024;
    tab.feed(0..40_000);
    tab.idle();
    NO_MOVE.lock().unwrap().push(pinned.clone());
    tab.h.keep(pinned.clone());
    tab.idle();
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskFailed { full: true, .. })));
    // The disk is still full: Try Again says so, and nothing goes to the new place.
    assert!(tab.h.retry_disk());
    tab.feed(40_000..41_000);
    tab.idle();
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskFailed { .. })));
    assert!(!pinned.exists() && cache.join("seg000000.fz").exists());
    // Room again.
    NO_MOVE.lock().unwrap().retain(|d| *d != pinned);
    assert!(tab.h.retry_disk());
    tab.feed(41_000..80_000);
    tab.idle();
    nearly_all(&tab.rows(), 80_000);
    let state = tab.state();
    tab.idle();
    drop(tab);
    assert!(!cache.exists(), "all of it moved");
    nearly_all(&Tab::open(2, &pinned, &state).rows(), 80_000);
}

#[test]
fn a_state_waits_for_the_folder_that_did_not_come() {
    // The same with no new output: the save as Ferma quits brings the folder first, or fails.
    let cache = temp_dir("full-save");
    let pinned = temp_dir("full-save-new").join("p");
    let mut tab = Tab::new(1, &cache);
    tab.h.budgets.warm = 64 * 1024;
    tab.feed(0..40_000);
    tab.idle();
    NO_MOVE.lock().unwrap().push(pinned.clone());
    tab.h.keep(pinned.clone());
    tab.idle();
    let save = |tab: &mut Tab, serial: u64| {
        let state = tab.state();
        assert!(tab.w.save(tab.h.ticket(serial), &pinned, state.1.clone()).is_ok());
        tab.idle();
        state
    };
    save(&mut tab, 1);
    assert!(!pinned.exists(), "no state without the rows it tells of");
    NO_MOVE.lock().unwrap().retain(|d| *d != pinned);
    let state = save(&mut tab, 2);
    assert!(pinned.join(SCREEN_FILE).exists() && !cache.exists());
    drop(tab);
    nearly_all(&Tab::open(2, &pinned, &state).rows(), 40_000);
}

#[test]
fn unpinned_before_the_folder_came_it_stays_where_it_was() {
    let cache = temp_dir("full-unpin");
    let pinned = temp_dir("full-unpin-new").join("p");
    let mut tab = Tab::new(1, &cache);
    tab.h.budgets.warm = 64 * 1024;
    tab.feed(0..40_000);
    tab.idle();
    NO_MOVE.lock().unwrap().push(pinned.clone());
    tab.h.keep(pinned.clone());
    tab.idle();
    tab.h.unkeep(cache.clone());
    tab.h.retry_disk();
    tab.feed(40_000..60_000);
    tab.idle();
    expect_lines(&tab.rows(), 0..60_000);
    assert!(!pinned.exists() && cache.join("seg000000.fz").exists());
}

#[test]
fn indexes_not_written_at_the_pin_are_written_later() {
    // The folder came, the index of a segment could not be made: the next blocks began one of
    // their own, and after a restart the rows before them were gone.
    let cache = temp_dir("no-ix");
    let pinned = temp_dir("no-ix-new").join("p");
    let mut tab = Tab::new(1, &cache);
    tab.h.budgets.warm = 64 * 1024;
    tab.feed(0..40_000);
    tab.idle();
    std::fs::create_dir(cache.join("seg000000.ix")).unwrap();
    tab.h.keep(pinned.clone());
    tab.idle();
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskFailed { .. })));
    std::fs::remove_dir(pinned.join("seg000000.ix")).unwrap();
    assert!(tab.h.retry_disk());
    tab.feed(40_000..80_000);
    tab.idle();
    let state = tab.state();
    tab.idle();
    drop(tab);
    expect_lines(&Tab::open(2, &pinned, &state).rows(), 0..80_000);
}

#[test]
fn an_ordinary_tab_has_its_history_again_after_the_disk_failed_or_fell_behind() {
    // NFR-REL-5: what was on disk before the rows dropped meanwhile stayed out of reach until the
    // tab closed; only pinned tabs had it back.
    let dir = temp_dir("plain-again");
    let mut tab = Tab::new(1, &dir);
    tab.h.budgets.warm = 256 * 1024;
    tab.feed(0..200_000);
    tab.idle();
    FULL.lock().unwrap().push(dir.clone());
    tab.feed(200_000..400_000);
    tab.idle();
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskFailed { .. })));
    FULL.lock().unwrap().retain(|d| *d != dir);
    assert!(tab.h.retry_disk());
    let oldest = |tab: &mut Tab| {
        let first = tab.h.range().0;
        crate::row::row_text(&tab.h.row(first).unwrap().1)
    };
    assert_eq!(oldest(&mut tab), "line 000000", "Try Again");
    let dir = temp_dir("plain-behind");
    let mut tab = Tab::new(1, &dir);
    tab.h.budgets.warm = 256 * 1024;
    tab.feed(0..100_000);
    tab.idle();
    STALLED.lock().unwrap().push(dir.clone());
    tab.feed(100_000..500_000);
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskBehind)));
    STALLED.lock().unwrap().retain(|d| *d != dir);
    tab.feed(500_000..520_000);
    tab.idle();
    assert_eq!(oldest(&mut tab), "line 000000", "the disk caught up");
}

#[test]
fn a_disk_that_caught_up_after_the_output_ended_has_the_history_again() {
    // NFR-REL-5, NFR-MEM-4: the blocks that found no place in the queue waited for the next output:
    // until then the tab held up to twice its budget, and what was on disk was out of reach. The
    // test above fell over it when the machine was busy.
    let dir = temp_dir("behind-end");
    let mut tab = Tab::new(1, &dir);
    tab.h.budgets.warm = 256 * 1024;
    tab.feed(0..100_000);
    tab.idle();
    STALLED.lock().unwrap().push(dir.clone());
    tab.feed(100_000..500_000);
    assert!(matches!(tab.h.warning.take(), Some(Warning::DiskBehind)));
    assert!(tab.h.warm_bytes > tab.h.budgets.warm);
    STALLED.lock().unwrap().retain(|d| *d != dir);
    tab.idle();
    assert!(tab.h.warm_bytes <= tab.h.budgets.warm, "{} bytes in memory", tab.h.warm_bytes);
    let first = tab.h.range().0;
    assert_eq!(crate::row::row_text(&tab.h.row(first).unwrap().1), "line 000000");
}

#[test]
fn a_segment_deleted_under_the_thread_is_begun_anew() {
    // FR-HIS-9: the limit of all tabs deletes the files of one asleep, one of them still open in
    // the thread: shown again, the tab wrote on into a file nobody could open.
    let dir = temp_dir("unlinked").join("p");
    let mut tab = Tab::new(1, &temp_dir("unlinked-unused"));
    tab.h.keep(dir.clone());
    tab.feed(0..20_000);
    tab.idle();
    let state = tab.state();
    let w = tab.w.clone();
    tab.idle();
    drop(tab);
    while drop_oldest_segment(&dir).is_some() {}
    let mut h = History::open(2, dir.clone(), budgets(), Some(w.clone()), &state.1).unwrap();
    let t = Terminal::restore(config(), &state.0, &mut h).unwrap();
    let mut tab = Tab { t, h, w, owner: 2 };
    tab.feed(20_000..60_000);
    tab.idle();
    let (_, lost) = lines_and_holes(&tab.rows());
    assert_eq!(lost, 0);
}

#[test]
fn an_index_with_a_hole_is_not_believed() {
    // FR-SES-10: an update while the disk was behind wrote blocks without listing them; after the
    // next start they were gone, though the file had them.
    let dir = temp_dir("hole").join("p");
    let mut tab = Tab::new(1, &temp_dir("hole-unused"));
    tab.h.budgets.warm = 64 * 1024;
    tab.h.keep(dir.clone());
    tab.feed(0..40_000);
    tab.idle();
    let state = tab.state();
    tab.idle();
    drop(tab);
    let ix = dir.join("seg000000.ix");
    let listed = std::fs::read(&ix).unwrap();
    assert!(listed.len() > 4 * 32, "{} blocks", listed.len() / 32);
    std::fs::write(&ix, [&listed[..32], &listed[96..]].concat()).unwrap();
    expect_lines(&Tab::open(2, &dir, &state).rows(), 0..40_000);
}

#[test]
fn a_line_as_long_as_the_history_is_saved_piece_by_piece() {
    // FR-HIS-7, invariant 4: a file without a newline (minified JSON, base64) was gathered whole
    // in memory before a byte of it was written.
    struct Most(usize, Vec<u8>);
    impl std::io::Write for Most {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.max(b.len());
            self.1.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut tab = Tab::new(1, &temp_dir("one-line"));
    let long = "0123456789 abcdef  ".repeat(100_000);
    tab.t.advance(format!("first\r\n\r\n{long}|   \r\n\r\nlast{}", "\r\n".repeat(3000)).as_bytes(), &mut tab.h);
    let mut out = Most(0, Vec::new());
    let source = tab.h.search_source();
    let done = source.write_text(&mut out, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    assert_eq!(String::from_utf8(out.1).unwrap(), format!("first\n\n{long}|\n\nlast\n"));
    assert_eq!((done.lines, done.lost), (5, 0));
    assert!(out.0 < 4096, "a piece of {} bytes", out.0);
}
