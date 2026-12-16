//! fermactl: commands for scripts and agent hooks (FR-CLI-1..7, FR-AG-3, FR-AG-4).

mod attach;
mod hooks;

use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use ferma_client::Conn;
use ferma_proto::{ClientKind, ListBuf, Msg, SessionInfo, Status};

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
                                        turn-done, idle (--hook reads the message
                                        from the hook JSON on stdin)
  send ID TEXT                          type TEXT into a session
  attach ID                             show a session here; Ctrl+] detaches
  stats [--json]                        memory, output, frames, wakeups
  hooks print                           Claude Code hook settings for statuses
  hooks install|uninstall [--file FILE] [--yes] [--dry-run]
                                        add Ferma's hooks to ~/.claude/settings.json
                                        (or take them out), showing the change first
  shell-integration zsh|bash|fish       the command marks of a shell (Cmd+↑/↓), for
                                        eval in its startup file; zsh of Ferma's
                                        own tabs gets them by itself
  upgrade                               hand every session to the fermad next to
                                        fermactl, without stopping them
  shutdown                              stop fermad and every session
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
    c.hello(ClientKind::Ctl)?;
    Ok(c)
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

/// The value of a top-level string field in a JSON object (enough for hook input).
fn json_field(json: &str, field: &str) -> Option<String> {
    let key = format!("\"{field}\"");
    let at = json.find(&key)? + key.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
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
    let mut c = match connect(false) {
        Ok(c) => c,
        Err(_) => {
            println!("{}", if json { "[]" } else { "no sessions (fermad is not running)" });
            return Ok(());
        }
    };
    c.send(&Msg::List)?;
    let Msg::Sessions(l) = c.recv()? else { return Err(io::Error::other("unexpected reply")) };
    let sessions: Vec<SessionInfo<'_>> = l.sessions().collect::<Result<_, _>>()?;
    if json {
        let items: Vec<String> = sessions
            .iter()
            .map(|s| {
                format!(
                    "{{\"id\":{},\"name\":{},\"title\":{},\"cwd\":{},\"status\":{},\"exit_code\":{},\"command\":{},\"pid\":{},\"cols\":{},\"rows\":{},\"started\":{},\"hot_bytes\":{},\"pinned\":{},\"asleep\":{}}}",
                    s.id,
                    json_str(s.name),
                    json_str(&s.display_title()),
                    json_str(s.cwd),
                    json_str(s.status.name()),
                    if s.status == Status::Exited { s.exit_code.to_string() } else { "null".into() },
                    json_str(s.command),
                    s.pid,
                    s.cols,
                    s.rows,
                    s.started_unix,
                    s.heap_bytes,
                    s.pinned,
                    s.asleep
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
    let mut c = connect(true)?;
    c.send(&Msg::New { cwd: &cwd, name: &name, argv: argv.as_list(), cols, rows })?;
    match c.recv()? {
        Msg::Created { session } => {
            println!("{session}");
            Ok(())
        }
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
    let status = Status::parse(state).ok_or_else(|| io::Error::other(format!("unknown status {state}")))?;
    let mut message = String::new();
    let mut turn: Option<String> = None;
    let mut session = std::env::var("FERMA_SESSION").ok().and_then(|s| s.parse().ok());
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
            }
            "--hook" => {
                // A hook's input: Notification's "message"; Stop's "last_assistant_message",
                // the agent's answer (FR-HIS-8), which may be long.
                let mut input = String::new();
                let _ = io::stdin().take(8 << 20).read_to_string(&mut input);
                if let Some(m) = json_field(&input, "message") {
                    message = m;
                }
                turn = hook_answer(&input);
            }
            other => return Err(io::Error::other(format!("unknown option {other}"))),
        }
        i += 1;
    }
    let Some(session) = session else { return Ok(()) };
    let mut c = Conn::connect(&socket())?;
    // A hook must never hang the agent.
    c.set_read_timeout(Some(Duration::from_secs(2)))?;
    c.hello(ClientKind::Ctl)?;
    c.send(&Msg::SetStatus { session, status, message: &message })?;
    expect_done(&mut c)?;
    if let Some(mut text) = turn.filter(|t| !t.trim().is_empty()) {
        // fermad keeps 256 KiB of it (its start): no more goes.
        let mut end = text.len().min(256 * 1024);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        c.send(&Msg::TurnText { session, text: &text })?;
        expect_done(&mut c)?;
    }
    Ok(())
}

/// FR-HIS-8: the agent's answer of a Stop hook's input (`last_assistant_message`), its escapes
/// undone; None when it is not there or the input is no JSON object.
fn hook_answer(input: &str) -> Option<String> {
    let hooks::Value::Object(fields) = hooks::parse(input).ok()? else { return None };
    fields.iter().find(|(k, _)| hooks::decode(k) == "last_assistant_message").and_then(|(_, v)| match v {
        hooks::Value::Raw(r) if r.starts_with('"') => Some(hooks::decode(r)),
        _ => None,
    })
}

const HOOKS: &str = r#"{
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl status working" }] }],
    "Notification": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl status waiting --hook" }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl status turn-done --hook" }] }],
    "SessionEnd": [{ "hooks": [{ "type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl status idle" }] }]
  }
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
        "shutdown" => match connect(false) {
            Ok(mut c) => {
                c.send(&Msg::Shutdown)?;
                expect_done(&mut c)
            }
            Err(_) => Ok(()),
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
    let mut tree = hooks::read(&file).map_err(io::Error::other)?;
    let changes =
        if install { hooks::install(&mut tree) } else { hooks::uninstall(&mut tree) }.map_err(io::Error::other)?;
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
    println!("{} {shown}:", if install { "to add to" } else { "to take out of" });
    for c in &changes {
        println!("  {} {c}", if install { "+" } else { "-" });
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
                eprintln!("  {} {c}", if install { "+" } else { "-" });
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
        let again =
            if install { hooks::install(&mut tree) } else { hooks::uninstall(&mut tree) }.map_err(io::Error::other)?;
        if again.is_empty() {
            println!("nothing to write: the file has it already");
            return Ok(());
        }
        // The file changed while the question was open: say what is written now.
        if again != changes {
            println!("the file changed meanwhile; written now:");
            for c in &again {
                println!("  {} {c}", if install { "+" } else { "-" });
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
        assert!(hooks::install(&mut printed).unwrap().is_empty(), "nothing missing from the printed fragment");
    }

    #[test]
    fn hook_message_is_extracted() {
        let j = r#"{"session_id":"x","hook_event_name":"Notification","message":"Claude needs your permission to use \"Bash\"\nok"}"#;
        assert_eq!(json_field(j, "message").unwrap(), "Claude needs your permission to use \"Bash\"\nok");
        assert_eq!(json_field("{}", "message"), None);
    }

    #[test]
    fn json_strings_are_escaped() {
        let control = format!("{}{}", '\\', "u0001");
        assert_eq!(json_str("a\"b\\c\n\u{1}"), format!("\"a\\\"b\\\\c\\n{control}\""));
    }
}
