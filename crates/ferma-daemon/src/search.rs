//! The search of a window through a session's history (FR-HIS-6). A thread of its own reads
//! the history from the newest rows to the oldest and hands matches over in batches; fermad
//! keeps the places of the newest and steps through them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ferma_core::find::Needle;
use ferma_history::search::{Hit, Source};

/// Matches kept with their places, newest first (16 bytes each); older ones are counted.
pub const KEEP: usize = 100_000;
/// Batches at most this often: the window's count moves without a message per block.
const BATCH: Duration = Duration::from_millis(50);
/// The window hears the count at most this often while the search runs.
const TELL: Duration = Duration::from_millis(100);

enum Batch {
    Hits(Vec<Hit>, u64),
    Done,
}

pub struct Search {
    pub session: u32,
    /// The window's number of the query; every answer carries it.
    pub id: u32,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Batch>,
    /// Newest first.
    pub hits: Vec<Hit>,
    /// Which numbers the rows of `hits` are (`History::numbered_anew`).
    pub numbering: u32,
    pub total: u64,
    pub done: bool,
    /// The match the window shows as current, an index into `hits`.
    pub current: Option<usize>,
    told: Option<(u64, bool)>,
    told_at: Option<Instant>,
    /// A count was held back by the 100 ms limit: fermad wakes for it then (`news_due`).
    held: bool,
}

impl Search {
    pub fn start(session: u32, id: u32, source: Source, needle: Needle, wake: Arc<dyn Fn() + Send + Sync>) -> Search {
        let stop = Arc::new(AtomicBool::new(false));
        let numbering = source.numbering;
        let (tx, rx) = mpsc::channel();
        let flag = stop.clone();
        let spawned = std::thread::Builder::new().name("ferma-search".into()).spawn(move || {
            // The first matches go at once (the newest rows, what the window shows): the view
            // goes to the nearest without waiting for the whole history.
            let (mut acc, mut more, mut last) = (Vec::new(), 0u64, None::<Instant>);
            source.scan(&needle, KEEP, &flag, &mut |hits, counted| {
                // Newest first: blocks come newest first, their matches oldest first.
                acc.extend(hits.iter().rev());
                more += counted;
                // Called after every block, those without matches too: what is held goes on time.
                if (!acc.is_empty() || more > 0) && last.is_none_or(|t| t.elapsed() >= BATCH) {
                    let _ = tx.send(Batch::Hits(std::mem::take(&mut acc), std::mem::take(&mut more)));
                    wake();
                    last = Some(Instant::now());
                }
            });
            if !acc.is_empty() || more > 0 {
                let _ = tx.send(Batch::Hits(acc, more));
            }
            let _ = tx.send(Batch::Done);
            wake();
        });
        let done = spawned.is_err();
        Search {
            session,
            id,
            stop,
            rx,
            hits: Vec::new(),
            numbering,
            total: 0,
            done,
            current: None,
            told: None,
            told_at: None,
            held: false,
        }
    }

    /// Takes what the thread found.
    pub fn collect(&mut self) {
        while let Ok(b) = self.rx.try_recv() {
            match b {
                Batch::Hits(hits, more) => {
                    self.total += hits.len() as u64 + more;
                    let room = KEEP.saturating_sub(self.hits.len());
                    self.hits.extend(hits.into_iter().take(room));
                }
                Batch::Done => self.done = true,
            }
        }
    }

    /// The count to tell the window now, if it changed: at once when the search ended, else
    /// at most every 100 ms.
    pub fn news(&mut self, now: Instant) -> Option<(u64, bool)> {
        let state = (self.total, self.done);
        if self.told == Some(state) {
            return None;
        }
        if !self.done && self.told_at.is_some_and(|t| now.duration_since(t) < TELL) {
            self.held = true;
            return None;
        }
        self.held = false;
        self.told = Some(state);
        self.told_at = Some(now);
        Some(state)
    }

