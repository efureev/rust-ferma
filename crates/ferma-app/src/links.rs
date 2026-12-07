//! Links in the output (FR-IN-10, FR-IN-11): URLs and paths of files found in the text of
//! a logical line under the pointer while Cmd is held. Nothing here runs without Cmd.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use ferma_core::{CellKind, RowFlags};
use ferma_proto::Mirror;

/// What a piece of text points at, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    /// A path, relative or absolute, and a place in the file when one follows it.
    Path {
        path: String,
        line: Option<u32>,
        column: Option<u32>,
    },
}

/// A logical line on the screen: rows joined by soft wraps, as text, and the cell of
/// every character.
pub struct Line {
    pub text: String,
    /// Byte offset in `text`, view row, column and width of each cell with a character.
    cells: Vec<(usize, usize, usize, usize)>,
}

/// Rows of one logical line looked at, either way from the pointer.
const MAX_ROWS: usize = 64;

impl Line {
    /// The logical line through view row `row`, within the screen.
    pub fn at(m: &Mirror, row: usize) -> Line {
        let mut text = String::new();
        let mut cells = Vec::new();
        if row >= m.rows {
            return Line { text, cells };
        }
        let mut top = row;
        while top > 0 && row - top < MAX_ROWS && m.row_flags(top - 1).contains(RowFlags::WRAPPED) {
            top -= 1;
        }
        let mut bottom = row;
        while bottom + 1 < m.rows && bottom - row < MAX_ROWS && m.row_flags(bottom).contains(RowFlags::WRAPPED) {
            bottom += 1;
        }
        for y in top..=bottom {
            let flags = m.row_flags(y);
            // The padding after a wide character that went on to the next row is not text.
            let spill = flags.contains(RowFlags::WRAPPED) && flags.contains(RowFlags::SPILL);
            let n = if spill { m.cols.saturating_sub(1) } else { m.cols };
            for (x, &cell) in m.row(y).iter().enumerate().take(n) {
                if cell.kind() == CellKind::WideTail {
                    continue;
                }
                let width = if cell.kind() == CellKind::Wide { 2 } else { 1 };
                cells.push((text.len(), y, x, width));
                if cell.is_empty() {
                    text.push(' ');
                } else {
                    m.text(cell, &mut text);
                }
            }
        }
        Line { text, cells }
    }

    /// Byte offset of the character in the cell at `row`, `col` (a wide character's
    /// second cell counts as the character).
    pub fn offset(&self, row: usize, col: usize) -> Option<usize> {
        self.cells.iter().find(|c| c.1 == row && c.2 <= col && col < c.2 + c.3).map(|c| c.0)
    }

    /// The first and the last cell (view row, column) of a byte range of the text.
    pub fn cells_of(&self, r: Range<usize>) -> Option<((usize, usize), (usize, usize))> {
        let first = self.cells.iter().find(|c| c.0 >= r.start)?;
        let last = self.cells.iter().rev().find(|c| c.0 < r.end)?;
        (first.0 < r.end).then_some(((first.1, first.2), (last.1, last.2 + last.3 - 1)))
    }
}

/// The link whose text covers byte `at` of `text`: a URL, or else something that looks
/// like a path. Whether the path exists is for [`resolve`] to say.
pub fn find(text: &str, at: usize) -> Option<(Range<usize>, Target)> {
    if at >= text.len() || !text.is_char_boundary(at) {
        return None;
    }
    url_at(text, at).or_else(|| path_at(text, at))
}

const SCHEMES: [&str; 4] = ["https://", "http://", "file://", "mailto:"];

fn url_char(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && !"<>\"'`{}|\\^".contains(c)
        // Box drawing and blocks: the frames of TUIs (Claude Code) around a URL.
        && !('\u{2500}'..='\u{259f}').contains(&c)
}

fn url_at(text: &str, at: usize) -> Option<(Range<usize>, Target)> {
    // The URL under `at` is the one that starts last at or before it: one look per scheme,
    // so the time grows with the line, not with how many schemes it repeats.
    let mut best: Option<Range<usize>> = None;
    for scheme in SCHEMES {
        // A scheme is ASCII: one that starts at or before `at` ends at a character boundary there.
        let mut limit = text.floor_char_boundary(at + scheme.len());
        // "xhttps://" is not a URL that starts at "h": the one before it may be.
        let start = loop {
            let Some(s) = text[..limit].rfind(scheme) else { break None };
            if !text[..s].chars().next_back().is_some_and(|c| c.is_alphanumeric()) {
                break Some(s);
            }
            limit = s;
        };
        let Some(start) = start else { continue };
        let end = url_end(text, start, scheme.len());
        if end > start + scheme.len() && at < end && best.as_ref().is_none_or(|b| start > b.start) {
            best = Some(start..end);
        }
    }
    best.map(|r| (r.clone(), Target::Url(text[r].to_string())))
}

