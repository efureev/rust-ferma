//! FR-AG-13: what the agent of a tab tells of itself — its model, how full its context is, the
//! limits of its account. Claude Code gives it to its status line, whose command (Install
//! Agent Hooks…) is `sh` alone: it writes the JSON to `agent-<run>-<tab>.json` beside the socket. The
//! file is read here, on a thread of its own: `fermad`'s loop waits for no disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use ferma_client::json::{self, Value};
use ferma_proto::Limits;

/// A file longer than this is not read: the status line of Claude Code is 1–3 KB.
pub const MOST: u64 = 64 << 10;

/// The file of tab `session` of run `run` beside the socket: an agent of an earlier run of Ferma
/// (in tmux) writes to its own, not to the tab that has its number now.
pub fn file(socket: &Path, run: &str, session: u32) -> PathBuf {
    socket.with_file_name(format!("agent-{run}-{session}.json"))
}

/// The files beside `socket` of runs whose fermad has gone (an agent of one left in tmux, a fermad
/// that fell), at a start that is not a hand-over. A fermad of another socket in the same folder
/// lives on, and so do its files. Only names `file` makes.
pub fn remove_stale(socket: &Path) {
    let Some(entries) = socket.parent().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    for e in entries.flatten() {
        let name = e.file_name();
        let gone = name.to_str().and_then(fermad_of).is_some_and(|pid| ferma_pty::process_started(pid).is_none());
        if gone && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The process of the fermad that wrote `agent-<run>-<tab>.json`: the run is `<time>-<pid>`, in
/// hex, as fermad makes it.
fn fermad_of(name: &str) -> Option<i32> {
    let middle = name.strip_prefix("agent-")?.strip_suffix(".json")?;
    let all = |s: &str, f: fn(&u8) -> bool| !s.is_empty() && s.as_bytes().iter().all(f);
    let parts: Vec<&str> = middle.split('-').collect();
    let [at, pid, tab] = parts[..] else { return None };
    if !(all(at, u8::is_ascii_hexdigit) && all(tab, u8::is_ascii_digit)) {
        return None;
    }
    i32::from_str_radix(pid, 16).ok().filter(|&p| p > 0)
}

/// What a file told.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Told {
    /// The conversation it is of (`session_id`).
    pub conversation: String,
    pub model: String,
    pub effort: String,
    pub context: Option<u8>,
    pub limits: Limits,
    /// The time it has spent on answers of the API, in milliseconds (0: not told): it grows with each, and
    /// only an answer brings new limits.
    pub answers: u64,
}

pub struct Found {
    pub session: u32,
    /// When the file was written, in Unix milliseconds: the limits of the account stand in the files of all
    /// tabs, and the last written is right, not the last read.
    pub written: u64,
    pub told: Option<Told>,
}

/// The thread that reads the files, started when the first is asked for.
pub struct Reader {
    ask: Sender<(u32, PathBuf)>,
    pub found: Receiver<Found>,
}

impl Reader {
    pub fn new(waker: Arc<mio::Waker>) -> std::io::Result<Reader> {
        let (ask, asked) = channel::<(u32, PathBuf)>();
        let (tell, found) = channel();
        std::thread::Builder::new().name("ferma-agent-info".into()).spawn(move || {
            while let Ok((session, path)) = asked.recv() {
                let written = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                let written = written.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let written = written.map_or(0, |d| d.as_millis() as u64);
                if tell.send(Found { session, written, told: read(&path) }).is_err() {
                    return;
                }
                let _ = waker.wake();
            }
        })?;
        Ok(Reader { ask, found })
    }

    pub fn ask(&self, session: u32, path: PathBuf) {
        let _ = self.ask.send((session, path));
    }
}

/// The file at `path`: a plain file of this user (no link, no FIFO) of at most `MOST` bytes, of
/// one JSON object.
pub fn read(path: &Path) -> Option<Told> {
    parse(std::str::from_utf8(&ferma_pty::read_own(path, MOST)?).ok()?)
}

/// What Claude Code's status line JSON says (2.1.353): `session_id`, `model.display_name`,
/// `effort.level`, `context_window.used_percentage`, `rate_limits.{five_hour,seven_day}`,
/// `cost.total_api_duration_ms`.
pub fn parse(text: &str) -> Option<Told> {
    let Ok(Value::Object(top)) = json::parse(text.trim_end()) else { return None };
    let at = |path: &[&str]| -> Option<&Value> {
        let mut fields = &top;
        let (last, ways) = path.split_last()?;
        for w in ways {
            let Some(Value::Object(f)) = json::field(fields, w) else { return None };
            fields = f;
        }
        json::field(fields, last)
    };
    let text = |path: &[&str]| match at(path) {
        Some(Value::Raw(r)) if r.starts_with('"') => json::decode(r),
        _ => String::new(),
    };
    let number = |path: &[&str]| match at(path) {
        Some(Value::Raw(r)) => r.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0),
        _ => None,
    };
    let share = |path: &[&str]| number(path).map(|n| n.round().min(100.0) as u8);
    // Seconds of a year with four digits; anything else is as good as not told.
    let time = |path: &[&str]| number(path).filter(|n| *n < 253_402_300_800.0).map_or(0, |n| n as u64);
    let limit = |name: &str| {
        let share = share(&["rate_limits", name, "used_percentage"])?;
        Some((share, time(&["rate_limits", name, "resets_at"])))
    };
    // A line the user sees, no control characters: as long as a model's name gets.
    let short = |s: String| s.chars().filter(|c| !c.is_control()).take(40).collect::<String>();
    Some(Told {
        conversation: text(&["session_id"]).chars().take(64).collect(),
        model: short(text(&["model", "display_name"])),
        effort: short(text(&["effort", "level"])),
        context: share(&["context_window", "used_percentage"]),
        limits: Limits { five_hours: limit("five_hour"), seven_days: limit("seven_day") },
        answers: number(&["cost", "total_api_duration_ms"]).map_or(0, |n| n as u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_claude_code_tells_its_status_line() {
        // As Claude Code 2.1.353 gave it, at the start (no use yet) and in a turn.
        let start = r#"{"session_id":"7c4a","model":{"id":"claude-haiku-5-5","display_name":"Haiku 5.5"},"context_window":{"total_input_tokens":0,"context_window_size":1000000,"current_usage":null,"used_percentage":null},"rate_limits":null,"effort":{"level":"medium"}}"#;
        let told = parse(start).unwrap();
        assert_eq!((told.model.as_str(), told.effort.as_str(), told.context), ("Haiku 5.5", "medium", None));
        assert_eq!(told.limits, Limits::default());
        assert_eq!(told.answers, 0);
        let turn = r#"{"session_id":"7c4a","cost":{"total_duration_ms":98000,"total_api_duration_ms":2301},"model":{"display_name":"Opus 5.5"},"context_window":{"used_percentage":42.6},"rate_limits":{"seven_day":{"used_percentage":10,"resets_at":1798376400}}}"#;
        let told = parse(turn).unwrap();
        assert_eq!((told.conversation.as_str(), told.context, told.answers), ("7c4a", Some(43), 2301));
        assert_eq!(told.limits, Limits { five_hours: None, seven_days: Some((10, 1798376400)) });
        // Milliseconds, and a time that no clock adds to.
        for far in ["1798376400000", "18000000000000000000", "1e300"] {
            let told = parse(&turn.replace("1798376400", far)).unwrap();
            assert_eq!(told.limits.seven_days, Some((10, 0)), "{far}");
        }
        for bad in ["", "[]", "{", "not json", r#"{"context_window":{"used_percentage":-3}}"#] {
            assert!(parse(bad).is_none_or(|t| t.context.is_none()), "{bad}");
        }
        // Over 100 is 100; a name with control characters loses them.
        let odd = r#"{"model":{"display_name":"Op\u001bus"},"context_window":{"used_percentage":250}}"#;
        assert_eq!(parse(odd).map(|t| (t.model, t.context)), Some(("Opus".into(), Some(100))));
    }

    #[test]
    fn a_file_too_big_or_a_link_is_not_read() {
        let dir = std::env::temp_dir().join(format!("ferma-agent-info-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("agent-1.json");
        std::fs::write(&good, r#"{"model":{"display_name":"Opus 5.5"}}"#).unwrap();
        assert_eq!(read(&good).map(|t| t.model), Some("Opus 5.5".into()));
        let big = dir.join("agent-2.json");
        std::fs::write(&big, format!(r#"{{"model":{{"display_name":"{}"}}}}"#, "x".repeat(MOST as usize))).unwrap();
        assert!(read(&big).is_none());
        let link = dir.join("agent-3.json");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&good, &link).unwrap();
        assert!(read(&link).is_none());
        assert!(read(&dir.join("agent-4.json")).is_none());
        // A FIFO in its place would hold the reader for ever (review): it is not read, at once.
        let fifo = dir.join("agent-5.json");
        let _ = std::fs::remove_file(&fifo);
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let t0 = std::time::Instant::now();
        assert!(read(&fifo).is_none());
        assert!(t0.elapsed() < std::time::Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