    /// When a count held back is due: fermad's loop wakes then (no batch may come to wake it).
    pub fn news_due(&self) -> Option<Instant> {
        self.told_at.filter(|_| self.held).map(|t| t + TELL)
    }

    /// The match to show next: older (`up`) or newer than the current one, or than the view
    /// (rows `top..bottom`) before any. None past the last one that way; rows older than
    /// `oldest` are gone and skipped.
    pub fn step(&mut self, up: bool, top: u64, bottom: u64, oldest: u64) -> Option<usize> {
        let alive = |h: &Hit| h.row >= oldest;
        let next = match (self.current, up) {
            (Some(i), true) => (i + 1..self.hits.len()).find(|&k| alive(&self.hits[k])),
            (Some(i), false) => (0..i).rev().find(|&k| alive(&self.hits[k])),
            // The newest at or above the bottom of the view.
            (None, true) => self.hits.iter().position(|h| h.row < bottom && alive(h)),
            // The oldest at or below its top.
            (None, false) => self.hits.iter().rposition(|h| h.row >= top && alive(h)),
        };
        if next.is_some() {
            self.current = next;
        }
        next
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(rows: &[u64]) -> Search {
        let (_tx, rx) = mpsc::channel();
        let hits = rows.iter().map(|&row| Hit { row, col: 0, len: 1 }).collect();
        Search {
            session: 1,
            id: 1,
            stop: Arc::new(AtomicBool::new(false)),
            rx,
            hits,
            numbering: 0,
            total: rows.len() as u64,
            done: true,
            current: None,
            told: None,
            told_at: None,
            held: false,
        }
    }

    #[test]
    fn the_first_step_starts_from_the_view_and_the_next_go_on() {
        // Newest first: rows 90, 70, 50, 30, 10; the view shows rows 40..60.
        let mut s = search(&[90, 70, 50, 30, 10]);
        assert_eq!(s.step(true, 40, 60, 0), Some(2), "up: the newest above the view's bottom");
        assert_eq!(s.step(true, 40, 60, 0), Some(3));
        assert_eq!(s.step(false, 40, 60, 0), Some(2));
        assert_eq!(s.step(false, 40, 60, 0), Some(1));
        let mut s = search(&[90, 70, 50, 30, 10]);
        assert_eq!(s.step(false, 40, 60, 0), Some(2), "down: the oldest below the view's top");
        // Past the end: stays.
        let mut s = search(&[90, 70]);
        assert_eq!(s.step(true, 0, 100, 0), Some(0));
        assert_eq!(s.step(true, 0, 100, 0), Some(1));
        assert_eq!(s.step(true, 0, 100, 0), None);
        assert_eq!(s.current, Some(1));
    }

    #[test]
    fn rows_gone_from_the_history_are_skipped() {
        let mut s = search(&[90, 50, 30, 10]);
        assert_eq!(s.step(true, 0, 100, 40), Some(0));
        assert_eq!(s.step(true, 0, 100, 40), Some(1));
        assert_eq!(s.step(true, 0, 100, 40), None, "30 and 10 are gone");
    }

    #[test]
    fn the_window_hears_the_count_at_most_every_100_ms_and_the_end_at_once() {
        let mut s = search(&[1]);
        s.done = false;
        let t = Instant::now();
        assert_eq!(s.news(t), Some((1, false)));
        s.total = 5;
        assert_eq!(s.news(t + Duration::from_millis(50)), None);
        assert_eq!(s.news_due(), Some(t + Duration::from_millis(100)), "a wake-up for the held count");
        assert_eq!(s.news(t + Duration::from_millis(120)), Some((5, false)));
        assert_eq!(s.news_due(), None);
        s.total = 9;
        s.done = true;
        assert_eq!(s.news(t + Duration::from_millis(130)), Some((9, true)));
        assert_eq!(s.news(t + Duration::from_millis(500)), None);
    }
}
