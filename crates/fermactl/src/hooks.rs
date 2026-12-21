//! FR-AG-3: Ferma's hooks in an agent's settings file (`~/.claude/settings.json`), added and
//! removed without touching anything else in it. The file is read into a tree that keeps
//! every string and number as it was written (no decoding, no float conversion) and every
//! object's keys in their order; only the indent is written anew (two spaces, as the agent
//! writes the file).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// A JSON value with its scalars as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Object(Vec<(String, Value)>),
    Array(Vec<Value>),
    /// A string with its quotes, a number, `true`, `false` or `null`, as in the source.
    Raw(String),
}

/// Before every command of ours: the agent runs its hooks in any terminal, and only Ferma's
/// tabs have `fermactl` in PATH. Elsewhere the shell would say "command not found" at each
/// event, before the check of `fermactl status` itself (FR-AG-4). `exec`: the shell becomes
/// `fermactl` instead of starting it, a process fewer a call (FR-AG-12, scripts/bench-agents:
/// 3.4 ms of CPU a call instead of 3.95).
const GUARD: &str = r#"[ -z "$FERMA_SOCKET" ] || exec "#;

/// The test of the guard: 0.1.23–0.1.31 wrote it without `exec`.
const TEST: &str = r#"[ -z "$FERMA_SOCKET" ] ||"#;

/// The hooks of the fragment `fermactl hooks print` gives, without the guard: event and
/// command.
pub const OURS: [(&str, &str); 10] = [
    // --hook: what the agent tells goes along, the number of the conversation too (FR-AG-11).
    ("UserPromptSubmit", "fermactl status working --hook"),
    // FR-AG-1: at once and with what it asks; it says nothing back, so the agent asks the user.
    ("PermissionRequest", "fermactl status asking --hook"),
    ("Notification", "fermactl status waiting --hook"),
    // The agent's last answer as well (FR-HIS-8, Copy Last Command Output).
    ("Stop", "fermactl status turn-done --hook"),
    ("SessionEnd", "fermactl status idle --hook"),
    // FR-AG-12: what the agent is doing, call by call. A call ends by PostToolBatch (after an error
    // and a "yes" too), Interrupt (Esc, a "no" in the dialog) or PermissionDenied (auto mode):
    // PostToolUse and PostToolUseFailure would tell it once more, a process a call (RETIRED).
    ("PreToolUse", "fermactl doing --hook"),
    ("PermissionDenied", "fermactl doing --hook"),
    ("PostToolBatch", "fermactl doing --hook"),
    ("Interrupt", "fermactl doing --hook"),
    // FR-AG-3: a turn an API error ended (a rate limit, the account): no Stop comes, and the tab
    // said "working" until the reminder a minute later. Since Claude Code 2.1.78.
    ("StopFailure", "fermactl doing --hook"),
];

/// FR-AG-12: the hooks of what the agent is doing. The newest of their events (Interrupt) came with
/// Claude Code 2.1.335; an older one shows a dialog at each start for an event it does not know, and
/// one older than 2.1.101 ignores the whole settings file. Install adds them only for this or later.
pub const DOING_SINCE: (u32, u32, u32) = (2, 1, 335);

pub fn doing(event: &str) -> bool {
    OURS.iter().any(|&(e, c)| e == event && c.starts_with("fermactl doing"))
}

/// The version `claude --version` prints ("2.1.353 (Claude Code)").
pub fn claude_version(out: &str) -> Option<(u32, u32, u32)> {
    let word = out.split_whitespace().next()?;
    let mut n = word.split('.').map(|p| p.parse::<u32>().ok());
    match (n.next()??, n.next()??, n.next()??, n.next()) {
        (a, b, c, None) => Some((a, b, c)),
        _ => None,
    }
}

/// FR-AG-12: hooks the agent runs in the background (`"async": true`): it does not wait for them
/// at each call. Interrupt ignores the key.
pub fn background(event: &str) -> bool {
    matches!(event, "PreToolUse" | "PermissionDenied" | "PostToolBatch")
}

/// Ferma's hooks as earlier versions installed them: Install updates them in place, Uninstall
/// takes them out too.
pub const LEGACY: [(&str, &str); 3] = [
    ("UserPromptSubmit", "fermactl status working"),
    ("Stop", "fermactl status turn-done"),
    ("SessionEnd", "fermactl status idle"),
];

/// Hooks of ours Ferma installs no more: Install takes them out, Uninstall too. 0.1.31 ended a
/// call by PostToolUse and PostToolUseFailure as well as by PostToolBatch: a process a call for
/// what the batch tells anyway (FR-AG-12, roadmap: cheaper hooks).
pub const RETIRED: [(&str, &str); 2] =
    [("PostToolUse", "fermactl doing --hook"), ("PostToolUseFailure", "fermactl doing --hook")];

/// `s` as a JSON string, escaped.
fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn quoted(s: &str) -> String {
    format!("\"{s}\"")
}

// ---- reading ----

/// A JSON number as the grammar has it: `-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`.
fn number(w: &str) -> bool {
    let b = w.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            digits(&mut i);
        }
        _ => return false,
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return false;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return false;
        }
    }
    i == b.len()
}

