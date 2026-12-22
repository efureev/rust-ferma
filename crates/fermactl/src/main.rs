//! fermactl: commands for scripts and agent hooks (FR-CLI-1..7, FR-AG-3, FR-AG-4).

mod attach;
mod hooks;

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use ferma_client::Conn;
use ferma_proto::{A_FORM, ALLOW, ASIDE, ClientKind, DoingStep, FORM, ListBuf, Msg, SessionInfo, Status};
use ferma_pty::Program;

const USAGE: &str = "usage: fermactl <command>

  list [--json]                         sessions: id, name, folder, status, command
  new [--cwd DIR] [--name NAME] [-- COMMAND...]
                                        start a session (a tab when the window is open)
  kill ID                               end a session (SIGHUP, SIGTERM, SIGKILL)
  rename ID NAME                        name a tab
  pin ID, unpin ID                      keep a tab and its history after a quit
  focus ID                              show a session in the window
  status STATE [--message TEXT] [--session ID] [--hook]
                                        set the agent status: working, waiting,
                                        turn-done, asking, idle (--hook reads the message
                                        from the hook JSON on stdin)
  doing --hook                          what the agent is doing, from the hook JSON of
                                        its calls on stdin (under the title of its tab)
  send ID TEXT                          type TEXT into a session
  attach ID                             show a session here; Ctrl+] detaches
  stats [--json]                        memory, output, frames, wakeups
  hooks print                           Claude Code hook settings for statuses and what
                                        the agent is doing
  hooks install|uninstall [--file FILE] [--yes] [--dry-run]
                                        add Ferma's hooks to ~/.claude/settings.json
                                        (or take them out), showing the change first
  shell-integration zsh|bash|fish       the command marks of a shell (Cmd+↑/↓), for
                                        eval in its startup file; zsh of Ferma's
                                        own tabs gets them by itself
  upgrade                               hand every session to the fermad next to
                                        fermactl, without stopping them
  shutdown                              stop fermad and every session; waits until it
                                        has left
  version";

fn socket() -> PathBuf {
    ferma_client::socket_path()
}

fn connect(spawn: bool) -> io::Result<Conn> {
    let path = socket();
    if spawn {
        let (c, hello) = Conn::open(&path, &ferma_client::daemon_path(), ClientKind::Ctl)?;
        return hello.map(|_| c);
    }
    let mut c = Conn::connect(&path).map_err(|e| io::Error::new(e.kind(), format!("fermad is not running ({e})")))?;
    // A connection taken in the moment fermad closes its socket may stay open with nobody there.
    c.hello_within(ClientKind::Ctl, Duration::from_secs(10))?;
    Ok(c)
}

/// The running fermad; None when there is none. One that answers with an error (another protocol
/// version right after an update) runs, and its sessions with it.
fn running() -> io::Result<Option<Conn>> {
    use io::ErrorKind::{ConnectionRefused, NotFound};
    match connect(false) {
        Ok(c) => Ok(Some(c)),
        Err(e) if matches!(e.kind(), NotFound | ConnectionRefused) || ferma_client::closed(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

fn parse_id(s: Option<&String>) -> io::Result<u32> {
    s.and_then(|s| s.parse().ok()).ok_or_else(|| io::Error::other(format!("expected a session id\n\n{USAGE}")))
}

fn expect_done(c: &mut Conn) -> io::Result<()> {
    match c.recv()? {
        Msg::Done | Msg::Created { .. } => Ok(()),
        Msg::Error { text } => Err(io::Error::other(text.to_string())),
        other => Err(io::Error::other(format!("unexpected reply {other:?}"))),
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                o.push('\\');
                o.push_str(&format!("u{:04x}", c as u32));
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn status_label(s: &SessionInfo<'_>) -> String {
    let status = match s.status {
        // FR-SES-12: no program until it is shown.
        _ if s.asleep => "asleep".to_string(),
        Status::Exited => format!("exited ({})", s.exit_code),
        other => other.name().to_string(),
    };
    if s.pinned { format!("{status}, pinned") } else { status }
}

fn list(json: bool) -> io::Result<()> {
    let Some(mut c) = running()? else {
        println!("{}", if json { "[]" } else { "no sessions (fermad is not running)" });
        return Ok(());
    };
    c.send(&Msg::List)?;
    let Msg::Sessions(l) = c.recv()? else { return Err(io::Error::other("unexpected reply")) };
    let sessions: Vec<SessionInfo<'_>> = l.sessions().collect::<Result<_, _>>()?;
    if json {
        let items: Vec<String> = sessions
            .iter()
            .map(|s| {
                format!(
                    "{{\"id\":{},\"name\":{},\"title\":{},\"cwd\":{},\"status\":{},\"message\":{},\"exit_code\":{},\"command\":{},\"pid\":{},\"cols\":{},\"rows\":{},\"started\":{},\"hot_bytes\":{},\"pinned\":{},\"asleep\":{},\"conversation\":{},\"agent\":{},\"doing\":{},\"doing_ms\":{},\"model\":{},\"effort\":{},\"context\":{}}}",
                    s.id,
                    json_str(s.name),
                    json_str(&s.display_title()),
                    json_str(s.cwd),
                    json_str(s.status.name()),
                    json_str(s.status_message),
                    if s.status == Status::Exited { s.exit_code.to_string() } else { "null".into() },
                    json_str(s.command),
                    s.pid,
                    s.cols,
                    s.rows,
                    s.started_unix,
                    s.heap_bytes,
                    s.pinned,
                    s.asleep,
                    if s.conversation.is_empty() { "null".into() } else { json_str(s.conversation) },
                    s.agent.map_or("null".into(), |a| json_str(a.name())),
                    if s.doing.is_empty() { "null".into() } else { json_str(s.doing) },
                    s.doing_ms.map_or("null".into(), |ms| ms.to_string()),
                    // FR-AG-13: what the agent tells of itself.
                    if s.model.is_empty() { "null".into() } else { json_str(s.model) },
                    if s.effort.is_empty() { "null".into() } else { json_str(s.effort) },
                    s.context.map_or("null".into(), |c| c.to_string())
                )
            })
            .collect();
        println!("[{}]", items.join(","));
        return Ok(());
    }
    if sessions.is_empty() {
        println!("no sessions");
        return Ok(());
    }
    let home = ferma_pty::home_dir().to_string_lossy().into_owned();
    let rows: Vec<[String; 5]> = sessions
        .iter()
        .map(|s| {
            let cwd = match s.cwd.strip_prefix(&home) {
                Some(rest) if !home.is_empty() => format!("~{rest}"),
                _ => s.cwd.to_string(),
            };
            // Never print control characters from programs into this terminal.
            let clean = |t: &str| t.chars().map(|c| if c.is_control() { '?' } else { c }).collect::<String>();
            [s.id.to_string(), clean(&s.display_title()), clean(&cwd), status_label(s), clean(s.command)]
        })
        .collect();
    let head = ["ID", "NAME", "FOLDER", "STATUS", "COMMAND"];
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).chain([head[i].len()]).max().unwrap_or(0).min(40);
    let w: Vec<usize> = (0..5).map(width).collect();
    let line = |r: [&str; 5]| {
        let mut s = String::new();
        for (i, cell) in r.iter().enumerate() {
            let cell: String = cell.chars().take(w[i]).collect();
            if i == 4 {
                s.push_str(&cell);
            } else {
                s.push_str(&format!("{cell:<width$}  ", width = w[i]));
            }
        }
        println!("{}", s.trim_end());
    };
    line(head);
    for r in &rows {
        line([&r[0], &r[1], &r[2], &r[3], &r[4]]);
    }
    Ok(())
}

fn stats(json: bool) -> io::Result<()> {
    let mut c = connect(false)?;
    c.send(&Msg::Stats)?;
    let Msg::Counters(l) = c.recv()? else { return Err(io::Error::other("unexpected reply")) };
    let items: Vec<(&str, u64)> = l.counters().collect::<Result<_, _>>()?;
    if json {
        let body: Vec<String> = items.iter().map(|(k, v)| format!("{}:{v}", json_str(k))).collect();
        println!("{{{}}}", body.join(","));
    } else {
        let w = items.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
        for (k, v) in items {
            println!("{k:<w$}  {v}");
        }
    }
    Ok(())
}

fn new(args: &[String]) -> io::Result<()> {
    let mut cwd = std::env::current_dir().ok().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut name = String::new();
    let mut argv = ListBuf::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cwd" => {
                i += 1;
                let dir = PathBuf::from(args.get(i).ok_or_else(|| io::Error::other("--cwd needs a folder"))?);
                cwd = std::fs::canonicalize(&dir)
                    .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.display())))?
                    .to_string_lossy()
                    .into_owned();
            }
            "--name" => {
                i += 1;
                name = args.get(i).cloned().ok_or_else(|| io::Error::other("--name needs a value"))?;
            }
            "--" => {
                for a in &args[i + 1..] {
                    argv.push_str(a);
                }
                break;
            }
            other => return Err(io::Error::other(format!("unknown option {other}\n\n{USAGE}"))),
        }
        i += 1;
    }
    let (cols, rows) = ferma_pty::terminal_size(1).unwrap_or((120, 40));
    let m = Msg::New { cwd: &cwd, name: &name, argv: argv.as_list(), cols, rows };
    let mut tries = 3;
    let session = loop {
        tries -= 1;
        match start(&m) {
            // A fermad that stops (`shutdown` a moment ago) starts nothing more and closes the
            // connection as it leaves: the session goes to the next one.
            Err(e) if tries > 0 && ferma_client::closed(&e) => {}
            done => break done?,
        }
    };
    println!("{session}");
    Ok(())
}

