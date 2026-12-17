//! Replays raw output recorded from real programs (scripts/record.py) and compares
//! the resulting screen with a reviewed snapshot in tests/fixtures/<name>.snap.
//!
//! A new or changed snapshot is written with FERMA_BLESS=1 and must be read
//! line by line before it is committed: the snapshot is the expected screen.

mod common;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use common::term;
use ferma_core::{Attrs, Cell, CellKind, ColorKind, Modes, NoScrollback, Style, Terminal, UnderlineStyle};

const COLS: usize = 100;
const ROWS: usize = 30;
const HISTORY_TAIL: usize = 5;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn replay(bytes: &[u8], chunk: usize) -> Terminal {
    let mut t = term(COLS, ROWS);
    for part in bytes.chunks(chunk) {
        t.advance(part, &mut NoScrollback);
        t.clear_responses();
    }
    t
}

fn color(c: ferma_core::Color) -> String {
    match c.kind() {
        ColorKind::Default => "default".into(),
        ColorKind::Indexed(i) => format!("{i}"),
        ColorKind::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
    }
}

fn describe(s: &Style) -> String {
    let mut parts = Vec::new();
    if s.fg != ferma_core::Color::DEFAULT {
        parts.push(format!("fg={}", color(s.fg)));
    }
    if s.bg != ferma_core::Color::DEFAULT {
        parts.push(format!("bg={}", color(s.bg)));
    }
    if s.underline_color != ferma_core::Color::DEFAULT {
        parts.push(format!("ul={}", color(s.underline_color)));
    }
    for (flag, name) in [
        (Attrs::BOLD, "bold"),
        (Attrs::DIM, "dim"),
        (Attrs::ITALIC, "italic"),
        (Attrs::BLINK, "blink"),
        (Attrs::INVERSE, "inverse"),
        (Attrs::HIDDEN, "hidden"),
        (Attrs::STRIKE, "strike"),
    ] {
        if s.attrs.contains(flag) {
            parts.push(name.into());
        }
    }
    if s.attrs.underline() != UnderlineStyle::None {
        parts.push(format!("underline={:?}", s.attrs.underline()).to_lowercase());
    }
    parts.join(" ")
}

fn row_text(t: &Terminal, cells: &[Cell]) -> String {
    let mut s = String::new();
    ferma_core::cells_to_text(cells, t.graphemes(), &mut s);
    s.trim_end().to_string()
}

/// Runs of equal non-default attribute in one row: "start..end value".
fn runs(cells: &[Cell], value: impl Fn(Cell) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut x = 0;
    while x < cells.len() {
        let v = value(cells[x]);
        let start = x;
        while x < cells.len() && value(cells[x]) == v {
            x += 1;
        }
        if let Some(v) = v {
            out.push(format!("{start}..{x} {v}"));
        }
    }
    out
}