/// The text of a string as written with its quotes (escapes undone; a lone surrogate is
/// U+FFFD).
pub fn decode(raw: &str) -> String {
    let inner = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(raw);
    let mut out = String::new();
    let mut units: Vec<u16> = Vec::new();
    let mut chars = inner.chars().peekable();
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        out.push_str(&String::from_utf16_lossy(units));
        units.clear();
    };
    while let Some(c) = chars.next() {
        if c != '\\' {
            flush(&mut units, &mut out);
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Ok(u) = u16::from_str_radix(&hex, 16) {
                    units.push(u);
                }
                continue;
            }
            Some(e) => {
                flush(&mut units, &mut out);
                out.push(match e {
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                });
            }
            None => {}
        }
    }
    flush(&mut units, &mut out);
    out
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn err(&self, what: &str) -> String {
        let line = self.s[..self.at.min(self.s.len())].iter().filter(|&&b| b == b'\n').count() + 1;
        format!("not JSON at line {line}: {what}")
    }

    fn space(&mut self) {
        while self.at < self.s.len() && matches!(self.s[self.at], b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 512 {
            return Err(self.err("nested too deep"));
        }
        self.space();
        match self.s.get(self.at) {
            Some(b'{') => {
                self.at += 1;
                let mut out = Vec::new();
                let mut keys = std::collections::HashSet::new();
                self.space();
                if self.s.get(self.at) == Some(&b'}') {
                    self.at += 1;
                    return Ok(Value::Object(out));
                }
                loop {
                    self.space();
                    if self.s.get(self.at) != Some(&b'"') {
                        return Err(self.err("a key in quotes expected"));
                    }
                    let key = self.string()?;
                    // Two values of one key: which one the agent reads is its own choice,
                    // and a change to the other would be lost. Looked up, not compared with
                    // every key before: a hook may bring an object of thousands.
                    if !keys.insert(decode(&key)) {
                        return Err(self.err(&format!("the key {key} twice in one object")));
                    }
                    self.space();
                    if self.s.get(self.at) != Some(&b':') {
                        return Err(self.err("':' expected"));
                    }
                    self.at += 1;
                    let v = self.value(depth + 1)?;
                    out.push((key, v));
                    self.space();
                    match self.s.get(self.at) {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(Value::Object(out));
                        }
                        _ => return Err(self.err("',' or '}' expected")),
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut out = Vec::new();
                self.space();
                if self.s.get(self.at) == Some(&b']') {
                    self.at += 1;
                    return Ok(Value::Array(out));
                }
                loop {
                    out.push(self.value(depth + 1)?);
                    self.space();
                    match self.s.get(self.at) {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(Value::Array(out));
                        }
                        _ => return Err(self.err("',' or ']' expected")),
                    }
                }
            }
            Some(b'"') => self.string().map(Value::Raw),
            Some(_) => {
                let start = self.at;
                while self.at < self.s.len()
                    && !matches!(self.s[self.at], b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
                {
                    self.at += 1;
                }
                let word = std::str::from_utf8(&self.s[start..self.at]).map_err(|_| self.err("not UTF-8"))?;
                if matches!(word, "true" | "false" | "null") || number(word) {
                    Ok(Value::Raw(word.to_string()))
                } else {
                    Err(self.err("a value expected"))
                }
            }
            None => Err(self.err("the file ends")),
        }
    }

    /// A string with its quotes, as written; escapes are checked, not decoded.
    fn string(&mut self) -> Result<String, String> {
        let start = self.at;
        self.at += 1;
        loop {
            match self.s.get(self.at) {
                None => return Err(self.err("a string does not end")),
                Some(b'"') => {
                    self.at += 1;
                    break;
                }
                Some(b'\\') => match self.s.get(self.at + 1) {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => self.at += 2,
                    Some(b'u')
                        if self
                            .s
                            .get(self.at + 2..self.at + 6)
                            .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit)) =>
                    {
                        self.at += 6
                    }
                    _ => return Err(self.err("a bad escape in a string")),
                },
                Some(&b) if b < 0x20 => return Err(self.err("a control character in a string")),
                Some(_) => self.at += 1,
            }
        }
        std::str::from_utf8(&self.s[start..self.at]).map(str::to_string).map_err(|_| self.err("not UTF-8"))
    }
}

pub fn parse(text: &str) -> Result<Value, String> {
    if text.starts_with('\u{feff}') {
        return Err("not JSON: it starts with a byte order mark".into());
    }
    let mut p = Parser { s: text.as_bytes(), at: 0 };
    let v = p.value(0)?;
    p.space();
    if p.at != p.s.len() {
        return Err(p.err("more after the value"));
    }
    Ok(v)
}

// ---- writing ----

fn write(v: &Value, indent: usize, out: &mut String) {
    let pad = |n: usize| "  ".repeat(n);
    match v {
        Value::Raw(r) => out.push_str(r),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Object(items) if items.is_empty() => out.push_str("{}"),
        Value::Array(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                out.push_str(&pad(indent + 1));
                write(item, indent + 1, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            let _ = write!(out, "{}]", pad(indent));
        }
        Value::Object(items) => {
            out.push_str("{\n");
            for (i, (k, item)) in items.iter().enumerate() {
                let _ = write!(out, "{}{k}: ", pad(indent + 1));
                write(item, indent + 1, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            let _ = write!(out, "{}}}", pad(indent));
        }
    }
}

pub fn to_text(v: &Value) -> String {
    let mut out = String::new();
    write(v, 0, &mut out);
    out.push('\n');
    out
}

// ---- Ferma's hooks ----

fn get<'a>(obj: &'a mut [(String, Value)], key: &str) -> Option<&'a mut Value> {
    obj.iter_mut().find(|(name, _)| decode(name) == key).map(|(_, v)| v)
}

pub fn field<'a>(obj: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    obj.iter().find(|(name, _)| decode(name) == key).map(|(_, v)| v)
}

