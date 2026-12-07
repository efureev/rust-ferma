//! FR-IN-10, FR-IN-11: links in recordings of real tools (crates/ferma-core/tests/fixtures,
//! made by scripts/record.py): every place in a file they print is found, with its line and
//! column, and the text that is underlined is just that place.

use std::path::Path;

use ferma_app::links::{Line, Target, find};
use ferma_core::{Config, NoScrollback, Terminal};
use ferma_proto::{FrameReader, Mirror, Msg, TableMark, ViewInfo, encode_screen};

fn mirror_of(name: &str) -> Mirror {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ferma-core/tests/fixtures").join(format!("{name}.bytes"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    // The size scripts/record.py records at.
    let mut t = Terminal::new(100, 30, Config::default());
    t.advance(&bytes, &mut NoScrollback);
    let mut out = Vec::new();
    encode_screen(&mut out, 1, &t, 0, ViewInfo::hot(&t, 0), 0..0, true, &mut TableMark::default());
    let mut reader = FrameReader::default();
    reader.read_from(&mut &out[..]).unwrap();
    let (kind, payload) = reader.next_frame().unwrap().unwrap();
    let Msg::Screen(u) = Msg::decode(kind, payload).unwrap() else { panic!("a screen") };
    let mut m = Mirror::default();
    m.apply(&u).unwrap();
    m
}

/// Every link the pointer finds anywhere on the screen: the text underlined and the target.
fn links(name: &str) -> Vec<(String, Target)> {
    let m = mirror_of(name);
    let mut out: Vec<(String, Target)> = Vec::new();
    for row in 0..m.rows {
        let line = Line::at(&m, row);
        for col in 0..m.cols {
            let Some((r, t)) = line.offset(row, col).and_then(|at| find(&line.text, at)) else { continue };
            let found = (line.text[r].to_string(), t);
            if !out.contains(&found) {
                out.push(found);
            }
        }
    }
    out
}

fn place(path: &str, line: Option<u32>, column: Option<u32>) -> Target {
    Target::Path { path: path.into(), line, column }
}

fn has(found: &[(String, Target)], text: &str, target: Target) -> bool {
    found.iter().any(|(s, t)| s == text && *t == target)
}

#[test]
fn rustc_errors_through_cargo() {
    let found = links("cargo-error");
    assert!(has(&found, "src/main.rs:4:18", place("src/main.rs", Some(4), Some(18))), "{found:#?}");
}

#[test]
fn tsc_in_both_formats() {
    let found = links("tsc-error");
    assert!(has(&found, "app.ts:1:7", place("app.ts", Some(1), Some(7))), "{found:#?}");
    assert!(has(&found, "app.ts(1,7)", place("app.ts", Some(1), Some(7))), "{found:#?}");
    assert!(has(&found, "app.ts:1", place("app.ts", Some(1), None)), "{found:#?}");
}

#[test]
fn pytest_and_python_tracebacks() {
    let found = links("pytest-fail");
    assert!(has(&found, "test_calc.py:5", place("test_calc.py", Some(5), None)), "{found:#?}");
    // "FAILED test_calc.py::test_add": the file, not the test id.
    assert!(has(&found, "test_calc.py", place("test_calc.py", None, None)), "{found:#?}");
    // Absolute paths: "--tb=line" prints "path:5", Python 'File "path", line 3'.
    let traceback = |file: &str, line: u32| {
        found.iter().any(|(s, t)| {
            s.starts_with("/private/tmp/calc-")
                && matches!(t, Target::Path { path, line: Some(l), column: None } if path.ends_with(file) && *l == line)
        })
    };
    assert!(traceback("/test_calc.py", 5), "{found:#?}");
    assert!(traceback("/crash.py", 3) && traceback("/calc.py", 2), "{found:#?}");
}

#[test]
fn an_answer_of_claude_code() {
    let found = links("claude-paths");
    assert!(has(&found, "src/math.rs:1", place("src/math.rs", Some(1), None)), "{found:#?}");
    // The folder in the banner of Claude Code.
    assert!(found.iter().any(|(s, _)| s.starts_with("/private/tmp/calc-")), "{found:#?}");
}

#[test]
fn a_frame_of_claude_code_gives_no_false_urls() {
    // Its one link is OSC 8 under the text "Security guide" (the window opens that one from
    // the cell); the frame and the text around it are no URL.
    let found = links("claude-start");
    assert!(!found.iter().any(|(_, t)| matches!(t, Target::Url(_))), "{found:#?}");
}
