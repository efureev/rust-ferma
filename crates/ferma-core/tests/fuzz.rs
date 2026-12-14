//! Fuzzing on stable Rust: mutates the recordings in tests/fixtures and random
//! escape-sequence soup, feeds them in random chunks with random resizes, and
//! checks the structural invariants of the screen after every step.
//!
//! The short run is part of the normal test suite (fixed seed). The long run:
//!     FERMA_FUZZ_SECS=600 cargo test -p ferma-core --test fuzz -- --ignored
//! prints its seed; repeat a failure with FERMA_FUZZ_SEED=<seed>. Shrink a saved input:
//!     FERMA_FUZZ_MIN=<file> cargo test -p ferma-core --test fuzz minimize -- --ignored --nocapture

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use ferma_core::{CellKind, Config, EvictedRow, NoScrollback, Scrollback, Terminal};

/// SplitMix64: small, deterministic, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const DICTIONARY: &[&[u8]] = &[
    b"\x1b[",
    b"\x1b]",
    b"\x1bP",
    b"\x1b\\",
    b"\x07",
    b"\x1b[?",
    b"\x1b[>",
    b"\x1b[<",
    b"\x1b[=",
    b"\x1b(0",
    b"\x1b(B",
    b"\x0e",
    b"\x0f",
    b"\x1b7",
    b"\x1b8",
    b"\x1bc",
    b"\x1bD",
    b"\x1bM",
    b"\x1bE",
    b"\x1b#8",
    b"\r\n",
    b"\n",
    b"\t",
    b"\x08",
    b";",
    b":",
    b"0",
    b"1",
    b"999999999",
    b"65535",
    b"4294967296",
    b"\x1b[?1049h",
    b"\x1b[?1049l",
    b"\x1b[?47h",
    b"\x1b[?1047l",
    b"\x1b[?6h",
    b"\x1b[?7l",
    b"\x1b[4h",
    b"\x1b[3;7r",
    // FR-VT-17: a region from the first row scrolls into the history.
    b"\x1b[1;5r",
    b"\x1b[r",
    b"\x1b[2J",
    b"\x1b[3J",
    b"\x1b[K",
    b"\x1b[@",
    b"\x1b[P",
    b"\x1b[L",
    b"\x1b[M",
    b"\x1b[S",
    b"\x1b[T",
    b"\x1b[X",
    b"\x1b[b",
    b"\x1b[Z",
    b"\x1b[I",
    b"\x1b[g",
    b"\x1b[3g",
    b"\x1bH",
    b"\x1b[38;2;1;2;3m",
    b"\x1b[48:5:200m",
    b"\x1b[58:2::1:2:3m",
    b"\x1b[4:3m",
    b"\x1b[0m",
    b"\x1b]8;;https://e.x/\x1b\\",
    b"\x1b]8;;\x1b\\",
    b"\x1b]0;t\x07",
    b"\x1b]52;c;aGk=\x07",
    b"\x1b]7;file:///tmp\x07",
    b"\x1b[>1u",
    b"\x1b[=3;1u",
    b"\x1b[<u",
    b"\x1b[?u",
    b"\x1b[c",
    b"\x1b[6n",
    b"\x1b[?2026h",
    b"\x1b[?2026l",
    b"\x1b[5 q",
    b"\x1b[!p",
    b"\x1b[$p",
    b"\x1b[?25$p",
    "漢".as_bytes(),
    "\u{301}".as_bytes(),
    "\u{200D}".as_bytes(),
    "\u{FE0F}".as_bytes(),
    "👩".as_bytes(),
    "\u{1F1FA}".as_bytes(),
    b"\xf0\x9f",
    b"\xe6",
    b"\xc3",
    b"\x80",
    b"\xff",
];

fn corpus() -> Vec<Vec<u8>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "bytes"))
        .collect();
    files.sort();
    files.into_iter().map(|p| std::fs::read(p).unwrap()).collect()
}

fn soup(rng: &mut Rng) -> Vec<u8> {
    let mut v = Vec::new();
    for _ in 0..rng.below(400) {
        if rng.below(4) == 0 {
            v.push(rng.next() as u8);
        } else {
            v.extend_from_slice(DICTIONARY[rng.below(DICTIONARY.len())]);
        }
    }
    v
}