/// Where a URL ends: the first character a URL cannot have, then without the punctuation of
/// the sentence around it and without closing brackets it did not open.
fn url_end(text: &str, start: usize, scheme: usize) -> usize {
    let rest = &text[start..];
    let mut end = start + rest.char_indices().find(|&(_, c)| !url_char(c)).map_or(rest.len(), |(i, _)| i);
    let body = &text[start + scheme..end];
    let count = |c: char| body.chars().filter(|&x| x == c).count();
    let (mut round, mut square) =
        (count('(') as isize - count(')') as isize, count('[') as isize - count(']') as isize);
    while let Some(last) = text[start + scheme..end].chars().next_back() {
        match last {
            '.' | ',' | ':' | ';' | '!' | '?' => {}
            ')' if round < 0 => round += 1,
            ']' if square < 0 => square += 1,
            _ => break,
        }
        end -= last.len_utf8();
    }
    end
}

fn path_char(c: char) -> bool {
    c.is_alphanumeric() || "_-./~+@%:".contains(c)
}

fn digits(s: &str) -> Option<(u32, usize)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 || n > 9 {
        return None;
    }
    Some((s[..n].parse().ok()?, n))
}

fn path_at(text: &str, at: usize) -> Option<(Range<usize>, Target)> {
    if !text[at..].chars().next().is_some_and(path_char) {
        return None;
    }
    let mut start = text[..at].char_indices().rev().take_while(|&(_, c)| path_char(c)).last().map_or(at, |(i, _)| i);
    let mut end = at + text[at..].char_indices().find(|&(_, c)| !path_char(c)).map_or(text.len() - at, |(i, _)| i);
    while text[start..end].starts_with(':') {
        start += 1;
    }
    // The end of a sentence or of a "file:12:" is not part of the path.
    while end > start && (text[..end].ends_with(':') || text[..end].ends_with('.')) {
        end -= 1;
    }
    let colon = text[start..end].find(':').map_or(end, |i| start + i);
    let path = &text[start..colon];
    if !path.chars().any(char::is_alphanumeric) {
        return None;
    }
    // A place in the file: "path:12", "path:12:5" (rustc, cargo, grep, pytest, tsc --pretty),
    // "path(12,5)" (tsc), "File "path", line 12" (Python).
    let (mut line, mut column, mut stop) = (None, None, colon);
    if let Some((l, n)) = text[colon..].strip_prefix(':').and_then(digits) {
        line = Some(l);
        stop = colon + 1 + n;
        if let Some((c, n)) = text[stop..].strip_prefix(':').and_then(digits) {
            column = Some(c);
            stop += 1 + n;
        }
    } else if colon == end {
        let after = &text[end..];
        if let Some((l, n)) = after.strip_prefix('(').and_then(digits) {
            let mut i = 1 + n;
            let mut c = None;
            if let Some((v, m)) = after[i..].strip_prefix(',').and_then(digits) {
                c = Some(v);
                i += 1 + m;
            }
            if after[i..].starts_with(')') {
                (line, column, stop) = (Some(l), c, end + i + 1);
            }
        } else if let Some((l, _)) = after.strip_prefix("\", line ").and_then(digits) {
            line = Some(l);
        }
    }
    // A word is a path when it looks like one: a folder, an extension or a place in it.
    if !(path.contains('/') || path.chars().skip(1).any(|c| c == '.') || line.is_some()) || at >= stop {
        return None;
    }
    Some((start..stop, Target::Path { path: path.to_string(), line, column }))
}

/// Folders above a folder in which a relative path is looked for: cargo prints paths from
/// the workspace root, which may be above the folder the command ran in.
const DEPTH: usize = 8;

