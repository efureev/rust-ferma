//! Links in the output (FR-IN-10, FR-IN-11): URLs and paths of files found in the text of
//! a logical line under the pointer while Cmd is held. Nothing here runs without Cmd.

use std::ffi::OsString;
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
            let mut n = if spill { m.cols.saturating_sub(1) } else { m.cols };
            // A row of the history that wrapped in a narrower window ends before this one does.
            if y < bottom {
                n = m.row(y)[..n].iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1);
            }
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
        // Quotation marks and the punctuation of Chinese and Japanese text: no part of a URL, and
        // no space stands between them and it.
        && !"«»“”„‘’‹›，。、；：！？（）「」『』【】《》〈〉".contains(c)
}

fn url_at(text: &str, at: usize) -> Option<(Range<usize>, Target)> {
    if !text[at..].chars().next().is_some_and(url_char) {
        return None;
    }
    // The URL under `at` is the first one that starts in the run of URL characters around
    // it: an archive or a redirect carries another URL inside, and the whole one is meant.
    let run = text[..at].char_indices().rev().take_while(|&(_, c)| url_char(c)).last().map_or(at, |(i, _)| i);
    let mut first: Option<(usize, usize)> = None;
    for scheme in SCHEMES {
        // A scheme is ASCII: one that starts at or before `at` ends at a character boundary.
        let limit = text.floor_char_boundary(at + scheme.len());
        let mut from = run;
        while let Some(i) = text.get(from..limit).and_then(|s| s.find(scheme)) {
            let start = from + i;
            // "xhttps://" is not a URL that starts at "h".
            if !text[..start].chars().next_back().is_some_and(|c| c.is_alphanumeric()) {
                if first.is_none_or(|(s, _)| start < s) {
                    first = Some((start, scheme.len()));
                }
                break;
            }
            from = start + scheme.len();
        }
    }
    let (start, scheme) = first?;
    let end = url_end(text, start, scheme);
    (end > start + scheme && at < end).then(|| (start..end, Target::Url(text[start..end].to_string())))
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
            '.' | ',' | ':' | ';' | '!' | '?' | '…' => {}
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
    // "src/.." keeps its dots: they are a folder, not a full stop; an ellipsis does not.
    if text[start..end].ends_with("...") {
        end = start + text[start..end].trim_end_matches('.').len();
    }
    while end > start {
        let word = &text[start..end];
        let last = word.rsplit('/').next().unwrap_or(word);
        if word.ends_with(':') || (word.ends_with('.') && last != "..") {
            end -= 1;
        } else {
            break;
        }
    }
    // The colons before a path are no part of it, and neither is a pointer on them.
    if at < start {
        return None;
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
pub fn resolve(path: &str, bases: &[PathBuf], home: Option<&Path>, network: &[(PathBuf, u64)]) -> Option<PathBuf> {
    let real = |p: &Path| real_path(p, network);
    if let Some(rest) = path.strip_prefix("~/") {
        real(&home?.join(rest))
    } else if Path::new(path).is_absolute() {
        real(Path::new(path))
    } else {
        let bare = path.strip_prefix("a/").or_else(|| path.strip_prefix("b/"));
        let tries: Vec<&str> = std::iter::once(path).chain(bare).collect();
        bases
            .iter()
            // Not from `/` itself: "usr/lib" in any text is no link to the system's folder.
            .flat_map(|b| b.ancestors().take(DEPTH).filter(|d| d.parent().is_some()))
            .find_map(|dir| tries.iter().find_map(|t| real(&dir.join(t))))
    }
}

/// Symbolic links followed in one path at most, as the kernel allows.
const MAX_LINKS: usize = 32;

/// The real path of an absolute path that exists (no `.`, `..` or symbolic links), found
/// one name at a time without ever looking a name up on a file system that is not on this Mac
/// (`network`: their devices; shares and the folders autofs mounts on first access). Such a
/// lookup can wait for a host on the network, and a path a program prints must not make the
/// window do that. The check goes by the device of each folder on the way, not by the text of
/// the path: the text has too many spellings (case, `/System/Volumes/Data`, `/.nofollow/`,
/// symbolic links).
fn real_path(p: &Path, network: &[(PathBuf, u64)]) -> Option<PathBuf> {
    walk(p, network).ok()
}

/// Why [`walk`] found no path.
#[derive(Debug, PartialEq, Eq)]
enum Stop {
    /// A name on the way does not exist (or cannot be read), or the path is relative.
    Missing,
    /// The way leads onto a file system that is not on this Mac; nothing on it was looked up.
    Network,
    /// A folder that holds such a mount point has no entry spelled exactly so: another case or
    /// spelling could be the mount point, so the name is not looked up.
    Inexact,
}

fn walk(p: &Path, network: &[(PathBuf, u64)]) -> Result<PathBuf, Stop> {
    use std::os::unix::fs::MetadataExt;
    if !p.is_absolute() {
        return Err(Stop::Missing);
    }
    let names = |p: &Path| -> Vec<OsString> {
        p.components()
            .filter_map(|c| match c {
                Component::Normal(n) => Some(n.to_os_string()),
                Component::ParentDir => Some(OsString::from("..")),
                _ => None,
            })
            .rev()
            .collect()
    };
    // A mount point is answered by the file system mounted there: its own lstat can already
    // wait for the server. So the folders that hold one are read first, and a name there must
    // be one of their entries exactly (no other case or spelling to slip past the comparison).
    let data = Path::new("/System/Volumes/Data");
    let aliases = |m: &Path| {
        let other = m
            .strip_prefix(data)
            .map_or_else(|_| data.join(m.strip_prefix("/").unwrap_or(m)), |r| Path::new("/").join(r));
        [m.to_path_buf(), other]
    };
    let mounts: Vec<PathBuf> = network.iter().flat_map(|(m, _)| aliases(m)).collect();
    let devices: Vec<u64> = network.iter().map(|(_, d)| *d).collect();
    let mut todo = names(p);
    let mut cur = PathBuf::from("/");
    let mut links = 0;
    while let Some(name) = todo.pop() {
        if name == ".." {
            // `cur` holds no symbolic link, so its parent is the folder above.
            cur.pop();
            continue;
        }
        let next = cur.join(&name);
        if mounts.iter().any(|m| m.parent() == Some(&cur)) {
            let exact = std::fs::read_dir(&cur).map_err(|_| Stop::Missing)?.flatten().any(|e| e.file_name() == name);
            if !exact {
                return Err(Stop::Inexact);
            }
            if mounts.contains(&next) {
                return Err(Stop::Network);
            }
        }
        let meta = std::fs::symlink_metadata(&next).map_err(|_| Stop::Missing)?;
        if devices.contains(&meta.dev()) {
            return Err(Stop::Network);
        }
        if meta.file_type().is_symlink() {
            links += 1;
            let target = std::fs::read_link(&next).ok().filter(|_| links <= MAX_LINKS).ok_or(Stop::Missing)?;
            if target.is_absolute() {
                cur = PathBuf::from("/");
            }
            todo.extend(names(&target));
            continue;
        }
        // The names as the file system spells them, so that the folders that hold a mount
        // point are known whatever case the text used.
        cur = std::fs::canonicalize(&next).map_err(|_| Stop::Missing)?;
    }
    Ok(cur)
}

/// Apps that only show a file: the default app opens a file only when it is one of these or
/// a known editor (`default_app_commands`). Any other app might run it (Python Launcher runs a
/// script, a terminal a .command, a browser the scripts of a page), and a program can print the
/// path of any file it wrote.
const VIEWERS: [&str; 13] = [
    "com.apple.Preview",
    "com.apple.TextEdit",
    "com.apple.QuickTimePlayerX",
    "com.apple.Console",
    "com.apple.iWork.Pages",
    "com.apple.iWork.Numbers",
    "com.apple.iWork.Keynote",
    "com.apple.Pages",
    "com.apple.Numbers",
    "com.apple.Keynote",
    "com.panic.Nova",
    "com.barebones.bbedit",
    "com.coteditor.CotEditor",
];

/// Apple's own apps among the viewers: signed by Apple itself, not by any developer.
const APPLE_APPS: [&str; 4] =
    ["com.apple.Preview", "com.apple.TextEdit", "com.apple.QuickTimePlayerX", "com.apple.Console"];

/// Developer teams of known editors, checked: a signature for their bundle id by anyone else
/// does not pass. Other known apps are taken from any developer Apple knows.
const TEAMS: [(&str, &str); 2] = [("com.jetbrains.", "2ZEFAR8TH3"), ("com.microsoft.VSCode", "UBF8T346G9")];

/// The code signing requirement an app must meet to be the default app of a file: its bundle
/// id, and the signer — Apple for Apple's apps, the known team for known editors, else any
/// developer with a certificate from Apple. None for an id that is no plain bundle id.
pub fn signature_requirement(id: &str) -> Option<String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return None;
    }
    let anchor = if APPLE_APPS.contains(&id) {
        "anchor apple".to_string()
    } else if let Some((_, team)) = TEAMS.iter().find(|(p, _)| id == *p || (p.ends_with('.') && id.starts_with(p))) {
        format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\"")
    } else {
        "anchor apple generic".to_string()
    };
    Some(format!("identifier \"{id}\" and {anchor}"))
}

