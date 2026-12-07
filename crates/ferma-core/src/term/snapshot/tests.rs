use std::fmt::Write as _;

use super::super::{Config, Cursor, NoScrollback, Saved, State, Terminal};
use crate::cell::CellKind;
use crate::grid::Grid;

/// Everything a program or the window can tell about a terminal, by value: styles and
/// links resolved through their tables (ids differ after a restore), erased cells by
/// style only (their link is not kept, see the module notes).
fn observe(t: &Terminal) -> String {
    let st = &t.st;
    let mut o = String::new();
    let _ = writeln!(o, "{}x{} first {} hist {}", st.cols, st.rows, st.primary.first_abs(), st.primary.history_len());
    grid(&mut o, st, "primary", &st.primary, st.primary.history_len() + st.rows);
    if let Some(alt) = &st.alt {
        grid(&mut o, st, "alt", alt, st.rows);
    }
    cursor(&mut o, st, "cur", &st.cur);
    saved(&mut o, st, "saved primary", &st.saved_primary);
    saved(&mut o, st, "saved alt", &st.saved_alt);
    let _ = writeln!(
        o,
        "modes {:#x} shape {:?} region {}..{}",
        st.modes.raw(),
        st.cursor_shape,
        st.scroll_top,
        st.scroll_bottom
    );
    let tabs: Vec<usize> = st.tabs.iter().enumerate().filter(|(_, t)| **t).map(|(i, _)| i).collect();
    let _ = writeln!(o, "tabs {tabs:?} charsets {:?} last {:?}", st.charsets, st.last_char);
    for (i, k) in st.kitty.iter().enumerate() {
        let _ = writeln!(o, "kitty {i}: {} {:?}", k.current, &k.stack[..k.len]);
    }
    o
}

fn grid(o: &mut String, st: &State, name: &str, g: &Grid, n: usize) {
    for i in 0..n {
        let _ = write!(o, "{name} {i} {:?}:", g.flags(i));
        for c in g.row(i) {
            let text = match c.grapheme_index() {
                Some(x) => st.graphemes.get(x).to_string(),
                None => c.char().map(String::from).unwrap_or_default(),
            };
            let link = if text.is_empty() { None } else { st.links.get(c.link()).filter(|_| c.link() != 0) };
            let kind = match c.kind() {
                CellKind::Narrow => "",
                CellKind::Wide => "W",
                CellKind::WideTail => "T",
            };
            let _ = write!(o, " [{kind}{text:?} {:?} {link:?}]", st.styles.get(c.style()));
        }
        o.push('\n');
    }
}

fn cursor(o: &mut String, st: &State, name: &str, c: &Cursor) {
    let link = st.links.get(c.pen.link).filter(|_| c.pen.link != 0);
    let _ = writeln!(o, "{name} {},{} wrap {} pen {:?} {link:?}", c.x, c.y, c.pending_wrap, c.pen.style);
}

fn saved(o: &mut String, st: &State, name: &str, s: &Option<Saved>) {
    match s {
        None => {
            let _ = writeln!(o, "{name} none");
        }
        Some(s) => {
            cursor(o, st, name, &s.cursor);
            let _ = writeln!(o, "{name} origin {} charsets {:?}", s.origin, s.charsets);
        }
    }
}

const PIECES: &[&str] = &[
    "hello ",
    "world",
    "x",
    "  ",
    "привет ",
    "\u{4e16}\u{754c}",
    "\u{1f600}",
    "e\u{301}",
    "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
    "\u{2764}\u{fe0f}",
    "\u{301}",
    "\u{200d}",
    "\u{1f4bb}",
    "\r\n",
    "\r\n",
    "\n",
    "\r",
    "\t",
    "\x08",
    "\x1b[1;31m",
    "\x1b[38;2;10;20;30;48;5;200m",
    "\x1b[4:3;58;5;9m",
    "\x1b[7;9m",
    "\x1b[0m",
    "\x1b[44m",
    "\x1b]8;id=a;https://example.com/a\x1b\\",
    "\x1b]8;;https://example.com/b\x07",
    "\x1b]8;;\x1b\\",
    "\x1b[3;5H",
    "\x1b[H",
    "\x1b[10;40H",
    "\x1b[2A",
    "\x1b[3C",
    "\x1b[K",
    "\x1b[1K",
    "\x1b[2J",
    "\x1b[J",
    "\x1b[3X",
    "\x1b[2@",
    "\x1b[2P",
    "\x1b[L",
    "\x1b[M",
    "\x1b[S",
    "\x1b[T",
    "\x1b[2;5r",
    "\x1b[r",
    "\x1b[?6h",
    "\x1b[?6l",
    "\x1b[4h",
    "\x1b[4l",
    "\x1b[?7l",
    "\x1b[?7h",
    "\x1b[?1049h",
    "\x1b[?1049l",
    "\x1b[?1047h",
    "\x1b[?47l",
    "\x1b7",
    "\x1b8",
    "\x1b(0lqqk\x1b(B",
    "\x1b)0\x0eqx\x0f",
    "\x1bH",
    "\x1b[g",
    "\x1b[3g",
    "\x1b[5 q",
    "\x1b[2 q",
    "\x1b[?12l",
    "\x1b[?25l",
    "\x1b[?25h",
    "\x1b[>1u",
    "\x1b[>5u",
    "\x1b[<u",
    "\x1b[?1h",
    "\x1b[?1000;1006h",
    "\x1b[?2004h",
    "\x1b[3b",
    "\x1bD",
    "\x1bM",
    "\x1bE",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn output(&mut self, pieces: usize) -> Vec<u8> {
        (0..pieces).flat_map(|_| PIECES[self.below(PIECES.len())].bytes()).collect()
    }
}