fn render(t: &Terminal) -> String {
    let mut s = String::new();
    let c = t.cursor();
    let modes: Vec<&str> = [
        (Modes::ALT_SCREEN, "alt-screen"),
        (Modes::APP_CURSOR, "app-cursor"),
        (Modes::APP_KEYPAD, "app-keypad"),
        (Modes::AUTOWRAP, "autowrap"),
        (Modes::ORIGIN, "origin"),
        (Modes::INSERT, "insert"),
        (Modes::BRACKETED_PASTE, "bracketed-paste"),
        (Modes::FOCUS_EVENTS, "focus-events"),
        (Modes::SYNC_OUTPUT, "sync-output"),
        (Modes::MOUSE_CLICK, "mouse-click"),
        (Modes::MOUSE_DRAG, "mouse-drag"),
        (Modes::MOUSE_MOTION, "mouse-motion"),
        (Modes::MOUSE_SGR, "mouse-sgr"),
    ]
    .into_iter()
    .filter(|(m, _)| t.modes().contains(*m))
    .map(|(_, n)| n)
    .collect();
    writeln!(s, "size {}x{}", t.cols(), t.rows()).unwrap();
    writeln!(s, "cursor {},{} visible={} shape={:?}", c.x, c.y, c.visible, c.shape).unwrap();
    writeln!(s, "modes {}", modes.join(" ")).unwrap();
    writeln!(s, "kitty-keyboard {}", t.kitty_keyboard_flags()).unwrap();
    writeln!(s, "history {} rows", t.history_len()).unwrap();
    let h = t.history_len();
    for i in h.saturating_sub(HISTORY_TAIL)..h {
        writeln!(s, "h{:>4}|{}", i, row_text(t, t.history_row(i))).unwrap();
    }
    s.push_str("--- screen\n");
    for y in 0..t.rows() {
        let wrap = if t.row_flags(y).contains(ferma_core::RowFlags::WRAPPED) { "+" } else { "|" };
        writeln!(s, "{y:>4}{wrap}{}", row_text(t, t.row(y))).unwrap();
    }
    s.push_str("--- styles\n");
    for y in 0..t.rows() {
        let r = runs(t.row(y), |cell| {
            let st = t.styles().get(cell.style());
            (*st != Style::default()).then(|| describe(st))
        });
        if !r.is_empty() {
            writeln!(s, "{y:>4} {}", r.join(", ")).unwrap();
        }
    }
    s.push_str("--- links\n");
    for y in 0..t.rows() {
        let r = runs(t.row(y), |cell| t.links().get(cell.link()).map(|l| l.uri.to_string()));
        if !r.is_empty() {
            writeln!(s, "{y:>4} {}", r.join(", ")).unwrap();
        }
    }
    s.push_str("--- wide\n");
    for y in 0..t.rows() {
        let wide: Vec<String> = t
            .row(y)
            .iter()
            .enumerate()
            .filter(|(_, c)| c.kind() == CellKind::Wide)
            .map(|(x, _)| x.to_string())
            .collect();
        if !wide.is_empty() {
            writeln!(s, "{y:>4} {}", wide.join(" ")).unwrap();
        }
    }
    s
}

#[test]
fn recorded_programs_match_snapshots() {
    let bless = std::env::var_os("FERMA_BLESS").is_some();
    let mut names: Vec<String> = std::fs::read_dir(fixtures())
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".bytes").map(str::to_string))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no recordings in tests/fixtures");
    let mut failures = Vec::new();
    for name in &names {
        let bytes = std::fs::read(fixtures().join(format!("{name}.bytes"))).unwrap();
        let got = render(&replay(&bytes, usize::MAX));
        // Read boundaries anywhere must not change the result.
        for chunk in [1, 3, 64, 4096] {
            let split = render(&replay(&bytes, chunk));
            assert!(split == got, "{name}: feeding by {chunk} bytes gives a different screen");
        }
        let snap = fixtures().join(format!("{name}.snap"));
        if bless {
            std::fs::write(&snap, &got).unwrap();
            continue;
        }
        match std::fs::read_to_string(&snap) {
            Ok(want) if want == got => {}
            Ok(want) => {
                let line = want.lines().zip(got.lines()).position(|(a, b)| a != b).unwrap_or(0);
                failures.push(format!(
                    "{name}: differs from line {}\n  want: {:?}\n  got:  {:?}",
                    line + 1,
                    want.lines().nth(line).unwrap_or(""),
                    got.lines().nth(line).unwrap_or("")
                ));
            }
            Err(_) => failures.push(format!("{name}: no snapshot; run with FERMA_BLESS=1 and review it")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn cargo_tells_its_progress() {
    // FR-TAB-17: cargo with term.progress.term-integration: none, 0 of 1 while it builds, none
    // again; no message of it is taken for a notification.
    use ferma_core::{Event, Progress};
    let bytes = std::fs::read(fixtures().join("cargo-progress.bytes")).unwrap();
    let mut t = term(COLS, ROWS);
    t.advance(&bytes, &mut NoScrollback);
    let told: Vec<Event> = t.drain_events().collect();
    // One read: the last word of it.
    assert_eq!(told, [Event::Progress(Progress::None)]);
    // As it came, a little at a time.
    let mut t = term(COLS, ROWS);
    let mut told: Vec<Event> = Vec::new();
    for b in bytes.chunks(7) {
        t.advance(b, &mut NoScrollback);
        told.extend(t.drain_events());
    }
    told.dedup();
    assert_eq!(told, [Progress::None, Progress::Share(0), Progress::None].map(Event::Progress));
}