fn mutate(base: &[u8], corpus: &[Vec<u8>], rng: &mut Rng) -> Vec<u8> {
    let mut v = base.to_vec();
    for _ in 0..1 + rng.below(16) {
        let at = rng.below(v.len() + 1);
        match rng.below(7) {
            0 if !v.is_empty() => {
                let i = rng.below(v.len());
                v[i] = rng.next() as u8;
            }
            1 => v.insert(at, rng.next() as u8),
            2 => {
                let w = DICTIONARY[rng.below(DICTIONARY.len())];
                v.splice(at..at, w.iter().copied());
            }
            3 => {
                let end = (at + rng.below(256)).min(v.len());
                v.drain(at..end);
            }
            4 => {
                let end = (at + rng.below(256)).min(v.len());
                let piece = v[at..end].to_vec();
                v.splice(at..at, piece);
            }
            5 => {
                let other = &corpus[rng.below(corpus.len())];
                let s = rng.below(other.len() + 1);
                let e = (s + rng.below(2048)).min(other.len());
                v.splice(at..at, other[s..e].iter().copied());
            }
            _ => {
                let s = soup(rng);
                v.splice(at..at, s);
            }
        }
    }
    v
}

/// Structural invariants that must hold after any input.
fn check(t: &Terminal, what: &str) {
    let (cols, rows) = (t.cols(), t.rows());
    let c = t.cursor();
    assert!(c.x < cols && c.y < rows, "{what}: cursor {},{} outside {cols}x{rows}", c.x, c.y);
    let check_row = |cells: &[ferma_core::Cell], name: &str| {
        assert_eq!(cells.len(), cols, "{what}: {name} has {} cells, not {cols}", cells.len());
        for (x, cell) in cells.iter().enumerate() {
            assert!((cell.style().0 as usize) < t.styles().len(), "{what}: {name} col {x}: dangling style");
            assert!((cell.link() as usize) < t.links().len(), "{what}: {name} col {x}: dangling link");
            if let Some(g) = cell.grapheme_index() {
                assert!((g as usize) < t.graphemes().len(), "{what}: {name} col {x}: dangling cluster");
            }
            match cell.kind() {
                CellKind::Wide => assert!(
                    x + 1 < cols && cells[x + 1].kind() == CellKind::WideTail,
                    "{what}: {name} col {x}: wide cell without tail"
                ),
                CellKind::WideTail => assert!(
                    x > 0 && cells[x - 1].kind() == CellKind::Wide,
                    "{what}: {name} col {x}: tail without wide cell"
                ),
                _ => {}
            }
        }
    };
    for y in 0..rows {
        check_row(t.row(y), &format!("row {y}"));
    }
    for i in 0..t.history_len() {
        check_row(t.history_row(i), &format!("history {i}"));
    }
    // Screen rings plus table budgets; see docs/memory-model.md, section 3.
    let ring = (t.history_len() + rows).div_ceil(64) * 64 * cols * 8;
    let limit = 2 * ring + 2 * 1024 * 1024;
    assert!(t.heap_bytes() <= limit, "{what}: heap {} > {limit}", t.heap_bytes());
}

fn run_one(data: &[u8], rng: &mut Rng) {
    let cols = 1 + rng.below(120);
    let rows = 1 + rng.below(40);
    let mut t = Terminal::new(cols, rows, Config { max_history: rng.below(300), ..Config::default() });
    let mut pos = 0;
    while pos < data.len() {
        let max = if rng.below(4) == 0 { 8 } else { 4096 };
        let len = 1 + rng.below(max);
        let end = (pos + len).min(data.len());
        t.advance(&data[pos..end], &mut NoScrollback);
        t.clear_responses();
        t.drain_events().for_each(drop);
        pos = end;
        if rng.below(16) == 0 {
            t.resize(1 + rng.below(120), 1 + rng.below(40), &mut NoScrollback);
            check(&t, "after resize");
        }
    }
    check(&t, "after input");
}