/// A command's words after the guard, with or without its `exec`; None without the guard.
fn behind_guard(command: &str) -> Option<Vec<&str>> {
    let all: Vec<&str> = command.split_whitespace().collect();
    let test: Vec<&str> = TEST.split_whitespace().collect();
    let rest = all.strip_prefix(&test[..])?;
    Some(rest.strip_prefix(&["exec"][..]).unwrap_or(rest).to_vec())
}

/// A command as words, without the guard, the program by its name:
/// `/usr/local/bin/fermactl  status idle` is `fermactl status idle`.
fn words(command: &str) -> Vec<String> {
    let all: Vec<&str> = command.split_whitespace().collect();
    let mut w: Vec<String> = behind_guard(command).unwrap_or(all).iter().map(|s| s.to_string()).collect();
    if let Some(first) = w.first_mut()
        && let Some(name) = Path::new(first.as_str()).file_name()
    {
        *first = name.to_string_lossy().into_owned();
    }
    w
}

/// The command of a hook (`{"type": "command", "command": …}`).
fn command_of(hook: &Value) -> Option<String> {
    let Value::Object(o) = hook else { return None };
    match field(o, "command") {
        Some(Value::Raw(c)) if c.starts_with('"') => Some(decode(c)),
        _ => None,
    }
}

/// Whether a hook runs `command`, with the guard or without.
fn is(hook: &Value, command: &str) -> bool {
    command_of(hook).is_some_and(|c| words(&c) == words(command))
}

/// Whether a command calls `fermactl` by its bare name with no guard: not found outside Ferma.
/// A full path is found everywhere.
fn unguarded(command: &str) -> bool {
    command.split_whitespace().next() == Some("fermactl")
}

/// A command of ours as Install writes it now: behind the guard with `exec` when it had the guard
/// or calls `fermactl` by its bare name; by a full path with no guard as it is (found everywhere).
fn as_now(command: &str) -> String {
    match behind_guard(command) {
        Some(rest) => format!("{GUARD}{}", rest.join(" ")),
        None if unguarded(command) => format!("{GUARD}{}", command.trim()),
        None => command.to_string(),
    }
}

/// Whether a hook is `command` as Install writes it now, or by a full path.
fn current(hook: &Value, command: &str) -> bool {
    is(hook, command) && command_of(hook).is_some_and(|c| as_now(&c) == c)
}

/// Whether a group of an event (`{"matcher": …, "hooks": [{"type": "command", "command": …}]}`)
/// has `command` as it is written now.
fn runs(group: &Value, command: &str) -> bool {
    let Value::Object(g) = group else { return false };
    matches!(field(g, "hooks"), Some(Value::Array(hs)) if hs.iter().any(|h| current(h, command)))
}

/// Ferma's hooks added to `root` where missing; the ones added, as "Event: command". Those of what
/// the agent is doing only `with_doing` (an agent that knows their events).
pub fn install(root: &mut Value, with_doing: bool) -> Result<Vec<String>, String> {
    let Value::Object(top) = root else { return Err("the file is not a JSON object".into()) };
    if get(top, "hooks").is_none() {
        top.push((quoted("hooks"), Value::Object(Vec::new())));
    }
    let Some(Value::Object(hooks)) = get(top, "hooks") else {
        return Err("\"hooks\" in the file is not an object".into());
    };
    // Every event is checked before anything changes: a file that cannot take them all
    // takes none.
    let ours: Vec<(&str, &str)> = OURS.into_iter().filter(|&(e, _)| with_doing || !doing(e)).collect();
    for &(event, _) in &ours {
        if get(hooks, event).is_some_and(|v| !matches!(v, Value::Array(_))) {
            return Err(format!("\"hooks\".\"{event}\" in the file is not a list"));
        }
    }
    let mut added = Vec::new();
    for (event, command) in ours {
        if get(hooks, event).is_none() {
            hooks.push((quoted(event), Value::Array(Vec::new())));
        }
        let Some(Value::Array(groups)) = get(hooks, event) else { continue };
        // An earlier version's hook: the first updated in place (its group, its matcher, its
        // path to fermactl stay: " --hook" goes after it, the guard before a bare name), any
        // other taken out, also when ours is there already (the agent would tell the end of
        // its turn twice).
        let guarded = format!("{GUARD}{command}");
        let mut written = guarded.clone();
        let old: Vec<&str> = LEGACY.iter().filter(|(e, _)| *e == event).map(|&(_, c)| c).collect();
        let had = groups.iter().any(|g| runs(g, command));
        let mut has = had;
        let mut touched = false;
        let mut emptied = vec![false; groups.len()];
        for (i, g) in groups.iter_mut().enumerate() {
            let Value::Object(fields) = g else { continue };
            let Some(Value::Array(hs)) = get(fields, "hooks") else { continue };
            let before = hs.len();
            hs.retain_mut(|h| {
                let legacy = old.iter().any(|o| is(h, o));
                if !legacy && (!is(h, command) || current(h, command)) {
                    return true;
                }
                touched = true;
                if has {
                    return false;
                }
                if let Value::Object(o) = h
                    && let Some(c) = get(o, "command")
                    && let Value::Raw(raw) = c
                {
                    let mut now = decode(raw);
                    if legacy {
                        now.push_str(" --hook");
                    }
                    // The guard before a bare name, `exec` after an old guard.
                    let now = as_now(&now);
                    *c = Value::Raw(json_string(&now));
                    written = now;
                    has = true;
                }
                true
            });
            // A group this emptied goes; an empty one the user made stays.
            emptied[i] = before > 0 && hs.is_empty();
        }
        let mut k = 0;
        groups.retain(|_| {
            k += 1;
            !emptied[k - 1]
        });
        if has {
            if touched {
                // Updated in place, or ours was there and only an older one beside it goes.
                let line = if had {
                    format!("{event}: {written} (an older one taken out)")
                } else {
                    format!("{event}: {written}")
                };
                added.push(line);
            }
            continue;
        }
        let mut fields = vec![
            (quoted("type"), Value::Raw(quoted("command"))),
            (quoted("command"), Value::Raw(json_string(&guarded))),
        ];
        if background(event) {
            fields.push((quoted("async"), Value::Raw("true".into())));
        }
        let hook = Value::Object(fields);
        groups.push(Value::Object(vec![(quoted("hooks"), Value::Array(vec![hook]))]));
        added.push(format!("{event}: {guarded}"));
    }
    Ok(added)
}