/// The number of the session that `new` started.
fn start(new: &Msg<'_>) -> io::Result<u32> {
    let mut c = connect(true)?;
    c.send(new)?;
    match c.recv()? {
        Msg::Created { session } => Ok(session),
        Msg::Error { text } => Err(io::Error::other(text.to_string())),
        other => Err(io::Error::other(format!("unexpected reply {other:?}"))),
    }
}

/// FR-AG-4: outside a Ferma session (no FERMA_SOCKET) this does nothing and succeeds.
fn status(args: &[String]) -> io::Result<()> {
    if std::env::var_os("FERMA_SOCKET").is_none() {
        return Ok(());
    }
    let state = args.first().ok_or_else(|| io::Error::other(format!("expected a status\n\n{USAGE}")))?;
    let mut status = Status::parse(state).ok_or_else(|| io::Error::other(format!("unknown status {state}")))?;
    let mut message = String::new();
    // FR-AG-1: the parts of a question, each an answer.
    let mut parts = 1;
    let mut hook: Option<Hook> = None;
    let mut session = std::env::var("FERMA_SESSION").ok().and_then(|s| s.parse().ok());
    let above = ferma_pty::programs_above();
    let (caller, agent) = caller(&above);
    let (mut named, mut form_ended) = (false, false);
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--message" => {
                i += 1;
                message = args.get(i).cloned().unwrap_or_default();
            }
            "--session" => {
                i += 1;
                session = Some(parse_id(args.get(i))?);
                named = true;
            }
            "--hook" => {
                // A hook's input may be long: Stop has the agent's answer (FR-HIS-8).
                let mut input = String::new();
                let _ = io::stdin().take(8 << 20).read_to_string(&mut input);
                let read = Hook::read(&input);
                form_ended = read.ends_form();
                if read.asks_nothing() && !form_ended {
                    return Ok(());
                }
                (status, parts) = read.tells(status, &mut message);
                hook = Some(read);
            }
            other => return Err(io::Error::other(format!("unknown option {other}"))),
        }
        i += 1;
    }
    // A script tells no end of what it asked: with another status it is over (FR-AG-1).
    let plain = || if status == Status::Asking { String::new() } else { "?".to_string() };
    let who = hook.as_ref().map_or_else(plain, |h| h.who(status));
    let agents = match hook.as_ref() {
        // FR-AG-15: after `/clear` and `/resume` they go on, and with the agent they end.
        Some(h) if status != Status::Idle || matches!(h.reason.as_deref(), Some("clear" | "resume")) => {
            h.agents.clone()
        }
        _ if status == Status::Idle => Some(String::new()),
        _ => None,
    };
    let agents = agents.unwrap_or_else(|| "?".to_string());
    let Some(session) = session else { return Ok(()) };
    // FR-AG-11: an agent started by an agent (`claude -p` in one of its commands) has the tab's
    // number in its environment; the tab is not its own.
    if caller == Caller::Nested && !named {
        return Ok(());
    }
    let mut c = Conn::connect(&socket())?;
    // A hook must never hang the agent.
    c.set_read_timeout(Some(Duration::from_secs(2)))?;
    c.set_write_timeout(Some(Duration::from_secs(2)))?;
    let run = c.hello_run(ClientKind::Ctl)?;
    // Ferma has quit since and begins to number its tabs anew; an agent in tmux or screen lives
    // on. The tab of this number is somebody else's.
    if !named && std::env::var("FERMA_RUN").is_ok_and(|r| r != run) {
        return Ok(());
    }
    if form_ended {
        c.send(&Msg::Doing { session, step: DoingStep::Batch, call: "", text: A_FORM })?;
        return expect_done(&mut c);
    }
    c.send(&Msg::SetStatus { session, status, message: &message, parts, who: &who, agents: &agents })?;
    expect_done(&mut c)?;
    // A tmux that Ferma 0.1.24 started has no `FERMA_RUN` to tell the tab by: only an agent under
    // fermad is known to be of this tab.
    let ours = std::env::var_os("FERMA_RUN").is_some() || above.iter().any(|p| p.path.ends_with("fermad"));
    let conversation = agent.filter(|_| ours || named).and_then(|a| conversation(a, hook.as_ref(), status));
    if let Some(mut text) = hook.and_then(|h| h.answer).filter(|t| !t.trim().is_empty()) {
        // fermad keeps 256 KiB of it (its start): no more goes.
        let mut end = text.len().min(256 * 1024);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        c.send(&Msg::TurnText { session, text: &text })?;
        expect_done(&mut c)?;
    }
    if let Some(id) = conversation {
        let pid = agent.map_or(0, |a| a.pid);
        let started = ferma_pty::process_started(pid).unwrap_or(0);
        c.send(&Msg::Conversation { session, agent: "claude", id: &id, pid, started })?;
        expect_done(&mut c)?;
    }
    Ok(())
}

