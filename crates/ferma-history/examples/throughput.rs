//! Core and history throughput on a file, fed in 64 KiB chunks as fermad reads a PTY.
//! Line feeds become CR LF, as the terminal driver's ONLCR turns them for `cat`; the
//! converted copy is kept next to the file and read in chunks, so the peak memory of
//! the process (`/usr/bin/time -l`) is the terminal's and the history's.
//!
//!     cargo run --release -p ferma-history --example throughput -- <file> [none|history] [COLSxROWS]

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ferma_core::{Config, NoScrollback, Scrollback, Terminal};
use ferma_history::{Budgets, History, Worker};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: throughput <file> [none|history] [COLSxROWS]");
    let mode = args.next().unwrap_or_else(|| "none".into());
    let (cols, rows) = args
        .next()
        .and_then(|s| s.split_once('x').and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?))))
        .unwrap_or((120, 40));
    let crlf = format!("{path}.crlf");
    if !std::path::Path::new(&crlf).exists() {
        let raw = std::fs::read(&path).expect("read the file");
        let mut bytes = Vec::with_capacity(raw.len() + raw.len() / 32);
        for &b in &raw {
            if b == b'\n' {
                bytes.push(b'\r');
            }
            bytes.push(b);
        }
        std::fs::write(&crlf, bytes).expect("write the CR LF copy");
    }
    let mut input = std::fs::File::open(&crlf).expect("open the CR LF copy");
    let mut chunk = vec![0u8; 64 * 1024];
    let mut t = Terminal::new(cols, rows, Config::default());
    match mode.as_str() {
        "history" => {
            let dir = std::env::temp_dir().join(format!("ferma-throughput-{}", std::process::id()));
            // As fermad: the worker wakes the loop, which then collects finished writes.
            let woken = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&woken);
            let worker = Worker::start(Box::new(move || flag.store(true, Ordering::Release)));
            let mut h = History::new(1, dir, Budgets::default(), Some(worker.clone()));
            let start = Instant::now();
            let len = run(&mut input, &mut chunk, &mut t, &mut h, |h| {
                if woken.swap(false, Ordering::AcqRel) {
                    h.collect();
                }
            });
            report(len, start.elapsed().as_secs_f64(), &mode);
            // The worker finishes what is queued.
            let settle = Instant::now();
            while h.pending_writes() > 0 && settle.elapsed().as_secs() < 30 {
                std::thread::sleep(Duration::from_millis(5));
                h.collect();
            }
            println!("worker caught up {:.2} s after the input ended", settle.elapsed().as_secs_f64());
            let (first, end) = h.range();
            println!(
                "history rows {first}..{end} ({} kept), warm {} KiB, cold {} MiB, warning: {:?}",
                end - first,
                h.warm_bytes() / 1024,
                h.cold_bytes() / (1024 * 1024),
                h.warning
            );
            // The worker deletes the files; ended before it, they stay under another name.
            drop(h);
            while !worker.idle() && settle.elapsed().as_secs() < 60 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        _ => {
            let start = Instant::now();
            let len = run(&mut input, &mut chunk, &mut t, &mut NoScrollback, |_| {});
            report(len, start.elapsed().as_secs_f64(), &mode);
        }
    }
}

fn run<S: Scrollback>(
    input: &mut std::fs::File,
    chunk: &mut [u8],
    t: &mut Terminal,
    sink: &mut S,
    mut after: impl FnMut(&mut S),
) -> usize {
    let mut len = 0;
    loop {
        let n = input.read(chunk).expect("read");
        if n == 0 {
            return len;
        }
        len += n;
        t.advance(&chunk[..n], sink);
        after(sink);
    }
}

fn report(len: usize, secs: f64, mode: &str) {
    println!("{mode}: {:.0} MB in {secs:.2} s = {:.0} MB/s", len as f64 / 1e6, len as f64 / 1e6 / secs);
}