/// Ferma's hooks taken out of `root`; what emptied because of it goes too. The ones taken.
pub fn uninstall(root: &mut Value) -> Result<Vec<String>, String> {
    take_out(root, |_| true)
}

/// FR-AG-12: only the hooks of what the agent is doing, for an agent too old for their events.
pub fn uninstall_doing(root: &mut Value) -> Result<Vec<String>, String> {
    take_out(root, doing)
}

/// The hooks Ferma installs no more (RETIRED) taken out: Install does it after adding.
pub fn retire(root: &mut Value) -> Result<Vec<String>, String> {
    take_out(root, |e| RETIRED.iter().any(|&(r, _)| r == e))
}

fn take_out(root: &mut Value, which: impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    let Value::Object(top) = root else { return Err("the file is not a JSON object".into()) };
    let Some(hooks_v) = get(top, "hooks") else { return Ok(Vec::new()) };
    let Value::Object(hooks) = hooks_v else { return Err("\"hooks\" in the file is not an object".into()) };
    let mut removed = Vec::new();
    // Ours as they are and as earlier versions installed them.
    for &(event, command) in
        OURS.iter().chain(LEGACY.iter()).chain(RETIRED.iter()).filter(|(e, c)| which(e) && !c.is_empty())
    {
        let Some(Value::Array(groups)) = get(hooks, event) else { continue };
        // The groups this emptied go; an empty one the user made stays.
        let mut emptied = vec![false; groups.len()];
        for (i, g) in groups.iter_mut().enumerate() {
            let Value::Object(fields) = g else { continue };
            let Some(Value::Array(hs)) = get(fields, "hooks") else { continue };
            let before = hs.len();
            hs.retain(|h| {
                let ours = is(h, command);
                if ours {
                    // As the file has it: with the guard, by a full path.
                    removed.push(format!("{event}: {}", command_of(h).unwrap_or_default()));
                }
                !ours
            });
            if hs.len() != before {
                emptied[i] = hs.is_empty();
            }
        }
        // "PostToolUse:" — not "PostToolUseFailure: …".
        let changed = emptied.iter().any(|&e| e) || removed.iter().any(|r| r.starts_with(&format!("{event}:")));
        let mut i = 0;
        groups.retain(|_| {
            i += 1;
            !emptied[i - 1]
        });
        if changed && groups.is_empty() {
            hooks.retain(|(name, _)| decode(name) != event);
        }
    }
    if !removed.is_empty() && hooks.is_empty() {
        top.retain(|(name, _)| decode(name) != "hooks");
    }
    Ok(removed)
}

// ---- the file ----

/// `~/.claude/settings.json`.
pub fn default_file() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    home.join(".claude/settings.json")
}

/// Where a link points, also when its target does not exist yet (as the settings of Ferma).
fn resolve(link: &Path) -> PathBuf {
    if let Ok(p) = std::fs::canonicalize(link) {
        return p;
    }
    let mut at = link.to_path_buf();
    for _ in 0..16 {
        match std::fs::read_link(&at) {
            Ok(t) if t.is_absolute() => at = t,
            Ok(t) => at = at.parent().map(|d| d.join(&t)).unwrap_or(t),
            Err(_) => break,
        }
    }
    at
}

/// The file's tree: an empty object when there is no file (or it is empty).
pub fn read(file: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(resolve(file)) {
        Ok(t) if t.trim().is_empty() => Ok(Value::Object(Vec::new())),
        Ok(t) => parse(&t).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Vec::new())),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// The tree into the file, whole or not at all: a temporary file with the target's