/// FR-AG-12: a hook of the agent's calls (PreToolUse, PermissionDenied, PostToolBatch, Interrupt;
/// PostToolUse and PostToolUseFailure as 0.1.31 installed them) tells the tab what the agent is
/// doing; Interrupt and StopFailure end its turn too (FR-AG-3). It runs in the background of the agent at each call: it says nothing, whatever happens,
/// and fails no call.
fn doing(args: &[String]) -> io::Result<()> {
    if std::env::var_os("FERMA_SOCKET").is_none() || !args.iter().any(|a| a == "--hook") {
        return Ok(());
    }
    // A Write carries the whole file; a batch, the answers of its calls (pictures in base64).
    const WHOLE: u64 = 8 << 20;
    let mut stdin = io::stdin().lock();
    let mut bytes = Vec::new();
    let _ = (&mut stdin).take(WHOLE).read_to_end(&mut bytes);
    let fields = if (bytes.len() as u64) < WHOLE {
        let Ok(hooks::Value::Object(fields)) = hooks::parse(&String::from_utf8_lossy(&bytes)) else { return Ok(()) };
        fields
    } else {
        // Longer: only a batch is of use, by the numbers of its calls (review: one of 9 MB ended
        // none of them, and its last call ran on in the line until the next).
        let Some(fields) = long_batch(&bytes, &mut stdin) else { return Ok(()) };
        fields
    };
    let call = text(&fields, "tool_use_id").unwrap_or_default();
    let (step, line) = match text(&fields, "hook_event_name").as_deref() {
        Some("PreToolUse") => {
            let tool = text(&fields, "tool_name").unwrap_or_default();
            // A subagent (or a teammate) has its number; a session started with `--agent` has
            // its type alone, and its calls are no subagent's.
            let agent = text(&fields, "agent_type").filter(|a| !a.is_empty() && text(&fields, "agent_id").is_some());
            match doing_line(&tool, hooks::field(&fields, "tool_input"), agent.as_deref()) {
                Some(line) if agent.is_some() => (DoingStep::StartAside, line),
                Some(line) => (DoingStep::Start, line),
                None => return Ok(()),
            }
        }
        // Ended, as the hooks of 0.1.31 tell it; or denied by auto mode: it does not run.
        Some("PostToolUse" | "PostToolUseFailure" | "PermissionDenied") => (DoingStep::End, String::new()),
        // Every call of the batch has ended, those a rule or a hook denied too (no other event
        // tells of them).
        Some("PostToolBatch") => (DoingStep::End, String::new()),
        Some("Interrupt") => (DoingStep::Stop, String::new()),
        // An API error ended the turn: what the agent shows of it goes with the status, and so
        // into the notification.
        Some("StopFailure") => {
            let error = text(&fields, "error").map(|e| format!("API error: {e}"));
            (
                DoingStep::Stop,
                text(&fields, "last_assistant_message").filter(|m| !m.is_empty()).or(error).unwrap_or_default(),
            )
        }
        _ => return Ok(()),
    };
    let Some(session) = std::env::var("FERMA_SESSION").ok().and_then(|s| s.parse().ok()) else { return Ok(()) };
    // FR-AG-11: an agent started by an agent is not the tab's.
    if caller(&ferma_pty::programs_above()).0 == Caller::Nested {
        return Ok(());
    }
    let tell = || -> io::Result<()> {
        let mut c = Conn::connect(&socket())?;
        c.set_read_timeout(Some(Duration::from_secs(2)))?;
        c.set_write_timeout(Some(Duration::from_secs(2)))?;
        let run = c.hello_run(ClientKind::Ctl)?;
        // Ferma has quit since and numbers its tabs anew: the tab of this number is another's.
        if std::env::var("FERMA_RUN").is_ok_and(|r| r != run) {
            return Ok(());
        }
        // FR-AG-14: nothing of this agent, or subagent, asks any more.
        if text(&fields, "hook_event_name").as_deref() == Some("PostToolBatch") {
            let of = text(&fields, "agent_id").unwrap_or_default();
            c.send(&Msg::Doing { session, step: DoingStep::Batch, call: "", text: &of })?;
            expect_done(&mut c)?;
        }
        // A batch: each of its calls.
        let calls: Vec<String> = match hooks::field(&fields, "tool_calls") {
            Some(hooks::Value::Array(all)) => all
                .iter()
                .take(64)
                .filter_map(|c| if let hooks::Value::Object(o) = c { text(o, "tool_use_id") } else { None })
                .collect(),
            _ => vec![call.clone()],
        };
        for call in &calls {
            c.send(&Msg::Doing { session, step, call, text: &line })?;
            expect_done(&mut c)?;
        }
        Ok(())
    };
    let _ = tell();
    Ok(())
}

/// FR-AG-12: a PostToolBatch longer than is read whole, as the event and the numbers of its calls
/// (at most 64), read to its end a piece at a time. Each call has its number before its answer; a
/// number inside an answer is in a string there, its quotes escaped, and is not taken.
fn long_batch(head: &[u8], rest: &mut impl Read) -> Option<Vec<(String, hooks::Value)>> {
    let calls_at = head.windows(12).position(|w| w == b"\"tool_calls\"")?;
    let event = br#""hook_event_name":"PostToolBatch""#;
    if !head[..calls_at].windows(event.len()).any(|w| w == event) {
        return None;
    }
    let mut ids = Vec::new();
    let mut text = head[calls_at..].to_vec();
    let mut piece = vec![0u8; 64 << 10];
    loop {
        numbers(b"\"tool_use_id\"", &text, &mut ids);
        // A number cut between two pieces is whole in the next: a tail longer than one goes on.
        let tail = text.len().saturating_sub(256);
        text.drain(..tail);
        match rest.read(&mut piece) {
            Ok(0) | Err(_) => break,
            Ok(n) => text.extend_from_slice(&piece[..n]),
        }
    }
    let calls = ids
        .into_iter()
        .map(|id| hooks::Value::Object(vec![("\"tool_use_id\"".into(), hooks::Value::Raw(format!("\"{id}\"")))]))
        .collect();
    let mut fields = vec![
        ("\"hook_event_name\"".into(), hooks::Value::Raw("\"PostToolBatch\"".into())),
        ("\"tool_calls\"".into(), hooks::Value::Array(calls)),
    ];
    // The subagent whose calls they are (FR-AG-14).
    let mut of = Vec::new();
    numbers(b"\"agent_id\"", &head[..calls_at], &mut of);
    fields.extend(of.first().map(|id| ("\"agent_id\"".into(), hooks::Value::Raw(format!("\"{id}\"")))));
    Some(fields)
}

/// The numbers `"tool_use_id": "…"` (`key`) in `text` not in `ids` yet, up to 64 in all.
fn numbers(key: &[u8], text: &[u8], ids: &mut Vec<String>) {
    let mut i = 0;
    while let Some(at) = text[i..].windows(key.len()).position(|w| w == key) {
        i += at + key.len();
        let Some(value) = text[i..].trim_ascii_start().strip_prefix(b":") else { continue };
        let Some(value) = value.trim_ascii_start().strip_prefix(b"\"") else { continue };
        let Some(end) = value.iter().position(|&c| c == b'"') else { continue };
        let id = &value[..end];
        let id = String::from_utf8_lossy(id).into_owned();
        if is_number(&id) && ids.len() < 64 && !ids.contains(&id) {
            ids.push(id);
        }
    }
}

/// FR-AG-12: the line of a call of `tool` with its input, by a subagent of `agent` type when one
/// makes it; None for bookkeeping, which leaves the line as it is.
fn doing_line(tool: &str, input: Option<&hooks::Value>, agent: Option<&str>) -> Option<String> {
    let none = Vec::new();
    let input = if let Some(hooks::Value::Object(o)) = input { o } else { &none };
    let file = |key: &str| {
        text(input, key).map(|p| Path::new(&p).file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned()))
    };
    let said = |key: &str, words: &str| text(input, key).map(|t| format!("{words}{}", line_of(&t)));
    let line = match tool {
        "TodoWrite" | "ToolSearch" | "AskUserQuestion" | "ExitPlanMode" | "EnterPlanMode" | "SubagentHandback"
        | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet" | "TaskOutput" => {
            return None;
        }
        "Bash" | "PowerShell" => text(input, "command").map(|c| line_of(&c)),
        "Edit" | "MultiEdit" => file("file_path").map(|f| format!("Editing {f}")),
        "NotebookEdit" => file("notebook_path").map(|f| format!("Editing {f}")),
        "Write" => file("file_path").map(|f| format!("Writing {f}")),
        "Read" => file("file_path").map(|f| format!("Reading {f}")),
        "Grep" => text(input, "pattern").map(|p| format!("Searching \"{}\"", line_of(&p))),
        "Glob" => said("pattern", "Finding "),
        "WebFetch" => text(input, "url").map(|u| {
            let rest = u.split_once("://").map_or(u.as_str(), |(_, rest)| rest);
            let place = rest.split(['/', '?', '#']).next().unwrap_or(rest);
            // Without a name and password the address may carry: the bar is no place for them.
            format!("Fetching {}", place.rsplit_once('@').map_or(place, |(_, host)| host))
        }),
        "WebSearch" => said("query", "Searching the web: "),
        "Agent" | "Task" => said("description", "Agent: "),
        "Skill" => said("skill", "Skill: "),
        // "mcp__server__tool" as "server: tool".
        t if t.starts_with("mcp__") => {
            let mut parts = t.splitn(3, "__").skip(1);
            match (parts.next(), parts.next()) {
                (Some(server), Some(name)) => Some(format!("{server}: {name}")),
                _ => None,
            }
        }
        _ => None,
    };
    let line = line.filter(|l| !l.trim().is_empty()).unwrap_or_else(|| tool.to_string());
    let line = match agent {
        Some(a) => format!("{a}: {line}"),
        None => line,
    };
    // At most 80 characters, as fermad keeps them.
    Some(if line.chars().count() <= 80 { line } else { line.chars().take(79).chain(['…']).collect() })
}