fn fuzz(seed: u64, budget: Duration, max_cases: usize) -> usize {
    let corpus = corpus();
    let mut rng = Rng(seed);
    let started = Instant::now();
    let mut cases = 0;
    while cases < max_cases && started.elapsed() < budget {
        let data = if rng.below(3) == 0 {
            soup(&mut rng)
        } else {
            mutate(&corpus[rng.below(corpus.len())], &corpus, &mut rng)
        };
        let case_seed = rng.next();
        let mut case_rng = Rng(case_seed);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_one(&data, &mut case_rng)));
        if result.is_err() {
            let path = std::env::temp_dir().join(format!("ferma-fuzz-{seed}-{cases}.bytes"));
            std::fs::write(&path, &data).unwrap();
            panic!("case {cases} (seed {seed}, case seed {case_seed}) failed; input saved to {}", path.display());
        }
        cases += 1;
    }
    cases
}

#[test]
fn mutated_recordings_keep_screen_consistent() {
    fuzz(1, Duration::from_secs(3600), 3000);
}

#[test]
#[ignore = "long run; see the module comment"]
fn fuzz_long() {
    let secs = std::env::var("FERMA_FUZZ_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let seed = std::env::var("FERMA_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64
    });
    eprintln!("fuzz seed {seed}");
    let cases = fuzz(seed, Duration::from_secs(secs), usize::MAX);
    eprintln!("fuzz: {cases} cases in {secs} s");
}

/// Everything a host can observe of a terminal, for the differential test.
fn observe(t: &mut Terminal, evicted: &Evicted) -> String {
    let mut s = String::new();
    for y in 0..t.rows() {
        let raw: Vec<u64> = t.row(y).iter().map(|c| c.raw()).collect();
        s += &format!("row {y} {:?} {raw:?}\n", t.row_flags(y));
    }
    for i in 0..t.history_len() {
        let raw: Vec<u64> = t.history_row(i).iter().map(|c| c.raw()).collect();
        s += &format!("hot {i} {:?} {raw:?}\n", t.history_row_flags(i));
    }
    let c = t.cursor();
    s += &format!(
        "cursor {} {} {} {:?} {}\nmodes {:?}\nkitty {}\nfirst {}\ntables {} {} {} {}\n",
        c.x,
        c.y,
        c.visible,
        c.shape,
        c.blinking,
        t.modes(),
        t.kitty_keyboard_flags(),
        t.first_abs_row(),
        t.styles().len(),
        t.graphemes().len(),
        t.links().len(),
        t.table_epoch(),
    );
    s += &format!("responses {:?}\n", t.responses());
    t.clear_responses();
    let events: Vec<_> = t.drain_events().collect();
    s += &format!("events {events:?}\nevicted {:?}\n", evicted.0);
    s
}

/// Rows that left hot history: number, flags, cells.
#[derive(Default)]
struct Evicted(Vec<(u64, String, Vec<u64>)>);

impl Scrollback for Evicted {
    fn evict(&mut self, row: EvictedRow<'_>) {
        self.0.push((row.abs, format!("{:?}", row.flags), row.cells.iter().map(|c| c.raw()).collect()));
    }

    fn clear_history(&mut self) {
        self.0.push((u64::MAX, "clear".into(), Vec::new()));
    }
}

/// The fast path for plain text (docs/architecture.md, section 7) against the parser
/// alone: the same input in the same random chunks, with the same resizes, must leave
/// everything observable the same after every chunk.
fn run_pair(data: &[u8], rng: &mut Rng) {
    let cols = 1 + rng.below(120);
    let rows = 1 + rng.below(40);
    let config = Config { max_history: rng.below(300), ..Config::default() };
    let mut fast = Terminal::new(cols, rows, config.clone());
    let mut slow = Terminal::new(cols, rows, config);
    slow.disable_fast_path();
    let (mut fe, mut se) = (Evicted::default(), Evicted::default());
    let mut pos = 0;
    let mut step = 0;
    while pos < data.len() {
        let max = if rng.below(4) == 0 { 8 } else { 4096 };
        let end = (pos + 1 + rng.below(max)).min(data.len());
        fast.advance(&data[pos..end], &mut fe);
        slow.advance(&data[pos..end], &mut se);
        pos = end;
        if rng.below(16) == 0 {
            let (c, r) = (1 + rng.below(120), 1 + rng.below(40));
            fast.resize(c, r, &mut fe);
            slow.resize(c, r, &mut se);
        }
        let (a, b) = (observe(&mut fast, &fe), observe(&mut slow, &se));
        if a != b {
            let line = a.lines().zip(b.lines()).position(|(x, y)| x != y).unwrap_or(0);
            panic!(
                "step {step} (byte {pos}): fast path differs\nfast: {}\nslow: {}",
                a.lines().nth(line).unwrap_or(""),
                b.lines().nth(line).unwrap_or("")
            );
        }
        step += 1;
    }
}