fn case(rng: &mut Rng) -> Result<(), String> {
    let (cols, rows) = (1 + rng.below(30), 1 + rng.below(10));
    let config = Config { max_history: rng.below(40), ..Config::default() };
    let mut a = Terminal::new(cols, rows, config.clone());
    let n = 1 + rng.below(300);
    a.advance(&rng.output(n), &mut NoScrollback);
    let snap = a.snapshot();
    let mut b = Terminal::restore(config, &snap, &mut NoScrollback).ok_or("the snapshot did not restore")?;
    if observe(&a) != observe(&b) {
        return Err(format!("{cols}x{rows} after restore:\n{}", diff(&observe(&a), &observe(&b))));
    }
    // And they go on alike.
    let n = 1 + rng.below(100);
    let more = rng.output(n);
    a.advance(&more, &mut NoScrollback);
    b.advance(&more, &mut NoScrollback);
    if observe(&a) != observe(&b) {
        return Err(format!("{cols}x{rows} after more output:\n{}", diff(&observe(&a), &observe(&b))));
    }
    Ok(())
}

fn diff(a: &str, b: &str) -> String {
    a.lines()
        .zip(b.lines())
        .filter(|(x, y)| x != y)
        .take(4)
        .map(|(x, y)| format!("- {x}\n+ {y}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_restored_terminal_is_the_same_terminal() {
    // FR-SES-10: a session handed to a new fermad looks and behaves as before.
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for i in 0..3000 {
        if let Err(e) = case(&mut rng) {
            panic!("case {i}: {e}");
        }
    }
}

/// `FERMA_FUZZ_SECS=600 cargo test --release -p ferma-core --lib snapshot_long -- --ignored`
#[test]
#[ignore]
fn snapshot_long() {
    let secs: u64 = std::env::var("FERMA_FUZZ_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let seed: u64 = std::env::var("FERMA_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x5eed_1234_abcd);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut rng = Rng(seed | 1);
    let mut n = 0u64;
    while std::time::Instant::now() < end {
        if let Err(e) = case(&mut rng) {
            panic!("case {n} (seed {seed}): {e}");
        }
        n += 1;
    }
    eprintln!("{n} cases");
}

#[test]
fn a_foreign_snapshot_is_refused() {
    let config = Config::default();
    assert!(Terminal::restore(config.clone(), b"", &mut NoScrollback).is_none());
    assert!(Terminal::restore(config.clone(), b"FRMS\x63", &mut NoScrollback).is_none());
    let mut snap = Terminal::new(10, 3, config.clone()).snapshot();
    snap.truncate(snap.len() - 3);
    assert!(Terminal::restore(config, &snap, &mut NoScrollback).is_none(), "a cut snapshot");
}

#[test]
fn real_programs_survive_a_restore_anywhere() {
    // FR-SES-10 on recorded output of vim, less, top, git, Claude Code: a snapshot taken
    // between reads at rest, restored, then the rest of the recording on both.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "bytes") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        for part in 1..8 {
            let config = Config { max_history: 200, ..Config::default() };
            let mut a = Terminal::new(100, 30, config.clone());
            let mut at = bytes.len() * part / 8;
            a.advance(&bytes[..at], &mut NoScrollback);
            // Read on until the parser is at rest, as fermad does before a hand-over.
            while !a.at_rest() && at < bytes.len() {
                a.advance(&bytes[at..at + 1], &mut NoScrollback);
                at += 1;
            }
            let mut b = Terminal::restore(config, &a.snapshot(), &mut NoScrollback).unwrap();
            let name = path.file_name().unwrap().to_string_lossy();
            assert_eq!(observe(&a), observe(&b), "{name} at {at}");
            a.advance(&bytes[at..], &mut NoScrollback);
            b.advance(&bytes[at..], &mut NoScrollback);
            assert!(observe(&a) == observe(&b), "{name} at {at}, then the rest:\n{}", diff(&observe(&a), &observe(&b)));
            checked += 1;
        }
    }
    assert!(checked >= 7 * 7, "{checked} snapshots of the recordings");
}