/// What a hook of the agent was given on stdin: the fields Ferma uses, their escapes undone.
#[derive(Debug, Default)]
struct Hook {
    event: Option<String>,
    /// Notification: what the agent wants.
    message: Option<String>,
    /// Stop: the agent's answer (FR-HIS-8, `last_assistant_message`).
    answer: Option<String>,
    /// FR-AG-11: the number of the conversation.
    id: Option<String>,
    /// SessionEnd: why.
    reason: Option<String>,
    /// Notification: of what kind.
    kind: Option<String>,
    /// PermissionRequest: what it wants to do, in a line, and the parts of a question.
    wants: Option<(String, u8)>,
    /// FR-AG-14: and it is to be allowed: no question, no plan.
    permit: bool,
    /// The number of the subagent that did it (a session started with `--agent` has only its type).
    subagent: Option<String>,
    /// Stop: the subagents that still work, a space between them.
    living: Option<String>,
    /// FR-AG-15, Stop: the agents that still work, as `SetStatus` has them.
    agents: Option<String>,
    /// UserPromptSubmit: not the user's message but the report of a subagent or a command that ran
    /// in the background (Claude Code 2.1.355 begins a turn with it), and the numbers of those that
    /// report, a space between them.
    report: Option<String>,
}

/// The most of a question that is told: a line of a notification.
const ASKS: usize = 200;

impl Hook {
    /// Nothing is there when the input is no JSON object.
    fn read(input: &str) -> Hook {
        let mut h = Hook::default();
        let Ok(hooks::Value::Object(fields)) = hooks::parse(input) else { return h };
        for (k, v) in &fields {
            let hooks::Value::Raw(raw) = v else { continue };
            if !raw.starts_with('"') {
                continue;
            }
            if hooks::decode(k) == "prompt" && raw.starts_with("\"<task-notification>") {
                h.report = Some(reports(&hooks::decode(raw)));
            }
            let to = match hooks::decode(k).as_str() {
                "hook_event_name" => &mut h.event,
                "message" => &mut h.message,
                "last_assistant_message" => &mut h.answer,
                "session_id" => &mut h.id,
                "reason" => &mut h.reason,
                "notification_type" => &mut h.kind,
                _ => continue,
            };
            *to = Some(hooks::decode(raw));
        }
        h.subagent = text(&fields, "agent_id");
        if let Some(hooks::Value::Array(tasks)) = hooks::field(&fields, "background_tasks") {
            let tasks = || tasks.iter().filter_map(|t| if let hooks::Value::Object(o) = t { Some(o) } else { None });
            // The documents do not say that a teammate asks under the number it has here: with one,
            // who still works is not known.
            let kind = |t: &[(String, hooks::Value)]| text(t, "type").unwrap_or_default();
            if !tasks().any(|t| kind(t) == "teammate") {
                h.living = Some(tasks().filter_map(|t| text(t, "id")).take(64).collect::<Vec<_>>().join(" "));
            }
            // FR-AG-15: what ends by itself and reports. A command may be a server, and a teammate
            // stays until it is let go.
            let agents = tasks().filter(|t| matches!(kind(t).as_str(), "subagent" | "workflow"));
            let line = |t: &Vec<(String, hooks::Value)>| {
                let id = text(t, "id").filter(|id| is_number(id))?;
                let what = text(t, "description").or_else(|| text(t, "name")).unwrap_or_default();
                Some(format!("{id} {}", line_of(&what).chars().take(80).collect::<String>()))
            };
            h.agents = Some(agents.filter_map(line).take(64).collect::<Vec<_>>().join("\n"));
        }
        if h.event.as_deref() == Some("PermissionRequest") {
            let tool = text(&fields, "tool_name");
            h.permit = tool.as_ref().is_some_and(|t| t != "AskUserQuestion" && t != "ExitPlanMode");
            h.wants = tool.map(|tool| wants(&tool, hooks::field(&fields, "tool_input")));
        }
        h
    }

    /// FR-AG-1: the agent stands still until the user answers: what it asks ("" when the hook
    /// does not tell) and the parts that take an answer each; None when this event is no question.
    fn asks(&self) -> Option<(String, u8)> {
        match self.event.as_deref()? {
            "PermissionRequest" => Some(self.wants.clone().unwrap_or((String::new(), 1))),
            // The reminder of the same question, 6 seconds later (all that hooks installed by
            // Ferma 0.1.28 and before have).
            "Notification" if self.kind.as_deref() == Some("permission_prompt") => Some((String::new(), 1)),
            _ => None,
        }
    }

    /// What to tell of the event, which `status` was written for in the hook, and its parts.
    fn tells(&self, status: Status, message: &mut String) -> (Status, u8) {
        if let Some((asks, parts)) = self.asks() {
            *message = asks;
            return (Status::Asking, if self.permit { ALLOW } else { parts });
        }
        if let Some(m) = &self.message {
            message.clone_from(m);
        }
        // FR-AG-14: a form of a server, an address to open, a question of a subagent…: a text for
        // the prompt is no answer to these.
        let parts = match self.kind.as_deref() {
            Some("elicitation_dialog" | "elicitation_url_dialog") if status == Status::Waiting => FORM,
            Some("idle_prompt") if status == Status::Waiting => 1,
            _ if status == Status::Waiting || self.report.is_some() => ASIDE,
            _ => 1,
        };
        (status, parts)
    }