fn differential(seed: u64, budget: Duration, max_cases: usize) -> usize {
    let corpus = corpus();
    let mut rng = Rng(seed);
    let started = Instant::now();
    let mut cases = 0;
    while cases < max_cases && started.elapsed() < budget {
        let data = if rng.below(3) == 0 {
            soup(&mut rng)
        } else {
            mutate(&corpus[rng.below(corpus.len())], &corpus, &mut rng)
        };
        let case_seed = rng.next();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_pair(&data, &mut Rng(case_seed))));
        if let Err(e) = result {
            let path = std::env::temp_dir().join(format!("ferma-diff-{seed}-{cases}.bytes"));
            std::fs::write(&path, &data).unwrap();
            let msg = e.downcast_ref::<String>().cloned().unwrap_or_default();
            panic!("case {cases} (seed {seed}, case seed {case_seed}); input saved to {}\n{msg}", path.display());
        }
        cases += 1;
    }
    cases
}

#[test]
fn fast_path_matches_the_parser() {
    differential(2, Duration::from_secs(3600), 2000);
}

#[test]
#[ignore = "long run: FERMA_FUZZ_SECS=600 cargo test -p ferma-core --test fuzz differential_long -- --ignored"]
fn differential_long() {
    let secs = std::env::var("FERMA_FUZZ_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let seed = std::env::var("FERMA_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64
    });
    eprintln!("differential seed {seed}");
    let cases = differential(seed, Duration::from_secs(secs), usize::MAX);
    eprintln!("differential: {cases} cases in {secs} s");
}

fn fails(data: &[u8], cols: usize, rows: usize, history: usize) -> bool {
    std::panic::catch_unwind(|| {
        let mut t = Terminal::new(cols, rows, Config { max_history: history, ..Config::default() });
        t.advance(data, &mut NoScrollback);
        check(&t, "whole input");
    })
    .is_err()
}

/// Finds a size at which the whole input fails without resizes, then removes
/// byte ranges while it still fails.
#[test]
#[ignore = "tool; see the module comment"]
fn minimize() {
    let path = std::env::var("FERMA_FUZZ_MIN").expect("FERMA_FUZZ_MIN=<file>");
    let mut data = std::fs::read(path).unwrap();
    std::panic::set_hook(Box::new(|_| {}));
    let sizes = (1..121).flat_map(|c| [1, 2, 3, 5, 10, 24, 40].into_iter().flat_map(move |r| [(c, r, 0), (c, r, 100)]));
    let found = sizes.into_iter().find(|&(c, r, h)| fails(&data, c, r, h));
    let Some((cols, rows, history)) = found else {
        drop(std::panic::take_hook());
        panic!("the whole input does not fail at any tried size; the failure needs resizes or chunking");
    };
    let mut chunk = data.len() / 2;
    while chunk >= 1 {
        let mut i = 0;
        while i < data.len() {
            let mut shorter = data.clone();
            shorter.drain(i..(i + chunk).min(data.len()));
            if fails(&shorter, cols, rows, history) {
                data = shorter;
            } else {
                i += chunk;
            }
        }
        chunk /= 2;
    }
    drop(std::panic::take_hook());
    eprintln!("{cols}x{rows}, history {history}: {:?}", String::from_utf8_lossy(&data));
    let _ = fails(&data, cols, rows, history);
}