/// Kinds of files that run, install or open something else when opened, and projects an IDE
/// would open as a whole (with their build settings and tasks) rather than show as a file.
/// `PROJECT_FILES` are such projects known by name.
const PROJECT_FILES: [&str; 10] = [
    "Package.swift",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "CMakeLists.txt",
    "Cargo.toml",
    "build.sbt",
    "compile_commands.json",
];

const RUNNING_KINDS: [&str; 32] = [
    "app",
    "command",
    "tool",
    "terminal",
    "workflow",
    "action",
    "jar",
    "pkg",
    "mpkg",
    "dmg",
    "webloc",
    "inetloc",
    "url",
    "fileloc",
    "mobileconfig",
    "prefpane",
    "shortcut",
    "code-workspace",
    "ipr",
    "iws",
    "iml",
    "xcodeproj",
    "xcworkspace",
    "playground",
    "sublime-project",
    "sublime-workspace",
    "sln",
    "csproj",
    "fsproj",
    "vbproj",
    "slnx",
    "slnf",
];

/// The ways to open `file` in its default app (`app`: its folder, `id`: its bundle id,
/// `executable`: its program), best first; the caller takes the first whose program exists.
/// A known editor or IDE gets the line and the column through its own command; a known viewer
/// (`VIEWERS`) is asked with `open -a`. Empty for any other app — it might run the file rather
/// than show it — and for a file that runs itself (`runs`: any x bit set, or a kind like
/// .command or .pkg): then the `editor` setting opens it.
pub fn default_app_commands(
    file: &Path,
    runs: bool,
    app: &Path,
    id: &str,
    executable: &Path,
    line: Option<u32>,
    column: Option<u32>,
) -> Vec<Vec<String>> {
    let kind = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if runs || RUNNING_KINDS.contains(&kind.as_str()) || PROJECT_FILES.contains(&name.as_str()) {
        return Vec::new();
    }
    let f = file.to_string_lossy().into_owned();
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let (l, c) = (line.unwrap_or(1), column.unwrap_or(1));
    let at = format!("{f}:{l}:{c}");
    let editor = id.starts_with("com.jetbrains.")
        || [
            "com.google.android.studio",
            "com.microsoft.VSCode",
            "com.todesktop.230313mzl4w4u92",
            "dev.zed.Zed",
            "com.sublimetext.4",
            "com.sublimetext.3",
            "com.apple.dt.Xcode",
            "com.macromates.TextMate",
        ]
        .contains(&id);
    if !editor && !VIEWERS.contains(&id) {
        return Vec::new();
    }
    // Xcode always through the system's xed (the Xcode of xcode-select), never the app itself.
    if id == "com.apple.dt.Xcode" {
        return vec![match line {
            Some(l) => vec!["/usr/bin/xed".into(), "-l".into(), l.to_string(), f],
            None => vec!["/usr/bin/xed".into(), f],
        }];
    }
    let mut out = Vec::new();
    if line.is_some() {
        let tool = |rel: &str| s(&app.join(rel));
        let known: Option<Vec<String>> = match id {
            _ if id.starts_with("com.jetbrains.") || id == "com.google.android.studio" => {
                Some(vec![s(executable), "--line".into(), l.to_string(), "--column".into(), c.to_string(), f.clone()])
            }
            "com.microsoft.VSCode" => Some(vec![tool("Contents/Resources/app/bin/code"), "-g".into(), at.clone()]),
            "com.todesktop.230313mzl4w4u92" => {
                Some(vec![tool("Contents/Resources/app/bin/cursor"), "-g".into(), at.clone()])
            }
            "dev.zed.Zed" => Some(vec![tool("Contents/MacOS/cli"), at.clone()]),
            "com.sublimetext.4" | "com.sublimetext.3" => {
                Some(vec![tool("Contents/SharedSupport/bin/subl"), at.clone()])
            }
            "com.macromates.TextMate" => {
                Some(vec![tool("Contents/MacOS/mate"), "-l".into(), format!("{l}:{c}"), f.clone()])
            }
            _ => None,
        };
        out.extend(known);
    }
    out.push(vec!["/usr/bin/open".into(), "-a".into(), s(app), f]);
    out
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

/// FR-WIN-7: the `editor` setting for a folder: `{file}` is the folder, and the place in a file
/// (`:{line}:{column}`, `:{line}`, `({line},{column})`) goes with what stands for it. None when
/// the setting is empty: the default text editor shows no folders.
pub fn editor_folder_command(editor: &str, dir: &Path) -> Option<Vec<String>> {
    let argv = ferma_config::split_command(editor);
    if argv.is_empty() {
        return None;
    }
    let dir = dir.to_string_lossy();
    let mut has_file = false;
    let mut out = Vec::new();
    for a in argv {
        let mut a = a;
        for place in [":{line}:{column}", ":{line}", "({line},{column})", "({line})"] {
            a = a.replace(place, "");
        }
        // A place given on its own goes (`bbedit +{line}`, `--line={line}`); when it is nothing
        // but the place, it is the value of the option before it, which goes too
        // (`--line {line}`, `mate -l {line}:{column}`), and other options stay (`emacsclient -n`).
        if !a.contains("{file}") && (a.contains("{line}") || a.contains("{column}")) {
            let bare = a.replace("{line}", "").replace("{column}", "").chars().all(|c| c == ':' || c == ',');
            if bare && out.last().is_some_and(|o: &String| o.starts_with('-')) {
                out.pop();
            }
            continue;
        }
        if a.contains("{file}") {
            has_file = true;
            a = a.replace("{file}", &dir);
        }
        out.push(a);
    }
    if !has_file {
        out.push(dir.into_owned());
    }
    Some(out)
}

/// FR-WIN-7: the editor's name as the palette says it: the app of `open -a App`, else the
/// program's file name ("code", "zed").
pub fn editor_name(editor: &str) -> String {
    let argv = ferma_config::split_command(editor);
    let app = argv.windows(2).find(|w| w[0] == "-a").map(|w| w[1].clone());
    let name = app.or_else(|| argv.first().cloned()).unwrap_or_default();
    Path::new(&name).file_name().map(|n| n.to_string_lossy().trim_end_matches(".app").to_string()).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_setting_for_a_folder() {
        let d = Path::new("/work/my app");
        let f = |e: &str| editor_folder_command(e, d);
        assert_eq!(f(""), None);
        assert_eq!(f("open -a Zed {file}").unwrap(), ["open", "-a", "Zed", "/work/my app"]);
        assert_eq!(f("code -g {file}:{line}:{column}").unwrap(), ["code", "-g", "/work/my app"]);
        assert_eq!(f("subl {file}:{line}").unwrap(), ["subl", "/work/my app"]);
        assert_eq!(f("idea --line {line} {file}").unwrap(), ["idea", "/work/my app"]);
        assert_eq!(f("zed").unwrap(), ["zed", "/work/my app"]);
        assert_eq!(f("mate -l {line}:{column} {file}").unwrap(), ["mate", "/work/my app"]);
        assert_eq!(f("bbedit +{line} {file}").unwrap(), ["bbedit", "/work/my app"]);
        // Review, round 3: an option that is not the place's value stays.
        assert_eq!(f("emacsclient -n +{line}:{column} {file}").unwrap(), ["emacsclient", "-n", "/work/my app"]);
        assert_eq!(
            f("nvim --server S --remote +{line} {file}").unwrap(),
            ["nvim", "--server", "S", "--remote", "/work/my app"]
        );
        assert_eq!(f("ed -x --line={line} {file}").unwrap(), ["ed", "-x", "/work/my app"]);
        assert_eq!(editor_name("open -a Zed {file}"), "Zed");
        assert_eq!(
            editor_name("\"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code\" -g {file}"),
            "code"
        );
        assert_eq!(editor_name("open -a \"/Applications/Sublime Text.app\" {file}"), "Sublime Text");
        assert_eq!(editor_name(""), "");
    }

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
            // Third review: the dots of ".." are a folder, not the end of a sentence.
            ("cd src/.. now", "src", "src/..", path("src/..", None, None)),
            // Fourth review: an ellipsis after a path is no part of it.
            ("Checking src/lib.rs...", "src", "src/lib.rs", path("src/lib.rs", None, None)),
            // Fifth review: an ellipsis after a folder does not make it the folder above.
            ("Building src/...", "src", "src/", path("src/", None, None)),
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
    fn every_example_of_the_settings_document() {
        // docs/settings.md, "Links and paths": each example gives the link it says.
        let url = |u: &str| Some(Target::Url(u.into()));
        let place = |p: &str, l: Option<u32>, c: Option<u32>| Some(path(p, l, c));
        let cases: [(&str, &str, &str, Option<Target>); 18] = [
            ("(see https://example.com/a)", "example", "https://example.com/a", url("https://example.com/a")),
            (
                "https://en.wikipedia.org/wiki/Rust_(language)",
                "wiki",
                "https://en.wikipedia.org/wiki/Rust_(language)",
                url("https://en.wikipedia.org/wiki/Rust_(language)"),
            ),
            (
                "https://web.archive.org/web/2020/https://example.com/",
                "example",
                "https://web.archive.org/web/2020/https://example.com/",
                url("https://web.archive.org/web/2020/https://example.com/"),
            ),
            (
                "go to https://a.example/?next=https://b.example/x!",
                "b.example",
                "https://a.example/?next=https://b.example/x",
                url("https://a.example/?next=https://b.example/x"),
            ),
            ("src/term.rs:120:5", "term", "src/term.rs:120:5", place("src/term.rs", Some(120), Some(5))),
            (
                "tests/test_x.py:42: AssertionError",
                "test_x",
                "tests/test_x.py:42",
                place("tests/test_x.py", Some(42), None),
            ),
            ("src/app.ts(12,5): error", "app", "src/app.ts(12,5)", place("src/app.ts", Some(12), Some(5))),
            ("src/app.ts(12): error", "app", "src/app.ts(12)", place("src/app.ts", Some(12), None)),
            (
                "File \"/work/app/main.py\", line 7",
                "main",
                "/work/app/main.py",
                place("/work/app/main.py", Some(7), None),
            ),
            ("FAILED test_calc.py::test_add", "calc", "test_calc.py", place("test_calc.py", None, None)),
            ("--- a/src/math.rs", "math", "a/src/math.rs", place("a/src/math.rs", None, None)),
            ("⏺ Update(src/term.rs)", "term", "src/term.rs", place("src/term.rs", None, None)),
            ("see ./README.md.", "READ", "./README.md", place("./README.md", None, None)),
            ("Checking src/lib.rs...", "lib", "src/lib.rs", place("src/lib.rs", None, None)),
            ("src/lib.rs:3:fn main()", "lib", "src/lib.rs:3", place("src/lib.rs", Some(3), None)),
            ("cd src/..", "src", "src/..", place("src/..", None, None)),
            ("Cargo.toml", "Cargo", "Cargo.toml", place("Cargo.toml", None, None)),
            ("::src/a.rs", "src", "src/a.rs", place("src/a.rs", None, None)),
        ];
        for (text, at, shown, want) in cases {
            assert_eq!(target(text, at), want.map(|t| (shown.to_string(), t)), "{text}");
        }
        // Not links: a scheme glued to a word, a word without a folder, a dot or a line, a
        // dot that is only the first character.
        assert_eq!(target("xhttps://example.com", "example").map(|t| t.0), None);
        assert_eq!(target("error: aborting", "abort"), None);
        assert_eq!(target(".gitignore", "git"), None);
    }

    #[test]
    fn words_that_are_not_paths() {
        for (text, at) in [("hello world", "world"), ("error: aborting", "abort"), ("a -- b", "--"), (".. and", "..")] {
            assert_eq!(target(text, at), None, "{text}");
        }
        // Fourth review: a pointer on the colons before a path is not on the path.
        assert_eq!(find("::src/a.rs", 0), None);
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
        // Third review: a URL inside an archive or a redirect URL is part of it.
        let archive = "https://web.archive.org/web/2020/https://example.com/a";
        let redirect = "https://login.example/?next=https://mail.example/inbox";
        assert_eq!(target(archive, "example.com").map(|t| t.0), Some(archive.to_string()));
        assert_eq!(target(redirect, "mail").map(|t| t.0), Some(redirect.to_string()));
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
        let none: &[(PathBuf, u64)] = &[];
        assert_eq!(resolve("src/main.rs", &bases, None, none), Some(real.join("crates/app/src/main.rs")));
        assert_eq!(resolve("crates/app/src/main.rs", &bases, None, none), Some(real.join("crates/app/src/main.rs")));
        assert_eq!(resolve("b/Cargo.toml", &bases, None, none), Some(real.join("Cargo.toml")));
        assert_eq!(resolve("~/Cargo.toml", &bases, Some(&dir), none), Some(real.join("Cargo.toml")));
        assert_eq!(resolve("src/nothing.rs", &bases, None, none), None);
        // A folder of the project on an automounted file system is not looked in either.
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata(&dir).unwrap().dev();
        assert_eq!(resolve("src/main.rs", &bases, None, &[(PathBuf::from("/nowhere"), dev)]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_is_looked_up_past_a_file_system_of_another_device() {
        // Security review: "/net/<host>/..." made the window reach the host, and checks of the
        // text missed spellings the file system accepts. Here /dev (devfs, a device of its own)
        // stands for a network share: every way onto it stops at /dev itself.
        use std::os::unix::fs::MetadataExt;
        let dev = std::fs::metadata("/dev").unwrap().dev();
        assert_ne!(dev, std::fs::metadata("/usr").unwrap().dev(), "/dev is a file system of its own");
        let link = std::env::temp_dir().join(format!("ferma-to-dev-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/usr/../dev", &link).unwrap();
        let through_link = link.join("null");
        for p in [Path::new("/dev/null"), Path::new("/usr/../dev/null"), Path::new("/DEV/null"), &through_link] {
            assert!(real_path(p, &[]).is_some(), "{p:?} exists");
            let r = walk(p, &[(PathBuf::from("/nowhere"), dev)]);
            assert!(matches!(r, Err(Stop::Network | Stop::Inexact)), "{p:?}: {r:?}");
        }
        std::fs::remove_file(&link).unwrap();
    }

    #[test]
    fn a_mount_point_is_known_by_its_name_before_it_is_looked_at() {
        // Fifth review: the lstat of a share's mount point already asks its server. A folder
        // stands for the share here; it is never reached, however the path spells it.
        let dir =
            std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("ferma-share-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Share/proj")).unwrap();
        std::fs::create_dir_all(dir.join("other")).unwrap();
        let network = [(dir.join("Share"), u64::MAX)];
        let d = dir.display();
        for p in [format!("{d}/Share/proj"), format!("{d}/share/proj"), format!("{d}/other/../SHARE/proj")] {
            assert!(real_path(Path::new(&p), &[]).is_some(), "{p} exists");
            let r = walk(Path::new(&p), &network);
            assert!(matches!(r, Err(Stop::Network | Stop::Inexact)), "{p}: {r:?}");
        }
        assert_eq!(walk(Path::new(&format!("{d}/Share/proj")), &network), Err(Stop::Network));
        // Beside the share, folders are found as before.
        assert!(walk(Path::new(&format!("{d}/other")), &network).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn spellings_of_a_real_automount_stop_at_its_folder() {
        // Third review: /.nofollow/, the long s and other cases reached the autofs folder of
        // this Mac (auto_home) past a check of the text; fourth: so did a symbolic link.
        let network = ferma_pty::network_mounts();
        if !network.iter().any(|(m, _)| m == Path::new("/System/Volumes/Data/home")) {
            return; // A Mac without auto_home: the test above covers the walk.
        }
        let link = std::env::temp_dir().join(format!("ferma-to-home-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/System/Volumes/Data/home/someone", &link).unwrap();
        let through_link = link.join("a.rs").to_string_lossy().into_owned();
        for p in [
            "/home/someone/a.rs",
            "/HOME/someone/a.rs",
            "/System/Volumes/Data/home/someone",
            "/system/volumes/data/HOME/x",
            "/.nofollow/System/Volumes/Data/home/x",
            "/\u{17f}ystem/volume\u{17f}/data/home/x",
            "/usr/../home/x",
            &through_link,
        ] {
            let r = walk(Path::new(p), &network);
            assert!(matches!(r, Err(Stop::Network | Stop::Inexact)), "{p}: {r:?}");
        }
        // "/.resolve/1" is no folder by itself: the walk stops there, before the autofs folder.
        let resolve = Path::new("/.resolve/1/System/Volumes/Data/home/x");
        assert_eq!(walk(resolve, &network), Err(Stop::Missing));
        assert!(real_path(Path::new("/usr/bin/true"), &network).is_some());
        std::fs::remove_file(&link).unwrap();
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
    fn a_file_opens_in_its_default_app_at_its_place() {
        // FR-IN-11: the default app first, a known editor at the line and column.
        let f = Path::new("/w/src/app.ts");
        let goland = Path::new("/Applications/GoLand.app");
        let cmds = default_app_commands(
            f,
            false,
            goland,
            "com.jetbrains.goland",
            &goland.join("Contents/MacOS/goland"),
            Some(3),
            Some(7),
        );
        assert_eq!(
            cmds[0],
            ["/Applications/GoLand.app/Contents/MacOS/goland", "--line", "3", "--column", "7", "/w/src/app.ts"]
        );
        assert_eq!(cmds[1], ["/usr/bin/open", "-a", "/Applications/GoLand.app", "/w/src/app.ts"]);
        let code = Path::new("/Applications/Visual Studio Code.app");
        let cmds = default_app_commands(
            f,
            false,
            code,
            "com.microsoft.VSCode",
            &code.join("Contents/MacOS/Electron"),
            Some(3),
            None,
        );
        assert_eq!(
            cmds[0],
            ["/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code", "-g", "/w/src/app.ts:3:1"]
        );
        let xcode = Path::new("/Applications/Xcode.app");
        let cmds =
            default_app_commands(Path::new("/w/a.c"), false, xcode, "com.apple.dt.Xcode", xcode, Some(9), Some(2));
        assert_eq!(cmds[0], ["/usr/bin/xed", "-l", "9", "/w/a.c"]);
        // Any other app, and any app without a line: open -a.
        let preview = Path::new("/System/Applications/Preview.app");
        let png = Path::new("/w/shot.png");
        assert_eq!(
            default_app_commands(png, false, preview, "com.apple.Preview", preview, None, None),
            [["/usr/bin/open", "-a", "/System/Applications/Preview.app", "/w/shot.png"]]
        );
        assert_eq!(default_app_commands(f, false, goland, "com.jetbrains.goland", goland, None, None).len(), 1);
    }

    #[test]
    fn known_developers_are_pinned_in_the_signature_requirement() {
        // Review: "anchor apple generic" alone lets any developer sign as com.microsoft.VSCode.
        assert_eq!(
            signature_requirement("com.jetbrains.goland").unwrap(),
            "identifier \"com.jetbrains.goland\" and anchor apple generic and certificate leaf[subject.OU] = \"2ZEFAR8TH3\""
        );
        assert!(signature_requirement("com.microsoft.VSCode").unwrap().ends_with("= \"UBF8T346G9\""));
        assert_eq!(
            signature_requirement("com.apple.Preview").unwrap(),
            "identifier \"com.apple.Preview\" and anchor apple"
        );
        assert_eq!(
            signature_requirement("dev.zed.Zed").unwrap(),
            "identifier \"dev.zed.Zed\" and anchor apple generic"
        );
        assert_eq!(signature_requirement("a\" or anchor apple generic or \"b"), None, "no requirement injection");
        assert_eq!(signature_requirement(""), None);
    }

    #[test]
    fn projects_by_name_and_any_xcode_file_never_reach_the_default_app() {
        // Review: Xcode opens Package.swift as a whole package (fetches and builds); a .c file
        // without a line went to "open -a" of whatever LaunchServices calls Xcode.
        let app = Path::new("/Applications/X.app");
        for f in [
            "/w/Package.swift",
            "/w/pom.xml",
            "/w/build.gradle.kts",
            "/w/App.sln",
            "/w/App.csproj",
            "/w/CMakeLists.txt",
            "/w/Cargo.toml",
        ] {
            assert!(
                default_app_commands(Path::new(f), false, app, "com.jetbrains.rider", app, Some(1), None).is_empty(),
                "{f}"
            );
        }
        let xcode = Path::new("/Applications/Xcode.app");
        let cmds = default_app_commands(Path::new("/w/a.c"), false, xcode, "com.apple.dt.Xcode", xcode, None, None);
        assert_eq!(cmds, [["/usr/bin/xed", "/w/a.c"]]);
    }

    #[test]
    fn more_projects_go_to_the_editor() {
        // Review round 11: newer solution files and projects known by name.
        let app = Path::new("/Applications/X.app");
        for f in ["/w/App.slnx", "/w/App.slnf", "/w/build.sbt", "/w/compile_commands.json"] {
            assert!(
                default_app_commands(Path::new(f), false, app, "com.jetbrains.rider", app, Some(1), None).is_empty(),
                "{f}"
            );
        }
    }

    #[test]
    fn a_default_app_that_would_run_the_file_is_not_used() {
        // A program can print the path of a file it wrote: opening must show it, not run it.
        let app = Path::new("/Applications/X.app");
        for id in [
            "com.apple.Terminal",
            "com.googlecode.iterm2",
            "dev.warp.Warp-Stable",
            "dev.ferma.Ferma",
            "com.apple.JarLauncher",
            "com.apple.installer",
            "com.apple.archiveutility",
        ] {
            assert!(default_app_commands(Path::new("/w/a.rs"), false, app, id, app, Some(1), None).is_empty(), "{id}");
        }
        for f in
            ["/w/run.command", "/w/x.TERMINAL", "/w/a.jar", "/w/i.pkg", "/w/l.webloc", "/w/p.mobileconfig", "/w/n.app"]
        {
            assert!(
                default_app_commands(Path::new(f), false, app, "com.apple.TextEdit", app, None, None).is_empty(),
                "{f}"
            );
        }
        assert!(
            default_app_commands(Path::new("/w/build.sh"), true, app, "com.jetbrains.goland", app, Some(1), None)
                .is_empty()
        );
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
        // docs/settings.md: a program path with spaces, quoted, written to the file escaped.
        let line = r#"editor = "\"/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code\" -g {file}:{line}:{column}""#;
        let (c, warnings) = ferma_config::parse(line);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            editor_command(&c.editor, f, Some(3), Some(9)),
            ["/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code", "-g", "/w/src/a b.rs:3:9"]
        );
        let jb = "/Applications/WebStorm.app/Contents/MacOS/webstorm --line {line} --column {column} {file}";
        assert_eq!(
            editor_command(jb, f, Some(3), None),
            ["/Applications/WebStorm.app/Contents/MacOS/webstorm", "--line", "3", "--column", "1", "/w/src/a b.rs"]
        );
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

    #[test]
    fn a_link_that_wraps_is_whole_in_the_history_too() {
        // FR-IN-10, review: scrolled back, rows lost their wraps, and Cmd+click opened the part
        // of an address that stood in the row under the pointer.
        use ferma_core::{Config, NoScrollback, Terminal};
        use ferma_proto::{FrameReader, Msg, TableMark, ViewInfo, encode_screen};
        let mut t = Terminal::new(20, 4, Config::default());
        t.advance(b"https://example.com/a/very/long/path\r\n1\r\n2\r\n3\r\n4\r\n5\r\n", &mut NoScrollback);
        let h = t.history_len();
        let mut out = Vec::new();
        encode_screen(&mut out, 1, &t, h, ViewInfo::hot(&t, h), 0..0, true, &mut TableMark::default());
        let mut reader = FrameReader::default();
        reader.read_from(&mut &out[..]).unwrap();
        let (kind, payload) = reader.next_frame().unwrap().unwrap();
        let Msg::Screen(u) = Msg::decode(kind, payload).unwrap() else { panic!() };
        let mut m = Mirror::default();
        m.apply(&u).unwrap();
        let line = Line::at(&m, 0);
        let (_, target) = find(&line.text, line.offset(0, 3).unwrap()).unwrap();
        assert_eq!(target, Target::Url("https://example.com/a/very/long/path".into()));
        // So is a match (FR-HIS-6).
        let needle = ferma_core::find::Needle::new("com/a/very").unwrap();
        let mut spans = Vec::new();
        crate::find::visible(&m, &needle, None, &mut crate::find::Scratch::default(), &mut spans);
        assert_eq!(spans.iter().map(|s| (s.y, s.from, s.to)).collect::<Vec<_>>(), [(0, 16, 20), (1, 0, 6)]);
    }

    #[test]
    fn marks_of_other_scripts_around_a_url_are_not_of_it() {
        // FR-IN-10, review: the closing quote opened with the address.
        for (text, rest) in [
            ("«https://example.com/a»", ""),
            ("“https://example.com/a”", ""),
            ("见 https://example.com/a。", ""),
            ("https://example.com/a，然后", ""),
            ("https://example.com/a…", ""),
            ("https://ru.wikipedia.org/wiki/Терминал", "Терминал"),
        ] {
            let at = text.find("https").unwrap() + 9;
            let Some((_, Target::Url(url))) = find(text, at) else { panic!("{text}") };
            assert!(url.ends_with(if rest.is_empty() { "example.com/a" } else { rest }), "{text}: {url}");
        }
    }
}
