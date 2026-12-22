//! fermactl end to end (FR-CLI-1…FR-CLI-7): the real binary against a real fermad,
//! which the first command starts as it does for the user.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Ctl {
    dir: PathBuf,
    socket: PathBuf,
}

/// fermad next to fermactl in the target folder, built when a test runs alone.
fn fermad() -> PathBuf {
    let ctl = Path::new(env!("CARGO_BIN_EXE_fermactl"));
    let daemon = ctl.with_file_name("fermad");
    if !daemon.exists() {
        let target = ctl.parent().and_then(Path::parent).expect("target folder");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let ok = Command::new(cargo)
            .args(["build", "-q", "-p", "ferma-daemon", "--bin", "fermad", "--target-dir"])
            .arg(target)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok && daemon.exists(), "fermad is needed next to fermactl");
    }
    daemon
}

impl Ctl {
    fn new() -> Ctl {
        let dir = std::env::temp_dir().join(format!("fermactl-test-{}-{}", std::process::id(), rand()));
        std::fs::create_dir_all(&dir).unwrap();
        // Quick closes: kill escalates after 0.2 s instead of 3 s.
        std::fs::write(dir.join("config.toml"), "[session]\nkill_grace = 0.2\n").unwrap();
        // The Claude Code that hooks install asks (FR-AG-12): one new enough, not the one of the machine.
        agent_of_version(&dir, "agent-claude", "2.1.353");
        let socket = dir.join("fermad.sock");
        Ctl { dir, socket }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fermactl"));
        c.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.dir)
            .env("SHELL", "/bin/sh")
            .env("FERMA_SOCKET", &self.socket)
            .env("FERMA_CONFIG", self.dir.join("config.toml"))
            .env("FERMA_DAEMON", fermad())
            .env("FERMA_CLAUDE", self.dir.join("agent-claude"));
        // Coverage runs (cargo llvm-cov) count fermactl and fermad by this file name.
        if let Some(p) = std::env::var_os("LLVM_PROFILE_FILE") {
            c.env("LLVM_PROFILE_FILE", p);
        }
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// stdout of a command that must succeed.
    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "fermactl {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn until(&self, args: &[&str], what: &str, ok: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let out = self.ok(args);
            if ok(&out) {
                return out;
            }
            assert!(Instant::now() < end, "waited for {what}; last output:\n{out}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Ctl {
    fn drop(&mut self) {
        let _ = self.run(&["shutdown"]);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A program that answers `--version` as Claude Code of `version` does.
fn agent_of_version(dir: &Path, name: &str, version: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\necho '{version} (Claude Code)'\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A number per test of this run: tests run side by side in one process, and the clock
/// alone gave two of them the same folder.
fn rand() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[test]
fn without_fermad_the_commands_say_so_and_hooks_stay_quiet() {
    // FR-CLI-1, FR-AG-4: no daemon is not an error for list or for agent hooks.
    let c = Ctl::new();
    assert_eq!(c.ok(&["list"]).trim(), "no sessions (fermad is not running)");
    assert_eq!(c.ok(&["list", "--json"]).trim(), "[]");
    let out = c.command(&["status", "working"]).env_remove("FERMA_SOCKET").output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty(), "outside Ferma a hook does nothing");
    assert!(c.ok(&["version"]).starts_with("fermactl "));
    assert!(c.ok(&["hooks", "print"]).contains("\"UserPromptSubmit\""));
    let bad = c.run(&["fly"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("usage: fermactl"));
}

#[test]
fn sessions_from_start_to_kill() {
    // FR-CLI-2…FR-CLI-5, FR-CLI-7: new starts fermad; list, rename, status, send, stats, kill.
    let c = Ctl::new();
    let id = c.ok(&["new", "--name", "build", "--cwd", "/tmp", "--", "sh", "-c", "echo hello-from-ctl; sleep 30"]);
    assert_eq!(id.trim(), "1");
    let list = c.ok(&["list"]);
    assert!(list.contains("build") && list.contains("/tmp"), "{list}");
    let json = c.ok(&["list", "--json"]);
    assert!(json.contains("\"name\":\"build\""), "{json}");
    c.ok(&["rename", "1", "tests"]);
    assert!(c.ok(&["list"]).contains("tests"));
    c.ok(&["status", "waiting", "--session", "1", "--message", "needs a look"]);
    c.until(&["list"], "the waiting status", |l| l.contains("waiting"));
    c.ok(&["focus", "1"]);
    let stats = c.ok(&["stats"]);
    assert!(stats.contains("daemon.sessions") && stats.contains("session.1.output_bytes"), "{stats}");
    assert!(c.ok(&["stats", "--json"]).trim_start().starts_with('{'));
    let cwd = c.dir.to_string_lossy().into_owned();
    let shell = c.ok(&["new", "--cwd", &cwd, "--", "sh"]);
    assert_eq!(shell.trim(), "2");
    c.ok(&["send", "2", "echo typed > typed.txt\n"]);
    let end = Instant::now() + Duration::from_secs(10);
    while !c.dir.join("typed.txt").exists() {
        assert!(Instant::now() < end, "send did not reach the shell");
        std::thread::sleep(Duration::from_millis(50));
    }
    c.ok(&["kill", "1"]);
    c.until(&["list"], "session 1 to go", |l| !l.contains("tests"));
    let missing = c.run(&["kill", "99"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no session 99"));
    c.ok(&["shutdown"]);
    assert_eq!(c.ok(&["list"]).trim(), "no sessions (fermad is not running)");
}

#[test]
fn a_pinned_session_is_there_after_a_shutdown() {
    // FR-TAB-15, FR-SES-12: pin, unpin, and how list tells them.
    let c = Ctl::new();
    c.ok(&["new", "--name", "api", "--", "sh", "-c", "echo from-the-first-run; sleep 30"]);
    c.ok(&["pin", "1"]);
    assert!(c.ok(&["list"]).contains(", pinned"));
    let bad = c.run(&["pin", "77"]);
    assert!(!bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("no session 77"));
    c.ok(&["shutdown"]);
    let end = Instant::now() + Duration::from_secs(10);
    while c.socket.exists() {
        assert!(Instant::now() < end, "fermad did not leave");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The next fermad (started by `new`) has the tab, asleep: no program runs in it.
    c.ok(&["new", "--name", "other", "--", "sleep", "30"]);
    let list = c.ok(&["list"]);
    let api = list.lines().find(|l| l.contains("api")).unwrap_or_else(|| panic!("{list}"));
    assert!(api.contains("asleep, pinned"), "{list}");
    let json = c.ok(&["list", "--json"]);
    assert!(json.contains("\"pinned\":true,\"asleep\":true") && json.contains("\"pinned\":false"), "{json}");
    let id = api.split_whitespace().next().unwrap().to_string();
    c.ok(&["unpin", &id]);
    let list = c.ok(&["list"]);
    assert!(list.contains("api") && !list.contains("pinned"), "an ordinary tab again: {list}");
}

#[test]
fn new_right_after_a_shutdown_starts_in_the_next_fermad() {
    // FR-CLI-2: a fermad that stops waits for its programs (here one that ignores SIGHUP and
    // SIGTERM). It took the new session meanwhile and ended it a moment later with itself. The
    // `shutdown` is somebody else's: one's own comes back when fermad has left.
    let c = Ctl::new();
    let ready = c.dir.join("ready");
    let script = format!("trap '' HUP TERM; touch '{}'; sleep 30; sleep 30", ready.display());
    assert_eq!(c.ok(&["new", "--name", "stubborn", "--", "/bin/sh", "-c", &script]).trim(), "1");
    let end = Instant::now() + Duration::from_secs(10);
    while !ready.exists() {
        assert!(Instant::now() < end, "the program did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut shutdown = c.command(&["shutdown"]).spawn().unwrap();
    c.until(&["list"], "the stop to begin", |l| !l.contains("stubborn"));
    assert!(shutdown.try_wait().unwrap().is_none(), "it is still stopping");
    // The next fermad numbers its sessions anew.
    assert_eq!(c.ok(&["new", "--name", "after", "--", "sleep", "30"]).trim(), "1");
    let list = c.ok(&["list"]);
    assert!(list.contains("after") && !list.contains("stubborn") && !list.contains("exited"), "{list}");
    assert!(shutdown.wait().unwrap().success());
}

#[test]
fn shutdown_comes_back_when_fermad_has_left() {
    // FR-CLI-2: it came back at once, and what followed it in a script met the fermad that was
    // still stopping.
    let c = Ctl::new();
    for _ in 0..5 {
        c.ok(&["new", "--", "/bin/sh", "-c", "trap '' HUP; sleep 30; sleep 30"]);
        c.ok(&["shutdown"]);
        assert!(!c.socket.exists() || std::os::unix::net::UnixStream::connect(&c.socket).is_err(), "still there");
        assert_eq!(c.ok(&["list"]).trim(), "no sessions (fermad is not running)");
    }
}

#[test]
fn a_fermad_of_another_version_is_not_taken_for_none() {
    // FR-CLI-1: right after an update the fermad of the last version still has the sessions.
    // `list` said that none runs, and `shutdown` that it was done.
    use ferma_proto::Msg;
    use std::io::{Read, Write};
    let c = Ctl::new();
    let why = "protocol version 27 is not supported by fermad 0.1.0 (version 26); restart Ferma";
    let other = std::os::unix::net::UnixListener::bind(&c.socket).unwrap();
    std::thread::spawn(move || {
        while let Ok((mut s, _)) = other.accept() {
            let mut out = Vec::new();
            Msg::Error { text: why }.encode(&mut out);
            let _ = s.read(&mut [0; 64]);
            let _ = s.write_all(&out);
        }
    });
    for args in [&["list"][..], &["list", "--json"], &["shutdown"], &["stats"]] {
        let out = c.run(args);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success() && said.contains(why), "{args:?}: {said}");
        assert!(out.stdout.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&out.stdout));
    }
}

#[test]
fn attach_shows_a_session_and_ctrl_bracket_leaves() {
    // FR-CLI-6: attach draws the screen of the session in this terminal.
    let c = Ctl::new();
    c.ok(&["new", "--", "sh", "-c", "echo seen-through-attach; sleep 30"]);
    let cmd = c.command(&["attach", "1"]);
    let spec = ferma_pty::SpawnSpec {
        program: cmd.get_program().into(),
        args: cmd.get_args().map(Into::into).collect(),
        env: cmd.get_envs().filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned()))).collect(),
        cols: 60,
        rows: 12,
        ..Default::default()
    };
    let mut pty = ferma_pty::Pty::spawn(&spec).unwrap();
    let mut seen = Vec::new();
    let mut buf = [0u8; 4096];
    let end = Instant::now() + Duration::from_secs(10);
    while !String::from_utf8_lossy(&seen).contains("seen-through-attach") {
        assert!(Instant::now() < end, "attach showed: {}", String::from_utf8_lossy(&seen));
        match pty.read(&mut buf) {
            Ok(n) if n > 0 => seen.extend_from_slice(&buf[..n]),
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    pty.write(&[0x1d]).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let status = loop {
        let _ = pty.read(&mut buf);
        if let Some(s) = pty.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < end, "Ctrl+] did not leave attach");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    // The session lives on after attach left.
    assert!(c.ok(&["list"]).contains("sleep"));
}

/// The text Copy Last Command Output gets for `session` (FR-HIS-8), or why there is none.
fn copied(ctl: &Ctl, session: u32) -> Result<String, String> {
    use ferma_proto::{ClientKind, Msg};
    let mut c = ferma_client::Conn::connect(&ctl.socket).unwrap();
    c.hello(ClientKind::Ctl).unwrap();
    c.send(&Msg::CopyLastOutput { request: 7, session }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Text { request: 7, utf8 } => return Ok(utf8.to_string()),
            Msg::Error { text } => return Err(text.to_string()),
            _ => {}
        }
    }
}

#[test]
fn the_stop_hook_hands_the_agents_answer_over() {
    // FR-HIS-8: `fermactl status turn-done --hook` with the agent's Stop input: its answer
    // (escapes, an emoji, a code block) is what Copy Last Command Output gets; a command's
    // output that ends after it is newer.
    let ctl = Ctl::new();
    let script = concat!(
        "read x; printf '\\033]133;A\\007$ x\\r\\n\\033]133;C\\007'; echo out; ",
        "printf '\\033]133;D;0\\007\\033]133;A\\007$ '; sleep 30"
    );
    let id: u32 = ctl.ok(&["new", "--", "sh", "-c", script]).trim().parse().unwrap();
    let answer = "Готово 😀\n```rust\nfn main() { println!(\"\\\\ ok\"); }\n```";
    let input = format!(
        r#"{{"session_id": "x", "hook_event_name": "Stop", "stop_hook_active": false, "last_assistant_message": {}}}"#,
        json(answer)
    );
    let mut hook = ctl.command(&["status", "turn-done", "--hook"]);
    hook.env("FERMA_SESSION", id.to_string()).stdin(std::process::Stdio::piped());
    let mut child = hook.spawn().unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(copied(&ctl, id).unwrap(), answer);
    // A command that ends after the answer: its output is the newer one.
    ctl.ok(&["send", &id.to_string(), "go\n"]);
    let end = Instant::now() + Duration::from_secs(10);
    while copied(&ctl, id).as_deref() != Ok("out") {
        assert!(Instant::now() < end, "the command's output: {:?}", copied(&ctl, id));
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A hook's command as the agent runs it: `/bin/sh -c`, the event's JSON on stdin.
fn run_hook(command: &str, env: &[(&str, &std::ffi::OsStr)]) -> Output {
    use std::io::Write;
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", command]).env_clear().env("PATH", "/usr/bin:/bin").envs(env.iter().copied());
    if let Some(p) = std::env::var_os("LLVM_PROFILE_FILE") {
        sh.env("LLVM_PROFILE_FILE", p);
    }
    sh.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = sh.spawn().unwrap();
    // A hook that does nothing may be gone before it reads this.
    let _ = child.stdin.take().unwrap().write_all(br#"{"message": "needs a look"}"#);
    child.wait_with_output().unwrap()
}

#[test]
fn install_over_the_hooks_of_0_1_31_updates_them_and_says_which_go() {
    // FR-AG-12, roadmap (cheaper hooks): `exec` in each command, in its place; PostToolUse and
    // PostToolUseFailure out; what changes is shown before it is written.
    let ctl = Ctl::new();
    let file = ctl.dir.join("s.json");
    let hook = |event: &str, what: &str, background: bool| {
        format!(
            r#""{event}": [{{"hooks": [{{"type": "command", "command": "[ -z \"$FERMA_SOCKET\" ] || fermactl {what} --hook"{}}}]}}]"#,
            if background { r#", "async": true"# } else { "" }
        )
    };
    let old: Vec<String> = [
        ("UserPromptSubmit", "status working", false),
        ("Stop", "status turn-done", false),
        ("PreToolUse", "doing", true),
        ("PostToolUse", "doing", true),
        ("PostToolUseFailure", "doing", true),
        ("PostToolBatch", "doing", true),
    ]
    .iter()
    .map(|&(e, w, b)| hook(e, w, b))
    .collect();
    std::fs::write(&file, format!(r#"{{"hooks": {{{}}}}}"#, old.join(", "))).unwrap();
    let path = file.to_string_lossy().into_owned();
    let said = ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    assert!(said.contains(r#"+ PreToolUse: [ -z "$FERMA_SOCKET" ] || exec fermactl doing --hook"#), "{said}");
    assert!(said.contains(r#"- PostToolUse: [ -z "$FERMA_SOCKET" ] || fermactl doing --hook"#), "{said}");
    assert!(said.contains(r#"- PostToolUseFailure: "#), "{said}");
    let hooks = installed_in(&file);
    // Nine of 0.1.31 and StopFailure (FR-AG-3).
    assert_eq!(hooks.len(), 10, "{hooks:?}");
    assert!(hooks.iter().all(|h| h.1.starts_with(r#"[ -z "$FERMA_SOCKET" ] || exec fermactl "#)), "{hooks:?}");
    assert!(!hooks.iter().any(|h| h.0.starts_with("PostToolUse")), "{hooks:?}");
    let again = ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    assert!(again.contains("already"), "{again}");
}

#[test]
fn installed_hooks_are_silent_in_other_terminals_and_work_in_ferma() {
    // FR-AG-3, FR-AG-4: the settings file is the agent's everywhere, and other terminals have
    // no fermactl in PATH: "command not found" at every prompt there.
    let ctl = Ctl::new();
    let file = ctl.dir.join("settings.json");
    // Three hooks as 0.1.21 installed them; the others are added.
    std::fs::write(
        &file,
        r#"{"hooks": {
            "UserPromptSubmit": [{"hooks": [{"type": "command", "command": "fermactl status working"}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "fermactl status waiting --hook"}]}],
            "Stop": [{"hooks": [{"type": "command", "command": "fermactl status turn-done"}]}]
        }}"#,
    )
    .unwrap();
    let path = file.to_string_lossy().into_owned();
    ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    let text = std::fs::read_to_string(&file).unwrap();
    let commands: Vec<String> = text
        .lines()
        // A hook of the background has "async" after its command.
        .filter_map(|l| l.trim().strip_prefix("\"command\": \"")?.trim_end_matches(',').strip_suffix('"'))
        .map(|c| c.replace("\\\"", "\""))
        .collect();
    // Five of the statuses, four of what the agent is doing (FR-AG-12), StopFailure (FR-AG-3), and
    // the status line (FR-AG-13): silent outside Ferma too.
    assert_eq!(commands.len(), 11, "{text}");
    for c in &commands {
        let out = run_hook(c, &[]);
        assert!(out.status.success(), "{c}: {:?}", out.status);
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{c}: {}", String::from_utf8_lossy(&out.stderr));
    }
    // In a tab of Ferma the same commands set the status.
    let id = ctl.ok(&["new", "--", "sleep", "30"]);
    let bin = Path::new(env!("CARGO_BIN_EXE_fermactl")).parent().unwrap();
    let tab_path = format!("{}:/usr/bin:/bin", bin.display());
    let env =
        [("PATH", tab_path.as_ref()), ("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", id.trim().as_ref())];
    for (of, shown) in
        [("working", "working"), ("waiting", "waiting"), ("turn-done", "turn"), ("asking", "asking"), ("idle", "idle")]
    {
        let c = commands.iter().find(|c| c.contains(of)).unwrap();
        let out = run_hook(c, &env);
        assert!(out.status.success() && out.stderr.is_empty(), "{c}: {}", String::from_utf8_lossy(&out.stderr));
        ctl.until(&["list"], shown, |l| l.contains(shown));
    }
}

/// `s` as a JSON string, escaped.
fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) > 0xFFFF => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of field `conversation` of the only session.
fn conversation(ctl: &Ctl) -> String {
    let list = ctl.ok(&["list", "--json"]);
    let at = list.find("\"conversation\":").unwrap_or_else(|| panic!("{list}")) + 15;
    list[at..].split(['}', ',']).next().unwrap().trim_matches('"').to_string()
}

/// Not a test: what a copy of this program under the name of an agent does in the next one. It
/// runs a command and waits for it.
#[test]
#[ignore = "run by another test"]
fn run_the_line_of_the_other_test() {
    if let Some(line) = std::env::var_os("FERMACTL_TEST_LINE") {
        assert!(Command::new("/bin/sh").arg("-c").arg(line).status().unwrap().success());
    }
}

/// A tab, and agents that live in it or had lived there: a copy of this program under the name of
/// one.
struct Agents<'a> {
    ctl: &'a Ctl,
    id: String,
    agent: PathBuf,
    run: String,
}

impl Agents<'_> {
    fn new(ctl: &Ctl) -> Agents<'_> {
        Agents::running(ctl, "sleep")
    }

    /// FR-AG-13: in a tab whose program is `program` after it has told its run.
    fn running<'a>(ctl: &'a Ctl, program: &str) -> Agents<'a> {
        let out = ctl.dir.join("run");
        // A tab before this one told the run of its fermad, which may have gone with it.
        let _ = std::fs::remove_file(&out);
        let script = format!("echo $FERMA_RUN > {}; exec {program} 60", out.display());
        let id = ctl.ok(&["new", "--", "sh", "-c", &script]).trim().to_string();
        Agents::told(ctl, id, &out)
    }

    /// FR-AG-13: in a tab with a shell of its own, after it has told its run.
    fn shell(ctl: &Ctl) -> Agents<'_> {
        let out = ctl.dir.join("run");
        let _ = std::fs::remove_file(&out);
        let id = ctl.ok(&["new", "--", "sh"]).trim().to_string();
        ctl.ok(&["send", &id, &format!("echo $FERMA_RUN > {}\n", out.display())]);
        Agents::told(ctl, id, &out)
    }

    /// Tab `id`, once it wrote its run to `out`.
    fn told<'a>(ctl: &'a Ctl, id: String, out: &Path) -> Agents<'a> {
        let end = Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(out).is_ok_and(|s| s.ends_with('\n')) {
            assert!(Instant::now() < end, "the tab did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        let run = std::fs::read_to_string(out).unwrap().trim().to_string();
        assert!(run.len() > 8, "{run}");
        let agent = ctl.dir.join("claude");
        std::fs::copy(std::env::current_exe().unwrap(), &agent).unwrap();
        Agents { ctl, id, agent, run }
    }

    /// `line`, run by the agent.
    fn by(&self, line: &str) -> String {
        let quoted = line.replace('\'', "'\\''");
        let agent = self.agent.display();
        format!(
            "FERMACTL_TEST_LINE='{quoted}' {agent} --exact run_the_line_of_the_other_test --ignored >/dev/null 2>&1"
        )
    }

    /// A hook of `event` with what the agent gives it. What it prints is the failure of the line:
    /// the agent takes that for words of the user.
    fn hook(&self, args: &str, event: &str, more: &str) -> String {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let json = self.ctl.dir.join(format!("hook-{n}.json"));
        std::fs::write(&json, format!(r#"{{"cwd":"/tmp","hook_event_name":"{event}"{more}}}"#)).unwrap();
        format!("test -z \"$({} status {args} < {})\"", env!("CARGO_BIN_EXE_fermactl"), json.display())
    }

    fn run(&self, line: &str) {
        self.run_in(&self.run, line);
    }

    fn run_in(&self, run: &str, line: &str) {
        // On its own: an agent may run these tests, and it would be above them too.
        let done = self.ctl.dir.join("done");
        let _ = std::fs::remove_file(&done);
        let line = format!("( {{ {line}; echo $? > {}; }} & )", done.display());
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &line]).env_clear().env("PATH", "/usr/bin:/bin").env("HOME", &self.ctl.dir);
        c.env("FERMA_SOCKET", &self.ctl.socket).env("FERMA_SESSION", &self.id).env("FERMA_RUN", run);
        if let Some(p) = std::env::var_os("LLVM_PROFILE_FILE") {
            c.env("LLVM_PROFILE_FILE", p);
        }
        assert!(c.output().unwrap().status.success());
        let end = Instant::now() + Duration::from_secs(20);
        while !std::fs::read_to_string(&done).is_ok_and(|s| s.ends_with('\n')) {
            assert!(Instant::now() < end, "it did not end: {line}");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&done).unwrap(), "0\n", "{line}");
    }
}

// ---- FR-AG-12: what the agent is doing ----

/// The hooks `fermactl hooks install` writes into a new file: event, command, and whether it runs
/// in the background (`"async": true`). The file is as fermactl writes it: two spaces a level.
fn installed(ctl: &Ctl) -> Vec<(String, String, bool)> {
    let file = ctl.dir.join("installed.json");
    let path = file.to_string_lossy().into_owned();
    let _ = std::fs::remove_file(&file);
    ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    installed_in(&file)
}

/// The hooks of a settings file Install wrote: event, command, async.
fn installed_in(file: &Path) -> Vec<(String, String, bool)> {
    let text = std::fs::read_to_string(file).unwrap();
    let mut hooks: Vec<(String, String, bool)> = Vec::new();
    let mut event = String::new();
    for line in text.lines() {
        let t = line.trim();
        // The hooks only: the status line (FR-AG-13) is a key of its own after them.
        if line.starts_with("  \"statusLine\"") {
            break;
        }
        if line.starts_with("    \"") && t.ends_with("\": [") {
            event = t.trim_end_matches("\": [").trim_start_matches('"').to_string();
        } else if let Some(c) = t.strip_prefix("\"command\": \"") {
            let c = c.trim_end_matches(',').trim_end_matches('"').replace("\\\"", "\"");
            hooks.push((event.clone(), c, false));
        } else if t.trim_end_matches(',') == "\"async\": true" {
            hooks.last_mut().expect("async after a command").2 = true;
        }
    }
    hooks
}

/// The command installed for `event`, as the agent runs it (fermactl by its full path: the
/// tests have no PATH to it).
fn command_of(hooks: &[(String, String, bool)], event: &str) -> String {
    let (_, c, _) = hooks.iter().find(|h| h.0 == event).unwrap_or_else(|| panic!("no hook for {event}: {hooks:?}"));
    c.replace("|| exec fermactl ", &format!("|| exec {} ", env!("CARGO_BIN_EXE_fermactl")))
}

/// A field of the only session in `fermactl list --json`: a string without its quotes and
/// escapes, or the value as written (`null`, a number).
fn field(ctl: &Ctl, key: &str) -> String {
    let list = ctl.ok(&["list", "--json"]);
    let at = list.find(&format!("\"{key}\":")).unwrap_or_else(|| panic!("no {key} in {list}")) + key.len() + 3;
    let rest = &list[at..];
    let Some(s) = rest.strip_prefix('"') else { return rest.split([',', '}']).next().unwrap().to_string() };
    let (mut out, mut chars) = (String::new(), s.chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap_or('\u{FFFD}'));
                }
                Some('n') => out.push('\n'),
                Some(e) => out.push(e),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

impl Agents<'_> {
    /// `command` with the agent's input for `event` on stdin; nothing it prints.
    fn hook_of(&self, command: &str, event: &str, more: &str) -> String {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let json = self.ctl.dir.join(format!("tool-{n}.json"));
        std::fs::write(&json, format!(r#"{{"cwd":"/tmp","hook_event_name":"{event}"{TALK}{more}}}"#)).unwrap();
        format!("test -z \"$({command} < {})\"", json.display())
    }
}

/// What PreToolUse gives for a call (the shape Claude Code 2.1.353 gave in the journal).
fn tool(name: &str, id: &str, input: &str) -> String {
    format!(r#","tool_name":"{name}","tool_use_id":"{id}","tool_input":{input}"#)
}

/// What PostToolBatch gives when these calls have ended: the end of a call Install hooks.
fn batch(ids: &[&str]) -> String {
    let calls: Vec<String> = ids
        .iter()
        .map(|id| format!(r#"{{"tool_name":"Read","tool_input":{{}},"tool_use_id":"{id}","tool_response":"1\tx"}}"#))
        .collect();
    format!(r#","tool_calls":[{}]"#, calls.join(","))
}

#[test]
fn the_tool_hooks_tell_what_the_agent_does_and_do_not_hold_it() {
    // FR-AG-12, FR-AG-3: the hooks as Install Agent Hooks… writes them, with what Claude Code gives
    // them, through a process named as the agent.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    for event in ["PreToolUse", "PermissionDenied", "PostToolBatch"] {
        assert!(
            hooks.iter().any(|h| h.0 == event && h.1.contains("fermactl doing --hook") && h.2),
            "{event}: {hooks:?}"
        );
    }
    assert!(hooks.iter().any(|h| h.0 == "Interrupt" && h.1.contains("fermactl doing --hook")), "{hooks:?}");
    let a = Agents::new(&ctl);
    // PostToolUse and PostToolUseFailure as the hooks of 0.1.31 still send them, until Install runs
    // again: the same command.
    let (pre, end, interrupt) =
        (command_of(&hooks, "PreToolUse"), command_of(&hooks, "PostToolBatch"), command_of(&hooks, "Interrupt"));
    let (post, failed) = (pre.clone(), pre.clone());
    let doing = |ctl: &Ctl| (field(ctl, "doing"), field(ctl, "doing_ms"));
    assert_eq!(field(&ctl, "doing"), "null", "nothing yet");
    a.run(&a.by(&a.hook_of(
        &pre,
        "PreToolUse",
        &tool("Edit", "t1", r#"{"file_path":"/w/crates/term.rs","old_string":"a","new_string":"b"}"#),
    )));
    let (text, ms) = doing(&ctl);
    assert_eq!(text, "Editing term.rs");
    assert!(ms.parse::<u32>().is_ok(), "it runs: {ms}");
    // It ended: the line stays, its time goes.
    a.run(&a.by(&a.hook_of(
        &post,
        "PostToolUse",
        &format!(r#"{},"tool_response":{{"filePath":"/w/crates/term.rs"}},"duration_ms":4"#, tool("Edit", "t1", "{}")),
    )));
    assert_eq!(doing(&ctl), ("Editing term.rs".into(), "null".into()));
    // A command: its first line.
    a.run(&a.by(&a.hook_of(
        &pre,
        "PreToolUse",
        &tool("Bash", "t2", r#"{"command":"cargo test -p ferma-core\n  --release","description":"Run the tests"}"#),
    )));
    assert_eq!(field(&ctl, "doing"), "cargo test -p ferma-core …");
    a.run(&a.by(&a.hook_of(
        &failed,
        "PostToolUseFailure",
        &format!(r#"{},"error":"Exit code 1","is_interrupt":false"#, tool("Bash", "t2", "{}")),
    )));
    assert_eq!(doing(&ctl), ("cargo test -p ferma-core …".into(), "null".into()));
    // As the hooks of now tell an end: by the batch.
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Grep", "t2b", r#"{"pattern":"fn main"}"#))));
    assert!(doing(&ctl).1.parse::<u32>().is_ok(), "it runs");
    a.run(&a.by(&a.hook_of(&end, "PostToolBatch", &batch(&["t2b"]))));
    assert_eq!(doing(&ctl).1, "null", "ended by the batch");
    // A subagent's action, with its type in front; its handing back changes nothing.
    let explore = r#","agent_id":"a4680397cb51ac0e3","agent_type":"Explore""#;
    a.run(&a.by(&a.hook_of(
        &pre,
        "PreToolUse",
        &format!("{explore}{}", tool("Bash", "t3", r#"{"command":"ls -1 /tmp"}"#)),
    )));
    assert_eq!(field(&ctl, "doing"), "Explore: ls -1 /tmp");
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &format!("{explore}{}", tool("SubagentHandback", "t4", "{}")))));
    assert_eq!(field(&ctl, "doing"), "Explore: ls -1 /tmp");
    // Esc in the middle of a command: no end of it comes, the Interrupt hook does.
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "t5", r#"{"command":"sleep 20"}"#))));
    assert_eq!(field(&ctl, "doing"), "sleep 20");
    a.run(&a.by(&a.hook_of(&interrupt, "Interrupt", r#","reason":"stop""#)));
    assert_eq!(field(&ctl, "doing"), "null", "interrupted");
    // The end of the turn, a new prompt, "waiting": the line goes.
    for (event, more) in [
        ("Stop", r#","stop_hook_active":false,"last_assistant_message":"done""#),
        ("UserPromptSubmit", r#","prompt":"go on""#),
        ("Notification", r#","notification_type":"idle_prompt","message":"Claude is waiting for your input""#),
    ] {
        a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Read", "t6", r#"{"file_path":"/w/README.md"}"#))));
        assert_eq!(field(&ctl, "doing"), "Reading README.md");
        a.run(&a.by(&a.hook_of(&command_of(&hooks, event), event, more)));
        assert_eq!(field(&ctl, "doing"), "null", "{event}");
    }
}

#[test]
fn each_tool_is_told_in_a_short_line() {
    // FR-AG-12: the words of the line for each kind of call; at most 80 characters; what would
    // turn the text round or hide in it shows as "�".
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let pre = command_of(&hooks, "PreToolUse");
    let a = Agents::new(&ctl);
    let long = "x".repeat(200);
    let cases: Vec<(&str, String, String)> = vec![
        ("Edit", r#"{"file_path":"/a/b/term.rs"}"#.into(), "Editing term.rs".into()),
        ("NotebookEdit", r#"{"notebook_path":"/a/x.ipynb"}"#.into(), "Editing x.ipynb".into()),
        ("Write", r#"{"file_path":"/a/new.rs","content":"fn main() {}"}"#.into(), "Writing new.rs".into()),
        ("Read", r#"{"file_path":"/a/README.md"}"#.into(), "Reading README.md".into()),
        ("Grep", r#"{"pattern":"fn main","path":"/a"}"#.into(), "Searching \"fn main\"".into()),
        ("Glob", r#"{"pattern":"**/*.rs"}"#.into(), "Finding **/*.rs".into()),
        ("WebFetch", r#"{"url":"https://docs.rs/vte/latest/vte/","prompt":"x"}"#.into(), "Fetching docs.rs".into()),
        ("WebSearch", r#"{"query":"rust vte parser"}"#.into(), "Searching the web: rust vte parser".into()),
        (
            "Agent",
            r#"{"description":"List the files","prompt":"…","subagent_type":"Explore"}"#.into(),
            "Agent: List the files".into(),
        ),
        ("Skill", r#"{"skill":"release"}"#.into(), "Skill: release".into()),
        ("mcp__github__create_issue", r#"{"title":"x"}"#.into(), "github: create_issue".into()),
        ("LSP", "{}".into(), "LSP".into()),
        ("Bash", format!(r#"{{"command":"echo {long}"}}"#), format!("echo {}…", "x".repeat(74))),
        ("Bash", r#"{"command":"ls \u202efr\u200b x"}"#.into(), "ls \u{FFFD}fr\u{FFFD} x".into()),
    ];
    for (n, (name, input, want)) in cases.iter().enumerate() {
        a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool(name, &format!("c{n}"), input))));
        assert_eq!(&field(&ctl, "doing"), want, "{name} {input}");
        assert!(want.chars().count() <= 80);
    }
    // Bookkeeping leaves the line as it is.
    for name in ["TodoWrite", "ToolSearch", "AskUserQuestion", "ExitPlanMode", "SubagentHandback"] {
        a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool(name, &format!("b-{name}"), "{}"))));
        assert_eq!(field(&ctl, "doing"), "ls \u{FFFD}fr\u{FFFD} x", "{name}");
    }
}

#[test]
fn a_late_hook_takes_no_question_away_and_brings_no_ended_call_back() {
    // FR-AG-12, FR-AG-1: the tool hooks run in the background, and the agent goes on without them:
    // one of them may come after the question that follows it, or after its own end.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let (pre, end) = (command_of(&hooks, "PreToolUse"), command_of(&hooks, "PostToolBatch"));
    let a = Agents::new(&ctl);
    let rm = r#"{"command":"rm -rf node_modules"}"#;
    a.run(&a.by(&a.hook_of(
        &command_of(&hooks, "PermissionRequest"),
        "PermissionRequest",
        &format!(r#","tool_name":"Bash","tool_input":{rm}"#),
    )));
    let asks = (field(&ctl, "status"), field(&ctl, "message"));
    assert_eq!(asks, ("asking".into(), "Allow Bash: rm -rf node_modules".into()));
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "q1", rm))));
    assert_eq!((field(&ctl, "status"), field(&ctl, "message")), asks, "the question stays");
    assert_eq!(field(&ctl, "doing"), "rm -rf node_modules");
    // The end of a call before its start: the start that comes late is of no call that runs.
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Read", "r1", r#"{"file_path":"/w/a.txt"}"#))));
    a.run(&a.by(&a.hook_of(&end, "PostToolBatch", &batch(&["r2"]))));
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "r2", r#"{"command":"ls"}"#))));
    assert_eq!(field(&ctl, "doing"), "Reading a.txt");
    // The late end of the call before does not end the one that runs.
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "r3", r#"{"command":"cargo build"}"#))));
    a.run(&a.by(&a.hook_of(&end, "PostToolBatch", &batch(&["r1"]))));
    assert_eq!(field(&ctl, "doing"), "cargo build");
    assert!(field(&ctl, "doing_ms").parse::<u32>().is_ok(), "it still runs");
}

#[test]
fn a_call_that_waited_for_an_answer_runs_from_the_answer() {
    // FR-AG-12, review: PreToolUse comes before the question; the time was the question's too.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let a = Agents::new(&ctl);
    let input = r#"{"command":"cargo test"}"#;
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PreToolUse"), "PreToolUse", &tool("Bash", "w1", input))));
    let asks = format!(r#","tool_name":"Bash","tool_input":{input}"#);
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PermissionRequest"), "PermissionRequest", &asks)));
    assert_eq!(field(&ctl, "status"), "asking");
    std::thread::sleep(Duration::from_millis(1500));
    ctl.ok(&["send", &a.id, "1"]);
    ctl.until(&["list", "--json"], "the answer", |l| l.contains("\"working\""));
    let ms: u32 = field(&ctl, "doing_ms").parse().unwrap();
    assert!(ms < 1000, "it runs from the answer: {ms} ms");
}

#[test]
fn a_start_late_after_the_turn_or_the_agent_brings_nothing_back() {
    // FR-AG-12, review: a call's end came first, then the end of the turn, then its start; and a
    // start after the agent itself ended.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let (pre, end) = (command_of(&hooks, "PreToolUse"), command_of(&hooks, "PostToolBatch"));
    let a = Agents::new(&ctl);
    a.run(&a.by(&a.hook_of(&end, "PostToolBatch", &batch(&["l1"]))));
    let stop = r#","stop_hook_active":false,"last_assistant_message":"done""#;
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "Stop"), "Stop", stop)));
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "l1", r#"{"command":"cargo build"}"#))));
    assert_eq!(field(&ctl, "doing"), "null", "after the turn");
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "SessionEnd"), "SessionEnd", r#","reason":"prompt_input_exit""#)));
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Read", "l2", r#"{"file_path":"/w/a.txt"}"#))));
    assert_eq!(field(&ctl, "doing"), "null", "after the agent");
}

#[test]
fn a_script_takes_back_what_it_asked() {
    // FR-AG-1: it has no hook for the answer: the next status it tells is all there is.
    let ctl = Ctl::new();
    let id = ctl.ok(&["new", "--", "sleep", "60"]);
    for (next, shows) in [("working", "working"), ("waiting", "waiting"), ("turn-done", "turn")] {
        ctl.ok(&["status", "asking", "--message", "Deploy?", "--session", id.trim()]);
        assert_eq!((field(&ctl, "status"), field(&ctl, "message")), ("asking".into(), "Deploy?".into()));
        ctl.ok(&["status", next, "--session", id.trim()]);
        assert!(field(&ctl, "status").starts_with(shows), "{next}: {}", field(&ctl, "status"));
    }
}

#[test]
fn the_hooks_tell_which_agent_asks_and_which_still_works() {
    // FR-AG-14, review: Decline from the notification of a second subagent refused the first one.
    use ferma_proto::{ClientKind, Event, Msg, Status};
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let a = claude_tab(&ctl);
    let id: u32 = a.id.parse().unwrap();
    let mut w = ferma_client::Conn::connect(&ctl.socket).unwrap();
    w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    w.hello(ClientKind::Window).unwrap();
    w.send(&Msg::WindowAttach { window: 0, adopt: id, cols: 40, rows: 10 }).unwrap();
    // What the window is told for the notification: 0 when it can only open the tab, or when it is
    // told nothing, as a request stands in front of what came.
    let mut told = |event: &str, more: &str, want: Status| {
        a.run(&a.by(&a.hook_of(&command_of(&hooks, event), event, more)));
        let (mut last, mut shows) = (0, None);
        w.send(&Msg::List).unwrap();
        loop {
            match w.recv().unwrap() {
                Msg::SessionEvent { event: Event::Status { status, wait, .. }, .. } => {
                    (last, shows) = (wait, Some(status))
                }
                Msg::Sessions(l) => {
                    // Told or not, the tab shows what came, or the request in front of it.
                    let tab = l.sessions().map(|s| s.unwrap()).find(|s| s.id == id).unwrap().status;
                    assert!(tab == want || matches!(tab, Status::Asking | Status::Waiting), "{tab:?} for {want:?}");
                    break;
                }
                Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
                _ => {}
            }
        }
        assert!(shows.is_none_or(|s| s == want), "{shows:?} for {want:?}");
        last
    };
    let asks = |of: &str| {
        format!(r#","tool_name":"Bash","tool_input":{{"command":"make {of}"}},"agent_id":"{of}","agent_type":"x""#)
    };
    let stop = |living: &str| format!(r#","stop_hook_active":false,"background_tasks":[{living}]"#);
    let s1 = r#"{"id":"s1","type":"subagent","status":"running","description":"d","agent_type":"x"}"#;
    assert_ne!(told("PermissionRequest", &asks("s1"), Status::Asking), 0);
    assert_eq!(told("PermissionRequest", &asks("s2"), Status::Asking), 0, "the first one is in front");
    std::thread::sleep(Duration::from_secs(2));
    // Longer than fermactl reads whole: whose it is comes before the calls.
    let long = format!(
        r#","agent_id":"s2","agent_type":"x","tool_calls":[{{"tool_name":"Bash","tool_use_id":"t1","tool_response":"{}"}}]"#,
        "QUJD".repeat(9 << 18)
    );
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PostToolBatch"), "PostToolBatch", &long)));
    assert_eq!(told("Stop", &stop(s1), Status::TurnDone), 0, "s1 still asks");
    // The report of the other begins a turn; s1 was stopped, which only the list tells.
    told("UserPromptSubmit", r#","prompt":"<task-notification>\n<task-id>s2</task-id>""#, Status::Working);
    assert_ne!(told("Stop", &stop(""), Status::TurnDone), 0);
    // A question is answered in the tab, also one that begins like a request to allow something.
    let question = r#","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Allow the deploy?"}]}"#;
    assert_eq!(told("PermissionRequest", question, Status::Asking), 0);
    // FR-AG-15: s1 works on, and so does the tab.
    assert_ne!(told("Stop", &stop(s1), Status::Working), 0);
    // A subagent's call opened the form of a server: the reply would be typed into it.
    let notice = |kind: &str| format!(r#","message":"m","notification_type":"{kind}""#);
    assert_eq!(told("Notification", &notice("elicitation_dialog"), Status::Waiting), 0);
    told("UserPromptSubmit", r#","prompt":"<task-notification>""#, Status::Working);
    assert_eq!(told("Stop", &stop(s1), Status::TurnDone), 0);
    // The form is sent: a reply goes to the agent, which waits, from here on.
    assert_ne!(told("Notification", &notice("elicitation_response"), Status::Working), 0);
    told("UserPromptSubmit", r#","prompt":"<task-notification>""#, Status::Working);
    told("Stop", &stop(s1), Status::Working);
}

#[test]
fn a_tab_works_until_the_last_agent_reports() {
    // FR-AG-15: from the hooks as Install writes them, with what Claude Code 2.1.355 gave them: a
    // command in the background is no agent.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let a = claude_tab(&ctl);
    let run = |event: &str, more: &str| a.run(&a.by(&a.hook_of(&command_of(&hooks, event), event, more)));
    let stop = |tasks: &[&str]| run("Stop", &format!(r#","background_tasks":[{}]"#, tasks.join(",")));
    let shows = || (field(&ctl, "status"), field(&ctl, "doing"));
    let is = |status: &str, line: &str| (status.to_string(), line.to_string());
    let call = |of: &str| {
        let more = format!("{}{of}", tool("Bash", "t1", r#"{"command":"cargo test"}"#));
        run("PreToolUse", &more);
    };
    let server = r#"{"id":"b1","type":"shell","status":"running","description":"Dev server","command":"npm run dev"}"#;
    let one = r#"{"id":"a1","type":"subagent","status":"running","description":"Fix the tests","agent_type":"x"}"#;
    let two = r#"{"id":"a2","type":"subagent","status":"running","description":"Read the docs","agent_type":"x"}"#;
    let report = |id: &str| {
        run(
            "UserPromptSubmit",
            &format!(r#","prompt":"<task-notification>\n<task-id>{id}</task-id>\n<status>killed</status>""#),
        );
    };
    run("UserPromptSubmit", r#","prompt":"fix it""#);
    stop(&[server, one, two]);
    assert_eq!(shows(), is("working", "2 agents"));
    report("a2");
    assert_eq!(shows(), is("working", "Fix the tests"), "at once, before the turn of the report ends");
    call(r#","agent_id":"a1","agent_type":"Explore""#);
    assert_eq!(shows(), is("working", "Fix the tests"), "a call of the other");
    call("");
    assert_eq!(shows(), is("working", "cargo test"), "its own");
    stop(&[server, one]);
    assert_eq!(shows(), is("working", "Fix the tests"));
    for reason in ["clear", "resume"] {
        run("SessionEnd", &format!(r#","reason":"{reason}""#));
        assert_eq!(shows(), is("working", "Fix the tests"), "{reason}: it reports in the new conversation");
    }
    report("a1");
    stop(&[server]);
    assert_eq!(shows(), is("turn-done", "null"));
    run("UserPromptSubmit", r#","prompt":"again""#);
    stop(&[one]);
    run("SessionEnd", r#","reason":"prompt_input_exit""#);
    assert_eq!(shows(), is("idle", "null"), "they ended with it");
}

#[test]
fn a_session_of_an_agent_type_is_no_subagent() {
    // FR-AG-12, review: `claude --agent X` gives its own calls `agent_type` too; a subagent has a
    // number besides it.
    let ctl = Ctl::new();
    let pre = command_of(&installed(&ctl), "PreToolUse");
    let a = Agents::new(&ctl);
    let own = format!(r#","agent_type":"security-reviewer"{}"#, tool("Bash", "s1", r#"{"command":"cargo test"}"#));
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &own)));
    assert_eq!(field(&ctl, "doing"), "cargo test");
}

#[test]
fn a_denied_call_and_a_batch_end_their_calls() {
    // FR-AG-12, review: auto mode denies a call (PermissionDenied); a rule or a hook denies one, and
    // only the end of the batch names it (PostToolBatch).
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let pre = command_of(&hooks, "PreToolUse");
    let a = Agents::new(&ctl);
    let rm = r#"{"command":"rm -rf /tmp/build"}"#;
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "d1", rm))));
    let denied = format!(r#"{},"reason":"[Irreversible Local Destruction]""#, tool("Bash", "d1", rm));
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PermissionDenied"), "PermissionDenied", &denied)));
    assert_eq!((field(&ctl, "doing"), field(&ctl, "doing_ms")), ("rm -rf /tmp/build".into(), "null".into()));
    let end = command_of(&hooks, "PostToolBatch");
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Read", "b2", r#"{"file_path":"/home/u/.ssh/id_rsa"}"#))));
    a.run(&a.by(&a.hook_of(&end, "PostToolBatch", &batch(&["b1"]))));
    assert!(field(&ctl, "doing_ms").parse::<u32>().is_ok(), "another batch: it still runs");
    a.run(&a.by(&a.hook_of(&end, "PostToolBatch", &batch(&["b1", "b2"]))));
    assert_eq!((field(&ctl, "doing"), field(&ctl, "doing_ms")), ("Reading id_rsa".into(), "null".into()));
}

#[test]
fn esc_ends_the_turn_at_once() {
    // FR-AG-3, FR-AG-12, review: Esc, or a "no" to a question, gives only Interrupt — no Stop. The
    // tab said "working" until the reminder of the agent a minute later.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let a = Agents::new(&ctl);
    let (pre, interrupt) = (command_of(&hooks, "PreToolUse"), command_of(&hooks, "Interrupt"));
    let status = |ctl: &Ctl| field(ctl, "status");
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "UserPromptSubmit"), "UserPromptSubmit", r#","prompt":"build it""#)));
    assert_eq!(status(&ctl), "working");
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Bash", "e1", r#"{"command":"sleep 20"}"#))));
    a.run(&a.by(&a.hook_of(&interrupt, "Interrupt", r#","reason":"stop""#)));
    assert_eq!((status(&ctl), field(&ctl, "doing")), ("turn-done".into(), "null".into()), "Esc in the middle of work");
    // A question, then "no".
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "UserPromptSubmit"), "UserPromptSubmit", r#","prompt":"go on""#)));
    a.run(&a.by(&a.hook_of(
        &command_of(&hooks, "PermissionRequest"),
        "PermissionRequest",
        r#","tool_name":"Bash","tool_input":{"command":"touch c4.txt"}"#,
    )));
    assert_eq!(status(&ctl), "asking");
    a.run(&a.by(&a.hook_of(&interrupt, "Interrupt", r#","reason":"stop""#)));
    assert_eq!(status(&ctl), "turn-done", "a no to the question");
    // The agent waits for the user already: an Interrupt changes nothing of it.
    let waits = r#","notification_type":"idle_prompt","message":"Claude is waiting for your input""#;
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "Notification"), "Notification", waits)));
    assert_eq!(status(&ctl), "waiting");
    a.run(&a.by(&a.hook_of(&interrupt, "Interrupt", r#","reason":"stop""#)));
    assert_eq!(status(&ctl), "waiting");
}

#[test]
fn an_api_error_ends_the_turn_and_says_why() {
    // FR-AG-3: a turn an API error ended gives StopFailure, not Stop (journal of Claude Code 2.1.353
    // with a model that does not exist); the tab said "working" until the reminder a minute later.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    assert!(hooks.iter().any(|h| h.0 == "StopFailure" && h.1.contains("fermactl doing --hook") && !h.2), "{hooks:?}");
    let a = Agents::new(&ctl);
    let (prompt, failed) = (command_of(&hooks, "UserPromptSubmit"), command_of(&hooks, "StopFailure"));
    a.run(&a.by(&a.hook_of(&prompt, "UserPromptSubmit", r#","prompt":"say hi""#)));
    a.run(&a.by(&a.hook_of(
        &command_of(&hooks, "PreToolUse"),
        "PreToolUse",
        &tool("Bash", "f1", r#"{"command":"ls"}"#),
    )));
    let said = "There's an issue with the selected model (claude-nonexistent-model-0). It may not exist or you may not have access to it. Run /model to pick a different model.";
    a.run(&a.by(&a.hook_of(
        &failed,
        "StopFailure",
        &format!(r#","error":"model_not_found","last_assistant_message":{}"#, json(said)),
    )));
    assert_eq!(
        (field(&ctl, "status"), field(&ctl, "message"), field(&ctl, "doing")),
        ("turn-done".into(), said.into(), "null".into())
    );
    // Without the text, the kind of error.
    a.run(&a.by(&a.hook_of(&prompt, "UserPromptSubmit", r#","prompt":"again""#)));
    a.run(&a.by(&a.hook_of(&failed, "StopFailure", r#","error":"rate_limit""#)));
    assert_eq!((field(&ctl, "status"), field(&ctl, "message")), ("turn-done".into(), "API error: rate_limit".into()));
}

#[test]
fn a_batch_too_long_to_read_whole_ends_its_calls() {
    // FR-AG-12, review: a batch carries the answers of its calls, pictures in base64; one longer
    // than fermactl reads whole (8 MiB) did not parse, and its calls ran on in the line.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let a = Agents::new(&ctl);
    let pre = command_of(&hooks, "PreToolUse");
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("Read", "p3", r#"{"file_path":"/w/shot.png"}"#))));
    assert!(field(&ctl, "doing_ms").parse::<u32>().is_ok(), "it runs");
    let picture = "QUJD".repeat(9 << 18); // 9 MiB of base64
    let call = |id: &str, answer: &str| {
        format!(
            r#"{{"tool_name":"Read","tool_input":{{"file_path":"/w/{id}.png"}},"tool_use_id":"{id}","tool_response":{answer}}}"#
        )
    };
    // An answer that names a number of its own, in a string: not a call of the batch.
    let batch = format!(
        r#","tool_calls":[{},{},{}]"#,
        call("p1", &format!(r#"[{{"type":"image","source":{{"data":"{picture}"}}}}]"#)),
        call("p2", r#""{\"tool_use_id\":\"zz\"}""#),
        call("p3", r#""ok""#)
    );
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PostToolBatch"), "PostToolBatch", &batch)));
    assert_eq!(
        (field(&ctl, "doing"), field(&ctl, "doing_ms")),
        ("Reading shot.png".into(), "null".into()),
        "the call after 9 MiB ended"
    );
}

#[test]
fn a_big_batch_pushes_out_no_late_start() {
    // FR-AG-12, second review: a batch names every call of it again, those whose end came too;
    // twenty of them pushed out the call whose start was still to come.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let a = Agents::new(&ctl);
    let build = r#"{"command":"cargo build"}"#;
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PostToolBatch"), "PostToolBatch", &batch(&["x"]))));
    let calls: Vec<String> = std::iter::once("x".to_string())
        .chain((0..20).map(|i| format!("c{i}")))
        .map(|id| format!(r#"{{"tool_name":"Read","tool_input":{{}},"tool_use_id":"{id}","tool_response":"1\tx"}}"#))
        .collect();
    let batch = format!(r#","tool_calls":[{}]"#, calls.join(","));
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PostToolBatch"), "PostToolBatch", &batch)));
    let stop = r#","stop_hook_active":false,"last_assistant_message":"done""#;
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "Stop"), "Stop", stop)));
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "PreToolUse"), "PreToolUse", &tool("Bash", "x", build))));
    assert_eq!(field(&ctl, "doing"), "null");
}

#[test]
fn an_older_agent_gets_no_hooks_it_does_not_know() {
    // FR-AG-12, review: Interrupt came with Claude Code 2.1.335; an older one shows a dialog at each
    // start for it, and one older than 2.1.101 ignores the whole settings file.
    let ctl = Ctl::new();
    let file = ctl.dir.join("old.json");
    let old = agent_of_version(&ctl.dir, "old-claude", "2.1.334");
    let out = ctl
        .command(&["hooks", "install", "--yes", "--file", &file.to_string_lossy()])
        .env("FERMA_CLAUDE", &old)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("needs Claude Code 2.1.335 or later (Claude Code is 2.1.334)"), "{said}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("fermactl status working --hook") && !text.contains("doing"), "{text}");
    // Updated, the same install adds them.
    ctl.ok(&["hooks", "install", "--yes", "--file", &file.to_string_lossy()]);
    assert!(std::fs::read_to_string(&file).unwrap().contains("\"Interrupt\""));
}

#[test]
fn an_agent_older_again_loses_what_it_does_not_know_and_an_odd_one_keeps_it() {
    // FR-AG-12, third review: Claude Code made older keeps no hooks it shows a dialog for; one whose
    // version is not known (it says something else, or nothing in time) takes nothing away.
    let ctl = Ctl::new();
    let file = ctl.dir.join("s.json");
    let path = file.to_string_lossy().into_owned();
    let install = |claude: &Path| {
        let out =
            ctl.command(&["hooks", "install", "--yes", "--file", &path]).env("FERMA_CLAUDE", claude).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    assert!(std::fs::read_to_string(&file).unwrap().contains("fermactl doing"));
    // Something else than a version, a program that hangs: the hooks stay, it says why.
    let odd = ctl.dir.join("odd-claude");
    std::fs::write(&odd, "#!/bin/sh\necho 'Claude Code'\n").unwrap();
    let slow = ctl.dir.join("slow-claude");
    // `exec`: the program killed is the one that sleeps, and no sleep outlives the test.
    std::fs::write(&slow, "#!/bin/sh\nexec sleep 30\n").unwrap();
    for p in [&odd, &slow] {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let said = install(&odd);
    assert!(said.contains("no version in what") && said.contains("odd-claude"), "{said}");
    let t0 = Instant::now();
    let said = install(&slow);
    assert!(t0.elapsed() < Duration::from_secs(10), "it waited {:?}", t0.elapsed());
    assert!(said.contains("no version in what"), "{said}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("fermactl doing"), "kept");
    // Older again: they go, the statuses stay.
    let said = install(&agent_of_version(&ctl.dir, "older-claude", "2.1.330"));
    assert!(said.contains("- PreToolUse"), "{said}");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("fermactl doing") && text.contains("fermactl status turn-done --hook"), "{text}");
}

#[test]
fn the_printed_hooks_say_what_they_need() {
    // FR-AG-12, third review: the fragment of `hooks print` is pasted by hand; the version is said
    // beside it, on stderr, so that what it prints stays JSON.
    let ctl = Ctl::new();
    let out = ctl.run(&["hooks", "print"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("2.1.335 or later"));
    assert!(String::from_utf8_lossy(&out.stdout).trim_start().starts_with('{'));
}

#[test]
fn an_address_with_a_password_shows_only_its_host() {
    // FR-AG-12, review: the line is in the bar and in `fermactl list`.
    let ctl = Ctl::new();
    let pre = command_of(&installed(&ctl), "PreToolUse");
    let a = Agents::new(&ctl);
    let input = r#"{"url":"https://user:s3cret@example.com:8443/a?token=x","prompt":"x"}"#;
    a.run(&a.by(&a.hook_of(&pre, "PreToolUse", &tool("WebFetch", "f1", input))));
    assert_eq!(field(&ctl, "doing"), "Fetching example.com:8443");
}

const TALK: &str = r#","session_id":"3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55""#;
const OTHER: &str = r#","session_id":"0b54d7aa-1111-4222-8333-123456789abc""#;

#[test]
fn hooks_tell_the_conversation_of_the_tab_and_its_end() {
    // FR-AG-11: the JSON as Claude Code 2.1.346 gives it, through the hooks as they are installed.
    let ctl = Ctl::new();
    let a = Agents::new(&ctl);
    assert_eq!(conversation(&ctl), "null");
    let talk = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";
    let prompt = format!(r#"{TALK},"prompt":"\"session_id\":\"no\"""#);
    a.run(&a.by(&a.hook("working --hook", "UserPromptSubmit", &prompt)));
    assert_eq!(conversation(&ctl), talk);
    assert!(ctl.ok(&["list"]).contains("working"));
    // The tab is closed or Ferma quits: cut short, not ended.
    let end = |reason: &str| a.hook("idle --hook", "SessionEnd", &format!(r#"{TALK},"reason":"{reason}""#));
    a.run(&a.by(&end("other")));
    assert_eq!(conversation(&ctl), talk);
    a.run(&a.by(&end("prompt_input_exit")));
    assert_eq!(conversation(&ctl), "null");
    a.run(&a.by(&a.hook("turn-done --hook", "Stop", &format!(r#"{TALK},"last_assistant_message":"done""#))));
    assert_eq!(conversation(&ctl), talk);
    // `fermactl status idle` in a script of the user's says nothing of it; a hook of another agent
    // has numbers of its own.
    a.run(&a.hook("idle", "SessionEnd", ""));
    a.run(&a.hook("waiting --hook", "Notification", OTHER));
    assert_eq!(conversation(&ctl), talk);
    // The SessionEnd hook as 0.1.24 installed it: with no word of why.
    a.run(&a.by(&a.hook("idle", "SessionEnd", TALK)));
    assert_eq!(conversation(&ctl), "null");
}

#[test]
fn an_agent_started_by_an_agent_changes_nothing_of_the_tab() {
    // FR-AG-11: `claude -p` in a command of the agent has the tab's number in its environment;
    // its end made the tab idle while the agent worked. Real processes.
    let ctl = Ctl::new();
    let a = Agents::new(&ctl);
    a.run(&a.by(&a.hook("working --hook", "UserPromptSubmit", TALK)));
    let talk = conversation(&ctl);
    assert!(talk.starts_with("3f2a9c1e"), "{talk}");
    a.run(&a.by(&a.by(&a.hook("idle --hook", "Stop", OTHER))));
    assert_eq!(conversation(&ctl), talk);
    assert!(ctl.ok(&["list"]).contains("working"), "{}", ctl.ok(&["list"]));
    // The file of the first one is gone (an update of it): it is above all the same.
    let inner = ctl.dir.join("other/claude");
    std::fs::create_dir(ctl.dir.join("other")).unwrap();
    std::fs::copy(&a.agent, &inner).unwrap();
    let nested = a.by(&a.hook("idle --hook", "Stop", OTHER)).replace("/claude --exact", "/other/claude --exact");
    a.run(&a.by(&format!("rm {}; {nested}", a.agent.display())));
    assert_eq!(conversation(&ctl), talk);
    assert!(ctl.ok(&["list"]).contains("working"));
}

#[test]
fn an_agent_of_a_ferma_that_has_quit_speaks_for_no_tab() {
    // FR-AG-11: in tmux or screen it lives on, and the next fermad numbers its tabs from 1 again:
    // the tab of its number is somebody else's.
    let ctl = Ctl::new();
    let a = Agents::new(&ctl);
    a.run(&a.by(&a.hook("working --hook", "UserPromptSubmit", TALK)));
    let before = (conversation(&ctl), ctl.ok(&["list"]));
    a.run_in("5f3c-1", &a.by(&a.hook("waiting --hook", "Notification", OTHER)));
    assert_eq!((conversation(&ctl), ctl.ok(&["list"])), before);
}

// ---- Roadmap, section 2: cheaper hooks ----

#[test]
fn the_hooks_program_and_fermad_load_no_framework() {
    // FR-AG-12, NFR-PERF-11: every hook of an agent starts fermactl, a dozen a second with ten
    // agents at work. Foundation and the Objective-C runtime (objc2, through dispatch2) took
    // 1.1 ms of CPU of each start's 4.2, `sh` with it; neither program has a use for them.
    for program in [PathBuf::from(env!("CARGO_BIN_EXE_fermactl")), fermad()] {
        let out = Command::new("otool").arg("-L").arg(&program).output().unwrap();
        let libraries = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{out:?}");
        assert!(
            !libraries.contains(".framework") && !libraries.contains("libobjc"),
            "{}: {libraries}",
            program.display()
        );
    }
}

// ---- FR-AG-13: what the agent tells of itself ----

/// What Claude Code gives its status line (2.1.353, as one line), of conversation `id`.
fn status_json(id: &str, context: u32, five_hours: u32) -> String {
    format!(
        r#"{{"session_id":"{id}","model":{{"id":"claude-opus-5-5","display_name":"Opus 5.5"}},"effort":{{"level":"xhigh"}},"context_window":{{"context_window_size":1000000,"used_percentage":{context}}},"rate_limits":{{"five_hour":{{"used_percentage":{five_hours},"resets_at":1798376400}},"seven_day":{{"used_percentage":31,"resets_at":1798900000}}}}}}"#
    ) + "\n"
}

/// The command of the status line in a settings file, if any.
fn status_line_of(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).unwrap();
    let at = text.find("\"statusLine\"")?;
    let rest = &text[at..];
    let c = rest.find("\"command\": \"")? + "\"command\": \"".len();
    let mut out = String::new();
    let mut chars = rest[c..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => break,
            '\\' => out.push(chars.next().unwrap()),
            ch => out.push(ch),
        }
    }
    Some(out)
}

/// `command` as Claude Code runs a status line: `/bin/sh -c`, the JSON on stdin.
fn run_status_line(command: &str, env: &[(&str, &std::ffi::OsStr)], json: &str) -> Output {
    use std::io::Write;
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", command]).env_clear().env("PATH", "/usr/bin:/bin").envs(env.iter().copied());
    sh.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = sh.spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(json.as_bytes());
    child.wait_with_output().unwrap()
}

/// A tab whose program Ferma takes for Claude Code (FR-TAB-18): a script by that name (a copy of a
/// program of the system is killed by macOS); its hooks run by a program of that name too, as the
/// agent's do.
fn claude_tab(ctl: &Ctl) -> Agents<'_> {
    let claude = ctl.dir.join("bin/claude");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, "#!/bin/sh\n/bin/sleep \"$1\"\n").unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let a = Agents::running(ctl, claude.to_str().unwrap());
    ctl.until(&["list", "--json"], "the agent is known", |l| l.contains("\"agent\":\"claude\""));
    a
}

/// The conversation the hooks of `hook_of` tell (`TALK`), and another (`OTHER`).
const TALK_1: &str = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";
const TALK_2: &str = "0b54d7aa-1111-4222-8333-123456789abc";

#[test]
fn install_sets_a_status_line_that_starts_no_program() {
    // FR-AG-13: the status line runs after every message of the agent; it is `sh` alone, which
    // writes what it gets beside the socket; outside Ferma it does nothing.
    let ctl = Ctl::new();
    let file = ctl.dir.join("s.json");
    let path = file.to_string_lossy().into_owned();
    ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    let command = status_line_of(&file).expect("a status line");
    assert!(!command.contains("fermactl") && command.contains("read"), "{command}");
    let out = run_status_line(&command, &[], &status_json("s1", 43, 74));
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(), "outside Ferma: {out:?}");
    assert!(ctl.ok(&["hooks", "install", "--yes", "--file", &path]).contains("already"));
    ctl.ok(&["hooks", "uninstall", "--yes", "--file", &path]);
    assert!(status_line_of(&file).is_none(), "{}", std::fs::read_to_string(&file).unwrap());
}

#[test]
fn a_status_line_of_the_users_own_stays() {
    // FR-AG-13: one status line a settings file: the user's stays, and Install says what it means.
    let ctl = Ctl::new();
    let file = ctl.dir.join("s.json");
    std::fs::write(&file, r#"{"statusLine": {"type": "command", "command": "~/.claude/line.sh"}}"#).unwrap();
    let path = file.to_string_lossy().into_owned();
    let said = ctl.ok(&["hooks", "install", "--yes", "--file", &path]);
    assert!(said.contains("status line"), "{said}");
    assert_eq!(status_line_of(&file).as_deref(), Some("~/.claude/line.sh"));
    ctl.ok(&["hooks", "uninstall", "--yes", "--file", &path]);
    assert_eq!(status_line_of(&file).as_deref(), Some("~/.claude/line.sh"));
}

#[test]
fn what_claude_code_tells_its_status_line_shows_in_its_tab() {
    // FR-AG-13: model, context and the account's limits, read by fermad at a hook of the tab.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let line = status_line_of(&ctl.dir.join("installed.json")).expect("a status line");
    let a = claude_tab(&ctl);
    let env =
        [("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", a.id.as_ref()), ("FERMA_RUN", a.run.as_ref())];
    let prompt = command_of(&hooks, "UserPromptSubmit");
    a.run(&a.by(&a.hook_of(&prompt, "UserPromptSubmit", r#","prompt":"go""#)));
    assert!(run_status_line(&line, &env, &status_json(TALK_1, 43, 74)).status.success());
    let stop = command_of(&hooks, "Stop");
    a.run(&a.by(&a.hook_of(&stop, "Stop", r#","last_assistant_message":"ok""#)));
    ctl.until(&["list", "--json"], "model and context", |l| {
        l.contains("\"model\":\"Opus 5.5\"") && l.contains("\"context\":43")
    });
    ctl.until(&["stats", "--json"], "the limits", |s| {
        s.contains("\"limits.five_hour\":74") && s.contains("\"limits.seven_day\":31")
    });
}

#[test]
fn a_tab_without_an_agent_or_of_another_conversation_reads_nothing() {
    // FR-AG-13: only a tab with an agent, and only its own conversation; a file too big or not a
    // plain file is not read.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let line = status_line_of(&ctl.dir.join("installed.json")).expect("a status line");
    let stop = command_of(&hooks, "Stop");
    let shell = Agents::new(&ctl);
    let env = [
        ("FERMA_SOCKET", ctl.socket.as_os_str()),
        ("FERMA_SESSION", shell.id.as_ref()),
        ("FERMA_RUN", shell.run.as_ref()),
    ];
    run_status_line(&line, &env, &status_json(TALK_1, 43, 74));
    run_status_line(&stop, &env, r#"{"hook_event_name":"Stop"}"#);
    // A tab with an agent after it: once fermad has read for it, it would have read for the shell.
    let a = claude_tab(&ctl);
    let env =
        [("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", a.id.as_ref()), ("FERMA_RUN", a.run.as_ref())];
    let prompt = command_of(&hooks, "UserPromptSubmit");
    and_read(&a, || {}, &a.hook_of(&prompt, "UserPromptSubmit", r#","prompt":"go""#));
    let list = ctl.ok(&["list", "--json"]);
    let of_shell = list.split("},{").find(|t| t.contains(&format!("\"id\":{},", shell.id))).unwrap();
    assert!(of_shell.contains("\"model\":null"), "a shell tab: {list}");
    ctl.ok(&["kill", &shell.id]);
    ctl.until(&["list"], "the shell's tab gone", |l| !l.contains("sleep 60"));
    let model = |ctl: &Ctl| {
        let list = ctl.ok(&["list", "--json"]);
        list.split("\"model\":").nth(1).map(|m| m.split([',', '}']).next().unwrap().to_string()).unwrap_or_default()
    };
    let write = || drop(run_status_line(&line, &env, &status_json(TALK_2, 43, 74)));
    and_read(&a, write, &a.hook_of(&stop, "Stop", ""));
    assert_eq!(model(&ctl), "null", "another conversation");
    // Too big: a line of 100 KB.
    let write =
        || drop(run_status_line(&line, &env, &status_json(TALK_1, 43, 74).replace("xhigh", &"x".repeat(100 << 10))));
    and_read(&a, write, &a.hook_of(&stop, "Stop", ""));
    assert_eq!(model(&ctl), "null", "too big");
    // Its own, as it should be: read.
    let write = || drop(run_status_line(&line, &env, &status_json(TALK_1, 43, 74)));
    and_read(&a, write, &a.hook_of(&stop, "Stop", ""));
    assert_eq!(model(&ctl), "\"Opus 5.5\"", "its own");
}

#[test]
fn a_status_line_after_the_end_of_the_turn_is_read() {
    // FR-AG-13, review: the agent runs its status line 300 ms after its message, so after the Stop
    // hook; what it writes then is read, not only what was there at the hook.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let line = status_line_of(&ctl.dir.join("installed.json")).expect("a status line");
    let a = claude_tab(&ctl);
    let env =
        [("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", a.id.as_ref()), ("FERMA_RUN", a.run.as_ref())];
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "Stop"), "Stop", r#","last_assistant_message":"ok""#)));
    std::thread::sleep(Duration::from_millis(300));
    assert!(run_status_line(&line, &env, &status_json(TALK_1, 61, 20)).status.success());
    ctl.until(&["list", "--json"], "what it wrote after the hook", |l| l.contains("\"context\":61"));
}

#[test]
fn a_plan_with_a_weekly_limit_alone_tells_only_it() {
    // FR-AG-13: some plans have no five-hour limit; their agent tells `rate_limits` null before its
    // first answer of the API, then the week alone (as Claude Code 2.1.353 did on such a plan).
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let line = status_line_of(&ctl.dir.join("installed.json")).expect("a status line");
    let a = claude_tab(&ctl);
    let env =
        [("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", a.id.as_ref()), ("FERMA_RUN", a.run.as_ref())];
    let told = |context: u32, limits: &str| {
        format!(
            r#"{{"session_id":"{TALK_1}","model":{{"display_name":"Opus 5.5"}},"context_window":{{"used_percentage":{context}}},"rate_limits":{limits}}}"#
        ) + "\n"
    };
    let stop = command_of(&hooks, "Stop");
    assert!(run_status_line(&line, &env, &told(4, "null")).status.success());
    a.run(&a.by(&a.hook_of(&stop, "Stop", r#","last_assistant_message":"ok""#)));
    ctl.until(&["list", "--json"], "the model before the first answer", |l| l.contains("\"context\":4"));
    let week = r#"{"seven_day":{"used_percentage":12,"resets_at":4102444800}}"#;
    assert!(run_status_line(&line, &env, &told(9, week)).status.success());
    a.run(&a.by(&a.hook_of(&stop, "Stop", r#","last_assistant_message":"ok""#)));
    let stats = ctl.until(&["stats", "--json"], "the week", |s| s.contains("\"limits.seven_day\":12"));
    assert!(!stats.contains("five_hour"), "no five hours where the plan has none: {stats}");
}

/// FR-AG-13: how many files of agents fermad has read (`fermactl stats --json`).
fn files_read(stats: &str) -> u64 {
    let at = stats.find("\"agents.files_read\":").unwrap_or_else(|| panic!("{stats}")) + 20;
    stats[at..].split([',', '}']).next().unwrap().trim().parse().unwrap()
}

/// `write` (what the status line writes), then `line` run by the agent of `a`, then the read of
/// its file that fermad asks for after a hook. The reads are counted before the file is written:
/// one begun before would not count for the hook.
fn and_read(a: &Agents, write: impl FnOnce(), line: &str) {
    let before = files_read(&a.ctl.ok(&["stats", "--json"]));
    write();
    a.run(&a.by(line));
    a.ctl.until(&["stats", "--json"], "fermad's read after the hook", |s| files_read(s) > before);
}

#[test]
fn the_files_of_agents_of_earlier_runs_go_when_fermad_starts() {
    // FR-AG-13, review: an agent of an earlier run (in tmux) or a fermad that fell left its file;
    // nobody read or took it away. Only names Ferma gives go.
    let ctl = Ctl::new();
    // Of a process that cannot be: its fermad has gone.
    let stale = ctl.dir.join("agent-18f2a9c1e5b7d-7ffffff0-3.json");
    let theirs = ctl.dir.join("agent-notes.json");
    std::fs::write(&stale, "{}\n").unwrap();
    std::fs::write(&theirs, "{}\n").unwrap();
    let a = Agents::new(&ctl);
    assert!(!stale.exists(), "an earlier run's");
    assert!(theirs.exists() && ctl.dir.join("agent-claude").exists(), "names Ferma does not give stay");
    ctl.ok(&["kill", &a.id]);
}

#[test]
fn the_files_of_a_fermad_that_lives_stay_when_another_starts() {
    // FR-AG-13, review: a fermad of another socket in the same folder lives on; its lock is not
    // this one's, so its files stay. This test stands for it: its process is alive.
    let ctl = Ctl::new();
    let alive = ctl.dir.join(format!("agent-18f2a9c1e5b7d-{:x}-3.json", std::process::id()));
    let gone = ctl.dir.join("agent-18f2a9c1e5b7d-7ffffff0-3.json");
    std::fs::write(&alive, "{}\n").unwrap();
    std::fs::write(&gone, "{}\n").unwrap();
    let a = Agents::new(&ctl);
    assert!(alive.exists(), "a living fermad's");
    assert!(!gone.exists(), "one whose fermad has gone");
    ctl.ok(&["kill", &a.id]);
}

#[test]
fn what_the_agent_told_goes_and_comes_back_with_its_conversation() {
    // FR-AG-13, review (two rounds): every way a conversation of the tab's agent ends, goes on or
    // gives way, in one tab with a shell. What the file says counts only once fermad has read it.
    let ctl = Ctl::new();
    let line = {
        installed(&ctl);
        status_line_of(&ctl.dir.join("installed.json")).expect("a status line")
    };
    let bin = ctl.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["claude", "codex"] {
        std::fs::write(bin.join(name), "#!/bin/sh\n/bin/sleep \"$1\"\n").unwrap();
        std::fs::set_permissions(bin.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let a = Agents::shell(&ctl);
    let env =
        [("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", a.id.as_ref()), ("FERMA_RUN", a.run.as_ref())];
    let type_in = |text: &str| ctl.ok(&["send", &a.id, text]);
    let agent_is = |name: &str| {
        let shown = if name == "null" { name.to_string() } else { format!("\"{name}\"") };
        ctl.until(&["list", "--json"], name, |l| l.contains(&format!("\"agent\":{shown}")));
    };
    let start = |program: &str| {
        type_in(&format!("{} 600\n", bin.join(program).display()));
        agent_is(program);
    };
    // The agent's status line writes, then a hook of `talk` comes and fermad reads: the context shown.
    let turn = |talk: &str, context: u32, event: &str, more: &str| {
        let write = || assert!(run_status_line(&line, &env, &status_json(talk, context, 20)).status.success());
        let args = match event {
            "UserPromptSubmit" => "working --hook",
            "SessionEnd" => "idle --hook",
            "Notification" => "waiting --hook",
            _ => "turn-done --hook",
        };
        and_read(&a, write, &a.hook(args, event, &format!(r#","session_id":"{talk}"{more}"#)));
        field(&ctl, "context")
    };
    let prompt = r#","prompt":"go""#;
    let end = |reason: &str| format!(r#","reason":"{reason}""#);
    start("claude");
    assert_eq!(turn(TALK_1, 41, "UserPromptSubmit", prompt), "41");
    // `/clear`: the first ends; its file, still there, is not read.
    assert_eq!(turn(TALK_1, 41, "SessionEnd", &end("clear")), "null", "/clear");
    let reminder = r#","notification_type":"idle_prompt","message":"waiting""#;
    assert_eq!(turn(TALK_1, 41, "Notification", reminder), "null", "a hook of the one that ended, late");
    assert_eq!(turn(TALK_2, 2, "UserPromptSubmit", prompt), "2", "the next one");
    // `/clear`, then `/resume` of the one that ended.
    assert_eq!(turn(TALK_2, 2, "SessionEnd", &end("clear")), "null");
    assert_eq!(turn(TALK_2, 3, "UserPromptSubmit", prompt), "3", "/resume of the one that ended");
    // Ctrl+Z: the agent leaves the foreground, and what it told goes; `fg`: the same one goes on.
    type_in("\u{1a}");
    agent_is("null");
    assert_eq!(field(&ctl, "context"), "null", "Ctrl+Z");
    type_in("fg\n");
    agent_is("claude");
    assert_eq!(turn(TALK_2, 5, "UserPromptSubmit", prompt), "5", "fg");
    // `/exit`, then `claude --resume` of the same.
    assert_eq!(turn(TALK_2, 5, "SessionEnd", &end("prompt_input_exit")), "null", "/exit");
    type_in("\u{3}");
    agent_is("null");
    start("claude");
    assert_eq!(turn(TALK_2, 6, "UserPromptSubmit", prompt), "6", "claude --resume");
    assert_eq!(turn(TALK_2, 7, "Stop", ""), "7");
    // Codex after Claude: what Claude told goes when it leaves (no file is read for a tab of
    // another agent at all: `ask_agent`).
    type_in("\u{3}");
    agent_is("null");
    start("codex");
    assert_eq!((field(&ctl, "model"), field(&ctl, "context")), ("null".into(), "null".into()), "Codex");
}

#[test]
fn a_conversation_that_ended_leaves_nothing_behind() {
    // FR-AG-13, review: `/clear` ends a conversation (SessionEnd) and starts another; the tab showed
    // what the first one told until the next prompt.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let line = status_line_of(&ctl.dir.join("installed.json")).expect("a status line");
    let a = claude_tab(&ctl);
    let env =
        [("FERMA_SOCKET", ctl.socket.as_os_str()), ("FERMA_SESSION", a.id.as_ref()), ("FERMA_RUN", a.run.as_ref())];
    let context = |ctl: &Ctl| {
        let list = ctl.ok(&["list", "--json"]);
        list.split("\"context\":").nth(1).map(|m| m.split([',', '}']).next().unwrap().to_string()).unwrap_or_default()
    };
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "UserPromptSubmit"), "UserPromptSubmit", r#","prompt":"go""#)));
    run_status_line(&line, &env, &status_json(TALK_1, 93, 20));
    a.run(&a.by(&a.hook_of(&command_of(&hooks, "Stop"), "Stop", "")));
    ctl.until(&["list", "--json"], "93% of the first", |l| l.contains("\"context\":93"));
    // `/clear`: the first one ends.
    and_read(&a, || {}, &a.hook_of(&command_of(&hooks, "SessionEnd"), "SessionEnd", r#","reason":"clear""#));
    assert_eq!(context(&ctl), "null", "its share gone, and its file, still there, is not read again");
    // The next one writes before its first prompt.
    run_status_line(&line, &env, &status_json(TALK_2, 2, 20));
    // Its hooks name it.
    let next = format!(r#","session_id":"{TALK_2}","notification_type":"idle_prompt","message":"waiting""#);
    a.run(&a.by(&a.hook("waiting --hook", "Notification", &next)));
    ctl.until(&["list", "--json"], "2% of the next", |l| l.contains("\"context\":2"));
}

#[test]
fn an_agent_of_another_run_or_a_folder_of_another_writes_nothing() {
    // FR-AG-13, review: an agent of an earlier run of Ferma (in tmux) writes to its own file, not to
    // the tab that has its number now; a socket in a folder of another (/tmp) gets nothing beside it.
    let ctl = Ctl::new();
    let hooks = installed(&ctl);
    let line = status_line_of(&ctl.dir.join("installed.json")).expect("a status line");
    let a = claude_tab(&ctl);
    let env = [
        ("FERMA_SOCKET", ctl.socket.as_os_str()),
        ("FERMA_SESSION", a.id.as_ref()),
        ("FERMA_RUN", std::ffi::OsStr::new("0000-old")),
    ];
    let write = || drop(run_status_line(&line, &env, &status_json(TALK_1, 55, 20)));
    and_read(&a, write, &a.hook_of(&command_of(&hooks, "Stop"), "Stop", ""));
    assert!(ctl.ok(&["list", "--json"]).contains("\"context\":null"), "another run's");
    let run = format!("test-{}-{}", std::process::id(), rand());
    let tmp = Path::new("/private/tmp");
    let env = [
        ("FERMA_SOCKET", tmp.join("f.sock").into_os_string()),
        ("FERMA_SESSION", "7".into()),
        ("FERMA_RUN", run.clone().into()),
    ];
    let env: Vec<(&str, &std::ffi::OsStr)> = env.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
    assert!(run_status_line(&line, &env, &status_json(TALK_1, 55, 20)).status.success());
    assert!(!tmp.join(format!("agent-{run}-7.json")).exists(), "a folder of root's: nothing written");
}

// ---- review of the whole project, 2026-12-22 ----

#[test]
fn fermad_keeps_nothing_of_the_script_that_started_it() {
    // A script's pipe never ended, its lock stayed taken and its disk could not be ejected while
    // the fermad it had started lived: it held the script's descriptors and folder.
    let ctl = Ctl::new();
    let script = "( exec 3>&1; \"$0\" new -- /bin/sleep 30 >/dev/null ) | cat";
    let like = ctl.command(&[]);
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", script, env!("CARGO_BIN_EXE_fermactl")]).env_clear().current_dir(&ctl.dir);
    let mut sh = sh.envs(like.get_envs().filter_map(|(k, v)| Some((k, v?)))).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while sh.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            let _ = sh.kill();
            panic!("the script's pipe is open as long as fermad lives");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = String::from_utf8(
        Command::new("pgrep")
            .args(["-f", &format!("fermad --socket {}", ctl.socket.display())])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let out = Command::new("/usr/sbin/lsof").args(["-a", "-d", "cwd", "-Fn", "-p", pid.trim()]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).lines().any(|l| l == "n/"), "{out:?}");
}

#[test]
fn fermad_starts_without_a_place_for_its_log() {
    // NFR-REL-5: a disk with no room for the log, a folder that cannot be written: no session
    // could start at all.
    let ctl = Ctl::new();
    std::fs::create_dir_all(ctl.dir.join("Library/Logs")).unwrap();
    std::fs::write(ctl.dir.join("Library/Logs/Ferma"), "not a folder").unwrap();
    assert_eq!(ctl.ok(&["new", "--", "sleep", "30"]).trim(), "1");
}

/// `fermactl attach` in a terminal of 60 columns: what it wrote, and how it ended. `each` sees all
/// that is written so far.
fn attached(cmd: Command, mut each: impl FnMut(&ferma_pty::Pty, &str)) -> (String, std::process::ExitStatus) {
    let spec = ferma_pty::SpawnSpec {
        program: cmd.get_program().into(),
        args: cmd.get_args().map(Into::into).collect(),
        env: cmd.get_envs().filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned()))).collect(),
        cols: 60,
        rows: 12,
        ..Default::default()
    };
    let mut pty = ferma_pty::Pty::spawn(&spec).unwrap();
    let (mut seen, mut buf) = (Vec::new(), [0u8; 4096]);
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        match pty.read(&mut buf) {
            Ok(n) if n > 0 => seen.extend_from_slice(&buf[..n]),
            _ => {
                if let Some(s) = pty.try_wait().unwrap() {
                    return (String::from_utf8_lossy(&seen).into_owned(), s);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let text = String::from_utf8_lossy(&seen);
        assert!(Instant::now() < end, "attach goes on: {text:?}");
        each(&pty, &text);
    }
}

#[test]
fn attach_shows_the_last_column() {
    // FR-CLI-6, review: ESC[K after a row to the edge took its last character away.
    let c = Ctl::new();
    c.ok(&["new", "--", "sh", "-c", "sleep 1; printf '%059dZ' 7; sleep 30"]);
    let mut left = false;
    let (text, _) = attached(c.command(&["attach", "1"]), |pty, text| {
        if !left && text.contains("7Z") {
            left = true;
            ferma_pty::signal_group(pty.pid(), ferma_pty::Signal::Terminate);
        }
    });
    let shown = text.split("\x1b[?1049l").next().unwrap();
    let mut t = ferma_core::Terminal::new(60, 12, ferma_core::Config::default());
    t.advance(shown.as_bytes(), &mut ferma_core::NoScrollback);
    assert!(t.visible_text().lines().next().unwrap().ends_with("7Z"), "{:?}", t.visible_text());
}

#[test]
fn attach_gives_the_terminal_back_when_it_is_stopped() {
    // FR-CLI-6, review: `kill` left the shell in the other screen, without echo.
    let c = Ctl::new();
    c.ok(&["new", "--", "sh", "-c", "echo seen; sleep 30"]);
    let mut stopped = false;
    let (text, _) = attached(c.command(&["attach", "1"]), |pty, text| {
        if !stopped && text.contains("seen") {
            stopped = true;
            ferma_pty::signal_group(pty.pid(), ferma_pty::Signal::Terminate);
        }
    });
    assert!(text.ends_with("\x1b[?1049l"), "{text:?}");
}

#[test]
fn attach_says_when_there_is_nothing_to_show() {
    // FR-CLI-6, review: a session that is not there ended with 0; its own tab showed itself in
    // itself without end.
    let c = Ctl::new();
    c.ok(&["new", "--", "sleep", "30"]);
    let (text, status) = attached(c.command(&["attach", "77"]), |_, _| {});
    assert!(!status.success() && text.contains("fermactl: "), "{text:?}");
    let mut conn = ferma_client::Conn::connect(&c.socket).unwrap();
    conn.hello(ferma_proto::ClientKind::Ctl).unwrap();
    let mut own = c.command(&["attach", "1"]);
    own.env("FERMA_SESSION", "1").env("FERMA_RUN", conn.run());
    let (text, status) = attached(own, |_, _| {});
    assert!(!status.success() && text.contains("is the tab this runs in"), "{text:?}");
}

#[test]
fn hooks_install_keeps_what_the_agent_saves_meanwhile() {
    // FR-AG-3, review: the settings were read, the agent was asked for its version (up to 5 s),
    // and the old text went over what it had saved.
    use std::os::unix::fs::PermissionsExt;
    let ctl = Ctl::new();
    let file = ctl.dir.join("settings.json");
    std::fs::write(&file, "{\"model\": \"old\"}\n").unwrap();
    let agent = ctl.dir.join("saving-claude");
    std::fs::write(
        &agent,
        format!("#!/bin/sh\necho '{{\"model\": \"new\"}}' > '{}'\necho '2.1.353 (Claude Code)'\n", file.display()),
    )
    .unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = ctl
        .command(&["hooks", "install", "--yes", "--file", file.to_str().unwrap()])
        .env("FERMA_CLAUDE", &agent)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"new\"") && text.contains("fermactl status"), "{text}");
}

#[test]
fn a_socket_with_nobody_behind_it_does_not_hold_fermactl() {
    // Review: a connection taken in the moment fermad left was waited on without end.
    let ctl = Ctl::new();
    let _silent = std::os::unix::net::UnixListener::bind(&ctl.socket).unwrap();
    let mut list =
        ctl.command(&["list"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(s) = list.try_wait().unwrap() {
            break s;
        }
        if Instant::now() > end {
            let _ = list.kill();
            let _ = list.wait();
            panic!("fermactl list waits on");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(!status.success());
}