/// permissions from its first byte, then `rename` (a link is written where it points).
pub fn write_file(file: &Path, v: &Value) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let target = resolve(file);
    let err = |e: std::io::Error| format!("{}: {e}", target.display());
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(&target).ok();
    // A file with more than one name (a hard link from a dotfiles folder): a new file would
    // part the names, and writing it in place could leave it half written (a full disk). It
    // is left as it is; a symbolic link is written where it points.
    if meta.as_ref().is_some_and(|m| m.nlink() > 1) {
        return Err(format!(
            "{}: the file has other names (hard links); nothing written. Add the hooks by hand (fermactl hooks print), or make it a symbolic link",
            target.display()
        ));
    }
    let mode = meta.map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o600);
    // A name of its own: two writers at once never rename the other's half-written file.
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = target.with_extension(format!("json.ferma-saving-{}-{nanos}", std::process::id()));
    let written = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp)?;
        f.write_all(to_text(v).as_bytes())?;
        // The old file's permissions whole: the mode given at creation is cut by the umask.
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        f.sync_all()?;
        std::fs::rename(&tmp, &target)?;
        // The new name on the disk too.
        if let Some(dir) = target.parent() {
            std::fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEIRS: &str = r#"{
  "model": "opus",
  "permissions": {"allow": ["Bash(ls:*)"], "deny": []},
  "number": 1.50e3,
  "text": "a \"quoted\" \u00e9 é \\ path",
  "hooks": {
    "Stop": [
      {"matcher": "", "hooks": [{"type": "command", "command": "say done"}]}
    ],
    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "check.sh"}]}]
  },
  "z": null, "a": true
}"#;

    #[test]
    fn a_large_object_is_read_in_time() {
        // Review: the check for a key given twice looked at every key before it; a hook with a
        // tool input of 20,000 keys took the agent's dialog 138 s in a debug build.
        let keys: Vec<String> = (0..20_000).map(|i| format!(r#""k{i}":{i}"#)).collect();
        let text = format!("{{{}}}", keys.join(","));
        let started = std::time::Instant::now();
        assert!(parse(&text).is_ok());
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        assert!(parse(r#"{"a":1,"\u0061":2}"#).is_err(), "still the same key twice");
    }

    #[test]
    fn a_file_is_written_as_it_was_but_for_the_indent() {
        let v = parse(THEIRS).unwrap();
        let text = to_text(&v);
        assert!(text.contains(r#""text": "a \"quoted\" \u00e9 é \\ path""#), "{text}");
        assert!(text.contains(r#""number": 1.50e3"#), "numbers as written: {text}");
        // Keys in their order.
        let at = |k: &str| text.find(k).unwrap();
        assert!(at("\"model\"") < at("\"permissions\"") && at("\"z\"") < at("\"a\""));
        assert_eq!(parse(&text).unwrap(), v, "and it reads back the same");
        for bad in ["", "{", "{\"a\" 1}", "[1,]", "{\"a\": tru}", "\"\\x\"", "{} {}", "{\"a\": \"b\n\"}"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn install_adds_what_is_missing_and_keeps_the_rest() {
        let mut v = parse(THEIRS).unwrap();
        let added = install(&mut v, true).unwrap();
        // The five of the statuses, the four of what the agent is doing (FR-AG-12) and StopFailure
        // (FR-AG-3).
        assert_eq!(added.len(), 10, "{added:?}");
        let text = to_text(&v);
        assert!(text.contains("say done") && text.contains("check.sh"), "their hooks stay");
        assert!(text.contains(r#""[ -z \"$FERMA_SOCKET\" ] || exec fermactl status turn-done --hook""#));
        // The Stop event keeps its own group first, ours after it.
        assert!(text.find("say done").unwrap() < text.find("fermactl status turn-done").unwrap());
        // A second run adds nothing and changes nothing.
        let again = parse(&text).unwrap();
        let mut v2 = again.clone();
        assert!(install(&mut v2, true).unwrap().is_empty());
        assert_eq!(to_text(&v2), text);
    }

    #[test]
    fn uninstall_takes_only_ours_and_what_emptied_by_it() {
        let mut v = parse(THEIRS).unwrap();
        install(&mut v, true).unwrap();
        let removed = uninstall(&mut v).unwrap();
        assert_eq!(removed.len(), 10);
        // The file is the user's again (as written anew), their Stop hook there.
        assert_eq!(to_text(&v), to_text(&parse(THEIRS).unwrap()));
        // A file with only ours: no hooks left at all.
        let mut only = Value::Object(Vec::new());
        install(&mut only, true).unwrap();
        uninstall(&mut only).unwrap();
        assert_eq!(to_text(&only), "{}\n");
        // An empty "hooks" the user made stays: it did not empty because of us.
        let mut theirs = parse(r#"{"hooks": {}}"#).unwrap();
        assert!(uninstall(&mut theirs).unwrap().is_empty());
        assert_eq!(to_text(&theirs), "{\n  \"hooks\": {}\n}\n");
    }

    #[test]
    fn json_as_the_grammar_has_it() {
        // Review: numbers the grammar refuses were taken; a key twice; a BOM.
        for ok in ["0", "-0", "1e5", "-1.25E-3", "10", "{\"a\": 1, \"b\": 2}"] {
            assert!(parse(ok).is_ok(), "{ok}");
        }
        for bad in ["01", "1.", "1e", "1-2", "-", ".5", "+1", "{\"a\": 1, \"a\": 2}", "\u{feff}{}"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(decode(r#""a\u00e9\n\ud83d\ude00""#), "aé\n😀");
    }

    #[test]
    fn an_earlier_stop_hook_is_updated_in_place() {
        // FR-HIS-8: Stop now hands the agent's answer over (--hook). The hook an earlier
        // version installed is updated where it is (its group and matcher stay), not doubled;
        // Uninstall takes it out too.
        let earlier = r#"{"hooks": {"Stop": [
            {"matcher": "m", "hooks": [{"type": "command", "command": "fermactl status turn-done"}]},
            {"hooks": [{"type": "command", "command": "say done"}]}
        ]}}"#;
        let mut v = parse(earlier).unwrap();
        let added = install(&mut v, true).unwrap();
        let ours = r#"Stop: [ -z "$FERMA_SOCKET" ] || exec fermactl status turn-done --hook"#;
        assert!(added.contains(&ours.to_string()), "{added:?}");
        let text = to_text(&v);
        assert_eq!(text.matches("turn-done").count(), 1, "updated, not doubled: {text}");
        assert!(text.find("\"matcher\": \"m\"").unwrap() < text.find("turn-done --hook").unwrap());
        assert!(text.find("turn-done --hook").unwrap() < text.find("say done").unwrap(), "in its place: {text}");
        let mut again = parse(&text).unwrap();
        assert!(install(&mut again, true).unwrap().is_empty(), "a second run changes nothing");
        let mut old = parse(earlier).unwrap();
        uninstall(&mut old).unwrap();
        let text = to_text(&old);
        assert!(!text.contains("fermactl") && text.contains("say done"), "{text}");
        // Review: a full path stays; a second old hook goes; the old one beside ours goes.
        let mut v = parse(
            r#"{"hooks": {"Stop": [
                {"hooks": [{"type": "command", "command": "/opt/ferma/bin/fermactl status turn-done"}]},
                {"hooks": [{"type": "command", "command": "fermactl status turn-done"}]}
            ]}}"#,
        )
        .unwrap();
        install(&mut v, true).unwrap();
        let text = to_text(&v);
        assert!(text.contains("\"/opt/ferma/bin/fermactl status turn-done --hook\""), "{text}");
        assert_eq!(text.matches("turn-done").count(), 1, "the second old one went: {text}");
        let mut v = parse(
            r#"{"hooks": {"Stop": [
                {"hooks": [{"type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status turn-done --hook"}]},
                {"hooks": [{"type": "command", "command": "fermactl status turn-done"}]}
            ]}}"#,
        )
        .unwrap();
        let added = install(&mut v, true).unwrap();
        assert!(added.contains(&format!("{ours} (an older one taken out)")), "said: {added:?}");
        assert_eq!(to_text(&v).matches("turn-done").count(), 1, "{}", to_text(&v));
    }

    #[test]
    fn a_hook_by_bare_name_gets_the_guard_in_place() {
        // FR-AG-4: 0.1.21 and 0.1.22 installed `fermactl status …`, which other terminals do
        // not find. Install puts the guard before it where it is; Uninstall knows both.
        let earlier = r#"{"hooks": {
            "UserPromptSubmit": [
                {"matcher": "m", "hooks": [{"type": "command", "command": "fermactl status working", "timeout": 5}]},
                {"hooks": [{"type": "command", "command": "say go"}]}
            ],
            "Notification": [{"hooks": [{"type": "command", "command": "/opt/ferma/bin/fermactl status waiting --hook"}]}],
            "Stop": [{"hooks": [{"type": "command", "command": "fermactl status turn-done"}]}],
            "SessionEnd": [{"hooks": [{"type": "command", "command": "/opt/ferma/bin/fermactl status idle"}]}]
        }}"#;
        let mut v = parse(earlier).unwrap();
        let added = install(&mut v, true).unwrap();
        assert_eq!(
            added,
            [
                r#"UserPromptSubmit: [ -z "$FERMA_SOCKET" ] || exec fermactl status working --hook"#,
                r#"PermissionRequest: [ -z "$FERMA_SOCKET" ] || exec fermactl status asking --hook"#,
                r#"Stop: [ -z "$FERMA_SOCKET" ] || exec fermactl status turn-done --hook"#,
                r#"SessionEnd: /opt/ferma/bin/fermactl status idle --hook"#,
                r#"PreToolUse: [ -z "$FERMA_SOCKET" ] || exec fermactl doing --hook"#,
                r#"PermissionDenied: [ -z "$FERMA_SOCKET" ] || exec fermactl doing --hook"#,
                r#"PostToolBatch: [ -z "$FERMA_SOCKET" ] || exec fermactl doing --hook"#,
                r#"Interrupt: [ -z "$FERMA_SOCKET" ] || exec fermactl doing --hook"#,
                r#"StopFailure: [ -z "$FERMA_SOCKET" ] || exec fermactl doing --hook"#,
            ],
            "a full path is found everywhere and stays"
        );
        let text = to_text(&v);
        assert_eq!(text.matches("status working").count(), 1, "updated, not doubled: {text}");
        assert_eq!(text.matches("status turn-done").count(), 1, "{text}");
        assert!(text.contains(r#""[ -z \"$FERMA_SOCKET\" ] || exec fermactl status working --hook""#), "{text}");
        assert!(text.contains("\"matcher\": \"m\"") && text.contains("\"timeout\": 5"), "{text}");
        assert!(text.find("status working").unwrap() < text.find("say go").unwrap(), "in its place: {text}");
        assert!(text.contains("\"/opt/ferma/bin/fermactl status idle --hook\""), "{text}");
        assert!(text.contains("\"/opt/ferma/bin/fermactl status waiting --hook\""), "{text}");
        let mut again = parse(&text).unwrap();
        assert!(install(&mut again, true).unwrap().is_empty(), "a second run changes nothing");
        // Install of an older Ferma after this one put its bare hook beside ours: it goes.
        let mut twice = parse(
            r#"{"hooks": {"SessionEnd": [
                {"hooks": [{"type": "command", "command": "fermactl status idle"}]},
                {"hooks": [{"type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status idle --hook"}]}
            ]}}"#,
        )
        .unwrap();
        let added = install(&mut twice, true).unwrap();
        let said = r#"SessionEnd: [ -z "$FERMA_SOCKET" ] || exec fermactl status idle --hook (an older one taken out)"#;
        assert!(added.iter().any(|a| a == said), "{added:?}");
        assert_eq!(to_text(&twice).matches("status idle").count(), 1, "{}", to_text(&twice));
        for before in [earlier, &text] {
            let mut v = parse(before).unwrap();
            uninstall(&mut v).unwrap();
            let left = to_text(&v);
            assert!(!left.contains("fermactl") && left.contains("say go"), "{left}");
        }
    }

    #[test]
    fn the_hooks_of_0_1_24_get_what_they_lack_where_they_are() {
        // FR-AG-11: two of the four read nothing of what the agent tells.
        let four = [
            ("UserPromptSubmit", "working"),
            ("Notification", "waiting --hook"),
            ("Stop", "turn-done --hook"),
            ("SessionEnd", "idle"),
        ];
        let one = |(event, what): &(&str, &str)| {
            format!(
                r#""{event}": [{{"hooks": [{{"type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl status {what}"}}]}}]"#
            )
        };
        let mut v =
            parse(&format!(r#"{{"hooks": {{{}}}}}"#, four.iter().map(one).collect::<Vec<_>>().join(","))).unwrap();
        let added = install(&mut v, true).unwrap();
        // The four get `exec` where they are; the one that tells what the agent asks is new
        // (FR-AG-1), the four of what it is doing (FR-AG-12) and StopFailure (FR-AG-3).
        assert_eq!(added.len(), 10, "{added:?}");
        let text = to_text(&v);
        assert_eq!(text.matches("fermactl").count(), 10, "{text}");
        for (event, command) in OURS {
            assert!(text.contains(&format!("{command}\"")), "{event}: {text}");
        }
        assert!(install(&mut v, true).unwrap().is_empty());
    }

    #[test]
    fn our_hooks_however_written_and_only_ours_go() {
        // Review: two spaces or a full path to fermactl is still ours; a key with an escape is
        // the same key; an empty group the user made stays.
        let mut v = parse(
            r#"{"hoo\u006bs": {"Stop": [
                {"hooks": [{"type": "command", "command": "/usr/local/bin/fermactl  status turn-done  --hook"}]},
                {"matcher": "x", "hooks": []}
            ]}}"#,
        )
        .unwrap();
        let added = install(&mut v, true).unwrap();
        // "Stop:", not "StopFailure:".
        assert!(!added.iter().any(|a| a.starts_with("Stop:")), "{added:?}");
        let text = to_text(&v);
        assert_eq!(text.matches("turn-done").count(), 1, "not added twice: {text}");
        assert!(!text.contains("\"hooks\": {"), "no second hooks object beside the escaped key: {text}");
        uninstall(&mut v).unwrap();
        let text = to_text(&v);
        assert!(text.contains("\"matcher\": \"x\""), "the user's empty group stays: {text}");
        assert!(!text.contains("fermactl"), "{text}");
    }

    #[test]
    fn an_agent_too_old_for_the_events_gets_none_of_them() {
        // FR-AG-12, review: an older Claude Code shows a dialog at each start for an event it does
        // not know, and one older than 2.1.101 ignores the whole file.
        assert_eq!(claude_version("2.1.353 (Claude Code)\n"), Some((2, 1, 353)));
        assert_eq!(claude_version("2.1.335"), Some((2, 1, 335)));
        for bad in ["", "Claude Code", "2.1", "2.1.x (Claude Code)", "2.1.3.4"] {
            assert_eq!(claude_version(bad), None, "{bad:?}");
        }
        assert!((2, 1, 334) < DOING_SINCE && (2, 1, 353) >= DOING_SINCE && (3, 0, 0) >= DOING_SINCE);
        let mut v = parse("{}").unwrap();
        let added = install(&mut v, false).unwrap();
        assert_eq!(added.len(), 5, "the statuses only: {added:?}");
        assert!(!to_text(&v).contains("doing"), "{}", to_text(&v));
        // Updated, it gets them by a second run.
        assert_eq!(install(&mut v, true).unwrap().len(), 5);
    }

    /// The hooks as 0.1.31 installed them: eleven, the guard without `exec`, beside the user's own.
    pub(crate) fn of_0_1_31() -> String {
        let old = [
            ("UserPromptSubmit", "status working", false),
            ("PermissionRequest", "status asking", false),
            ("Notification", "status waiting", false),
            ("Stop", "status turn-done", false),
            ("SessionEnd", "status idle", false),
            ("PreToolUse", "doing", true),
            ("PostToolUse", "doing", true),
            ("PostToolUseFailure", "doing", true),
            ("PermissionDenied", "doing", true),
            ("PostToolBatch", "doing", true),
            ("Interrupt", "doing", false),
        ];
        let events: Vec<String> = old
            .iter()
            .map(|(event, what, background)| {
                let ours = format!(
                    r#"{{"type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl {what} --hook"{}}}"#,
                    if *background { r#", "async": true"# } else { "" }
                );
                let theirs = if *event == "PostToolUse" {
                    r#"{"matcher": "Edit", "hooks": [{"type": "command", "command": "fmt.sh"}]}, "#
                } else {
                    ""
                };
                format!(r#""{event}": [{theirs}{{"hooks": [{ours}]}}]"#)
            })
            .collect();
        format!(r#"{{"model": "opus", "hooks": {{{}}}}}"#, events.join(", "))
    }

    #[test]
    fn the_hooks_of_0_1_31_get_exec_where_they_are_and_two_of_them_go() {
        // FR-AG-12, roadmap (cheaper hooks): a call of a hook is a process of `sh` and one of
        // `fermactl`; `exec` saves one, and PostToolUse and PostToolUseFailure told what
        // PostToolBatch tells anyway.
        let mut v = parse(&of_0_1_31()).unwrap();
        // Nine updated in place, StopFailure new (FR-AG-3).
        let updated = install(&mut v, true).unwrap();
        assert_eq!(updated.len(), 10, "{updated:?}");
        assert!(updated.iter().all(|u| u.contains(r#"[ -z "$FERMA_SOCKET" ] || exec fermactl "#)), "{updated:?}");
        let gone = retire(&mut v).unwrap();
        assert_eq!(
            gone,
            [
                r#"PostToolUse: [ -z "$FERMA_SOCKET" ] || fermactl doing --hook"#,
                r#"PostToolUseFailure: [ -z "$FERMA_SOCKET" ] || fermactl doing --hook"#
            ]
        );
        let text = to_text(&v);
        assert_eq!(text.matches("fermactl").count(), 10, "{text}");
        assert_eq!(text.matches("|| exec fermactl").count(), 10, "{text}");
        assert_eq!(text.matches(r#""async": true"#).count(), 3, "PreToolUse, PermissionDenied, PostToolBatch: {text}");
        // The user's hook of PostToolUse and the rest of the file stay.
        assert!(text.contains("fmt.sh") && text.contains(r#""model": "opus""#), "{text}");
        assert!(!text.contains("PostToolUseFailure"), "the event emptied by it goes: {text}");
        // A second run changes nothing.
        let mut again = parse(&text).unwrap();
        assert!(install(&mut again, true).unwrap().is_empty());
        assert!(retire(&mut again).unwrap().is_empty());
        assert_eq!(to_text(&again), text);
        // Uninstall knows every one of them, in both files.
        for file in [of_0_1_31(), text] {
            let mut v = parse(&file).unwrap();
            uninstall(&mut v).unwrap();
            let left = to_text(&v);
            assert!(!left.contains("fermactl") && left.contains("fmt.sh"), "{left}");
        }
        // A full path of the user's stays as it is: no guard is needed for it.
        let mut v = parse(r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "/opt/f/fermactl status turn-done --hook"}]}]}}"#).unwrap();
        assert!(!install(&mut v, true).unwrap().iter().any(|a| a.starts_with("Stop:")));
        assert!(to_text(&v).contains(r#""/opt/f/fermactl status turn-done --hook""#));
    }

    #[test]
    fn a_file_it_cannot_take_is_left_alone() {
        for bad in [r#"[]"#, r#"{"hooks": []}"#, r#"{"hooks": {"Stop": {}}}"#] {
            let mut v = parse(bad).unwrap();
            let before = v.clone();
            assert!(install(&mut v, true).is_err(), "{bad}");
            assert_eq!(v, before, "nothing changed: {bad}");
        }
    }

    #[test]
    fn the_file_on_disk() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("fermactl-hooks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A link to the real file: the link stays, the file changes; its mode is kept.
        let real = dir.join("real.json");
        std::fs::write(&real, THEIRS).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        let link = dir.join("settings.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut v = read(&link).unwrap();
        install(&mut v, true).unwrap();
        write_file(&link, &v).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("fermactl status idle"));
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
        // Review: a group-writable file stays so, whatever the umask.
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o664)).unwrap();
        write_file(&link, &v).unwrap();
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o664);
        // Review: a file with a second name is not written (in place it could be left half).
        let twin = dir.join("twin.json");
        std::fs::hard_link(&real, &twin).unwrap();
        let before = std::fs::read_to_string(&real).unwrap();
        assert!(write_file(&link, &Value::Object(Vec::new())).unwrap_err().contains("hard links"));
        assert_eq!(std::fs::read_to_string(&real).unwrap(), before);
        // No file: made.
        let none = dir.join("sub/new.json");
        let mut v = read(&none).unwrap();
        install(&mut v, true).unwrap();
        write_file(&none, &v).unwrap();
        assert!(std::fs::read_to_string(&none).unwrap().contains("fermactl status working"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
