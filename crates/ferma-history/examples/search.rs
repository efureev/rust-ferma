//! Search speed over a big history (FR-HIS-6, docs/testing.md): fills a history with about
//! `FERMA_SEARCH_MB` (default 1024) MB of coloured log output through the core, the warm and
//! cold tiers on disk, then times searches.
//!
//!     cargo run --release -p ferma-history --example search

use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ferma_core::find::Needle;
use ferma_core::{Config, Terminal};
use ferma_history::{Budgets, History, Worker};

fn main() {
    let mb: usize = std::env::var("FERMA_SEARCH_MB").ok().and_then(|s| s.parse().ok()).unwrap_or(1024);
    let dir = std::env::temp_dir().join(format!("ferma-search-bench-{}", std::process::id()));
    let worker = Worker::start(Box::new(|| {}));
    let budgets = Budgets { warm: 8 << 20, cold: 4 << 30, disk: true };
    let mut h = History::new(1, dir, budgets, Some(worker.clone()));
    let mut t = Terminal::new(120, 40, Config { max_history: 2000, ..Config::default() });
    let words = ["compile", "finished", "warning", "linking", "running", "request", "загрузка", "готово"];
    let mut out = Vec::with_capacity(1 << 20);
    let mut fed = 0usize;
    let t0 = Instant::now();
    let mut i = 0u64;
    while fed < mb << 20 {
        out.clear();
        while out.len() < 1 << 20 {
            let w = words[(i % 8) as usize];
            let lvl = ["\x1b[32mINFO\x1b[0m", "\x1b[33mWARN\x1b[0m", "\x1b[2mDEBUG\x1b[0m"][(i % 3) as usize];
            out.extend_from_slice(
                format!("2026-12-09T10:{:02}:{:02}.{:03}Z {lvl} worker-{} {w} item {i} took {} ms path=/srv/app/src/module_{}.rs\r\n", i / 60 % 60, i % 60, i % 1000, i % 16, i % 997, i % 211).as_bytes(),
            );
            i += 1;
        }
        // A rare word, once in a while.
        if i % 50_000 < 3000 && i.is_multiple_of(7) {
            out.extend_from_slice(b"panic: needle-in-the-haystack at frame 42\r\n");
        }
        t.advance(&out, &mut h);
        fed += out.len();
        h.collect();
        h.trim();
    }
    // Wait for the writes to the cold tier.
    let w0 = Instant::now();
    while h.pending_writes() > 0 && w0.elapsed().as_secs() < 300 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.collect();
    }
    let (first, end) = h.range();
    eprintln!(
        "filled {} MB in {:.1} s: {} rows in the history, warm {} MB, cold {} MB on disk",
        fed >> 20,
        t0.elapsed().as_secs_f64(),
        end - first,
        h.warm_bytes() >> 20,
        h.cold_bytes() >> 20
    );
    let stop = AtomicBool::new(false);
    for q in [
        "needle-in-the-haystack",
        "warning",
        "загрузка",
        "ZZZ-not-there",
        "e",
        "café",
        "é",
        "für",
        "item é",
        "ms é",
        "ée",
    ] {
        let needle = Needle::new(q).unwrap();
        for run in 0..3 {
            let src = h.search_source();
            let t1 = Instant::now();
            let mut hits = 0usize;
            let done = src.scan(&needle, 100_000, &stop, &mut |b, more| hits += b.len() + more as usize);
            let dt = t1.elapsed().as_secs_f64();
            eprintln!("{q:24} run {run}: {hits:10} hits in {:.3} s (lost blocks {})", dt, done.lost);
        }
    }
    // The worker deletes the files; ended before it, they stay under another name.
    drop(h);
    while !worker.idle() && w0.elapsed().as_secs() < 600 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