/// The file or folder a path from the output names, as an absolute path: an absolute path,
/// `~/`, or a path relative to one of `bases` or to a folder above it (git's `a/` and `b/`
/// may be dropped). None when nothing there exists.
pub fn resolve(path: &str, bases: &[PathBuf], home: Option<&Path>, automounts: &[PathBuf]) -> Option<PathBuf> {
    let on_this_mac = |p: &Path| on_this_mac(p, automounts);
    let found = if let Some(rest) = path.strip_prefix("~/") {
        on_this_mac(&home?.join(rest)).filter(|p| p.exists())
    } else if Path::new(path).is_absolute() {
        on_this_mac(Path::new(path)).filter(|p| p.exists())
    } else {
        let bare = path.strip_prefix("a/").or_else(|| path.strip_prefix("b/"));
        let tries: Vec<&str> = std::iter::once(path).chain(bare).collect();
        bases
            .iter()
            .flat_map(|b| b.ancestors().take(DEPTH))
            .find_map(|dir| tries.iter().filter_map(|t| on_this_mac(&dir.join(t))).find(|p| p.exists()))
    }?;
    std::fs::canonicalize(found).ok()
}

/// Folders macOS may mount on first access even when they are not mounted now.
const AUTOMOUNTS: [&str; 4] = ["/net", "/Network", "/home", "/private/net"];

/// The path with `.` and `..` worked out from its text; None under a folder that autofs
/// mounts on first access (`automounts`, and the usual ones): a path a program prints must
/// not make the window reach out to a host, and wait for it, when the pointer passes over it.
/// The file system ignores case, and `/System/Volumes/Data` holds the same folders.
fn on_this_mac(p: &Path, automounts: &[PathBuf]) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    // Case first, then the data volume: "/system/volumes/data/NET" is "/net" too.
    let fold = |p: &Path| {
        let s = p.to_string_lossy().to_lowercase();
        match s.strip_prefix("/system/volumes/data") {
            Some("") => "/".to_string(),
            Some(rest) if rest.starts_with('/') => rest.to_string(),
            _ => s,
        }
    };
    let here = fold(&out);
    let under = |root: &Path| {
        let root = fold(root);
        here == root || here.starts_with(&format!("{}/", root.trim_end_matches('/')))
    };
    let remote = AUTOMOUNTS.iter().map(Path::new).chain(automounts.iter().map(PathBuf::as_path)).any(under);
    (!remote).then_some(out)
}

