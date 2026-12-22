//! Folders of the tests: they go with their test, one that failed included.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::Worker;

/// What the test on this thread leaves behind; every test has a thread of its own.
#[derive(Default)]
struct Left {
    dirs: Vec<PathBuf>,
    /// Jobs not done yet of each history thread it started.
    jobs: Vec<Arc<AtomicUsize>>,
}

thread_local! {
    static LEFT: RefCell<Left> = RefCell::default();
}

/// A path of its own in the temporary folder; nothing is there yet.
pub(crate) fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ferma-history-{}-{name}-{n}", std::process::id()));
    LEFT.with_borrow_mut(|l| l.dirs.push(dir.clone()));
    dir
}

/// A history thread with these jobs: it touches files only while it has some.
pub(crate) fn started(jobs: &Arc<AtomicUsize>) {
    LEFT.with_borrow_mut(|l| l.jobs.push(Arc::clone(jobs)));
}

/// This one stands still for ever, as after an exec: its jobs are not waited for.
pub(crate) fn stopped(worker: &Worker) {
    LEFT.with_borrow_mut(|l| l.jobs.retain(|j| !Arc::ptr_eq(j, &worker.pending)));
}

impl Drop for Left {
    fn drop(&mut self) {
        // The sessions of the test are gone by now: what is queued is all there will be. A thread
        // held by a test that failed does not hold the run.
        let end = Instant::now() + Duration::from_secs(10);
        while self.jobs.iter().any(|j| j.load(Ordering::Acquire) > 0) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        for dir in &self.dirs {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[test]
fn the_folders_of_a_test_go_with_it() {
    // Every run left 51 of them in the temporary folder, thousands in a few days.
    use crate::{Budgets, History};
    for fails in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let test = std::thread::spawn(move || {
            let (cache, pinned) = (temp_dir("ends"), temp_dir("ends-pinned"));
            // A slow one: blocks of a pinned tab still go to its files after the session.
            let worker = Worker::start(Box::new(|| std::thread::sleep(Duration::from_millis(20))));
            let jobs = Arc::clone(&worker.pending);
            let mut h = History::new(1, cache.clone(), Budgets::default(), Some(worker));
            h.keep(pinned.join("p"));
            crate::tests::feed(&mut h, 0..60_000);
            let end = Instant::now() + Duration::from_secs(10);
            while !pinned.join("p").exists() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(1));
            }
            let there = pinned.join("p").exists() && jobs.load(Ordering::Acquire) > 0;
            tx.send((there, jobs, [cache, pinned])).unwrap();
            assert!(!fails, "as a test that fails does");
        });
        assert_eq!(test.join().is_err(), fails);
        let (there, jobs, dirs) = rx.recv().unwrap();
        assert!(there, "files to remove, and more on their way");
        assert_eq!(jobs.load(Ordering::Acquire), 0, "nothing comes after the folders are gone");
        assert!(dirs.iter().all(|d| !d.exists()), "{dirs:?}");
    }
}
