//! Core and history throughput on a file, fed in 64 KiB chunks as fermad reads a PTY.
//!
//!     cargo run --release -p ferma-history --example throughput -- <file> [none|history] [COLSxROWS]

use std::time::Instant;

use ferma_core::{Config, NoScrollback, Terminal};
use ferma_history::{Budgets, History, Worker};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: throughput <file> [none|history] [COLSxROWS]");
    let mode = args.next().unwrap_or_else(|| "none".into());
    let (cols, rows) = args
        .next()
        .and_then(|s| s.split_once('x').and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?))))
        .unwrap_or((120, 40));
    let bytes = std::fs::read(&path).expect("read the file");
    let mut t = Terminal::new(cols, rows, Config::default());
    let start = Instant::now();
    match mode.as_str() {
        "history" => {
            let dir = std::env::temp_dir().join(format!("ferma-throughput-{}", std::process::id()));
            let worker = Worker::start(Box::new(|| {}));
            let mut h = History::new(1, dir.clone(), Budgets::default(), Some(worker));
            for chunk in bytes.chunks(64 * 1024) {
                t.advance(chunk, &mut h);
            }
            let secs = start.elapsed().as_secs_f64();
            report(bytes.len(), secs, &mode);
            drop(h);
            let _ = std::fs::remove_dir_all(dir);
        }
        _ => {
            for chunk in bytes.chunks(64 * 1024) {
                t.advance(chunk, &mut NoScrollback);
            }
            report(bytes.len(), start.elapsed().as_secs_f64(), &mode);
        }
    }
}

fn report(len: usize, secs: f64, mode: &str) {
    println!("{mode}: {:.0} MB in {secs:.2} s = {:.0} MB/s", len as f64 / 1e6, len as f64 / 1e6 / secs);
}