    /// FR-AG-14: whose the status is, as `SetStatus` has it.
    fn who(&self, status: Status) -> String {
        match status {
            Status::Asking => self.subagent.clone().unwrap_or_default(),
            Status::TurnDone => self.living.clone().unwrap_or_else(|| "?".to_string()),
            Status::Working => self.report.clone().unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// A Notification that only tells of something: the agent does not wait for it, and what it
    /// did before it goes on doing (FR-AG-3).
    fn asks_nothing(&self) -> bool {
        let told = [
            "auth_success",
            "auth_storage_failure",
            "elicitation_complete",
            "elicitation_response",
            "agent_completed",
            "quota_auto_resume_fired",
            "plugin_notification",
        ];
        self.event.as_deref() == Some("Notification") && self.kind.as_deref().is_some_and(|k| told.contains(&k))
    }

    /// FR-AG-14: the form of a server is gone, sent or not.
    fn ends_form(&self) -> bool {
        self.event.as_deref() == Some("Notification")
            && matches!(self.kind.as_deref(), Some("elicitation_complete" | "elicitation_response"))
    }

    /// FR-AG-11: the conversation the tab has from now on, "" for none; None when this event
    /// changes nothing. "other" is the end by a signal: the tab closes, Ferma quits.
    fn conversation(&self) -> Option<String> {
        match self.event.as_deref()? {
            "SessionEnd" => (self.reason.as_deref() != Some("other")).then(String::new),
            _ => self.id.clone(),
        }
    }
}

/// The number of a task, as Claude Code gives them.
fn is_number(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// FR-AG-15: the numbers of those whose reports are in the prompt `s`, a space between them. Only
/// where a report begins: what an agent wrote in its own may look the same.
fn reports(s: &str) -> String {
    let id = |part: &str| {
        let (id, _) = part.trim_start().strip_prefix("<task-id>")?.split_once("</task-id>")?;
        is_number(id).then(|| id.to_string())
    };
    s.split("<task-notification>").filter_map(id).take(64).collect::<Vec<_>>().join(" ")
}

/// The string `key` of an object, its escapes undone.
fn text(obj: &[(String, hooks::Value)], key: &str) -> Option<String> {
    match hooks::field(obj, key)? {
        hooks::Value::Raw(raw) if raw.starts_with('"') => Some(hooks::decode(raw)),
        _ => None,
    }
}

/// What a tool of the agent with this input wants, in a line, and the parts of a question that
/// take an answer each (FR-AG-1).
fn wants(tool: &str, input: Option<&hooks::Value>) -> (String, u8) {
    let none = Vec::new();
    let input = if let Some(hooks::Value::Object(o)) = input { o } else { &none };
    let cut = |s: String, room: usize| -> String {
        if s.chars().count() <= room { s } else { s.chars().take(room - 1).chain(['…']).collect() }
    };
    match tool {
        "ExitPlanMode" => ("The plan is ready for your answer".to_string(), 1),
        "AskUserQuestion" => {
            let all: &[hooks::Value] =
                if let Some(hooks::Value::Array(a)) = hooks::field(input, "questions") { a } else { &[] };
            let first =
                all.first().and_then(|q| if let hooks::Value::Object(o) = q { text(o, "question") } else { None });
            let parts = u8::try_from(all.len()).unwrap_or(u8::MAX).clamp(1, ALLOW - 1);
            // Choices to tick: a digit ticks one, and so does Enter (Claude Code 2.1.355).
            let ticks = all.iter().any(|q| {
                let hooks::Value::Object(q) = q else { return false };
                matches!(hooks::field(q, "multiSelect"), Some(hooks::Value::Raw(raw)) if raw.trim() == "true")
            });
            let (said, parts) = match first {
                None => ("A question for you".to_string(), parts),
                Some(q) if parts == 1 => (cut(line_of(&q), ASKS), 1),
                // The first part cut to leave room for how many more there are.
                Some(q) => {
                    let more = format!(" (and {} more)", parts - 1);
                    (cut(line_of(&q), ASKS - more.chars().count()) + &more, parts)
                }
            };
            (said, if ticks { FORM } else { parts })
        }
        _ => {
            // "mcp__server__tool" as "server tool".
            let name = tool.strip_prefix("mcp__").map_or_else(|| tool.to_string(), |t| t.replace("__", " "));
            let keys = ["command", "file_path", "notebook_path", "url", "query", "pattern", "path", "skill"];
            let said = match keys.iter().find_map(|k| text(input, k)) {
                Some(what) => format!("Allow {name}: {}", line_of(&what)),
                None => format!("Allow {name}"),
            };
            (cut(said, ASKS), 1)
        }
    }
}

/// The first line of `s` that says something, its spaces single; "…" when there are more.
fn line_of(s: &str) -> String {
    let mut lines = s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() { format!("{first} …") } else { first }
}

/// FR-AG-11: the conversation of the tab after what `agent` did: "" for none, None when that says
/// nothing of it. The hooks of other agents may be given to fermactl too: those have no say.
fn conversation(agent: &Program, hook: Option<&Hook>, status: Status) -> Option<String> {
    match hook {
        // It says one thing and ends; nobody goes on with it.
        _ if ferma_client::answers_once(&agent.args) => None,
        Some(h) => h.conversation(),
        // The SessionEnd hook as Ferma wrote it before: with no word of why.
        None => (status == Status::Idle).then(String::new),
    }
}

/// Who runs this `fermactl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Caller {
    /// An agent, through a hook.
    Agent,
    /// An agent started by an agent.
    Nested,
    Other,
}

/// By the programs above it, nearest first: a hook is a child of the agent, with a shell
/// between them or without. What is above fermad is no business of the tab: Ferma itself may
/// have been started by an agent of another terminal. The agent as well, when there is one.
fn caller(above: &[Program]) -> (Caller, Option<&Program>) {
    let name = |p: &Program| p.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let shell = |p: &&Program| matches!(name(p).as_str(), "sh" | "bash" | "zsh" | "dash" | "fish");
    // Its own installer names the file by the version, in …/claude/versions/; npm runs a script.
    let script = |a: &String| Path::new(a).ends_with("claude") || a.contains("/claude-code/");
    // One that gave itself a title has no arguments left.
    let in_node = |p: &Program| {
        let titled = p.args.first().is_some_and(|a| a == "claude");
        matches!(name(p).as_str(), "node" | "bun") && (titled || p.args.get(1).is_some_and(script))
    };
    let agent = |p: &&Program| {
        name(p) == "claude" || p.path.parent().is_some_and(|d| d.ends_with("claude/versions")) || in_node(p)
    };
    let mut rest = above.iter().take_while(|p| name(p) != "fermad").skip_while(shell).peekable();
    let Some(first) = rest.next().filter(agent) else { return (Caller::Other, None) };
    // The script of the npm package that starts the program of the same package: one agent.
    rest.next_if(|p| in_node(p));
    let nested = rest.any(|p| agent(&p));
    (if nested { Caller::Nested } else { Caller::Agent }, Some(first))
}

const HOOKS: &str = r#"{
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status working --hook" }] }],
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status asking --hook" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status waiting --hook" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status turn-done --hook" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl status idle --hook" }] }],
    "PreToolUse": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl doing --hook", "async": true }] }],
    "PermissionDenied": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl doing --hook", "async": true }] }],
    "PostToolBatch": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl doing --hook", "async": true }] }],
    "Interrupt": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl doing --hook" }] }],
    "StopFailure": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || exec fermactl doing --hook" }] }]
  },
  "statusLine": { "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || [ -z \"$FERMA_SESSION\" ] || [ -z \"$FERMA_RUN\" ] || [ ! -O \"${FERMA_SOCKET%/*}\" ] || { read -r j; printf '%s\\n' \"$j\" > \"${FERMA_SOCKET%/*}/agent-$FERMA_RUN-$FERMA_SESSION.json\"; }" }
}"#;

fn simple(msg: Msg<'_>) -> io::Result<()> {
    let mut c = connect(false)?;
    c.send(&msg)?;
    expect_done(&mut c)
}