/// The command that opens `file` at a line and column: the `editor` setting with
/// {file}, {line} and {column} put in (1 when the output gave none; the file goes last when
/// the setting has no {file}), or the default text editor of macOS without one.
pub fn editor_command(editor: &str, file: &Path, line: Option<u32>, column: Option<u32>) -> Vec<String> {
    let file = file.to_string_lossy();
    let mut argv = ferma_config::split_command(editor);
    if argv.is_empty() {
        return vec!["/usr/bin/open".into(), "-t".into(), file.into_owned()];
    }
    let has_file = argv.iter().any(|a| a.contains("{file}"));
    let (line, column) = (line.unwrap_or(1).to_string(), column.unwrap_or(1).to_string());
    // One pass: braces in the path itself stay as they are.
    let fill = |a: &str| {
        let mut out = String::new();
        let mut rest = a;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let (put, len) = if rest.starts_with("{file}") {
                (&*file, 6)
            } else if rest.starts_with("{line}") {
                (line.as_str(), 6)
            } else if rest.starts_with("{column}") {
                (column.as_str(), 8)
            } else {
                ("{", 1)
            };
            out.push_str(put);
            rest = &rest[len..];
        }
        out + rest
    };
    for a in &mut argv {
        *a = fill(a);
    }
    if !has_file {
        argv.push(file.into_owned());
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(text: &str, needle: &str) -> Option<(String, Target)> {
        let at = text.find(needle).expect("needle in text");
        find(text, at).map(|(r, t)| (text[r].to_string(), t))
    }

    fn path(p: &str, line: Option<u32>, column: Option<u32>) -> Target {
        Target::Path { path: p.into(), line, column }
    }

    #[test]
    fn places_in_files_as_compilers_and_tools_print_them() {
        // FR-IN-11: cargo and rustc, tsc in both formats, pytest, Python, grep -n, git diff.
        let cases = [
            (
                "  --> crates/ferma-core/src/term.rs:120:5",
                "term",
                "crates/ferma-core/src/term.rs:120:5",
                path("crates/ferma-core/src/term.rs", Some(120), Some(5)),
            ),
            ("error: src/a.ts(12,5): error TS2322", "a.ts", "src/a.ts(12,5)", path("src/a.ts", Some(12), Some(5))),
            ("src/a.ts:12:5 - error TS2322: Type", "src", "src/a.ts:12:5", path("src/a.ts", Some(12), Some(5))),
            ("tests/test_x.py:42: AssertionError", "42", "tests/test_x.py:42", path("tests/test_x.py", Some(42), None)),
            (
                "  File \"/work/app/main.py\", line 7, in <module>",
                "main",
                "/work/app/main.py",
                path("/work/app/main.py", Some(7), None),
            ),
            ("src/lib.rs:3:fn main() {", "lib", "src/lib.rs:3", path("src/lib.rs", Some(3), None)),
            ("+++ b/docs/roadmap.md", "road", "b/docs/roadmap.md", path("b/docs/roadmap.md", None, None)),
            ("⏺ Update(src/term.rs)", "term", "src/term.rs", path("src/term.rs", None, None)),
            ("see ./README.md.", "READ", "./README.md", path("./README.md", None, None)),
            ("Makefile:12: recipe for target", "Make", "Makefile:12", path("Makefile", Some(12), None)),
            (
                "~/.config/ferma/config.toml",
                "config.toml",
                "~/.config/ferma/config.toml",
                path("~/.config/ferma/config.toml", None, None),
            ),
        ];
        for (text, at, shown, want) in cases {
            assert_eq!(target(text, at), Some((shown.to_string(), want)), "{text}");
        }
    }

    #[test]
    fn words_that_are_not_paths() {
        for (text, at) in [("hello world", "world"), ("error: aborting", "abort"), ("a -- b", "--"), (".. and", "..")] {
            assert_eq!(target(text, at), None, "{text}");
        }
        // Past the place in the file: the rest of a grep line is not the link.
        assert_eq!(target("src/lib.rs:3:fn main()", "fn"), None);
    }

    #[test]
    fn urls_end_where_the_sentence_resumes() {
        // FR-IN-10: plain URLs, without the punctuation and brackets around them.
        let cases = [
            ("see https://example.com/a?b=1&c=2.", "example", "https://example.com/a?b=1&c=2"),
            ("[docs](https://example.com/x_(y)) here", "x_", "https://example.com/x_(y)"),
            ("(https://example.com/path), then", "path", "https://example.com/path"),
            ("│ https://code.claude.com/docs │", "code", "https://code.claude.com/docs"),
            ("<http://localhost:8080/>", "local", "http://localhost:8080/"),
            ("mailto:someone@example.com,", "some", "mailto:someone@example.com"),
            ("file:///Users/x/a.txt", "a.txt", "file:///Users/x/a.txt"),
        ];
        for (text, at, url) in cases {
            assert_eq!(target(text, at), Some((url.to_string(), Target::Url(url.into()))), "{text}");
        }
        // The text before the scheme is no part of it.
        assert_eq!(target("go https://example.com", "go"), None);
        // Review: a scheme glued to a word inside a URL hid the URL around it.
        let glued = "https://archive.example/2023xhttps://y.com/a z";
        assert_eq!(
            target(glued, "y.com"),
            Some((glued[..glued.len() - 2].to_string(), Target::Url(glued[..glued.len() - 2].into())))
        );
        assert_eq!(target("xhttps://example.com", "example").map(|t| t.0), None);
    }

    #[test]
    fn a_path_is_looked_for_above_the_folder_of_the_command() {
        let dir = std::env::temp_dir().join(format!("ferma-links-{}", std::process::id()));
        let sub = dir.join("crates/app");
        std::fs::create_dir_all(sub.join("src")).unwrap();
        std::fs::write(sub.join("src/main.rs"), "").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        let real = std::fs::canonicalize(&dir).unwrap();
        let bases = [sub.clone()];
        let none: &[PathBuf] = &[];
        assert_eq!(resolve("src/main.rs", &bases, None, none), Some(real.join("crates/app/src/main.rs")));
        assert_eq!(resolve("crates/app/src/main.rs", &bases, None, none), Some(real.join("crates/app/src/main.rs")));
        assert_eq!(resolve("b/Cargo.toml", &bases, None, none), Some(real.join("Cargo.toml")));
        assert_eq!(resolve("~/Cargo.toml", &bases, Some(&dir), none), Some(real.join("Cargo.toml")));
        assert_eq!(resolve("src/nothing.rs", &bases, None, none), None);
        // A folder of the project under an automount point is not looked in either.
        assert_eq!(resolve("src/main.rs", &bases, None, &[dir.join("crates")]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn paths_to_folders_mounted_from_the_network_are_not_looked_at() {
        // Security review: hovering over "/net/<host>/..." made the window reach the host;
        // the file system ignores case, and ".." and /System/Volumes/Data lead there too.
        let mounted = [PathBuf::from("/System/Volumes/Data/home"), PathBuf::from("/Network/Servers")];
        for p in [
            "/net/example.com/share/a.rs",
            "/NET/example.com/a.rs",
            "/tmp/../Network/Servers/x",
            "/System/Volumes/Data/net/h/x",
            "/system/volumes/data/NET/h/x",
            "/SYSTEM/Volumes/DATA/home/x",
            "/home/someone/a.rs",
            "/HOME/x",
            "/tmp/a/../../../../net/h/x",
        ] {
            assert_eq!(on_this_mac(Path::new(p), &mounted), None, "{p}");
        }
        assert_eq!(
            on_this_mac(Path::new("/Volumes/dev/./a/../b.rs"), &mounted),
            Some(PathBuf::from("/Volumes/dev/b.rs"))
        );
        assert_eq!(on_this_mac(Path::new("/network-tools/x"), &mounted), Some(PathBuf::from("/network-tools/x")));
        let data_x = Path::new("/System/Volumes/Data-x/net/a");
        assert_eq!(on_this_mac(data_x, &mounted), Some(data_x.to_path_buf()));
    }

    #[test]
    fn any_place_in_any_text_is_safe() {
        // Review: a word starting with a letter of two bytes or more panicked under Cmd.
        let texts = [
            "привет мир, файл.rs:3 école 日本語.txt 👩‍💻/x.py https://пример.рф/путь).",
            "é.é:1 ё/ж:2:3 (日本.ts(1,2)) \"Файл\", line 7 mailto:я@пример.рф",
        ];
        for text in texts {
            for (at, _) in text.char_indices() {
                let _ = find(text, at);
            }
        }
        assert_eq!(target("привет мир", "мир"), None);
        assert_eq!(target("см. отчёт.txt:4", "отчёт"), Some(("отчёт.txt:4".into(), path("отчёт.txt", Some(4), None))));
    }

    #[test]
    fn a_long_line_of_brackets_and_schemes_is_quick() {
        // Review: closing brackets and repeated schemes made the search quadratic.
        let text = "https://".repeat(2000) + &")".repeat(50_000);
        let started = std::time::Instant::now();
        for at in [0, text.len() / 2, text.len() - 1] {
            let _ = find(&text, at);
        }
        assert!(started.elapsed() < std::time::Duration::from_millis(200), "{:?}", started.elapsed());
    }

    #[test]
    fn the_editor_gets_the_place_in_the_file() {
        // Review: braces in a folder name were filled in as well.
        assert_eq!(
            editor_command("code -g {file}:{line}", Path::new("/u/{column}/a.rs"), Some(3), None),
            ["code", "-g", "/u/{column}/a.rs:3"]
        );
        let f = Path::new("/w/src/a b.rs");
        assert_eq!(editor_command("", f, Some(3), None), ["/usr/bin/open", "-t", "/w/src/a b.rs"]);
        assert_eq!(
            editor_command("code -g {file}:{line}:{column}", f, Some(3), None),
            ["code", "-g", "/w/src/a b.rs:3:1"]
        );
        assert_eq!(editor_command("xed -l {line}", f, None, None), ["xed", "-l", "1", "/w/src/a b.rs"]);
    }

    fn mirror_of(bytes: &[u8], cols: usize, rows: usize) -> Mirror {
        use ferma_core::{Config as TermConfig, NoScrollback, Terminal};
        use ferma_proto::{FrameReader, Msg, TableMark, ViewInfo, encode_screen};
        let mut t = Terminal::new(cols, rows, TermConfig::default());
        t.advance(bytes, &mut NoScrollback);
        let mut out = Vec::new();
        encode_screen(&mut out, 1, &t, 0, ViewInfo::hot(&t, 0), 0..0, true, &mut TableMark::default());
        let mut reader = FrameReader::default();
        reader.read_from(&mut &out[..]).unwrap();
        let (kind, payload) = reader.next_frame().unwrap().unwrap();
        let Msg::Screen(u) = Msg::decode(kind, payload).unwrap() else { panic!() };
        let mut m = Mirror::default();
        m.apply(&u).unwrap();
        m
    }

    #[test]
    fn a_wrapped_line_is_one_line() {
        let m = mirror_of(b"1234567 src/term.rs:7 tail", 10, 4);
        let line = Line::at(&m, 1);
        assert!(line.text.starts_with("1234567 src/term.rs:7 tail"), "{:?}", line.text);
        let at = line.offset(1, 3).unwrap();
        let (r, t) = find(&line.text, at).unwrap();
        assert_eq!(t, path("src/term.rs", Some(7), None));
        assert_eq!(line.cells_of(r), Some(((0, 8), (2, 0))));
    }
}