fn run(args: &[String]) -> io::Result<()> {
    let cmd = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    let json = rest.iter().any(|a| a == "--json");
    match cmd {
        "list" | "ls" => list(json),
        "new" => new(rest),
        "kill" => simple(Msg::Kill { session: parse_id(rest.first())? }),
        "rename" => {
            let name = rest.get(1..).unwrap_or_default().join(" ");
            simple(Msg::Rename { session: parse_id(rest.first())?, name: &name })
        }
        "pin" | "unpin" => simple(Msg::SetPinned { session: parse_id(rest.first())?, pinned: cmd == "pin" }),
        "focus" => simple(Msg::Focus { session: parse_id(rest.first())? }),
        "status" => status(rest),
        "doing" => doing(rest),
        "send" => {
            let id = parse_id(rest.first())?;
            let text = rest.get(1..).unwrap_or_default().join(" ");
            let mut c = connect(false)?;
            c.send(&Msg::Input { session: id, bytes: text.as_bytes() })?;
            // The reply to List confirms the input was taken; an error comes first.
            c.send(&Msg::List)?;
            match c.recv()? {
                Msg::Error { text } => Err(io::Error::other(text.to_string())),
                _ => Ok(()),
            }
        }
        "attach" => {
            let id = parse_id(rest.first())?;
            attach::run(connect(false)?, id)
        }
        "stats" => stats(json),
        "hooks" if rest.first().map(String::as_str) == Some("print") => {
            println!("{HOOKS}");
            // FR-AG-12: on stderr, so that the fragment stays JSON.
            let (a, b, c) = hooks::DOING_SINCE;
            eprintln!(
                "the hooks of `fermactl doing` need Claude Code {a}.{b}.{c} or later: leave them out for an older one"
            );
            Ok(())
        }
        "hooks" if matches!(rest.first().map(String::as_str), Some("install" | "uninstall")) => {
            hooks_change(rest[0] == "install", &rest[1..])
        }
        // FR-HIS-8: for bash, ssh hosts with fermactl, or shell_integration = false.
        "shell-integration" => match rest.first().map(String::as_str) {
            Some("zsh") => {
                print!("{}", include_str!("../../ferma-daemon/shell/ferma.zsh"));
                Ok(())
            }
            Some("bash") => {
                print!("{}", include_str!("../../ferma-daemon/shell/ferma.bash"));
                Ok(())
            }
            Some("fish") => {
                print!("{}", include_str!("../../ferma-daemon/shell/ferma.fish"));
                Ok(())
            }
            _ => Err(io::Error::other("fermactl shell-integration zsh|bash|fish")),
        },
        "upgrade" => {
            // FR-SES-10: the fermad installed next to this fermactl takes over.
            let daemon = ferma_client::daemon_path();
            ferma_client::upgrade(&socket(), &daemon)?;
            println!("fermad now runs {}", daemon.display());
            Ok(())
        }
        "shutdown" => match running()? {
            Some(mut c) => {
                c.send(&Msg::Shutdown)?;
                expect_done(&mut c)?;
                // That was "I will": its programs have a few seconds to end. It closes the
                // connection as it leaves, and what comes after this command finds none running.
                while c.recv().is_ok() {}
                Ok(())
            }
            None => Ok(()),
        },
        "version" | "--version" => {
            println!("fermactl {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

/// FR-AG-12: the Claude Code the user runs, by what `--version` says.
enum Claude {
    Of((u32, u32, u32)),
    /// Found, and what it said has no version (or it said nothing in time).
    Unknown(PathBuf),
    Missing,
}

/// `FERMA_CLAUDE`, else `claude` in PATH or where its installers put it: the window of Ferma has a
/// short PATH, and npm under nvm, volta or bun puts it in folders of their own.
fn claude() -> Claude {
    use std::io::BufRead as _;
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let found = match std::env::var_os("FERMA_CLAUDE").map(PathBuf::from) {
        Some(p) => Some(p),
        None => {
            let in_path = std::env::var_os("PATH")
                .map(|p| std::env::split_paths(&p).map(|d| d.join("claude")).collect::<Vec<_>>())
                .unwrap_or_default();
            // nvm keeps a folder a Node version; the newest name last.
            let mut nvm: Vec<PathBuf> = std::fs::read_dir(home.join(".nvm/versions/node"))
                .map(|d| d.flatten().map(|e| e.path().join("bin/claude")).collect())
                .unwrap_or_default();
            nvm.sort();
            let usual = [
                ".local/bin/claude",
                ".claude/local/claude",
                ".npm-global/bin/claude",
                ".bun/bin/claude",
                ".volta/bin/claude",
                ".local/share/mise/shims/claude",
                ".asdf/shims/claude",
            ]
            .map(|p| home.join(p));
            let system = ["/opt/homebrew/bin/claude", "/usr/local/bin/claude"].map(PathBuf::from);
            in_path.into_iter().chain(usual).chain(nvm.into_iter().rev()).chain(system).find(|p| p.is_file())
        }
    };
    let Some(program) = found else { return Claude::Missing };
    let Ok(mut child) = std::process::Command::new(&program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return Claude::Unknown(program);
    };
    // Its first line, at most 5 s: a program that hangs, or leaves a child with the pipe open,
    // holds no Install.
    let out = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        if let Some(o) = out {
            let _ = std::io::BufReader::new(o.take(4096)).read_line(&mut line);
        }
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(5)).ok();
    let _ = child.kill();
    let _ = child.wait();
    match line.as_deref().and_then(hooks::claude_version) {
        Some(v) => Claude::Of(v),
        None => Claude::Unknown(program),
    }
}

/// FR-AG-3: Ferma's hooks into an agent's settings file, or out of it, after showing what
/// changes and a yes (`--yes`, or typed at a terminal); `--dry-run` only shows it.
fn hooks_change(install: bool, args: &[String]) -> io::Result<()> {
    use std::io::{BufRead, IsTerminal, Write};
    let mut file = hooks::default_file();
    let (mut yes, mut dry) = (false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--yes" => yes = true,
            "--dry-run" => dry = true,
            "--file" => {
                i += 1;
                file = args.get(i).map(PathBuf::from).ok_or_else(|| io::Error::other("--file needs a path"))?;
            }
            a => return Err(io::Error::other(format!("unknown option {a}"))),
        }
        i += 1;
    }
    // FR-AG-12: the hooks of what the agent is doing only for an agent that knows their events;
    // one known to be older does not keep them (it shows a dialog at each start for them).
    // Asked before the file is read: that takes seconds, and what an agent saves meanwhile stays.
    let claude = if install { claude() } else { Claude::Missing };
    let mut tree = hooks::read(&file).map_err(io::Error::other)?;
    let with_doing = matches!(claude, Claude::Of(v) if v >= hooks::DOING_SINCE);
    let too_old = matches!(claude, Claude::Of(v) if v < hooks::DOING_SINCE);
    let theirs = std::cell::Cell::new(false);
    let change = |tree: &mut hooks::Value| -> Result<Vec<String>, String> {
        if !install {
            let mut all: Vec<String> = hooks::uninstall(tree)?.into_iter().map(|c| format!("- {c}")).collect();
            if hooks::uninstall_status_line(tree)? {
                all.push(format!("- statusLine: {}", hooks::STATUS_LINE));
            }
            return Ok(all);
        }
        let mut all: Vec<String> = hooks::install(tree, with_doing)?.into_iter().map(|c| format!("+ {c}")).collect();
        // What Ferma installs no more goes (0.1.31's PostToolUse and PostToolUseFailure).
        all.extend(hooks::retire(tree)?.into_iter().map(|c| format!("- {c}")));
        if too_old {
            all.extend(hooks::uninstall_doing(tree)?.into_iter().map(|c| format!("- {c}")));
        }
        // FR-AG-13: what the agent tells of itself.
        match hooks::install_status_line(tree)? {
            hooks::StatusLine::Added => all.push(format!("+ statusLine: {}", hooks::STATUS_LINE)),
            hooks::StatusLine::Updated => {
                all.push(format!("+ statusLine: {} (an older one taken out)", hooks::STATUS_LINE))
            }
            hooks::StatusLine::Already => {}
            hooks::StatusLine::Theirs => theirs.set(true),
        }
        Ok(all)
    };
    let changes = change(&mut tree).map_err(io::Error::other)?;
    if theirs.get() {
        println!(
            "your own status line stays: the agent's model, context and limits in Ferma need Ferma's in its place"
        );
    }
    if install && !with_doing {
        let (a, b, c) = hooks::DOING_SINCE;
        let why = match &claude {
            Claude::Of((x, y, z)) => format!("(Claude Code is {x}.{y}.{z}): update it and install again"),
            Claude::Unknown(p) => {
                format!("(no version in what {} --version says): check it and install again", p.display())
            }
            Claude::Missing => "and none was found here: run `fermactl hooks install` in a tab of Ferma".to_string(),
        };
        println!("what the agent is doing needs Claude Code {a}.{b}.{c} or later {why}");
    }
    let shown = file.display();
    if changes.is_empty() {
        println!(
            "{}",
            if install {
                format!("Ferma's hooks are in {shown} already")
            } else {
                format!("no Ferma hooks in {shown}")
            }
        );
        return Ok(());
    }
    let adds = changes.iter().any(|c| c.starts_with('+'));
    println!("{} {shown}:", if adds { "to add to" } else { "to take out of" });
    for c in &changes {
        println!("  {c}");
    }
    if dry {
        return Ok(());
    }
    if !yes {
        if !io::stdin().is_terminal() {
            return Err(io::Error::other("nothing written: run with --yes to write it"));
        }
        // The question on stderr: with stdout in a file it still reaches the one who answers,
        // and so does the list it is about.
        if !io::stdout().is_terminal() {
            for c in &changes {
                eprintln!("  {c}");
            }
        }
        eprint!("write it? [y/N] ");
        io::stderr().flush()?;
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            println!("nothing written");
            return Ok(());
        }
        // The file as it is now: what the agent saved while the question was open stays
        // (the change shown is made again on it).
        tree = hooks::read(&file).map_err(io::Error::other)?;
        let again = change(&mut tree).map_err(io::Error::other)?;
        if again.is_empty() {
            println!("nothing to write: the file has it already");
            return Ok(());
        }
        // The file changed while the question was open: say what is written now.
        if again != changes {
            println!("the file changed meanwhile; written now:");
            for c in &again {
                println!("  {c}");
            }
        }
    }
    hooks::write_file(&file, &tree).map_err(io::Error::other)?;
    println!("written");
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fermactl: {e}");
            // Hooks must not fail the agent because Ferma is unavailable (FR-AG-4).
            if args.first().is_some_and(|a| a == "status") { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn print_and_install_are_the_same_hooks() {
        // FR-AG-3: what `hooks print` shows is what `hooks install` adds.
        let mut printed = hooks::parse(HOOKS).unwrap();
        assert!(hooks::install(&mut printed, true).unwrap().is_empty(), "nothing missing from the printed fragment");
        // FR-AG-13: the status line too, as it is written.
        assert_eq!(hooks::install_status_line(&mut printed).unwrap(), hooks::StatusLine::Already);
    }

    #[test]
    fn hook_message_is_extracted() {
        let j = r#"{"session_id":"x","hook_event_name":"Notification","message":"Claude needs your permission to use \"Bash\"\nok"}"#;
        assert_eq!(Hook::read(j).message.unwrap(), "Claude needs your permission to use \"Bash\"\nok");
        // Only a field of the event itself: not one of an object in it, nor text that looks like it.
        for j in ["{}", "", "[1]", r#"{"tool":{"message":"no"}}"#, r#"{"prompt":"\"message\":\"no\""}"#] {
            assert_eq!(Hook::read(j).message, None, "{j}");
        }
    }

    #[test]
    fn a_hook_says_what_the_agent_asks() {
        // FR-AG-1: as Claude Code 2.1.351 sends them.
        let of = |event: &str, rest: &str| {
            Hook::read(&format!(r#"{{"session_id":"x","hook_event_name":"{event}",{rest}}}"#)).asks()
        };
        let asked = |tool: &str, input: &str| {
            of("PermissionRequest", &format!(r#""tool_name":"{tool}","tool_input":{input}"#)).unwrap()
        };
        let asks = |tool: &str, input: &str| asked(tool, input).0;
        for (tool, input, says) in [
            (
                "Bash",
                r#"{"command":"rm -rf node_modules","description":"Remove it"}"#,
                "Allow Bash: rm -rf node_modules",
            ),
            ("Bash", r#"{"command":"\n  cat <<'E' > a\nb\nE","timeout":5}"#, "Allow Bash: cat <<'E' > a …"),
            ("Edit", r#"{"old_string":"command","file_path":"/a/b.rs"}"#, "Allow Edit: /a/b.rs"),
            ("NotebookEdit", r#"{"notebook_path":"/a/b.ipynb"}"#, "Allow NotebookEdit: /a/b.ipynb"),
            ("WebFetch", r#"{"prompt":"read","url":"https://example.com/"}"#, "Allow WebFetch: https://example.com/"),
            ("WebSearch", r#"{"query":"rust"}"#, "Allow WebSearch: rust"),
            ("mcp__github__create_issue", r#"{"title":"x"}"#, "Allow github create_issue"),
            ("Bash", "{}", "Allow Bash"),
            ("ExitPlanMode", r#"{"plan":"1. do"}"#, "The plan is ready for your answer"),
            ("AskUserQuestion", r#"{"questions":[{"question":"Tea or coffee?","header":"Drink"}]}"#, "Tea or coffee?"),
            ("AskUserQuestion", r#"{"questions":[{"question":"A?"},{"question":"B?"}]}"#, "A? (and 1 more)"),
            ("AskUserQuestion", r#"{"questions":7}"#, "A question for you"),
        ] {
            assert_eq!(asks(tool, input), says, "{tool} {input}");
        }
        let long = asks("Bash", &format!(r#"{{"command":"echo {}"}}"#, "я".repeat(5000)));
        assert!(long.ends_with('…') && long.chars().count() <= 200, "{}", long.chars().count());
        // FR-AG-1: a question in parts says how many, also when its first part is long (review:
        // the cut took that away).
        assert_eq!(asked("AskUserQuestion", r#"{"questions":[{"question":"A?"},{"question":"B?"}]}"#).1, 2);
        assert_eq!(asked("Bash", r#"{"command":"ls (and 2 more)"}"#).1, 1);
        let first = "а".repeat(300);
        let (text, parts) =
            asked("AskUserQuestion", &format!(r#"{{"questions":[{{"question":"{first}"}},{{"question":"B?"}}]}}"#));
        assert_eq!(parts, 2);
        assert!(text.ends_with("… (and 1 more)") && text.chars().count() <= 200, "{text}");
        // Choices to tick: a digit is no answer (Claude Code 2.1.355).
        let ticks = r#"{"questions":[{"question":"A?","multiSelect":false},{"question":"B?","multiSelect":true}]}"#;
        assert_eq!(asked("AskUserQuestion", ticks), ("A? (and 1 more)".to_string(), FORM));
        // The reminder says no more than that it waits; the others are no question.
        assert_eq!(of("PermissionRequest", r#""cwd":"/""#), Some((String::new(), 1)));
        assert_eq!(
            of("Notification", r#""message":"m","notification_type":"permission_prompt""#),
            Some((String::new(), 1))
        );
        assert_eq!(of("Notification", r#""message":"m","notification_type":"idle_prompt""#), None);
        assert_eq!(of("Stop", r#""last_assistant_message":"m""#), None);
    }

    #[test]
    fn a_hook_tells_what_a_text_for_the_prompt_would_not_answer() {
        // FR-AG-14, review: a reply from a notification went into a form of an MCP server, and a
        // request of a subagent was taken for one of the main agent (fields of Claude Code 2.1.355).
        let of = |status, rest: &str| {
            let mut message = String::new();
            let hook = Hook::read(&format!(r#"{{"session_id":"x",{rest}}}"#));
            let (status, parts) = hook.tells(status, &mut message);
            (status, parts, message, hook.who(status))
        };
        let event =
            |kind: &str| format!(r#""hook_event_name":"Notification","message":"m","notification_type":"{kind}""#);
        let waits = |kind: &str| of(Status::Waiting, &event(kind));
        assert_eq!(waits("idle_prompt"), (Status::Waiting, 1, "m".into(), "".into()));
        for (kind, parts) in [
            ("elicitation_dialog", FORM),
            ("elicitation_url_dialog", FORM),
            ("agent_needs_input", ASIDE),
            ("a new one", ASIDE),
        ] {
            assert_eq!(waits(kind), (Status::Waiting, parts, "m".into(), "".into()), "{kind}");
        }
        let ends = |kind: &str| Hook::read(&format!("{{{}}}", event(kind))).ends_form();
        assert!(ends("elicitation_response") && ends("elicitation_complete") && !ends("elicitation_dialog"));
        assert_eq!(waits("permission_prompt"), (Status::Asking, 1, "".into(), "".into()));
        let old = of(Status::Waiting, r#""hook_event_name":"Notification","message":"m""#);
        assert_eq!(old.1, ASIDE, "an older one does not tell a request from the end of a turn");
        // These only tell of something: the tab said "waits for input" though nothing does.
        let quiet = |kind: &str| Hook::read(&format!("{{{}}}", event(kind))).asks_nothing();
        for kind in ["auth_success", "elicitation_response", "agent_completed", "quota_auto_resume_fired"] {
            assert!(quiet(kind), "{kind}");
        }
        for kind in ["idle_prompt", "permission_prompt", "elicitation_dialog", "quota_auto_resume_stale", "a new one"] {
            assert!(!quiet(kind), "{kind}");
        }
        let asks = r#""hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}"#;
        assert_eq!(of(Status::Asking, asks), (Status::Asking, ALLOW, "Allow Bash: ls".into(), "".into()));
        // A question is answered in the tab, whatever it begins with.
        let question = r#""hook_event_name":"PermissionRequest","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Allow the deploy?"}]}"#;
        assert_eq!(of(Status::Asking, question), (Status::Asking, 1, "Allow the deploy?".into(), "".into()));
        let subagent = format!(r#"{asks},"agent_id":"a2a6cd2a76ac57b55","agent_type":"general-purpose""#);
        assert_eq!(of(Status::Asking, &subagent).3, "a2a6cd2a76ac57b55");
        // Who works still, for the requests of those that were stopped.
        let stop = |rest: &str| of(Status::TurnDone, &format!(r#""hook_event_name":"Stop"{rest}"#));
        assert_eq!(stop(""), (Status::TurnDone, 1, "".into(), "?".into()), "an older one does not tell");
        assert_eq!(stop(r#","background_tasks":[]"#).3, "");
        let two =
            r#","background_tasks":[{"id":"a1","type":"subagent","status":"running"},{"id":"b2","type":"shell"}]"#;
        assert_eq!(stop(two).3, "a1 b2");
        let team = r#","background_tasks":[{"id":"a1","type":"subagent"},{"id":"t1","type":"teammate"}]"#;
        assert_eq!(stop(team).3, "?", "a teammate may ask under another number");
        // The report of a subagent is no message of the user: a draft lies there still.
        let prompt =
            |text: &str| of(Status::Working, &format!(r#""hook_event_name":"UserPromptSubmit","prompt":"{text}""#)).1;
        assert_eq!(prompt("<task-notification>\\n<task-id>a1</task-id>"), ASIDE);
        assert_eq!(prompt("what is a <task-notification>?"), 1);
    }

    #[test]
    fn a_hook_tells_which_agents_work_on_and_which_report() {
        // FR-AG-15: the fields of Claude Code 2.1.355, its other kinds of tasks as its documents
        // name them.
        let task =
            |id: &str, kind: &str, more: &str| format!(r#"{{"id":"{id}","type":"{kind}","status":"running"{more}}}"#);
        let stop = |tasks: &[String]| {
            Hook::read(&format!(r#"{{"hook_event_name":"Stop","background_tasks":[{}]}}"#, tasks.join(","))).agents
        };
        let said = |d: &str| format!(r#","description":"{d}""#);
        let all = [
            task("a1", "subagent", &said("Fix the\\n tests")),
            task("b1", "shell", &said("Dev server")),
            task("w1", "workflow", r#","name":"review-changes""#),
            task("m1", "monitor", &said("The log")),
            task("t1", "teammate", &said("Anna")),
            task("c1", "cloud session", &said("x")),
            task("a2", "subagent", ""),
            task("a 3", "subagent", &said("no number")),
        ];
        assert_eq!(stop(&all).as_deref(), Some("a1 Fix the …\nw1 review-changes\na2 "));
        assert_eq!(stop(&all[1..2]).as_deref(), Some(""), "a server holds no tab");
        assert_eq!(Hook::read(r#"{"hook_event_name":"Stop"}"#).agents, None, "an older one does not tell");
        assert!(stop(&[task("a1", "subagent", &said(&"x".repeat(1000)))]).unwrap().len() < 100);
        let report = |prompt: &str| {
            Hook::read(&format!(r#"{{"hook_event_name":"UserPromptSubmit","prompt":"{prompt}"}}"#)).who(Status::Working)
        };
        let of =
            |id: &str, more: &str| format!("<task-notification>\\n<task-id>{id}</task-id>{more}</task-notification>");
        assert_eq!(report(&of("a1", "")), "a1");
        assert_eq!(report(&(of("a1", "<result>a<task-id>a9</task-id></result>") + "\\n" + &of("b2", ""))), "a1 b2");
        assert_eq!(report("go on"), "");
    }

    #[test]
    fn a_hook_tells_whose_conversation_goes_on_and_which_ended() {
        // FR-AG-11: as Claude Code 2.1.346 sends them.
        let of = |j: &str| Hook::read(j).conversation();
        let id = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";
        for event in ["UserPromptSubmit", "Stop", "Notification"] {
            let j = format!(r#"{{"session_id":"{id}","hook_event_name":"{event}","cwd":"/tmp"}}"#);
            assert_eq!(of(&j).as_deref(), Some(id), "{event}");
        }
        for (reason, forgotten) in
            [("prompt_input_exit", true), ("clear", true), ("resume", true), ("logout", true), ("other", false)]
        {
            let j = format!(r#"{{"session_id":"{id}","hook_event_name":"SessionEnd","reason":"{reason}"}}"#);
            assert_eq!(of(&j).as_deref(), forgotten.then_some(""), "{reason}");
        }
        // Another agent's hook, or a JSON of something else, says nothing of it.
        assert_eq!(of(r#"{"message":"look"}"#), None);
    }

    #[test]
    fn an_agent_that_answers_once_has_no_conversation() {
        // FR-AG-11: `claude -p` typed into a shell ends with "other", as one that is cut short.
        let agent = |line: &str| Program { args: line.split(' ').map(str::to_string).collect(), ..Program::default() };
        let hook = Hook::read(r#"{"hook_event_name":"UserPromptSubmit","session_id":"x"}"#);
        assert_eq!(conversation(&agent("claude"), Some(&hook), Status::Working).as_deref(), Some("x"));
        assert_eq!(conversation(&agent("claude"), None, Status::Idle).as_deref(), Some(""));
        assert_eq!(conversation(&agent("claude"), None, Status::Working), None);
        for once in ["claude -p hi", "claude --print hi", "claude -cp hi"] {
            assert_eq!(conversation(&agent(once), Some(&hook), Status::Working), None, "{once}");
            assert_eq!(conversation(&agent(once), None, Status::Idle), None, "{once}");
        }
    }

    #[test]
    fn an_agent_inside_an_agent_is_known_by_the_one_above_it() {
        // FR-AG-11: the chain of a hook, nearest first, as `ps` showed it.
        let program = |n: &&str| {
            let args: Vec<String> = n.split(' ').map(str::to_string).collect();
            Program { pid: 7, path: PathBuf::from(&args[0]), args }
        };
        let chain = |names: &[&str]| caller(&names.iter().map(program).collect::<Vec<_>>()).0;
        assert_eq!(chain(&["/opt/homebrew/bin/claude", "/bin/zsh", "/App/fermad"]), Caller::Agent);
        assert_eq!(chain(&["/bin/sh", "/usr/local/bin/claude", "/bin/zsh"]), Caller::Agent);
        // As the installer of Claude Code names its program.
        let native = "/Users/me/.local/share/claude/versions/2.1.346";
        assert_eq!(chain(&[native, "/bin/zsh", "/App/fermad"]), Caller::Agent);
        assert_eq!(chain(&[native, "/bin/zsh", native, "/bin/zsh"]), Caller::Nested);
        assert_eq!(chain(&["/a/claude", "/bin/bash", "/a/claude", "/bin/zsh"]), Caller::Nested);
        // In tmux, and a command the agent runs: nobody else's.
        assert_eq!(chain(&["/bin/sh", "/a/claude", "/bin/zsh", "/opt/homebrew/bin/tmux"]), Caller::Agent);
        // Ferma started from a terminal where an agent runs.
        assert_eq!(
            chain(&["/a/claude", "/bin/zsh", "/App/fermad", "/App/ferma", "/bin/zsh", "/a/claude"]),
            Caller::Agent
        );
        // A script of the user, also one run by an agent through a program of its own.
        assert_eq!(chain(&["/bin/zsh", "/App/fermad"]), Caller::Other);
        assert_eq!(chain(&["/usr/bin/make", "/bin/zsh", "/a/claude"]), Caller::Other);
        assert_eq!(chain(&[]), Caller::Other);
        // From npm, and another agent that runs in node as well.
        assert_eq!(chain(&["/bin/sh", "/usr/bin/node /opt/homebrew/bin/claude --ide"]), Caller::Agent);
        let cli = "/usr/bin/node /x/node_modules/@anthropic-ai/claude-code/cli.js";
        assert_eq!(chain(&[cli, "/bin/zsh", cli]), Caller::Nested);
        assert_eq!(chain(&["/bin/sh", "/usr/bin/node /opt/homebrew/bin/gemini"]), Caller::Other);
        // The npm package that runs its own program: one agent. With a title: no arguments left.
        let wrapper = "/usr/bin/node /x/@anthropic-ai/claude-code/cli-wrapper.cjs";
        let program = "/x/@anthropic-ai/claude-code-darwin-arm64/claude";
        assert_eq!(chain(&["/bin/sh", program, wrapper, "/bin/zsh"]), Caller::Agent);
        assert_eq!(chain(&[program, wrapper, "/bin/zsh", program, wrapper, "/bin/zsh"]), Caller::Nested);
        assert_eq!(chain(&[program, program, "/bin/zsh"]), Caller::Nested);
        let titled = Program { pid: 7, path: "/usr/bin/node".into(), args: vec!["claude".into(), String::new()] };
        assert_eq!(caller(&[titled]).0, Caller::Agent);
    }

    #[test]
    fn json_strings_are_escaped() {
        let control = format!("{}{}", '\\', "u0001");
        assert_eq!(json_str("a\"b\\c\n\u{1}"), format!("\"a\\\"b\\\\c\\n{control}\""));
    }
}
