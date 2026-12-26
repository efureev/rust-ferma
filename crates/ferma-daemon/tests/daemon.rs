//! fermad end to end: a real daemon on a temporary socket, real shells in PTYs.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use ferma_client::Conn;
use ferma_proto::{
    A_FORM, ALLOW, ASIDE, Agent, ClientKind, DoingStep, EndHow, Event, FORM, ListBuf, Mirror, Msg, Progress, Refused,
    Status, VERSION,
};

mod branch;

struct Daemon {
    child: Child,
    socket: PathBuf,
    dir: PathBuf,
}

impl Daemon {
    fn start(extra: &[&str]) -> Daemon {
        Daemon::start_with(extra, "")
    }

    /// With a settings file (FR-CFG-1) written into the test's home.
    fn start_with(extra: &[&str], config: &str) -> Daemon {
        Daemon::start_env(extra, config, &[])
    }

    /// With a settings file and environment variables for fermad.
    fn start_env(extra: &[&str], config: &str, env: &[(&str, &str)]) -> Daemon {
        let dir = std::env::temp_dir().join(format!("fermad-test-{}-{}", std::process::id(), rand()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), config).unwrap();
        let socket = dir.join("fermad.sock");
        let child = Command::new(env!("CARGO_BIN_EXE_fermad"))
            .args(["--foreground", "--stay", "--socket"])
            .arg(&socket)
            .args(extra)
            .env("SHELL", "/bin/sh")
            .env("HOME", &dir)
            .env("FERMA_CONFIG", dir.join("config.toml"))
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            // FERMA_TEST_LOG=1 shows the daemon log.
            .stderr(if std::env::var_os("FERMA_TEST_LOG").is_some() { Stdio::inherit() } else { Stdio::null() })
            .spawn()
            .unwrap();
        let d = Daemon { child, socket, dir };
        let end = Instant::now() + Duration::from_secs(5);
        while Conn::connect(&d.socket).is_err() {
            assert!(Instant::now() < end, "fermad did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        d
    }

    fn conn(&self, kind: ClientKind) -> Conn {
        let mut c = Conn::connect(&self.socket).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.hello(kind).unwrap();
        c
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Ok(mut c) = Conn::connect(&self.socket) {
            // One that answers nobody fails its test and does not hold it.
            let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = c.hello(ClientKind::Ctl);
            let _ = c.send(&Msg::Shutdown);
        }
        // Shutdown takes a program that ignores SIGHUP and SIGTERM through the whole
        // escalation (FR-SES-4); a fermad killed before its end leaves the program running
        // after the test, as an orphan.
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while self.child.try_wait().is_ok_and(|s| s.is_none()) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Unique per test in this process: tests run in parallel and the clock is too coarse
/// to tell them apart (two daemons on one socket shut each other down).
fn rand() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn new_session(c: &mut Conn, argv: &[&str]) -> u32 {
    let mut l = ListBuf::default();
    for a in argv {
        l.push_str(a);
    }
    c.send(&Msg::New { cwd: "/tmp", name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Created { session } => return session,
            Msg::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
}

#[derive(Debug)]
struct Row {
    id: u32,
    status: Status,
    exit_code: i32,
    pid: i32,
    title: String,
    message: String,
}

fn list(c: &mut Conn) -> Vec<Row> {
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            return l
                .sessions()
                .map(|s| {
                    let s = s.unwrap();
                    Row {
                        id: s.id,
                        status: s.status,
                        exit_code: s.exit_code,
                        pid: s.pid,
                        title: s.title.to_string(),
                        message: s.status_message.to_string(),
                    }
                })
                .collect();
        }
    }
}

fn wait_for(what: &str, timeout: Duration, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + timeout;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: i32) -> bool {
    Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().unwrap().success()
}

/// Reads updates until the mirror shows `needle`, giving credit after each frame.
fn screen_until(c: &mut Conn, m: &mut Mirror, needle: &str) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < end, "screen never showed {needle:?}");
        let mut got = false;
        // A read that times out says what the screen showed.
        let msg = c.recv().unwrap_or_else(|e| {
            let text: Vec<String> = (0..m.rows).map(|y| m.row_text(y)).collect();
            panic!("screen never showed {needle:?} ({e}):\n{}", text.join("\n"))
        });
        if let Msg::Screen(u) = msg {
            m.apply(&u).unwrap();
            got = true;
        }
        if got {
            c.send(&Msg::FrameReady).unwrap();
            let text: Vec<String> = (0..m.rows).map(|y| m.row_text(y)).collect();
            let text = text.join("\n");
            if text.contains(needle) {
                return text;
            }
        }
    }
}

/// Waits until the screen shows `n` rows that start with a prompt (`$`, or `S$` of a prompt
/// set by a stand-in of starship): an empty line or Ctrl+C prints nothing else to wait for.
fn prompts_until(c: &mut Conn, m: &mut Mirror, n: usize) {
    let end = Instant::now() + Duration::from_secs(10);
    let count =
        |m: &Mirror| (0..m.rows).filter(|&y| m.row_text(y).starts_with('$') || m.row_text(y).starts_with("S$")).count();
    while count(m) < n {
        assert!(Instant::now() < end, "the screen never showed {n} prompts");
        let msg = c.recv().unwrap_or_else(|e| {
            let text: Vec<String> = (0..m.rows).map(|y| m.row_text(y)).collect();
            panic!("the screen never showed {n} prompts ({e}):\n{}", text.join("\n"))
        });
        if let Msg::Screen(u) = msg {
            m.apply(&u).unwrap();
            c.send(&Msg::FrameReady).unwrap();
        }
    }
}

#[test]
fn a_tab_whose_program_was_stopped_goes_on_with_it() {
    // FR-SES-1: `kill -STOP`, or `suspend` in the shell. fermad took the stop for an end, closed
    // the terminal, and the program was lost with its work.
    let d = Daemon::start(&["--kill-grace", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "echo ready; read x; echo \"got $x\"; sleep 30"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "ready");
    let pid = list(&mut c)[0].pid.to_string();
    let tell = |signal: &str| assert!(Command::new("kill").args([signal, &pid]).status().unwrap().success());
    let stat = || {
        let ps = Command::new("ps").args(["-o", "stat=", "-p", &pid]).output().unwrap();
        String::from_utf8(ps.stdout).unwrap()
    };
    tell("-STOP");
    wait_for("it to stop", Duration::from_secs(5), || stat().starts_with('T'));
    // Typed meanwhile: it reads that when it goes on.
    v.send(&Msg::Input { session: id, bytes: b"more\r" }).unwrap();
    // fermad has heard of the stop by then (SIGCHLD).
    std::thread::sleep(Duration::from_millis(300));
    assert_ne!(list(&mut c)[0].status, Status::Exited, "{}", stat());
    tell("-CONT");
    screen_until(&mut v, &mut m, "got more");
    // One stopped for good is closed as any other.
    tell("-STOP");
    c.send(&Msg::Kill { session: id }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    assert!(list(&mut c).is_empty(), "the tab leaves the list at once");
    wait_for("the stopped program to die", Duration::from_secs(10), || !alive(pid.parse().unwrap()));
}

#[test]
fn session_runs_shows_screen_and_takes_input() {
    // FR-SES-1, FR-SES-3, FR-CLI-6.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &["sh", "-c", "echo \"term=$TERM session=$FERMA_SESSION\"; read x; echo \"got $x\"; sleep 30"],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, &format!("term=xterm-256color session={id}"));
    v.send(&Msg::Input { session: id, bytes: "привет\r".as_bytes() }).unwrap();
    screen_until(&mut v, &mut m, "got привет");
    let rows = list(&mut c);
    assert_eq!(rows.len(), 1);
    assert!(alive(rows[0].pid));
}

#[test]
fn kill_escalates_to_sigkill_for_programs_that_ignore_hangup() {
    // FR-SES-4: SIGHUP, then SIGTERM, then SIGKILL; the session disappears.
    let d = Daemon::start(&["--kill-grace", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "trap '' HUP TERM; echo ready; while :; do sleep 0.05; done"]);
    std::thread::sleep(Duration::from_millis(300));
    let pid = list(&mut c)[0].pid;
    c.send(&Msg::Kill { session: id }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    assert!(list(&mut c).is_empty(), "the session leaves the list at once");
    wait_for("the stubborn process to die", Duration::from_secs(5), || !alive(pid));
}

#[test]
fn exit_codes_and_default_shell_exit() {
    // FR-SES-5: a custom command stays with its code; the default shell's exit 0 closes the tab.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "exit 3"]);
    wait_for("exit status", Duration::from_secs(5), || {
        list(&mut c).iter().any(|r| r.id == id && r.status == Status::Exited && r.exit_code == 3)
    });
    let shell = new_session(&mut c, &[]);
    c.send(&Msg::Input { session: shell, bytes: b"exit 0\r" }).unwrap();
    wait_for("the shell tab to close", Duration::from_secs(5), || list(&mut c).iter().all(|r| r.id != shell));
    assert!(list(&mut c).iter().any(|r| r.id == id), "the finished command stays");
}

#[test]
fn statuses_follow_hooks_terminal_signals_and_silence() {
    // FR-AG-2: explicit beats terminal signals, terminal signals beat heuristics.
    let d = Daemon::start(&["--idle-after", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "echo hi; read x; printf '\\a'; read y; echo more; sleep 30"]);
    let status = |c: &mut Conn| list(c).into_iter().find(|r| r.id == id).unwrap().status;
    wait_for("idle after silence", Duration::from_secs(5), || status(&mut c) == Status::Idle);
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    wait_for("BEL means waiting", Duration::from_secs(5), || status(&mut c) == Status::Waiting);
    c.send(&Msg::SetStatus { session: id, status: Status::Working, message: "", parts: 1, who: "", agents: "?" })
        .unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(status(&mut c), Status::Working, "silence does not override an explicit status");
}

#[test]
fn frames_need_credit() {
    // Section 5.3: without FrameReady there is at most one update in flight.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id =
        new_session(&mut c, &["sh", "-c", "i=0; while [ $i -lt 3000 ]; do echo line $i; i=$((i+1)); done; sleep 30"]);
    let mut v = d.conn(ClientKind::Attach);
    v.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut frames = 0;
    while let Ok(m) = v.recv() {
        if matches!(m, Msg::Screen(_)) {
            frames += 1;
        }
    }
    assert_eq!(frames, 1);
    v.send(&Msg::FrameReady).unwrap();
    v.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert!(matches!(v.recv().unwrap(), Msg::Screen(_)));
}

#[test]
fn old_protocol_gets_a_clear_message() {
    // NFR-REL-7.
    let d = Daemon::start(&[]);
    let mut c = Conn::connect(&d.socket).unwrap();
    c.send(&Msg::Hello { version: VERSION + 1, kind: ClientKind::Window }).unwrap();
    match c.recv().unwrap() {
        Msg::Error { text } => assert!(text.contains("protocol version"), "{text}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn window_tabs_are_kept_by_the_daemon() {
    // FR-TAB-9, NFR-REL-1: tabs, order and the active tab survive the window.
    let d = Daemon::start(&[]);
    let tabs = |c: &mut Conn| -> (u32, Vec<u32>) {
        loop {
            if let Msg::WindowState { active, tabs, .. } = c.recv().unwrap() {
                return (active, tabs.sessions().map(|s| s.unwrap().id).collect());
            }
        }
    };
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (active, first) = tabs(&mut w);
    assert_eq!(first.len(), 1, "an empty window gets a shell");
    assert_eq!(active, first[0]);
    w.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    let (active, two) = tabs(&mut w);
    assert_eq!(two.len(), 2);
    assert_eq!(active, two[1]);
    w.send(&Msg::TabMove { session: two[1], index: 0 }).unwrap();
    let (_, moved) = tabs(&mut w);
    assert_eq!(moved, vec![two[1], two[0]]);
    drop(w);
    // The window comes back once fermad has seen the old one go.
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the window to go", Duration::from_secs(5), || counter(&mut ctl, "daemon.clients") == 1);
    let mut again = d.conn(ClientKind::Window);
    again.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (active2, restored) = tabs(&mut again);
    assert_eq!(restored, moved);
    assert_eq!(active2, two[1]);
    again.send(&Msg::TabClose { session: two[1], force: true }).unwrap();
    let (active3, left) = loop {
        let (a, t) = tabs(&mut again);
        if t.len() == 1 {
            break (a, t);
        }
    };
    assert_eq!(left, vec![two[0]]);
    assert_eq!(active3, two[0]);
}

/// The window id and tabs of the next window state on `c`.
fn window_state(c: &mut Conn) -> (u32, Vec<u32>) {
    loop {
        if let Msg::WindowState { window, tabs, .. } = c.recv().unwrap() {
            return (window, tabs.sessions().map(|s| s.unwrap().id).collect());
        }
    }
}

#[test]
fn a_hidden_window_is_no_place_for_new_sessions() {
    // FR-TAB-13: the window used last hides (Keep in Background): a session from fermactl
    // goes to the window that shows something.
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, _) = window_state(&mut a);
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wb, _) = window_state(&mut b);
    assert_ne!(wa, wb);
    b.send(&Msg::Detach).unwrap();
    let mut ctl = d.conn(ClientKind::Ctl);
    let s = new_session(&mut ctl, &["/bin/sh"]);
    wait_for("the session in the shown window", Duration::from_secs(5), || window_state(&mut a).1.contains(&s));
}

#[test]
fn a_tab_sent_to_a_hidden_window_leaves_new_sessions_with_the_shown_one() {
    // FR-TAB-13, ADR-0020, review: Keep in Background of a tab sends it to a hidden window;
    // fermad took that window as the one used last, and `fermactl new` went there, unseen.
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, _) = window_state(&mut a);
    a.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    let tabs = loop {
        let (_, t) = window_state(&mut a);
        if t.len() == 2 {
            break t;
        }
    };
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wb, _) = window_state(&mut b);
    b.send(&Msg::Detach).unwrap();
    a.send(&Msg::TabToWindow { session: tabs[1], window: wb, index: 1 }).unwrap();
    wait_for("the tab in the hidden window", Duration::from_secs(5), || window_state(&mut b).1.contains(&tabs[1]));
    let mut ctl = d.conn(ClientKind::Ctl);
    let s = new_session(&mut ctl, &["/bin/sh"]);
    wait_for("the new session in the shown window", Duration::from_secs(5), || window_state(&mut a).1.contains(&s));
    let _ = wa;
}

#[test]
fn a_window_made_for_a_tab_that_ended_takes_nothing_and_starts_nothing() {
    // ADR-0020, review: Keep in Background of a tab that ended while asked made a hidden window
    // with a new shell no one started (or took a window no client showed).
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let _ = window_state(&mut a);
    let mut ctl = d.conn(ClientKind::Ctl);
    let before = counter(&mut ctl, "daemon.sessions");
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 4242, cols: 40, rows: 10 }).unwrap();
    let (_, tabs) = window_state(&mut b);
    assert!(tabs.is_empty(), "no tab for it: {tabs:?}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(counter(&mut ctl, "daemon.sessions"), before, "no shell started");
}

#[test]
fn a_window_bound_again_hears_its_tabs_and_shows_nothing() {
    // FR-TAB-13: after a reconnect a hidden window binds its group without a screen: it
    // is told its tabs, gets no screen, and new sessions still go to the shown window.
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, _) = window_state(&mut a);
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wb, tabs_b) = window_state(&mut b);
    b.send(&Msg::Detach).unwrap();
    drop(b);
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the hidden window's connection to go", Duration::from_secs(5), || {
        counter(&mut ctl, "daemon.clients") == 2
    });
    let mut b2 = d.conn(ClientKind::Window);
    b2.send(&Msg::WindowBind { window: wb }).unwrap();
    assert_eq!(window_state(&mut b2), (wb, tabs_b.clone()), "its own group, its own tabs");
    let s = new_session(&mut ctl, &["/bin/sh"]);
    wait_for("the new session in the shown window", Duration::from_secs(5), || window_state(&mut a).1.contains(&s));
    // Its tab at work: the hidden window hears it, and no screen comes.
    ctl.send(&Msg::Input { session: tabs_b[0], bytes: b"echo hi\n" }).unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(2);
    b2.set_read_timeout(Some(Duration::from_millis(200))).ok();
    while std::time::Instant::now() < end {
        if let Ok(Msg::Screen(_)) = b2.recv() {
            panic!("a bound window gets no screen");
        }
    }
    let _ = wa;
}

#[test]
fn a_hidden_window_that_lost_its_connection_is_no_place_for_new_sessions() {
    // FR-TAB-13: fermad may find a connection broken before it has read the Detach in it; the window
    // binds its group again as a hidden one, and was the last used.
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, _) = window_state(&mut a);
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wb, _) = window_state(&mut b);
    drop(b);
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the connection to go", Duration::from_secs(5), || counter(&mut ctl, "daemon.clients") == 2);
    let mut b2 = d.conn(ClientKind::Window);
    b2.send(&Msg::WindowBind { window: wb }).unwrap();
    window_state(&mut b2);
    let s = new_session(&mut ctl, &["/bin/sh"]);
    a.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut had = false;
    while let Ok(m) = a.recv() {
        if let Msg::WindowState { tabs, .. } = m {
            had |= tabs.sessions().any(|t| t.unwrap().id == s);
        }
        if had {
            break;
        }
    }
    assert!(had, "window {wa} shows something: the new session is there");
}

#[test]
fn a_window_bound_to_a_group_that_is_gone_gets_an_empty_one_of_its_own() {
    // FR-TAB-13, FR-TAB-19: after fermad started afresh a hidden window binds a group it no
    // longer has, or one whose number another window took: a new group with no tabs. A session
    // that comes to it (`fermactl new`) has a window that tells of it.
    let d = Daemon::start(&[]);
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowBind { window: 42 }).unwrap();
    let (wb, tabs_b) = window_state(&mut b);
    assert!(wb != 0 && wb != 42 && tabs_b.is_empty(), "a group fermad does not have: {wb} {tabs_b:?}");
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, tabs_a) = window_state(&mut a);
    let mut c = d.conn(ClientKind::Window);
    c.send(&Msg::WindowBind { window: wa }).unwrap();
    let (wc, tabs_c) = window_state(&mut c);
    assert!(![0, wa, wb].contains(&wc) && tabs_c.is_empty(), "a group another window shows: {wc} {tabs_c:?}");
    assert_eq!(window_state(&mut a).1, tabs_a, "that window keeps its tabs");
}

#[test]
fn a_hidden_window_is_shown_nothing_when_its_active_tab_leaves() {
    // FR-TAB-13, NFR-IDLE-3: Open Here takes the active tab of a hidden window; the tab in
    // front there is not shown to it, and what it does is still marked for later.
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, _) = window_state(&mut a);
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (_, first) = window_state(&mut b);
    b.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    let tabs = loop {
        let (_, t) = window_state(&mut b);
        if t.len() == 2 {
            break t;
        }
    };
    let (stays, leaves) = (first[0], tabs[1]);
    b.send(&Msg::Detach).unwrap();
    b.send(&Msg::TabToWindow { session: leaves, window: wa, index: 1 }).unwrap();
    let mut ctl = d.conn(ClientKind::Ctl);
    // Output a second later: not the echo of what was typed, so it counts as activity.
    ctl.send(&Msg::Input { session: stays, bytes: b"sleep 1; echo out; printf '\\a'\n" }).unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(4);
    let mut marked = false;
    b.set_read_timeout(Some(Duration::from_millis(200))).ok();
    while std::time::Instant::now() < end && !marked {
        match b.recv() {
            // A screen of the tab it showed before hiding may still be on its way; the tab
            // left in front must never come.
            Ok(Msg::Screen(u)) if u.session == stays => panic!("a hidden window gets no screen"),
            Ok(Msg::WindowState { tabs, .. }) => {
                marked = tabs.sessions().flatten().any(|s| s.id == stays && s.activity && s.attention);
            }
            _ => {}
        }
    }
    assert!(marked, "the tab left in front of the hidden window keeps its marks");
}

#[test]
fn a_hidden_window_bound_again_is_shown_nothing_when_its_active_tab_leaves() {
    // FR-TAB-13: the same after a reconnect: a window bound again with WindowBind is hidden
    // too, and the tab left in front of it is neither shown to it nor marked seen.
    let d = Daemon::start(&[]);
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wa, _) = window_state(&mut a);
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let (wb, first) = window_state(&mut b);
    b.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    let tabs = loop {
        let (_, t) = window_state(&mut b);
        if t.len() == 2 {
            break t;
        }
    };
    let (stays, leaves) = (first[0], tabs[1]);
    b.send(&Msg::Detach).unwrap();
    drop(b);
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the hidden window's connection to go", Duration::from_secs(5), || {
        counter(&mut ctl, "daemon.clients") == 2
    });
    let mut b2 = d.conn(ClientKind::Window);
    b2.send(&Msg::WindowBind { window: wb }).unwrap();
    let _ = window_state(&mut b2);
    b2.send(&Msg::TabToWindow { session: leaves, window: wa, index: 1 }).unwrap();
    ctl.send(&Msg::Input { session: stays, bytes: b"sleep 1; echo out; printf '\\a'\n" }).unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(4);
    let mut marked = false;
    b2.set_read_timeout(Some(Duration::from_millis(200))).ok();
    while std::time::Instant::now() < end && !marked {
        match b2.recv() {
            Ok(Msg::Screen(u)) if u.session == stays => panic!("a window bound again, hidden, gets no screen"),
            Ok(Msg::WindowState { tabs, .. }) => {
                marked = tabs.sessions().flatten().any(|s| s.id == stays && s.activity && s.attention);
            }
            _ => {}
        }
    }
    assert!(marked, "the tab left in front keeps its marks");
}

/// The top row of the view once it is `want` (screens keep coming while it moves).
fn top_until(c: &mut Conn, m: &mut Mirror, want: &str) {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < end, "the top row never became {want:?}: {:?}", m.row_text(0));
        if let Msg::Screen(u) = c.recv().unwrap() {
            m.apply(&u).unwrap();
            c.send(&Msg::FrameReady).unwrap();
            if m.row_text(0).trim_end() == want {
                return;
            }
        }
    }
}

#[test]
fn cmd_up_and_down_walk_the_prompts_in_every_tier() {
    // FR-HIS-8: a prompt mark every 250 rows of 3000; hot history is 100 rows, so most
    // prompts are in the warm tier. Cmd+↑ goes up one prompt at a time, Cmd+↓ back, past the
    // last to live.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let script = "i=0; while [ $i -lt 3000 ]; do [ $((i % 250)) -eq 0 ] && printf '\\033]133;A\\007'; \
                  echo row$i; i=$((i+1)); done; echo done; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    for want in ["row2750", "row2500", "row2250", "row2000"] {
        v.send(&Msg::PromptJump { session: id, up: true }).unwrap();
        top_until(&mut v, &mut m, want);
        assert!(m.row_flags(0).contains(ferma_core::RowFlags::PROMPT), "the mark comes with the row ({want})");
    }
    assert!(m.offset > 900, "row2000 is in the warm tier: {}", m.offset);
    for want in ["row2250", "row2500"] {
        v.send(&Msg::PromptJump { session: id, up: false }).unwrap();
        top_until(&mut v, &mut m, want);
    }
    for _ in 0..2 {
        v.send(&Msg::PromptJump { session: id, up: false }).unwrap();
    }
    let end = Instant::now() + Duration::from_secs(10);
    while m.offset != 0 {
        assert!(Instant::now() < end, "back to live after the last prompt");
        if let Msg::Screen(u) = v.recv().unwrap() {
            m.apply(&u).unwrap();
            v.send(&Msg::FrameReady).unwrap();
        }
    }
}

#[test]
fn cmd_f_finds_matches_in_every_tier_and_steps_to_them() {
    // FR-HIS-6: 30,000 rows and 100 of hot history, most of them in the warm tier. The window
    // searches, hears the count, and steps from the newest match up and back down; the view
    // shows each.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let script = "awk 'BEGIN { for (i = 0; i < 30000; i++) { if (i % 5000 == 7) print \"Needle at \" i; print \"row\" i } \
                  print \"done\" }'; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    v.send(&Msg::Search { session: id, id: 1, query: "needle" }).unwrap();
    // The count: all six, the search over.
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < end, "the search ends");
        match v.recv().unwrap() {
            Msg::SearchFound { session, total, done, .. } => {
                assert_eq!(session, id);
                if done {
                    assert_eq!(total, 6);
                    break;
                }
            }
            Msg::Screen(u) => {
                m.apply(&u).unwrap();
                v.send(&Msg::FrameReady).unwrap();
            }
            _ => {}
        }
    }
    let step = |v: &mut Conn, m: &mut Mirror, q: u32, up: bool| -> (u64, u64, u16, u16) {
        v.send(&Msg::SearchStep { session: id, id: q, up }).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < end, "an answer to the step");
            match v.recv().unwrap() {
                Msg::SearchHit { index, total, col, len, .. } => return (index, total, col, len),
                Msg::Screen(u) => {
                    m.apply(&u).unwrap();
                    v.send(&Msg::FrameReady).unwrap();
                }
                _ => {}
            }
        }
    };
    for (up, want, index) in [
        (true, "Needle at 25007", 1),
        (true, "Needle at 20007", 2),
        (true, "Needle at 15007", 3),
        (false, "Needle at 20007", 2),
    ] {
        assert_eq!(step(&mut v, &mut m, 1, up), (index, 6, 0, 6), "{want}");
        screen_until(&mut v, &mut m, want);
    }
    assert!(m.offset > 9000, "Needle at 20007 is in the warm tier: {}", m.offset);
    // An empty query ends the search: a step finds nothing. A step of an older query is
    // answered as none (the window drops it by its number).
    v.send(&Msg::Search { session: id, id: 2, query: "" }).unwrap();
    assert_eq!(step(&mut v, &mut m, 2, true).0, 0, "no search: index 0");
    v.send(&Msg::Search { session: id, id: 3, query: "zzz-none" }).unwrap();
    assert_eq!(step(&mut v, &mut m, 3, true).0, 0, "no match: index 0");
    assert_eq!(step(&mut v, &mut m, 1, true).0, 0, "an older query: index 0");
}

#[test]
fn cmd_up_lands_on_the_prompt_while_frames_are_held_back() {
    // Review: rows that came after the last frame sent (the window had no credit) were added
    // to the jump's offset a second time, so Cmd+Up showed rows far above the prompt.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = "seq -f pre%g 1 1000; printf '\\033]133;A\\007P1\\n'; seq -f row%g 1 30; echo mid; \
                  sleep 1; seq -f post%g 1 400; echo end; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "mid");
    // No more credit: the 400 rows come while the window shows an older frame.
    std::thread::sleep(Duration::from_millis(2500));
    v.send(&Msg::PromptJump { session: id, up: true }).unwrap();
    top_until(&mut v, &mut m, "P1");
}

#[test]
fn a_command_tells_its_exit_code_and_how_long_it_ran() {
    // FR-HIS-8: what the tooltip of a mark shows.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = "printf '\\033]133;A\\007$ x\\n\\033]133;C\\007'; sleep 1; \
                  printf '\\033]133;D;3\\007\\033]133;A\\007$ y\\n'; echo done; sleep 1; \
                  printf '\\033]133;C\\007'; echo started; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    let failed = ferma_core::RowFlags::PROMPT.union(ferma_core::RowFlags::DONE).union(ferma_core::RowFlags::FAILED);
    let y = (0..m.rows).find(|&y| m.row_flags(y).contains(failed)).expect("the failed command's prompt row");
    let waiting = (0..m.rows).find(|&y| m.row_flags(y) == ferma_core::RowFlags::PROMPT);
    c.send(&Msg::CommandInfo { request: 9, session: id, row: m.abs_row(y) }).unwrap();
    let (exit, millis) = loop {
        if let Msg::CommandIs { request: 9, exit, millis } = c.recv().unwrap() {
            break (exit, millis);
        }
    };
    assert_eq!(exit, 3);
    assert!((900..3000).contains(&millis), "{millis} ms");
    let r = waiting.expect("the prompt after it, y not started yet");
    c.send(&Msg::CommandInfo { request: 10, session: id, row: m.abs_row(r) }).unwrap();
    let (exit, millis) = loop {
        if let Msg::CommandIs { request: 10, exit, millis } = c.recv().unwrap() {
            break (exit, millis);
        }
    };
    assert_eq!((exit, millis), (i32::MIN, u32::MAX), "the next command has not started");
    // Once y starts: running, with the time so far.
    screen_until(&mut v, &mut m, "started");
    let running = ferma_core::RowFlags::PROMPT.union(ferma_core::RowFlags::RUNNING);
    assert_eq!(m.row_flags(r), running);
    c.send(&Msg::CommandInfo { request: 11, session: id, row: m.abs_row(r) }).unwrap();
    let (exit, millis) = loop {
        if let Msg::CommandIs { request: 11, exit, millis } = c.recv().unwrap() {
            break (exit, millis);
        }
    };
    assert_eq!(exit, i32::MIN, "no exit code while it runs");
    assert!(millis < 2000, "how long it has run so far: {millis} ms");
}

#[test]
fn a_session_tells_its_branch_the_command_running_and_how_the_last_one_ended() {
    // FR-WIN-6: what the session line shows, from the shell's marks: the git branch of the
    // folder at a prompt, a command running and its time, then its exit code and how long it
    // took. Without job control (sh -c) the command's process has no group of its own: its
    // name stays unknown, the rest is told.
    let d = Daemon::start(&[]);
    let repo = std::env::temp_dir().join(format!("ferma-line-{}", rand()));
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/line\n").unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let script = format!(
        "cd '{}/sub'; printf '\\033]133;A\\007$ x\\n\\033]133;C\\007'; sleep 2; \
         printf '\\033]133;D;3\\007\\033]133;A\\007$ '; sleep 60",
        repo.display()
    );
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let info = |c: &mut Conn| -> (String, String, Option<u32>, i32, Option<u32>) {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                let s = l.sessions().map(Result::unwrap).find(|s| s.id == id).expect("the session");
                return (s.cwd.to_string(), s.branch.to_string(), s.running_ms, s.last_exit, s.last_ms);
            }
        }
    };
    let mut seen = info(&mut c);
    wait_for("the branch and a command running", Duration::from_secs(5), || {
        seen = info(&mut c);
        seen.1 == "feat/line" && seen.2.is_some()
    });
    assert!(seen.0.ends_with("/sub"), "{}", seen.0);
    assert_eq!(seen.4, None, "nothing has ended yet");
    wait_for("how it ended", Duration::from_secs(10), || {
        seen = info(&mut c);
        seen.4.is_some()
    });
    assert_eq!((seen.2, seen.3), (None, 3), "none runs; the last one failed with 3");
    assert!((1800..4000).contains(&seen.4.unwrap()), "{:?} ms", seen.4);
    let _ = std::fs::remove_dir_all(&repo);
}

#[test]
fn bash_marks_only_the_commands_that_ran() {
    // Review: bash printed D at every prompt, so an empty line and Ctrl+C after `false` came
    // out as failed commands of their own.
    let d = Daemon::start(&[]);
    let rc = d.dir.join("bashrc");
    std::fs::write(&rc, format!("PS1='$ '\neval \"$(cat {}/shell/ferma.bash)\"\n", env!("CARGO_MANIFEST_DIR")))
        .unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", rc.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for (keys, wait) in [(&b"false\r"[..], "$ false"), (b"\r", ""), (b"\x03", ""), (b"true\r", "$ true")] {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        if !wait.is_empty() {
            screen_until(&mut v, &mut m, wait);
        }
    }
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    let text = screen_until(&mut v, &mut m, "\nend");
    let marks = |y: usize| m.row_flags(y).intersection(ferma_core::RowFlags::MARKS);
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let rows: Vec<(String, ferma_core::RowFlags)> =
        (0..m.rows).map(|y| (m.row_text(y), marks(y))).filter(|(t, _)| t.starts_with('$')).collect();
    let of = |text: &str| rows.iter().filter(|(t, _)| t.trim_end() == text).map(|r| r.1).collect::<Vec<_>>();
    assert_eq!(of("$ false"), [p.union(done).union(failed)], "{text}\n{rows:?}");
    assert_eq!(of("$ true"), [p.union(done)], "{rows:?}");
    assert!(of("$").iter().all(|&f| f == p), "an empty line and Ctrl+C ran nothing: {rows:?}");
}

#[test]
fn bash_keeps_the_prompt_commands_of_others_working() {
    // Review: our hook made the code of the command 0 for the prompt commands after it, and
    // a command added to PROMPT_COMMAND after the eval made an empty line a command.
    let d = Daemon::start(&[]);
    let rc = d.dir.join("bashrc");
    let codes = d.dir.join("codes");
    std::fs::write(
        &rc,
        format!(
            "PS1='$ '\nst() {{ echo $? >> {codes}; }}\nPROMPT_COMMAND=st\neval \"$(cat {}/shell/ferma.bash)\"\n\
             PROMPT_COMMAND=\"$PROMPT_COMMAND; history -a 2>/dev/null\"\n",
            env!("CARGO_MANIFEST_DIR"),
            codes = codes.display()
        ),
    )
    .unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", rc.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 12 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    // The first prompt puts our hooks at the ends again; from the next one on it all counts.
    for (keys, wait) in
        [(&b":\r"[..], "$ :"), (b"false\r", "$ false"), (b"\r", ""), (b"\x03", ""), (b"true\r", "$ true")]
    {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        if !wait.is_empty() {
            screen_until(&mut v, &mut m, wait);
        }
    }
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    screen_until(&mut v, &mut m, "\nend");
    let marks = |y: usize| m.row_flags(y).intersection(ferma_core::RowFlags::MARKS);
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let rows: Vec<(String, ferma_core::RowFlags)> =
        (0..m.rows).map(|y| (m.row_text(y), marks(y))).filter(|(t, _)| t.starts_with('$')).collect();
    let of = |text: &str| rows.iter().filter(|(t, _)| t.trim_end() == text).map(|r| r.1).collect::<Vec<_>>();
    assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rows:?}");
    assert_eq!(of("$ true"), [p.union(done)], "{rows:?}");
    assert!(of("$").iter().all(|&f| f == p), "an empty line and Ctrl+C ran nothing: {rows:?}");
    let codes = std::fs::read_to_string(&codes).unwrap();
    assert!(codes.lines().any(|l| l == "1"), "the prompt command saw the code of false: {codes:?}");
}

#[test]
fn records_follow_their_prompts_when_the_screen_is_erased() {
    // Review: after Ctrl+L the prompts erased with the screen kept their records, and the
    // tooltips of older commands showed the codes of newer ones.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = "printf '\\033]133;A\\007$ false\\n\\033]133;C\\007\\033]133;D;1\\007'; seq 1 12; \
                  printf '\\033]133;A\\007$ \\n\\033]133;A\\007$ \\033[H\\033[2J$ true\\n'; \
                  printf '\\033]133;C\\007\\033]133;D;0\\007\\033]133;A\\007$ y\\n\\033]133;C\\007\\033]133;D;3\\007'; \
                  printf '\\033]133;A\\007$ '; echo; echo done; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    let y = (0..m.rows).find(|&y| m.row_text(y).trim_end() == "$ y").expect("the row of y");
    let ask = |c: &mut Conn, request: u32, row: u64| {
        c.send(&Msg::CommandInfo { request, session: id, row }).unwrap();
        loop {
            if let Msg::CommandIs { request: r, exit, .. } = c.recv().unwrap()
                && r == request
            {
                break exit;
            }
        }
    };
    assert_eq!(ask(&mut c, 1, m.abs_row(y)), 3, "y ended with 3");
    // false is in hot history now: its row is the first of the session.
    v.send(&Msg::Viewport { session: id, offset: 1000 }).unwrap();
    top_until(&mut v, &mut m, "$ false");
    assert_eq!(ask(&mut c, 2, m.abs_row(0)), 1, "false keeps its own code");
}

#[test]
fn records_stay_with_their_prompts_when_older_ones_are_erased_or_a_prompt_waits() {
    // Review: an ED 0 below a prompt drawn at the top took the newest record, the one of the
    // prompt that stays; and a prompt waiting for its row (output filled the last one) was
    // not counted, so the oldest record went.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let a = |s: &str| format!("\\033]133;A\\007{s}");
    let script = format!(
        "printf 'x\\n{}\\n\\033]133;C\\007\\033]133;D;5\\007{}\\n\\033]133;C\\007\\033]133;D;6\\007'; \
         printf '\\033[H{}\\033[J\\n\\033]133;C\\007\\033]133;D;7\\007{}\\n\\033]133;C\\0070123456789\\033]133;D;0\\007\\033]133;A\\007'; \
         sleep 0.5; printf '$ \\n'; echo done; sleep 60",
        a("$ a"),
        a("$ b"),
        a("$ c"),
        a("$ d"),
    );
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 10, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    let ask = |c: &mut Conn, request: u32, text: &str, m: &Mirror| {
        let y = (0..m.rows).find(|&y| m.row_text(y).trim_end() == text).unwrap_or_else(|| panic!("no row {text}"));
        c.send(&Msg::CommandInfo { request, session: id, row: m.abs_row(y) }).unwrap();
        loop {
            if let Msg::CommandIs { request: r, exit, .. } = c.recv().unwrap()
                && r == request
            {
                break exit;
            }
        }
    };
    assert_eq!(ask(&mut c, 1, "$ c", &m), 7, "c drawn at the top keeps its record");
    assert_eq!(ask(&mut c, 2, "$ d", &m), 0, "d, whose output filled its row");
}

#[test]
fn bash_keeps_prompt_commands_of_any_shape() {
    // Review: PROMPT_COMMAND was cut at semicolons and joined again: a trailing ; or &, or
    // if ... fi over lines, became a syntax error at every prompt.
    let d = Daemon::start(&[]);
    let rc = d.dir.join("bashrc");
    std::fs::write(
        &rc,
        format!(
            "PS1='$ '\nPROMPT_COMMAND='history -a; history -c; history -r; '\neval \"$(cat {}/shell/ferma.bash)\"\n\
             PROMPT_COMMAND+=$'\\nif true; then\\n :\\nfi'\nPROMPT_COMMAND=\"$PROMPT_COMMAND; true &\"\n",
            env!("CARGO_MANIFEST_DIR"),
        ),
    )
    .unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", rc.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 12 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for (keys, wait) in [(&b":\r"[..], "$ :"), (b"false\r", "$ false"), (b"\r", ""), (b"true\r", "$ true")] {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        if !wait.is_empty() {
            screen_until(&mut v, &mut m, wait);
        }
    }
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    let text = screen_until(&mut v, &mut m, "\nend");
    assert!(!text.contains("syntax error"), "{text}");
    let marks = |y: usize| m.row_flags(y).intersection(ferma_core::RowFlags::MARKS);
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let rows: Vec<(String, ferma_core::RowFlags)> =
        (0..m.rows).map(|y| (m.row_text(y), marks(y))).filter(|(t, _)| t.starts_with('$')).collect();
    let of = |text: &str| rows.iter().filter(|(t, _)| t.trim_end() == text).map(|r| r.1).collect::<Vec<_>>();
    assert_eq!(of("$ false"), [p.union(done).union(failed)], "{text}\n{rows:?}");
    assert_eq!(of("$ true"), [p.union(done)], "{rows:?}");
    assert!(of("$").iter().all(|&f| f == p), "{rows:?}");
}

/// Marks of the rows of a bash started with `rc` after `:` (it settles PROMPT_COMMAND),
/// `false`, an empty line and `true`: text and marks of every prompt row.
fn bash_rows(rc: &str) -> (String, Vec<(String, ferma_core::RowFlags)>) {
    bash_rows_in("/bin/bash", rc)
}

/// bash 5.1 or later of Homebrew, or None: the tests of bash 5 say so and stop where it is not
/// installed (5.1 is where bash runs every element of a PROMPT_COMMAND array).
fn bash5() -> Option<&'static str> {
    ["/opt/homebrew/bin/bash", "/usr/local/bin/bash"].into_iter().find(|p| {
        let v = Command::new(p).args(["-c", "echo ${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}"]).output();
        let v = v.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let mut n = v.split(' ').map(|x| x.parse::<u32>().unwrap_or(0));
        let (major, minor) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
        major > 5 || (major == 5 && minor >= 1)
    })
}

/// The real bash-preexec: $FERMA_TEST_BASH_PREEXEC, or the one of Homebrew
/// (`brew install bash-preexec`); None where there is none.
fn bash_preexec() -> Option<String> {
    std::env::var("FERMA_TEST_BASH_PREEXEC")
        .ok()
        .into_iter()
        .chain([
            "/opt/homebrew/etc/profile.d/bash-preexec.sh".to_string(),
            "/usr/local/etc/profile.d/bash-preexec.sh".to_string(),
        ])
        .find(|p| std::path::Path::new(p).exists())
}

/// As `bash_rows`, with this bash.
fn bash_rows_in(bash: &str, rc: &str) -> (String, Vec<(String, ferma_core::RowFlags)>) {
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    std::fs::write(&path, rc.replace("SCRIPT", &format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR")))).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    // Each line ends at a new prompt: wait for it, not for a time (an empty line and Ctrl+C
    // print nothing else).
    for (n, keys) in [&b":\r"[..], b"false\r", b"\r", b"\x03", b"true\r"].into_iter().enumerate() {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    let text = screen_until(&mut v, &mut m, "\nend");
    let rows = (0..m.rows)
        .map(|y| (m.row_text(y).trim_end().to_string(), m.row_flags(y).intersection(ferma_core::RowFlags::MARKS)))
        .filter(|(t, _)| t.starts_with('$') || t.starts_with("S$"))
        .collect();
    (text, rows)
}

/// fish of the machine, or None: the fish tests say so and stop where it is not installed.
fn fish() -> Option<String> {
    ["/opt/homebrew/bin/fish", "/usr/local/bin/fish", "/usr/bin/fish"]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .map(str::to_string)
}

/// The prompt rows of a fish session that ran `false`, an empty line and `true`, with
/// `fish_features` as given and `init` run after the start (SCRIPT: our script); the screen too.
fn fish_rows(fish: &str, features: &str, init: &str) -> (String, Vec<(String, ferma_core::RowFlags)>) {
    let d = Daemon::start(&[]);
    let path = d.dir.join("init.fish");
    let init = init.replace("SCRIPT", &format!("{}/shell/ferma.fish", env!("CARGO_MANIFEST_DIR")));
    std::fs::write(&path, format!("function fish_prompt; echo -n '$ '; end\n{init}\n")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let source = format!("source {}", path.display());
    // fermad passes only some variables of its own: the features go through env.
    let features = format!("fish_features={features}");
    let id = new_session(&mut c, &["/usr/bin/env", &features, fish, "-i", "--no-config", "-C", &source]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 14 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    // Each line ends at a new prompt: wait for it, not for a time.
    for (n, keys) in [&b"false\r"[..], b"\r"].into_iter().enumerate() {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    // No Ctrl+C here: under load (8 at once) fish read nothing more after a Ctrl+C at its
    // prompt in 3 runs of 48, even in 40 s; whether the cause is fish or the replies of the
    // terminal to the queries fish sends after it is open. Ctrl+C at a bash prompt is checked.
    c.send(&Msg::Input { session: id, bytes: b"true\r" }).unwrap();
    screen_until(&mut v, &mut m, "$ true");
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    let text = screen_until(&mut v, &mut m, "\nend");
    let rows = (0..m.rows)
        .map(|y| (m.row_text(y).trim_end().to_string(), m.row_flags(y).intersection(ferma_core::RowFlags::MARKS)))
        .filter(|(t, _)| t.starts_with('$'))
        .collect();
    (text, rows)
}

#[test]
fn fish_marks_commands_by_itself_or_with_our_script_never_twice() {
    // FR-HIS-8, ADR-0016: fish 4 marks prompts, commands and their ends itself (A with
    // click_events, C with cmdline_url, ST at the end); our script adds marks only where fish
    // does not (fish 3, or no-mark-prompt), and the user's file goes on after it.
    let Some(fish) = fish() else {
        eprintln!("fish is not installed: its marks are not checked");
        return;
    };
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let line = "cat SCRIPT | source\necho after-$(functions -q __ferma_prompt; and echo hooked; or echo quiet)";
    for (features, init, hooked) in
        [("", "", None), ("", line, Some("after-quiet")), ("no-mark-prompt", line, Some("after-hooked"))]
    {
        let (text, rows) = fish_rows(&fish, features, init);
        if let Some(h) = hooked {
            assert!(text.contains(h), "{features} {init}: {h}\n{text}");
        }
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{features} {init}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{features} {init}\n{rows:?}");
        assert!(of("$").iter().all(|&f| f == p), "an empty line ran nothing: {features}\n{rows:?}");
    }
    // The case above is ours only if no-mark-prompt really keeps fish quiet.
    let (text, rows) = fish_rows(&fish, "no-mark-prompt", "");
    assert!(
        rows.iter().all(|r| r.1 == ferma_core::RowFlags::default()),
        "fish marked by itself with no-mark-prompt\n{text}\n{rows:?}"
    );
}

#[test]
fn bash_5_marks_with_prompt_command_as_a_string_or_an_array() {
    // FR-HIS-8, ADR-0016: bash 5.1 and later run every element of a PROMPT_COMMAND array. One
    // set before the eval had prompts marked only; one appended after it (PROMPT_COMMAND+=(y))
    // ran y after our last prompt command, and the trap took it for a typed command: an empty
    // line and Ctrl+C came out as failed commands.
    let Some(bash) = bash5() else {
        eprintln!("bash 5 is not installed: its marks are not checked");
        return;
    };
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    for rc in [
        "PS1='$ '\neval \"$(cat SCRIPT)\"\n",
        "PS1='$ '\ny() { :; }\nPROMPT_COMMAND=(y)\neval \"$(cat SCRIPT)\"\n",
        "PS1='$ '\neval \"$(cat SCRIPT)\"\ny() { :; }\nPROMPT_COMMAND+=(y)\n",
        "PS1='$ '\ny() { :; }\nz() { :; }\nPROMPT_COMMAND=(y)\neval \"$(cat SCRIPT)\"\nPROMPT_COMMAND+=('z;')\n",
        "PS1='$ '\ny() { :; }\nPROMPT_COMMAND='y'\neval \"$(cat SCRIPT)\"\nPROMPT_COMMAND=\"$PROMPT_COMMAND ; y\"\n",
    ] {
        let (text, rows) = bash_rows_in(bash, rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
        assert!(
            of("$").iter().chain(&of("$ ^C")).all(|&f| f == p),
            "an empty line and Ctrl+C ran nothing: {rc}\n{rows:?}"
        );
    }
}

#[test]
fn bash_5_marks_with_the_real_bash_preexec() {
    // FR-HIS-8, ADR-0016 (review): bash-preexec makes PROMPT_COMMAND an array in bash 5.1 and
    // later. Loaded before the eval, our prompt command never went into it, and a precmd
    // function that sets PS1 after ours (starship) took A out of every prompt; loaded after
    // it, an element appended later ran after ours and did the same.
    let (Some(bash), Some(bp)) = (bash5(), bash_preexec()) else {
        eprintln!("bash 5 or bash-preexec is not installed: their marks are not checked");
        return;
    };
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let eval = "eval \"$(cat SCRIPT)\"\n";
    let source = format!("source {bp}\n");
    let ps1 = "z() { PS1='$ '; }\n";
    for rc in [
        format!("PS1='$ '\n{source}{eval}"),
        format!("PS1='$ '\n{eval}{source}"),
        format!("PS1='$ '\n{source}{eval}{ps1}precmd_functions+=(z)\n"),
        format!("PS1='$ '\n{source}{eval}{ps1}PROMPT_COMMAND+=(z)\n"),
        format!("PS1='$ '\n{eval}{source}{ps1}PROMPT_COMMAND+=(z)\n"),
        format!("PS1='$ '\ny() {{ :; }}\nPROMPT_COMMAND=(y)\n{eval}{source}"),
    ] {
        let (text, rows) = bash_rows_in(bash, &rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
        assert!(
            of("$").iter().chain(&of("$ ^C")).all(|&f| f == p),
            "an empty line and Ctrl+C ran nothing: {rc}\n{rows:?}"
        );
    }
}

#[test]
fn bash_marks_with_an_err_trap_hooks_sourced_again_and_our_word_in_an_element() {
    // FR-HIS-8, ADR-0016 (review): our prompt commands handed on a failed code and set off an
    // ERR trap of the user at every prompt, and what it printed passed for a typed command (an
    // empty line came out failed, true lost its start); a program that looks for its hook in
    // $PROMPT_COMMAND, element 0, added it again at every source in bash 5 when element 0 was
    // ours alone; `a; _ferma_end; b` as an element marked an empty line.
    let tool = "hook() { :; }\n[[ ${PROMPT_COMMAND:=} != *hook* ]] && PROMPT_COMMAND=\"hook;${PROMPT_COMMAND#;}\"\n";
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut runs = vec![("/bin/bash", "PS1='$ '\ntrap 'echo ERR' ERR\neval \"$(cat SCRIPT)\"\n")];
    if let Some(bash) = bash5() {
        runs.push((bash, "PS1='$ '\ny() { :; }\nPROMPT_COMMAND=(y)\ntrap 'echo ERR' ERR\neval \"$(cat SCRIPT)\"\n"));
        runs.push((
            bash,
            "PS1='$ '\na() { :; }\nb() { :; }\neval \"$(cat SCRIPT)\"\nPROMPT_COMMAND+=('a; _ferma_end; b')\n",
        ));
    } else {
        eprintln!("bash 5 is not installed: its cases are not checked");
    }
    for (bash, rc) in runs {
        let (text, rows) = bash_rows_in(bash, rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
        assert!(of("$").iter().chain(&of("$ ^C")).all(|&f| f == p), "{rc}\n{rows:?}");
        if rc.contains("trap") {
            assert_eq!(text.matches("ERR").count(), 1, "ERR once, for false itself\n{text}");
        }
    }
    // A hook sourced again and again stays one: put first with a ; and looked for as ";hook;"
    // (direnv, mise, starship) with PROMPT_COMMAND a string, and looked for anywhere (zoxide)
    // with it an array in bash 5. Without Ferma direnv adds its hook again to an array itself.
    let direnv = "hook() { :; }\n[[ \";${PROMPT_COMMAND[*]:-};\" != *\";hook;\"* ]] && PROMPT_COMMAND=\"hook${PROMPT_COMMAND:+;$PROMPT_COMMAND}\"\n";
    // (before: the hook is sourced before our line, as the docs ask ours to come last.)
    let mut runs = vec![("/bin/bash", direnv, "", false), ("/bin/bash", direnv, "", true)];
    if let Some(bash) = bash5() {
        runs.push((bash, direnv, "", false));
        runs.push((bash, direnv, "", true));
        runs.push((bash, tool, "y() { :; }\nPROMPT_COMMAND+=(y)\n", false));
    }
    for (bash, tool, after, before) in runs {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let tool_path = d.dir.join("tool.sh");
        std::fs::write(&tool_path, tool).unwrap();
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        let source = format!("source {}\n", tool_path.display());
        let eval = format!("eval \"$(cat {script})\"\n");
        let rc = if before { format!("PS1='$ '\n{source}{eval}") } else { format!("PS1='$ '\n{eval}{after}{source}") };
        std::fs::write(&path, &rc).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        for n in 0..3 {
            let line = format!("source {}\r", tool_path.display());
            c.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        let count = b"echo \"hooks=$(grep -ow hook <<<\"${PROMPT_COMMAND[*]}\" | wc -l | tr -d ' ')=\"\r";
        c.send(&Msg::Input { session: id, bytes: count }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nhooks=");
        assert!(text.contains("\nhooks=1="), "{bash}\n{rc}\n{text}");
    }
}

#[test]
fn bash_marks_prompts_when_prompt_command_is_set_anew_and_commands_with_an_array_in_old_bash() {
    // FR-HIS-8, ADR-0016 (review): PROMPT_COMMAND set anew after the eval (history -a), and in
    // bash before 5.1 a PROMPT_COMMAND array with PS1 set after the eval, left no mark at all,
    // not even on prompts. Now prompts are marked there; commands are not where none of our
    // lines run. In bash before 5.1 our lines go into element 0 of an array, the one it runs,
    // and commands are marked too (review round 20).
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    for (rc, commands) in [
        ("PS1='$ '\neval \"$(cat SCRIPT)\"\nPROMPT_COMMAND='history -a'\n", false),
        ("y() { :; }\nPROMPT_COMMAND=(y)\neval \"$(cat SCRIPT)\"\nPS1='$ '\n", true),
    ] {
        let (text, rows) = bash_rows_in("/bin/bash", rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        let (f, t) = if commands { (p.union(done).union(failed), p.union(done)) } else { (p, p) };
        assert_eq!(of("$ false"), [f], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [t], "{rc}\n{rows:?}");
    }
}

/// A stand-in of starship 1.27 and older without bash-preexec: it moves the PROMPT_COMMAND it
/// finds into STARSHIP_PROMPT_COMMAND, runs it from starship_precmd and then sets PS1.
const STARSHIP_OLD: &str = "_starship_set_return() { return \"${1:-0}\"; }\nstarship_preexec() { :; }\nif [[ \"${BASH_VERSINFO[0]}\" -gt 4 || ( \"${BASH_VERSINFO[0]}\" -eq 4 && \"${BASH_VERSINFO[1]}\" -ge 4 ) ]]; then\n  starship_preexec_ps0() { echo 0; }\n  PS0='${STARSHIP_START_TIME:$((STARSHIP_START_TIME=\"$(starship_preexec_ps0)\",STARSHIP_PREEXEC_READY=0,0)):0}'\"${PS0-}\"\nelse\n  eval \"STARSHIP_DEBUG_TRAP=($(trap -p DEBUG))\"\n  STARSHIP_DEBUG_TRAP=(\"${STARSHIP_DEBUG_TRAP[2]}\")\n  if [[ -z \"$STARSHIP_DEBUG_TRAP\" ]]; then trap 'starship_preexec \"$_\"' DEBUG\n  else starship_preexec_all() { local PREV_LAST_ARG=$1 ; eval -- \"$STARSHIP_DEBUG_TRAP\"; starship_preexec; : \"$PREV_LAST_ARG\"; }\n       trap 'starship_preexec_all \"$_\"' DEBUG; fi\nfi\nstarship_precmd() {\n  STARSHIP_CMD_STATUS=$?\n  _starship_set_return \"$STARSHIP_CMD_STATUS\"\n  if [[ -n \"${STARSHIP_PROMPT_COMMAND-}\" ]]; then eval \"$STARSHIP_PROMPT_COMMAND\"; fi\n  PS1='S$ '\n}\nif [[ -z \"${PROMPT_COMMAND-}\" ]]; then PROMPT_COMMAND=\"starship_precmd\"\nelif [[ \"$PROMPT_COMMAND\" != *\"starship_precmd\"* ]]; then STARSHIP_PROMPT_COMMAND=\"$PROMPT_COMMAND\"; PROMPT_COMMAND=\"starship_precmd\"; fi\n";

#[test]
fn bash_marks_with_old_starship_after_us_a_ctrl_c_in_a_slow_prompt_command_and_an_export() {
    // FR-HIS-8, ADR-0016 (review): starship 1.27 sourced after our line ran our last prompt
    // command inside its own, then set PS1, and ours did not put A back: no prompt of the tab
    // was marked; bash 5.3 runs PROMPT_COMMAND again after a Ctrl+C in it, with $? 130, and a
    // command that went well came out failed; an exported PROMPT_COMMAND carried our commands
    // into nested shells, which said "command not found" at every prompt.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        let rc = format!("PS1='$ '\neval \"$(cat SCRIPT)\"\n{STARSHIP_OLD}\n");
        let (text, rows) = bash_rows_in(bash, &rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r.trim_start_matches('S') == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{rows:?}");
    }
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let flag = d.dir.join("flag");
        let started = d.dir.join("started");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        let rc = format!(
            "PS1='$ '\nslow() {{ if [[ -e {f} ]]; then rm -f {f}; touch {s}; sleep 3; fi; }}\nexport PROMPT_COMMAND=slow\neval \"$(cat {script})\"\n",
            f = flag.display(),
            s = started.display()
        );
        std::fs::write(&path, &rc).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        // The command goes well; the prompt command after it sleeps 3 s and gets Ctrl+C.
        let touch = format!("touch {}\r", flag.display());
        c.send(&Msg::Input { session: id, bytes: touch.as_bytes() }).unwrap();
        // The slow command marks its start: Ctrl+C now lands in it.
        wait_for("the slow prompt command", Duration::from_secs(5), || started.exists());
        c.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
        // The terminal drops what came before Ctrl+C, not what comes after it.
        c.send(&Msg::Input { session: id, bytes: b"echo mid\r" }).unwrap();
        screen_until(&mut v, &mut m, "\nmid");
        // A nested shell gets no PROMPT_COMMAND of ours.
        c.send(&Msg::Input { session: id, bytes: b"bash --norc -i\r" }).unwrap();
        c.send(&Msg::Input { session: id, bytes: b"exit\r" }).unwrap();
        c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nend");
        let row = (0..m.rows).find(|&y| m.row_text(y).starts_with("$ touch")).expect(&text);
        let marks = m.row_flags(row).intersection(ferma_core::RowFlags::MARKS);
        assert_eq!(marks, p.union(done), "{bash}: touch went well\n{text}");
        assert!(!text.contains("not found"), "{bash}\n{text}");
    }
}

#[test]
fn bash_keeps_dollar_underscore_marks_after_sourcing_again_and_a_ctrl_c_in_a_slow_precmd() {
    // FR-HIS-8, ADR-0016 (review): our DEBUG trap left $_ as _ferma_debug, so `mkdir d && cd
    // "$_"` failed; sourcing ~/.bashrc again, which set PROMPT_COMMAND anew, left the tab with
    // no mark and its `source` running for ever; with bash-preexec a slow precmd function
    // before ours, cut by Ctrl+C, left the code to the pass bash 5.3 makes again (130).
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, format!("PS1='$ '\ny() {{ :; }}\nPROMPT_COMMAND=y\neval \"$(cat {script})\"\n")).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 80, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        let lines = [
            format!("mkdir -p {}/d1 && cd \"$_\" && pwd", d.dir.display()),
            "echo b1 b2".to_string(),
            "echo \"[$_]\"".to_string(),
            format!("source {}", path.display()),
            "false".to_string(),
            String::new(),
            "true".to_string(),
        ];
        for (n, line) in lines.iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nend");
        let d1 = format!("{}/d1", d.dir.display());
        assert!((0..m.rows).any(|y| m.row_text(y).trim_end() == d1), "{bash}: cd \"$_\"\n{text}");
        assert!((0..m.rows).any(|y| m.row_text(y).trim_end() == "[b2]"), "{bash}: $_ as it was\n{text}");
        let rows: Vec<_> = (0..m.rows)
            .map(|y| (m.row_text(y).trim_end().to_string(), m.row_flags(y).intersection(ferma_core::RowFlags::MARKS)))
            .collect();
        let of = |t: &str| rows.iter().filter(|(r, _)| r.starts_with(t)).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ source"), [p.union(done)], "{bash}: source ended\n{text}\n{rows:?}");
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}: marks after it\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{rows:?}");
    }
    // bash-preexec, a slow precmd function before ours, Ctrl+C in it (bash 5.3).
    let (Some(bash), Some(bp)) = (bash5(), bash_preexec()) else {
        eprintln!("bash 5 or bash-preexec is not installed: Ctrl+C in a precmd function is not checked");
        return;
    };
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let flag = d.dir.join("flag");
    let started = d.dir.join("started");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    let rc = format!(
        "PS1='$ '\nsource {bp}\nslow() {{ if [[ -e {f} ]]; then rm -f {f}; touch {s}; sleep 3; fi; }}\nprecmd_functions+=(slow)\neval \"$(cat {script})\"\n",
        f = flag.display(),
        s = started.display()
    );
    std::fs::write(&path, &rc).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 80, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    c.send(&Msg::Input { session: id, bytes: b":\r" }).unwrap();
    prompts_until(&mut v, &mut m, 2);
    let touch = format!("touch {}\r", flag.display());
    c.send(&Msg::Input { session: id, bytes: touch.as_bytes() }).unwrap();
    // The slow function marks its start: Ctrl+C now lands in it.
    wait_for("the slow precmd function", Duration::from_secs(5), || started.exists());
    c.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    let text = screen_until(&mut v, &mut m, "\nend");
    let row = (0..m.rows).find(|&y| m.row_text(y).starts_with("$ touch")).expect(&text);
    assert_eq!(m.row_flags(row).intersection(ferma_core::RowFlags::MARKS), p.union(done), "touch went well\n{text}");
    // bash-preexec sourced again leaves at once, and the file sets PROMPT_COMMAND anew: its
    // hooks are gone, so ours take over and `source` ends instead of running for ever.
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    std::fs::write(&path, format!("PS1='$ '\nPROMPT_COMMAND='history -a'\nsource {bp}\neval \"$(cat {script})\"\n"))
        .unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 80, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for (n, line) in [":".to_string(), format!("source {}", path.display()), "true".to_string()].iter().enumerate() {
        c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    let text = (0..m.rows).map(|y| m.row_text(y)).collect::<Vec<_>>().join("\n");
    let row = (0..m.rows).find(|&y| m.row_text(y).starts_with("$ source")).expect(&text);
    assert_eq!(m.row_flags(row).intersection(ferma_core::RowFlags::MARKS), p.union(done), "source ended\n{text}");
}

#[test]
fn bash_marks_with_bash_preexec_lists_set_anew_bash_preexec_0_4_and_an_export_after_us() {
    // FR-HIS-8, ADR-0016 (review): a file sourced again that set precmd_functions anew lost
    // our hooks for good (the flag said they were in); bash-preexec 0.4 (no
    // bash_preexec_imported) went unseen, our lines took over and in bash 3.2 its preexec ran
    // after the command; `export PROMPT_COMMAND=…` after our line carried our commands into
    // nested shells again.
    let bp = bash_preexec();
    if bp.is_none() {
        eprintln!("bash-preexec is not installed: its cases are not checked");
    }
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        // The export needs no bash-preexec: checked wherever bash is.
        let mut cases = vec![(
            "PS1='$ '\neval \"$(cat SCRIPT)\"\nexport PROMPT_COMMAND=\"${PROMPT_COMMAND:+$PROMPT_COMMAND; }true\"\n"
                .to_string(),
            vec![":", "bash --norc -i <<< exit", "false", "", "true"],
        )];
        if let Some(bp) = &bp {
            cases.push((
                format!("PS1='$ '\nsource {bp}\nq() {{ :; }}\nprecmd_functions=(q)\npreexec_functions=(q)\neval \"$(cat SCRIPT)\"\n"),
                vec!["source RC", "false", "", "true"],
            ));
            cases.push((
                format!("PS1='$ '\nsource {bp}\nunset bash_preexec_imported\npreexec() {{ echo \"PRE:$1\"; }}\neval \"$(cat SCRIPT)\"\n"),
                vec![":", "false", "", "echo hi", "true"],
            ));
        }
        for (rc, lines) in &cases {
            bash_case(bash, rc, lines);
        }
    }
}

/// Runs `lines` in a bash session started with `rc` (SCRIPT: our script, RC: the file itself)
/// and checks the marks of false, true, empty lines and a `source`, no "not found", and the
/// output of preexec before the command's own.
fn bash_case(bash: &str, rc: &str, lines: &[&str]) {
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(&path, rc.replace("SCRIPT", &script)).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 80, rows: 40 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for (n, line) in lines.iter().enumerate() {
        let line = line.replace("RC", &path.display().to_string());
        c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
    let text = screen_until(&mut v, &mut m, "\nend");
    let rows: Vec<_> = (0..m.rows)
        .map(|y| (m.row_text(y).trim_end().to_string(), m.row_flags(y).intersection(ferma_core::RowFlags::MARKS)))
        .collect();
    let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
    assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash} {rc}\n{text}\n{rows:?}");
    assert_eq!(of("$ true"), [p.union(done)], "{bash} {rc}\n{rows:?}");
    assert!(of("$").iter().all(|&f| f == p), "{bash} {rc}\n{rows:?}");
    if let Some(src) = rows.iter().find(|(r, _)| r.starts_with("$ source")) {
        assert_eq!(src.1, p.union(done), "{bash}: source ended\n{text}");
    }
    assert!(!text.contains("not found"), "{bash}\n{text}");
    if rc.contains("PRE:") {
        let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
        let at = |s: &str| lines.iter().position(|l| *l == s).unwrap_or_else(|| panic!("{s}\n{text}"));
        assert!(at("PRE:echo hi") < at("hi"), "{bash}: preexec before the command\n{text}");
    }
}

#[test]
fn bash_marks_with_read_only_variables_odd_prompt_commands_posix_mode_and_a_logged_session() {
    // FR-HIS-8, ADR-0016 (review): a read-only PROMPT_COMMAND (audit settings) cut the eval short
    // with an error and left no mark; a read-only PS1 failed our assignment at every prompt; a
    // PROMPT_COMMAND ending in a backslash, or in an escaped ; (find -exec … \;), took our last
    // command as its argument; with nocasematch and set -E our check of set -e saw E and handed
    // on 0; bash 5.3 in POSIX mode says "trap -- - DEBUG" for no trap, taken for one of
    // another program; a session logged through tee lost every command mark to a check of the
    // terminal (round 8, taken back); PROMPT_COMMAND="$PROMPT_COMMAND; …" sourced again left
    // pieces of our lines behind.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut runs = vec![
        ("/bin/bash", "PS1='$ '\nPROMPT_COMMAND='echo pc \\'\neval \"$(cat SCRIPT)\"\n".to_string(), true),
        ("/bin/bash", "PS1='$ '\nPROMPT_COMMAND='echo pc \\;'\neval \"$(cat SCRIPT)\"\n".to_string(), true),
        ("/bin/bash", "PS1='$ '\nshopt -s nocasematch\nset -E\ny() { echo \"sees=$?=\"; }\nPROMPT_COMMAND=y\neval \"$(cat SCRIPT)\"\n".to_string(), true),
        ("/bin/bash", "PS1='$ '\nPROMPT_COMMAND=:\nreadonly PROMPT_COMMAND\neval \"$(cat SCRIPT)\"\n".to_string(), false),
        ("/bin/bash", "PS1='$ '\nreadonly PS1\neval \"$(cat SCRIPT)\"\n".to_string(), true),
        ("/bin/bash", "PS1='$ '\nexec > >(cat) 2>&1\neval \"$(cat SCRIPT)\"\n".to_string(), true),
    ];
    if let Some(bash) = bash5() {
        runs.push((
            bash,
            "PS1='$ '\nset -o posix\ny() { :; }\nPROMPT_COMMAND=y\neval \"$(cat SCRIPT)\"\n".to_string(),
            true,
        ));
        runs.push((bash, "PS1='$ '\nreadonly PS1\neval \"$(cat SCRIPT)\"\n".to_string(), true));
    }
    for (bash, rc, commands) in &runs {
        let (text, rows) = bash_rows_in(bash, rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert!(!text.contains("readonly") && !text.contains("_ferma"), "{rc}\n{text}");
        if *commands {
            assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash} {rc}\n{text}\n{rows:?}");
            assert_eq!(of("$ true"), [p.union(done)], "{bash} {rc}\n{rows:?}");
        } else {
            assert_eq!(of("$ false"), [p], "prompts only: {rc}\n{text}\n{rows:?}");
        }
        assert!(of("$").iter().chain(&of("$ ^C")).all(|&f| f == p), "{rc}\n{rows:?}");
        if rc.contains("sees") {
            assert!(text.contains("sees=1="), "the code of false reaches y\n{text}");
        }
    }
    // A file that adds to PROMPT_COMMAND, sourced again: no piece of our lines stays behind.
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(
        &path,
        format!("PS1='$ '\neval \"$(cat {script})\"\nPROMPT_COMMAND=\"${{PROMPT_COMMAND:+$PROMPT_COMMAND; }}true\"\n"),
    )
    .unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for (n, line) in
        [":".to_string(), format!("source {}", path.display()), format!("source {}", path.display())].iter().enumerate()
    {
        c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    c.send(&Msg::Input {
        session: id,
        bytes: b"echo \"passes=$(grep -o _ferma_pass <<<\"$PROMPT_COMMAND\" | wc -l | tr -d ' ')=\"\r",
    })
    .unwrap();
    let text = screen_until(&mut v, &mut m, "\npasses=");
    assert!(text.contains("\npasses=2="), "only our own lines hold _ferma_pass\n{text}");
}

#[test]
fn bash_keeps_a_debug_trap_of_the_user_when_sourced_and_its_lists_with_another_ifs() {
    // FR-HIS-8, ADR-0016 (review): the line in a function of the user (a lazy loader) left no
    // trap at all after round 10: the check from the top of the eval ran inside that function.
    // bash 4 and later take the DEBUG trap away while they read a
    // file with source and keep a trap set inside it, so our line in ~/.bashrc, sourced from
    // ~/.bash_profile, took the place of a trap of the user; a function sees no trap anyway
    // without the trace attribute. With IFS of no space the lists of bash-preexec, checked
    // through "${list[*]}", got our hooks again at every source.
    let p = ferma_core::RowFlags::PROMPT;
    let (done, failed) = (ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        // (wrapped: the line inside a function of the user, which loads it lazily.)
        for (trap, commands, wrapped) in [
            ("trap 'n=$((n+1))' DEBUG\n", false, false),
            ("", true, false),
            ("", true, true),
            ("set -T\n", true, true),
            ("trap 'n=$((n+1))' DEBUG\n", false, true),
        ] {
            let d = Daemon::start(&[]);
            let inner = d.dir.join("inner");
            let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
            let eval = format!("eval \"$(cat {script})\"");
            let line = if wrapped { format!("load() {{ {eval}; }}\nload") } else { eval };
            std::fs::write(&inner, format!("PS1='$ '\n{line}\n")).unwrap();
            let path = d.dir.join("bashrc");
            std::fs::write(&path, format!("{trap}source {}\n", inner.display())).unwrap();
            let mut c = d.conn(ClientKind::Ctl);
            let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
            let mut v = d.conn(ClientKind::Attach);
            v.send(&Msg::Attach { session: id, cols: 80, rows: 30 }).unwrap();
            let mut m = Mirror::default();
            screen_until(&mut v, &mut m, "$");
            for (n, line) in ["false", "true"].iter().enumerate() {
                c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
                prompts_until(&mut v, &mut m, n + 2);
            }
            c.send(&Msg::Input { session: id, bytes: b"echo \"trap=[$(trap -p DEBUG)]\"\r" }).unwrap();
            let text = screen_until(&mut v, &mut m, "\ntrap=[");
            let rows: Vec<_> = (0..m.rows)
                .map(|y| {
                    (m.row_text(y).trim_end().to_string(), m.row_flags(y).intersection(ferma_core::RowFlags::MARKS))
                })
                .collect();
            let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
            if commands {
                // The first command of the tab too: the trap goes in at the first prompt.
                assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash} {trap}{line}\n{text}\n{rows:?}");
                assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{rows:?}");
            } else {
                assert!(
                    text.contains("trap=[trap -- 'n=$((n+1))' DEBUG]"),
                    "{bash}: the trap of the user stays\n{text}"
                );
                assert_eq!(of("$ false"), [p], "{bash}: prompts only, as with any trap of another program\n{rows:?}");
            }
        }
    }
    // IFS of no space, bash-preexec, the file sourced again: our hooks once each.
    let Some(bp) = bash_preexec() else {
        eprintln!("bash-preexec is not installed: its lists are not checked");
        return;
    };
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, format!("PS1='$ '\nIFS=$'\\n\\t'\nsource {bp}\nmyp() {{ :; }}\nprecmd_functions+=(myp)\neval \"$(cat {script})\"\n")).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        for n in 0..2 {
            c.send(&Msg::Input { session: id, bytes: format!("source {}\r", path.display()).as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        let count = b"IFS=' '; echo \"ours=$(printf '%s\\n' \"${precmd_functions[@]}\" \"${preexec_functions[@]}\" | grep -c ^_ferma_)=\"\r";
        c.send(&Msg::Input { session: id, bytes: count }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nours=");
        assert!(text.contains("\nours=2="), "{bash}: _ferma_precmd and _ferma_preexec once each\n{text}");
    }
}

#[test]
fn bash_marks_with_set_t_and_a_trap_that_calls_ours_and_our_first_line_at_the_end_of_another() {
    // FR-HIS-8, ADR-0016 (review): with set -T the DEBUG trap goes off inside our functions too,
    // and when the trap of another program calls ours from a function of its own (starship in
    // bash 3.2), ours was looked for in FUNCNAME[1] only: a C before every prompt, empty lines
    // came out failed. Our first line at the end of a line of others (y;$PROMPT_COMMAND) was
    // left as _ferma_pass && _ferma_pass.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let wrap = "prev_trap=\"$(trap -p DEBUG)\"\neval \"prev_arr=($prev_trap)\"\nprev=\"${prev_arr[2]}\"\nwrap_all() { local PREV_LAST_ARG=$1; eval -- \"$prev\"; :; : \"$PREV_LAST_ARG\"; }\ntrap 'wrap_all \"$_\"' DEBUG\n";
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        let rc = format!("set -T\nPS1='$ '\neval \"$(cat SCRIPT)\"\n{wrap}");
        let (text, rows) = bash_rows_in(bash, &rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{rows:?}");
        assert!(of("$").iter().chain(&of("$ ^C")).all(|&f| f == p), "{bash}: no C at a prompt\n{rows:?}");
    }
    // A hook put first with a ; by the startup file after our line, while our check of the trap
    // still waits for the first prompt in PROMPT_COMMAND (bash 4 and later): our first line
    // ended up last on the line of the hook.
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    let rc = format!("PS1='$ '\ny() {{ :; }}\neval \"$(cat {script})\"\nPROMPT_COMMAND=\"y;$PROMPT_COMMAND\"\n");
    std::fs::write(&path, &rc).unwrap();
    let bash = bash5().unwrap_or("/bin/bash");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for n in 0..2 {
        c.send(&Msg::Input { session: id, bytes: b":\r" }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    c.send(&Msg::Input {
        session: id,
        bytes: b"echo \"passes=$(grep -o _ferma_pass <<<\"$PROMPT_COMMAND\" | wc -l | tr -d ' ')=\"\r",
    })
    .unwrap();
    let text = screen_until(&mut v, &mut m, "\npasses=");
    assert!(text.contains("\npasses=2="), "{bash}: only our own lines hold _ferma_pass\n{text}");
}

#[test]
fn bash_hands_the_code_on_through_the_check_of_the_trap_and_a_read_only_prompt_command_below() {
    // FR-HIS-8, ADR-0016 (review): our check of the DEBUG trap, waiting in PROMPT_COMMAND for
    // the first prompt (bash 4 and later read the startup files as source), returned 0, and a
    // prompt command of the user after it saw $? 0 instead of the code of the command; a
    // PROMPT_COMMAND made read-only below our line failed the check's assignment in every tab;
    // "history -a; $PROMPT_COMMAND" left a piece of our first line behind.
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        let rc = format!("PS1='$ '\ny() {{ echo \"y=$?=\"; }}\nPROMPT_COMMAND=y\neval \"$(cat {script})\"\nfalse\n");
        std::fs::write(&path, &rc).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        let text = screen_until(&mut v, &mut m, "$");
        assert!(
            text.starts_with("y=1=") || text.contains("\ny=1="),
            "{bash}: the first prompt sees the code of false\n{text}"
        );
        c.send(&Msg::Input { session: id, bytes: format!("source {}; false\r", path.display()).as_bytes() }).unwrap();
        prompts_until(&mut v, &mut m, 2);
        c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nend");
        assert_eq!(text.matches("y=1=").count(), 2, "{bash}: after source too\n{text}");
    }
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    for bash in &bashes {
        let rc = "PS1='$ '\neval \"$(cat SCRIPT)\"\nreadonly PROMPT_COMMAND\n";
        let (text, rows) = bash_rows_in(bash, rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert!(!text.contains("readonly"), "{bash}\n{text}");
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{rows:?}");
    }
    // bash 5, where the check of the trap waits in PROMPT_COMMAND for the first prompt.
    let Some(bash) = bash5() else {
        eprintln!("bash 5 is not installed: \"history -a; $PROMPT_COMMAND\" is not checked");
        return;
    };
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(
        &path,
        format!("PS1='$ '\neval \"$(cat {script})\"\nPROMPT_COMMAND=\"history -a; $PROMPT_COMMAND\"\n"),
    )
    .unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for n in 0..2 {
        c.send(&Msg::Input { session: id, bytes: b":\r" }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    c.send(&Msg::Input {
        session: id,
        bytes: b"echo \"passes=$(grep -o _ferma_pass <<<\"$PROMPT_COMMAND\" | wc -l | tr -d ' ')=\"\r",
    })
    .unwrap();
    let text = screen_until(&mut v, &mut m, "\npasses=");
    assert!(text.contains("\npasses=2="), "only our own lines hold _ferma_pass\n{text}");
}

#[test]
fn bash_keeps_its_marks_out_of_a_file_a_command_writes() {
    // FR-HIS-8, ADR-0016 (review): the DEBUG trap goes off on the first simple command inside a
    // for, while, if or { …; } whose output goes to a file, with the redirection already in
    // place, and C went into the user's file (since 0.1.9). C goes to stderr then, when that is
    // the terminal; a session sent through tee as a whole keeps C on its way.
    let (p, done) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE);
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, format!("PS1='$ '\neval \"$(cat {script})\"\n")).unwrap();
        let input = d.dir.join("in");
        std::fs::write(&input, "a\nb\n").unwrap();
        let (f1, f2, f3, f4, f5) =
            (d.dir.join("f1"), d.dir.join("f2"), d.dir.join("f3"), d.dir.join("f4"), d.dir.join("f5"));
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 200, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        let lines = [
            format!("for i in 1; do echo $i; done > {}", f1.display()),
            format!("{{ echo hi; }} > {}", f2.display()),
            format!("while read l; do echo \"$l\"; done < {} > {}", input.display(), f3.display()),
            // stderr away too: C goes to the terminal itself.
            format!("for i in 2; do echo $i; done > {} 2>/dev/null", f4.display()),
            // Into a pipe of its own: no session through tee, C goes to the terminal.
            format!("for i in 3; do echo $i; done > >(cat > {})", f5.display()),
        ];
        for (n, line) in lines.iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "1\n", "{bash}: for … > file");
        assert_eq!(std::fs::read_to_string(&f2).unwrap(), "hi\n", "{bash}: {{ …; }} > file");
        assert_eq!(std::fs::read_to_string(&f3).unwrap(), "a\nb\n", "{bash}: while … > file");
        assert_eq!(std::fs::read_to_string(&f4).unwrap(), "2\n", "{bash}: for … > file 2>/dev/null");
        // cat writes after the command ended: wait for its line, which C would come before.
        wait_for("the output of > >(cat)", Duration::from_secs(5), || {
            std::fs::read_to_string(&f5).is_ok_and(|s| s.ends_with("3\n"))
        });
        assert_eq!(std::fs::read_to_string(&f5).unwrap(), "3\n", "{bash}: for … > >(cat > file)");
        for (n, line) in lines.iter().enumerate() {
            let row = (0..m.rows).find(|&y| m.row_text(y).starts_with(&format!("$ {}", &line[..12]))).unwrap();
            assert_eq!(m.row_flags(row).intersection(ferma_core::RowFlags::MARKS), p.union(done), "{bash}: {line}");
            // Its start reached the terminal: a command without C has no time (u32::MAX).
            let request = 20 + n as u32;
            c.send(&Msg::CommandInfo { request, session: id, row: m.abs_row(row) }).unwrap();
            let (exit, millis) = loop {
                if let Msg::CommandIs { request: r, exit, millis } = c.recv().unwrap()
                    && r == request
                {
                    break (exit, millis);
                }
            };
            assert_eq!(exit, 0, "{bash}: {line}");
            assert_ne!(millis, u32::MAX, "{bash}: {line} has its start too");
        }
    }
}

/// A stand-in of starship 1.10 to 1.18 in bash before 4.4: it takes the first word of the DEBUG
/// trap it finds (cut -f3) and calls it from its own trap; the lines on the trap are theirs.
const STARSHIP_118: &str = "starship_preexec() { :; }\nstarship_precmd() {\n  STARSHIP_CMD_STATUS=$?\n  if [[ -n \"${STARSHIP_PROMPT_COMMAND-}\" ]]; then eval \"$STARSHIP_PROMPT_COMMAND\"; fi\n  PS1='S$ '\n}\ndbg_trap=\"$(trap -p DEBUG | cut -d' ' -f3 | tr -d \\')\"\nif [[ -z \"$dbg_trap\" ]]; then\n  trap 'starship_preexec \"$_\"' DEBUG\nelif [[ \"$dbg_trap\" != 'starship_preexec \"$_\"' && \"$dbg_trap\" != 'starship_preexec_all \"$_\"' ]]; then\n  starship_preexec_all() {\n    local PREV_LAST_ARG=$1 ; $dbg_trap; starship_preexec; : \"$PREV_LAST_ARG\";\n  }\n  trap 'starship_preexec_all \"$_\"' DEBUG\nfi\nif [[ -z \"${PROMPT_COMMAND-}\" ]]; then\n  PROMPT_COMMAND=\"starship_precmd\"\nelif [[ \"${PROMPT_COMMAND-}\" != *\"starship_precmd\"* ]]; then\n  STARSHIP_PROMPT_COMMAND=\"$PROMPT_COMMAND\"\n  PROMPT_COMMAND=\"starship_precmd\"\nfi\n";

#[test]
fn bash_marks_with_starship_1_18_after_us_a_ps1_made_read_only_below_and_a_spaced_semicolon() {
    // FR-HIS-8, ADR-0016 (review): our trap started with [[, and starship 1.18 called that word
    // alone: "[[: command not found" at every command, no marks; a PS1 made read-only below our
    // line failed our assignment at every prompt in bash 3.2, with no marks either;
    // "$PROMPT_COMMAND ; y" (autojump) left a piece of our last line behind.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let rc = format!("PS1='$ '\neval \"$(cat SCRIPT)\"\n{STARSHIP_118}");
    let (text, rows) = bash_rows_in("/bin/bash", &rc);
    let of = |t: &str| rows.iter().filter(|(r, _)| r.trim_start_matches('S') == t).map(|r| r.1).collect::<Vec<_>>();
    assert!(!text.contains("not found"), "{text}");
    assert_eq!(of("$ false"), [p.union(done).union(failed)], "{text}\n{rows:?}");
    assert_eq!(of("$ true"), [p.union(done)], "{rows:?}");
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        // PS1 set anew below our line, without A, and made read-only.
        let rc = "PS1='$ '\neval \"$(cat SCRIPT)\"\nPS1='$ '\nreadonly PS1\n";
        let (text, rows) = bash_rows_in(bash, rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert!(!text.contains("readonly"), "{bash}\n{text}");
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{rows:?}");
    }
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(
            &path,
            format!("PS1='$ '\neval \"$(cat {script})\"\ny() {{ :; }}\nPROMPT_COMMAND=\"$PROMPT_COMMAND ; y\"\n"),
        )
        .unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        for n in 0..2 {
            c.send(&Msg::Input { session: id, bytes: b":\r" }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        c.send(&Msg::Input {
            session: id,
            bytes: b"echo \"passes=$(grep -o _ferma_pass <<<\"$PROMPT_COMMAND\" | wc -l | tr -d ' ')=\"\r",
        })
        .unwrap();
        let text = screen_until(&mut v, &mut m, "\npasses=");
        assert!(text.contains("\npasses=2="), "{bash}: only our own lines hold _ferma_pass\n{text}");
    }
}

#[test]
fn bash_marks_after_a_ctrl_c_in_a_function_and_keeps_a_read_only_ps1_off_the_lines_before_the_prompt() {
    // FR-HIS-8, ADR-0016 (review): bash 3.2 keeps a function stopped by Ctrl+C on a builtin in
    // FUNCNAME, and a check of our caller by name took every later end of the prompt for one
    // inside another function: no command of the tab was marked again. With a read-only PS1 the
    // integration wrote A at once, and the line the startup file printed next became a prompt;
    // with bash-preexec our precmd function wrote it before the output of the others; with
    // PROMPT_COMMAND read-only and unset as well, bash 3.2 did not see it so and said
    // "readonly variable".
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    // Ctrl+C in a function on a builtin: bash 3.2 keeps it in FUNCNAME for the rest of the tab.
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, format!("PS1='$ '\nh() {{ echo started; read x; }}\neval \"$(cat {script})\"\n"))
            .unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        c.send(&Msg::Input { session: id, bytes: b"h\r" }).unwrap();
        screen_until(&mut v, &mut m, "\nstarted");
        c.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
        prompts_until(&mut v, &mut m, 2);
        for (n, line) in [&b"false\r"[..], b"true\r"].into_iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: line }).unwrap();
            prompts_until(&mut v, &mut m, n + 3);
        }
        let text = (0..m.rows).map(|y| m.row_text(y).trim_end().to_string()).collect::<Vec<_>>().join("\n");
        let of = |t: &str| {
            (0..m.rows)
                .filter(|&y| m.row_text(y).trim_end() == t)
                .map(|y| m.row_flags(y).intersection(ferma_core::RowFlags::MARKS))
                .collect::<Vec<_>>()
        };
        assert_eq!(of("$ h").len(), 1, "{bash}\n{text}");
        assert!(of("$ h")[0].contains(done), "{bash}: h ended\n{text}");
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}\n{text}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{text}");
    }
    // A read-only PS1 with bash-preexec: the precmd functions after ours print before the prompt.
    if let Some(bp) = bash_preexec() {
        for (bash, after) in bashes.iter().flat_map(|b| [(b, false), (b, true)]) {
            let d = Daemon::start(&[]);
            let path = d.dir.join("bashrc");
            let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
            // bash-preexec before our line, or after it (its first prompt then runs our _ferma_end).
            let (load, ours) = (format!("source {bp}\n"), format!("eval \"$(cat {script})\"\n"));
            let (first, second) = if after { (ours, load) } else { (load, ours) };
            let rc = format!(
                "PS1='$ '; readonly PS1\n{first}{second}precmd() {{ echo PRECMD; }}\nprecmd_functions+=(precmd)\n"
            );
            std::fs::write(&path, rc).unwrap();
            let mut c = d.conn(ClientKind::Ctl);
            let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
            let mut v = d.conn(ClientKind::Attach);
            v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
            let mut m = Mirror::default();
            screen_until(&mut v, &mut m, "$");
            for line in [&b"true\r"[..], b"false\r", b"true\r"] {
                c.send(&Msg::Input { session: id, bytes: line }).unwrap();
            }
            c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
            let text = screen_until(&mut v, &mut m, "\nend");
            prompts_until(&mut v, &mut m, 4);
            let precmd = (0..m.rows).filter(|&y| m.row_text(y).starts_with("PRECMD")).collect::<Vec<_>>();
            assert!(precmd.len() >= 3, "{bash} after={after}\n{text}");
            for y in precmd {
                assert!(
                    !m.row_flags(y).contains(p),
                    "{bash} after={after}: the line of a precmd function is no prompt\n{text}"
                );
            }
            let row = (0..m.rows).find(|&y| m.row_text(y).starts_with("$ false")).unwrap();
            assert_eq!(
                m.row_flags(row).intersection(ferma_core::RowFlags::MARKS),
                p.union(done).union(failed),
                "{bash} after={after}\n{text}"
            );
        }
        // bash 3.2 runs element 0 of an array alone: _ferma_ps1 goes there, also when bash-preexec
        // sets PROMPT_COMMAND anew and a precmd function sets PS1.
        let rc = format!(
            "PROMPT_COMMAND=(x)\nx() {{ :; }}\nsource {bp}\neval \"$(cat SCRIPT)\"\nsp() {{ PS1='S$ '; }}\nprecmd_functions+=(sp)\n"
        );
        let (text, rows) = bash_rows_in("/bin/bash", &rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("S$ false"), [p.union(done).union(failed)], "{text}\n{rows:?}");
        assert_eq!(of("S$ true"), [p.union(done)], "{text}\n{rows:?}");
    } else {
        eprintln!("bash-preexec is not installed: a read-only PS1 with it is not checked");
    }
    for bash in &bashes {
        for both in [false, true] {
            let d = Daemon::start(&[]);
            let path = d.dir.join("bashrc");
            let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
            let ro = if both { "readonly PS1 PROMPT_COMMAND" } else { "readonly PS1" };
            std::fs::write(&path, format!("PS1='$ '; {ro}\neval \"$(cat {script})\"\necho Welcome-line\n")).unwrap();
            let mut c = d.conn(ClientKind::Ctl);
            let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
            let mut v = d.conn(ClientKind::Attach);
            v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
            let mut m = Mirror::default();
            screen_until(&mut v, &mut m, "$");
            c.send(&Msg::Input { session: id, bytes: b"false\r" }).unwrap();
            c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
            let text = screen_until(&mut v, &mut m, "\nend");
            assert!(!text.contains("readonly"), "{bash} {ro}\n{text}");
            let welcome = (0..m.rows).find(|&y| m.row_text(y).starts_with("Welcome-line")).unwrap();
            assert_eq!(
                m.row_flags(welcome).intersection(ferma_core::RowFlags::MARKS),
                ferma_core::RowFlags::from_raw(0),
                "{bash} {ro}"
            );
            let row = (0..m.rows).find(|&y| m.row_text(y).starts_with("$ false")).unwrap();
            let want = if both { ferma_core::RowFlags::from_raw(0) } else { p.union(done).union(failed) };
            if !both {
                prompts_until(&mut v, &mut m, 3);
            }
            assert_eq!(m.row_flags(row).intersection(ferma_core::RowFlags::MARKS), want, "{bash} {ro}\n{text}");
        }
    }
}

#[test]
fn bash_marks_in_a_tab_that_outlived_an_update_and_after_a_load_in_a_function_past_a_ctrl_c() {
    // FR-HIS-8, ADR-0016 (review): a tab that outlived an update of Ferma (fermactl upgrade
    // hands the sessions over) has the functions of the old script; sourcing the new one called
    // _ferma_install, which 0.1.9 had not: "command not found", the ERR trap of the user went
    // off, the old marks stayed. bash 3.2 keeps a function stopped by Ctrl+C in FUNCNAME, and
    // the check of the trap, waiting for a call from the top level, waited for ever: the
    // integration line in a function of the user marked no command again.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    // A stand-in of the script of 0.1.9: its marker, its trap and its lines.
    let old = "_ferma_marks=1\n_ferma_debug() { :; }\n_ferma_begin() { :; }\n_ferma_end() { :; }\ntrap '_ferma_debug' DEBUG\nPROMPT_COMMAND=$'_ferma_begin\\n_ferma_end'\n";
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let (path, new) = (d.dir.join("bashrc"), d.dir.join("new"));
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, format!("PS1='$ '\ntrap 'echo ERR-TRAP' ERR\n{old}")).unwrap();
        std::fs::write(&new, format!("eval \"$(cat {script})\"\n")).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        // $_ after the trap of 0.1.9 left in place would be its own word.
        let lines =
            [format!("source {}", new.display()), "false".into(), "true".into(), "echo a b; echo \"[$_]\"".into()];
        for (n, line) in lines.iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nend");
        assert!(!text.contains("not found"), "{bash}\n{text}");
        assert_eq!(text.matches("ERR-TRAP").count(), 1, "{bash}: only false sets it off\n{text}");
        assert!(text.contains("\n[b]"), "{bash}: the trap of 0.1.9 is replaced, $_ is kept\n{text}");
        let of = |t: &str| {
            (0..m.rows)
                .filter(|&y| m.row_text(y).trim_end() == t)
                .map(|y| m.row_flags(y).intersection(ferma_core::RowFlags::MARKS))
                .collect::<Vec<_>>()
        };
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{bash}\n{text}");
        assert_eq!(of("$ true"), [p.union(done)], "{bash}\n{text}");
    }
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(
            &path,
            format!("PS1='$ '\nh() {{ echo started; read x; }}\nload() {{ eval \"$(cat {script})\"; }}\n"),
        )
        .unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 60, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        c.send(&Msg::Input { session: id, bytes: b"h\r" }).unwrap();
        screen_until(&mut v, &mut m, "\nstarted");
        c.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
        prompts_until(&mut v, &mut m, 2);
        // The check of the trap waits one prompt at most: the second command is marked.
        for (n, line) in [&b"load\r"[..], b":\r", b"true\r"].into_iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: line }).unwrap();
            prompts_until(&mut v, &mut m, n + 3);
        }
        let text = (0..m.rows).map(|y| m.row_text(y).trim_end().to_string()).collect::<Vec<_>>().join("\n");
        let row = (0..m.rows).find(|&y| m.row_text(y).trim_end() == "$ true").unwrap();
        assert_eq!(m.row_flags(row).intersection(ferma_core::RowFlags::MARKS), p.union(done), "{bash}\n{text}");
    }
    // bash-preexec after our line: our trapcheck does not run, the trap of 0.1.9 calls
    // _ferma_debug, which puts ours in its place (bash 5; bash 3.2 has bash-preexec take it).
    match (bash5(), bash_preexec()) {
        (Some(bash), Some(bp)) => {
            let d = Daemon::start(&[]);
            let (path, new) = (d.dir.join("bashrc"), d.dir.join("new"));
            let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
            std::fs::write(&path, format!("PS1='$ '\n{old}source {bp}\n")).unwrap();
            std::fs::write(&new, format!("eval \"$(cat {script})\"\nsource {bp}\n")).unwrap();
            let mut c = d.conn(ClientKind::Ctl);
            let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
            let mut v = d.conn(ClientKind::Attach);
            v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
            let mut m = Mirror::default();
            screen_until(&mut v, &mut m, "$");
            let lines = [format!("source {}", new.display()), "false".into(), "echo a b; echo \"[$_]\"".into()];
            for (n, line) in lines.iter().enumerate() {
                c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
                prompts_until(&mut v, &mut m, n + 2);
            }
            c.send(&Msg::Input { session: id, bytes: b"echo end\r" }).unwrap();
            let text = screen_until(&mut v, &mut m, "\nend");
            assert!(text.contains("\n[b]"), "with bash-preexec too\n{text}");
        }
        _ => eprintln!("bash 5 or bash-preexec is not installed: an update with bash-preexec is not checked"),
    }
    // Sourced again with starship 1.27 after our line: the count of waits of the check of the
    // trap starts anew, and the DEBUG trap of the user stays.
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(
            &path,
            format!(
                "PS1='$ '\ntrap ': user' DEBUG\nPROMPT_COMMAND='history -a'\neval \"$(cat {script})\"\n{STARSHIP_OLD}\n"
            ),
        )
        .unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        let lines =
            ["true".to_string(), "true".into(), format!("source {}", path.display()), "true".into(), "true".into()];
        for (n, line) in lines.iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        c.send(&Msg::Input { session: id, bytes: b"trap -p DEBUG; echo end\r" }).unwrap();
        let text = screen_until(&mut v, &mut m, "\nend");
        assert!(!text.contains("_ferma_trap"), "{bash}: the trap of the user stays\n{text}");
    }
}

#[test]
fn bash_marks_commands_with_an_array_in_bash_3_2_and_keeps_c_out_of_a_pipe_of_its_own_in_a_tee_session() {
    // FR-HIS-8, ADR-0016 (review): bash before 5.1 runs element 0 of a PROMPT_COMMAND array alone;
    // our install put only _ferma_ps1 there, so with an array only prompts were marked, and a
    // tab that marked commands while PROMPT_COMMAND was a string lost them at a second source,
    // with the source itself running for ever. In a session sent through tee as a whole, a
    // command sending its output to a pipe of its own got C in that pipe.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(&path, format!("PS1='$ '\neval \"$(cat {script})\"\nPROMPT_COMMAND+=('history -a')\n")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    let lines = ["true".to_string(), format!("source {}", path.display()), "false".into(), "true".into()];
    for (n, line) in lines.iter().enumerate() {
        c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
        prompts_until(&mut v, &mut m, n + 2);
    }
    let text = (0..m.rows).map(|y| m.row_text(y).trim_end().to_string()).collect::<Vec<_>>().join("\n");
    let of = |t: &str| {
        (0..m.rows)
            .filter(|&y| m.row_text(y).trim_end() == t)
            .map(|y| m.row_flags(y).intersection(ferma_core::RowFlags::MARKS))
            .collect::<Vec<_>>()
    };
    assert!(of(&format!("$ source {}", path.display()))[0].contains(done), "the source ended\n{text}");
    assert_eq!(of("$ false"), [p.union(done).union(failed)], "{text}");
    assert_eq!(of("$ true"), [p.union(done), p.union(done)], "{text}");
    let mut bashes = vec!["/bin/bash"];
    bashes.extend(bash5());
    for bash in &bashes {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let out = d.dir.join("out");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, format!("PS1='$ '\nexec > >(cat) 2>&1\neval \"$(cat {script})\"\n")).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &[bash, "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 120, rows: 30 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        let lines =
            [":".to_string(), format!("for i in 4; do echo $i; done > >(cat > {})", out.display()), "false".into()];
        for (n, line) in lines.iter().enumerate() {
            c.send(&Msg::Input { session: id, bytes: format!("{line}\r").as_bytes() }).unwrap();
            prompts_until(&mut v, &mut m, n + 2);
        }
        wait_for("the output of > >(cat)", Duration::from_secs(5), || {
            std::fs::read_to_string(&out).is_ok_and(|s| s.ends_with("4\n"))
        });
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "4\n", "{bash}: no mark in the pipe of the command");
        // C of the session itself still goes the way of the rest.
        let row = (0..m.rows).find(|&y| m.row_text(y).starts_with("$ false")).unwrap();
        assert_eq!(m.row_flags(row).intersection(ferma_core::RowFlags::MARKS), p.union(done).union(failed), "{bash}");
    }
}

#[test]
fn bash_5_marks_commands_with_an_empty_prompt_command_array() {
    // FR-HIS-8, ADR-0016 (review round 21): with PROMPT_COMMAND=() before our line, bash 5.1 and
    // later got our first line without the check of the trap, which waits for the first prompt
    // in a startup file: no trap, no command of the tab marked.
    let Some(bash) = bash5() else {
        eprintln!("bash 5 is not installed: an empty PROMPT_COMMAND array is not checked");
        return;
    };
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    for rc in [
        "PS1='$ '\nPROMPT_COMMAND=()\neval \"$(cat SCRIPT)\"\n",
        "PS1='$ '\ndeclare -a PROMPT_COMMAND\neval \"$(cat SCRIPT)\"\n",
    ] {
        let (text, rows) = bash_rows_in(bash, rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
    }
}

#[test]
fn bash_marks_with_prompt_commands_added_in_every_way() {
    // Review: `y;$PROMPT_COMMAND` with it empty (as direnv adds its hook) and `$PROMPT_COMMAND ; y`
    // ran our prompt command twice; a precmd function of bash-preexec added later (starship)
    // set PS1 after ours and took A out of it.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    let bp = BASH_PREEXEC;
    for rc in [
        "PS1='$ '\nPROMPT_COMMAND=\neval \"$(cat SCRIPT)\"\ny() { :; }\nPROMPT_COMMAND=\"y${PROMPT_COMMAND:+;$PROMPT_COMMAND}\"\n".to_string(),
        "PS1='$ '\neval \"$(cat SCRIPT)\"\ny() { :; }\nPROMPT_COMMAND=\"$PROMPT_COMMAND ; y\"\n".to_string(),
        format!("PS1='$ '\n{bp}eval \"$(cat SCRIPT)\"\nstarship_precmd() {{ PS1='S$ '; }}\nprecmd_functions+=(starship_precmd)\n"),
    ] {
        let (text, rows) = bash_rows(&rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r.trim_start_matches('S') == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
        assert!(of("$").iter().all(|&f| f == p), "{rc}\n{rows:?}");
    }
}

/// A stand-in of bash-preexec as far as it matters here: installed at the first prompt by a
/// line of PROMPT_COMMAND (in bash 3.2 a trap set in a sourced file goes when the file ends if
/// there was one before it), which adds precmd and preexec to its lists and calls the precmd functions itself;
/// its two prompt commands put back at the
/// ends of PROMPT_COMMAND at every prompt; commands told only after its last one ran.
const BASH_PREEXEC: &str = "bash_preexec_imported=defined\nprecmd_functions=()\npreexec_functions=()\n__bp_set() { return \"$1\"; }\n__bp_lines() {\n  local nl=$'\\n'\n  local rest=\"${PROMPT_COMMAND-}$nl\" line out=\"\"\n  while [[ -n \"$rest\" ]]; do\n    line=\"${rest%%\"$nl\"*}\"; rest=\"${rest#*\"$nl\"}\"\n    case \"$line\" in \"\"|__bp_precmd_invoke_cmd|__bp_interactive_mode|__bp_install) continue ;; esac\n    out=\"$out$line$nl\"\n  done\n  PROMPT_COMMAND=\"__bp_precmd_invoke_cmd$nl${out}__bp_interactive_mode\"\n}\n__bp_precmd_invoke_cmd() {\n  local s=$? f\n  __bp_ready=\n  for f in \"${precmd_functions[@]}\"; do\n    if builtin declare -F \"$f\" >/dev/null; then __bp_set $s; \"$f\"; fi\n  done\n  __bp_lines\n}\n__bp_interactive_mode() { __bp_ready=1; }\n__bp_preexec_invoke_exec() {\n  [[ -n \"${__bp_ready-}\" ]] || return 0\n  [[ \"$BASH_COMMAND\" == __bp_* || \"${FUNCNAME[1]-}\" == __bp_* ]] && return 0\n  __bp_ready=\n  local f\n  for f in \"${preexec_functions[@]}\"; do\n    if builtin declare -F \"$f\" >/dev/null; then \"$f\"; fi\n  done\n  return 0\n}\n# As bash-preexec: installed at the first prompt by a line of PROMPT_COMMAND (in bash 3.2 a trap set in a\n# sourced file goes when the file ends if there was one before it); it adds the functions precmd and\n# preexec to its lists, calls the precmd functions and turns its mode on itself.\n__bp_install() {\n  local s=$?\n  trap '__bp_preexec_invoke_exec' DEBUG\n  __bp_lines\n  precmd_functions+=(precmd)\n  preexec_functions+=(preexec)\n  __bp_set $s\n  __bp_precmd_invoke_cmd\n  __bp_interactive_mode\n}\ndeclare -ft __bp_install __bp_precmd_invoke_cmd\nPROMPT_COMMAND=\"${PROMPT_COMMAND:+$PROMPT_COMMAND$'\\n'}__bp_install\"\n";

#[test]
fn bash_marks_with_set_u_names_like_ours_and_bash_preexec_loaded_after() {
    // Review: `$1` under set -u broke the prompt for good; a function of the user whose name
    // holds _ferma_end was renamed; bash-preexec loaded after the eval and our script put
    // their lines in order in turn at every prompt, PROMPT_COMMAND grew, and no command was
    // marked.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    for rc in [
        "PS1='$ '\neval \"$(cat SCRIPT)\"\ny() { :; }\nPROMPT_COMMAND=\"$PROMPT_COMMAND;y\"\nset -u\n".to_string(),
        "PS1='$ '\nmy_ferma_end_hook() { :; }\nPROMPT_COMMAND=my_ferma_end_hook\neval \"$(cat SCRIPT)\"\ny() { :; }\n\
         PROMPT_COMMAND=\"$PROMPT_COMMAND;y\"\n"
            .to_string(),
        format!("PS1='$ '\neval \"$(cat SCRIPT)\"\n{BASH_PREEXEC}"),
    ] {
        let (text, rows) = bash_rows(&rc);
        assert!(!text.contains("unbound") && !text.contains("not found"), "{rc}\n{text}");
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
        assert!(of("$").iter().all(|&f| f == p), "{rc}\n{rows:?}");
    }
    // PROMPT_COMMAND keeps its length from prompt to prompt with bash-preexec loaded after.
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(&path, format!("PS1='$ '\neval \"$(cat {script})\"\n{BASH_PREEXEC}")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 12 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    let mut lengths = Vec::new();
    for round in 0..2 {
        // Input comes in order: nothing to wait for between the lines.
        for _ in 0..4 {
            c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
        }
        c.send(&Msg::Input { session: id, bytes: format!("echo L{round}=${{#PROMPT_COMMAND}}\r").as_bytes() }).unwrap();
        let text = screen_until(&mut v, &mut m, &format!("\nL{round}="));
        let n = text.split(&format!("\nL{round}=")).nth(1).unwrap().lines().next().unwrap().trim().to_string();
        lengths.push(n);
    }
    assert_eq!(lengths[0], lengths[1], "PROMPT_COMMAND does not grow");
}

#[test]
fn bash_marks_with_our_words_in_the_middle_a_ps1_line_after_bash_preexec_and_set_e() {
    // Review: `a; _ferma_end; b` ran our last prompt command in the middle and b looked like a
    // command; a prompt command setting PS1 after the first line of bash-preexec took A out of
    // PS1, and C and D went on an older prompt; with set -e a failed command ended the shell.
    let (p, done, failed) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE, ferma_core::RowFlags::FAILED);
    for rc in [
        "PS1='$ '\na() { :; }\nb() { :; }\neval \"$(cat SCRIPT)\"\nPROMPT_COMMAND=\"a; _ferma_end; b\"\n".to_string(),
        format!(
            "PS1='$ '\neval \"$(cat SCRIPT)\"\nPROMPT_COMMAND=\"${{PROMPT_COMMAND:+$PROMPT_COMMAND$'\\n'}}\"'PS1=\"$ \"'\n{BASH_PREEXEC}"
        ),
    ] {
        let (text, rows) = bash_rows(&rc);
        let of = |t: &str| rows.iter().filter(|(r, _)| r == t).map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(of("$ false"), [p.union(done).union(failed)], "{rc}\n{text}\n{rows:?}");
        assert_eq!(of("$ true"), [p.union(done)], "{rc}\n{rows:?}");
        assert!(of("$").iter().all(|&f| f == p), "{rc}\n{rows:?}");
    }
    // set -e: a command list that failed does not end the shell through our prompt commands.
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(&path, format!("PS1='$ '\neval \"$(cat {script})\"\nset -e\n")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 12 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    c.send(&Msg::Input { session: id, bytes: b"false && true\r" }).unwrap();
    c.send(&Msg::Input { session: id, bytes: b"echo ali${x}ve\r" }).unwrap();
    screen_until(&mut v, &mut m, "\nalive");
}

#[test]
fn the_first_command_runs_marked_with_bash_preexec_loaded_first() {
    // Review: our line went into PROMPT_COMMAND at the eval, after the line that installs
    // bash-preexec at the first prompt; it ran after the install had turned the mode on in
    // which bash-preexec tells the command typed, and the first command of every session got
    // no C.
    let d = Daemon::start(&[]);
    let path = d.dir.join("bashrc");
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(&path, format!("PS1='$ '\n{BASH_PREEXEC}eval \"$(cat {script})\"\n")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/bash", "--rcfile", path.to_str().unwrap(), "-i"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 12 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    c.send(&Msg::Input { session: id, bytes: b"sleep 3\r" }).unwrap();
    screen_until(&mut v, &mut m, "$ sleep 3");
    let running = ferma_core::RowFlags::PROMPT.union(ferma_core::RowFlags::RUNNING);
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        let y = (0..m.rows).find(|&y| m.row_text(y).trim_end() == "$ sleep 3").unwrap();
        if m.row_flags(y) == running {
            break;
        }
        assert!(Instant::now() < end, "the first command runs: {:?}", m.row_flags(y));
        if let Ok(Msg::Screen(u)) = v.recv() {
            m.apply(&u).unwrap();
            v.send(&Msg::FrameReady).unwrap();
        }
    }
}

#[test]
fn a_later_precmd_function_never_puts_a_mark_on_another_row() {
    // Reviews 8 to 10: a precmd function or a prompt command that runs after ours, at the
    // prompt where ours is not last yet (bash-preexec installing itself, before the eval or
    // after it; a prompt command added after the eval). One that prints must not leave A on
    // the row above the prompt: A goes into PS1. One that sets PS1 (starship) takes A out of
    // it, and that prompt stays unmarked rather than marked on a wrong row.
    let (p, done) = (ferma_core::RowFlags::PROMPT, ferma_core::RowFlags::DONE);
    // The first prompt: its result where it starts, or none (A gone with PS1), or the prompt
    // alone (the first command after PROMPT_COMMAND was put in order again is not told).
    let any = [p.union(done), ferma_core::RowFlags::default(), p];
    let echo = "precmd() { echo; }\n";
    let pp = "pp() { printf 'status line\\n'; }\nprecmd_functions+=(pp)\n";
    let sp = "sp() { PS1='sp$ '; }\nprecmd_functions+=(sp)\n";
    let eval = "eval \"$(cat SCRIPT)\"\n";
    for (rc, first, prompt) in [
        (format!("PS1='$ '\n{BASH_PREEXEC}{eval}{echo}"), &any[..1], "$ "),
        (format!("PS1='$ '\n{BASH_PREEXEC}{eval}{sp}"), &any[..], "sp$ "),
        (format!("PS1='$ '\n{eval}{BASH_PREEXEC}{pp}"), &any[..1], "$ "),
        (format!("PS1='$ '\n{eval}{BASH_PREEXEC}{echo}"), &any[..1], "$ "),
        (format!("PS1='$ '\n{eval}PROMPT_COMMAND+=$'\\necho'\n"), &[p], "$ "),
    ] {
        let d = Daemon::start(&[]);
        let path = d.dir.join("bashrc");
        let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
        std::fs::write(&path, rc.replace("SCRIPT", &script)).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let id = new_session(&mut c, &["/bin/bash", "--rcfile", path.to_str().unwrap(), "-i"]);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 60, rows: 14 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, prompt.trim_end());
        for word in ["one", "two", "end"] {
            c.send(&Msg::Input { session: id, bytes: format!("echo {word}\r").as_bytes() }).unwrap();
            screen_until(&mut v, &mut m, &format!("\n{word}"));
        }
        let rows: Vec<(String, ferma_core::RowFlags)> = (0..m.rows)
            .map(|y| (m.row_text(y).trim_end().to_string(), m.row_flags(y).intersection(ferma_core::RowFlags::MARKS)))
            .collect();
        let of =
            |t: &str| rows.iter().find(|(r, _)| r == t).map(|r| r.1).unwrap_or_else(|| panic!("no row {t}: {rows:?}"));
        assert!(first.contains(&of(&format!("{prompt}echo one"))), "{rc}\n{rows:?}");
        assert_eq!(of(&format!("{prompt}echo two")), p.union(done), "{rc}\n{rows:?}");
        let wrong: Vec<&(String, ferma_core::RowFlags)> = rows
            .iter()
            .filter(|(t, f)| *f != ferma_core::RowFlags::default() && !t.starts_with(prompt.trim_end()))
            .collect();
        assert!(wrong.is_empty(), "marks only on prompt rows: {rc}\n{wrong:?}");
    }
}

#[test]
fn the_shell_folder_comes_back_for_a_new_tab() {
    // Review: the folder was written once a fermad; a cleaner that removed it left new zsh
    // tabs with a ZDOTDIR that has no .zshenv, and zsh then skips the user's own files.
    let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
    let mut c = d.conn(ClientKind::Ctl);
    new_session(&mut c, &[]);
    let support = d.dir.join("Library/Application Support/Ferma");
    let folder = std::fs::read_dir(&support)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("shell-")))
        .expect("the scripts' folder");
    assert!(folder.join("zsh/.zshenv").is_file());
    std::fs::remove_dir_all(&folder).unwrap();
    new_session(&mut c, &[]);
    assert!(folder.join("zsh/.zshenv").is_file(), "written again for the new tab");
    assert!(folder.join("ferma.zsh").is_file());
}

#[test]
fn closing_a_busy_tab_asks_first() {
    // FR-TAB-3.
    let d = Daemon::start(&[]);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let id = loop {
        if let Msg::WindowState { active, .. } = w.recv().unwrap() {
            break active;
        }
    };
    w.send(&Msg::Input { session: id, bytes: b"sleep 30\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    w.send(&Msg::TabClose { session: id, force: false }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::ConfirmClose { session, what, .. } => {
                assert_eq!(session, id);
                assert_eq!(what, "sleep");
                break;
            }
            Msg::SessionEvent { event: Event::Closed, .. } => panic!("closed without asking"),
            _ => {}
        }
    }
}

fn wakeups(c: &mut Conn) -> u64 {
    c.send(&Msg::Stats).unwrap();
    loop {
        if let Msg::Counters(l) = c.recv().unwrap() {
            return l.counters().map(Result::unwrap).find(|(k, _)| *k == "daemon.wakeups").unwrap().1;
        }
    }
}

/// A `pids_of` pattern for the program run as `marker` itself, not for the shell whose
/// script mentions it: that shell is there before the script's `trap` has run.
fn program(marker: &str) -> String {
    format!("^{marker}$")
}

fn pids_of(pattern: &str) -> Vec<i32> {
    let out = Command::new("pgrep").args(["-f", pattern]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect()
}

#[test]
fn quiet_program_in_synchronized_output_does_not_spin() {
    // NFR-IDLE-1 (review): a program left mode 2026 on and went quiet.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    new_session(&mut c, &["sh", "-c", "printf '\\033[?2026h'; sleep 30"]);
    std::thread::sleep(Duration::from_millis(800));
    let w0 = wakeups(&mut c);
    std::thread::sleep(Duration::from_secs(2));
    let w1 = wakeups(&mut c);
    assert!(w1 - w0 < 20, "{} wakeups in 2 s", w1 - w0);
}

#[test]
fn killing_a_busy_session_does_not_spin() {
    // NFR-IDLE-1 (review): the idle deadline of a session being killed.
    let d = Daemon::start(&["--idle-after", "0.3", "--kill-grace", "1"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "trap '' HUP TERM; while :; do echo x; sleep 0.2; done"]);
    std::thread::sleep(Duration::from_millis(500));
    c.send(&Msg::Kill { session: id }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    let w0 = wakeups(&mut c);
    std::thread::sleep(Duration::from_millis(1500));
    let w1 = wakeups(&mut c);
    assert!(w1 - w0 < 50, "{} wakeups while killing", w1 - w0);
}

#[test]
fn kill_reaches_background_jobs_in_the_leader_group() {
    // FR-SES-4 (review): count processes, not groups.
    let d = Daemon::start(&["--kill-grace", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let marker = format!("sleep 1001.{}", std::process::id());
    let script = format!("(trap '' HUP; exec {marker}) & sleep 2002");
    let id = new_session(&mut c, &["sh", "-c", &script]);
    wait_for("the background job", Duration::from_secs(5), || !pids_of(&program(&marker)).is_empty());
    c.send(&Msg::Kill { session: id }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    wait_for("the background job to die", Duration::from_secs(5), || pids_of(&marker).is_empty());
}

#[test]
fn shutdown_stops_programs_that_ignore_hangup() {
    // FR-SES-4 on shutdown (review).
    let d = Daemon::start(&["--kill-grace", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let marker = format!("sleep 1002.{}", std::process::id());
    let script = format!("trap '' HUP TERM; {marker}; sleep 5");
    new_session(&mut c, &["sh", "-c", &script]);
    wait_for("the program", Duration::from_secs(5), || !pids_of(&program(&marker)).is_empty());
    c.send(&Msg::Shutdown).unwrap();
    wait_for("everything to stop", Duration::from_secs(5), || pids_of(&marker).is_empty());
}

#[test]
fn closing_a_tab_with_a_custom_command_asks_first() {
    // FR-TAB-3 (review): `exec "$@"` makes the command the session leader.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sleep", "500"]);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::TabClose { session: id, force: false }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::ConfirmClose { session, what, .. } => {
                assert_eq!((session, what), (id, "sleep"));
                break;
            }
            Msg::SessionEvent { event: Event::Closed, .. } => panic!("closed without asking"),
            _ => {}
        }
    }
}

#[test]
fn another_viewer_changing_the_width_sends_a_full_screen() {
    // Review: attach froze after another client changed only the width.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "echo hi; sleep 30"]);
    let mut a = d.conn(ClientKind::Attach);
    a.send(&Msg::Attach { session: id, cols: 80, rows: 24 }).unwrap();
    let mut ma = Mirror::default();
    screen_until(&mut a, &mut ma, "hi");
    let mut b = d.conn(ClientKind::Attach);
    b.send(&Msg::Attach { session: id, cols: 100, rows: 24 }).unwrap();
    loop {
        if let Msg::Screen(u) = a.recv().unwrap() {
            ma.apply(&u).expect("the update for the new width applies");
            a.send(&Msg::FrameReady).unwrap();
            if ma.cols == 100 {
                break;
            }
        }
    }
}

#[test]
fn viewers_learn_that_a_session_closed() {
    // Review: attach waited forever after kill.
    let d = Daemon::start(&["--kill-grace", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "sleep 30"]);
    let mut a = d.conn(ClientKind::Attach);
    a.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    c.send(&Msg::Kill { session: id }).unwrap();
    loop {
        if let Msg::SessionEvent { session, event: Event::Closed } = a.recv().unwrap() {
            assert_eq!(session, id);
            break;
        }
    }
}

#[test]
fn titles_and_names_lose_control_characters() {
    // Security review: `fermactl list` prints them into a terminal.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "printf '\\033]2;a\\033[31mb\\007'; sleep 30"]);
    c.send(&Msg::Rename { session: id, name: "x\u{1b}]52;c;AA\u{7}y" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    wait_for("the title", Duration::from_secs(5), || {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                let s = l.sessions().next().unwrap().unwrap();
                assert!(!s.name.contains('\u{1b}') && !s.title.contains('\u{1b}'), "{:?} {:?}", s.name, s.title);
                return !s.title.is_empty();
            }
        }
    });
}

#[test]
fn scrolled_view_stays_on_its_rows_while_output_continues() {
    // FR-HIS-1: new output does not move a view that looks at the history.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "i=0; while [ $i -lt 100 ]; do echo row$i; i=$((i+1)); done; read x; echo more1; echo more2; sleep 30",
        ],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "row99");
    v.send(&Msg::Viewport { session: id, offset: 50 }).unwrap();
    let before = screen_until(&mut v, &mut m, "row49");
    // Input from another client: this view keeps its offset and gets new output underneath.
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        v.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        match v.recv() {
            Ok(Msg::Screen(u)) => {
                m.apply(&u).unwrap();
                v.send(&Msg::FrameReady).unwrap();
            }
            Ok(_) => {}
            Err(_) => {}
        }
    }
    let after: Vec<String> = (0..m.rows).map(|y| m.row_text(y)).collect();
    assert_eq!(before, after.join("\n"), "the view moved");
}

#[test]
fn deep_history_scrolls_and_copies_across_tiers() {
    // FR-HIS-2, FR-HIS-5, AT-3 in small: 300 000 lines (random tails, so lz4 does
    // not squeeze them under the budget) with 1 MB warm budget and 100 hot rows;
    // the first lines come back from disk.
    let d = Daemon::start_with(
        &[],
        "[history]
hot_rows = 100
warm_mb = 1
",
    );
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "awk 'BEGIN{srand(1); for(i=0;i<300000;i++) printf \"line %d of the long output %08x\\n\", i, int(rand()*2147483647)}'; echo done; sleep 60",
        ],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    wait_for("cold segment files", Duration::from_secs(10), || {
        std::fs::read_dir(&cache).map(|r| r.flatten().any(|e| e.path().is_dir())).unwrap_or(false)
    });
    // Scroll to the very beginning.
    v.send(&Msg::Viewport { session: id, offset: u64::MAX }).unwrap();
    let top = screen_until(&mut v, &mut m, "line 0 of the long output");
    assert!(top.starts_with("line 0 of the long output"), "{top}");
    assert!(top.lines().nth(1).unwrap().starts_with("line 1 of the long output"), "{top}");
    assert!(m.history > 299_000, "rows above: {}", m.history);
    // Copy rows 0..2 by absolute number: from the cold tier.
    let first = m.abs_row(0);
    v.send(&Msg::Copy {
        request: 7,
        session: id,
        span: ferma_proto::Span { from_row: first, from_col: 0, to_row: first + 2, to_col: 59, rect: false },
    })
    .unwrap();
    let text = loop {
        match v.recv().unwrap() {
            Msg::Text { request: 7, utf8 } => break utf8.to_string(),
            Msg::Screen(_) => v.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    for (i, l) in lines.iter().enumerate() {
        assert!(l.starts_with(&format!("line {i} of the long output ")), "{text}");
    }
    // FR-HIS-5: the files go with the session (the daemon's own folder may stay).
    c.send(&Msg::Kill { session: id }).unwrap();
    wait_for("the history files to go", Duration::from_secs(10), || files_under(&cache) == 0);
}

#[test]
fn resizing_to_the_same_size_sends_nothing() {
    // Review: a client that asked again for a size it could not get caused a
    // stream of full frames while idle.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "echo hi; sleep 30"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "hi");
    v.set_read_timeout(Some(Duration::from_millis(700))).unwrap();
    let mut frames = 0;
    for _ in 0..20 {
        v.send(&Msg::Resize { session: id, cols: 40, rows: 10 }).unwrap();
    }
    while let Ok(msg) = v.recv() {
        if matches!(msg, Msg::Screen(_)) {
            frames += 1;
            v.send(&Msg::FrameReady).unwrap();
        }
    }
    assert!(frames <= 1, "{frames} frames for a resize to the same size");
}

#[test]
fn deep_history_view_keeps_the_live_modes() {
    // Review: a scrolled-back view sent the scratch screen's modes, so a paste lost
    // its brackets and keys their application mode.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "printf '\\033[?2004h\\033[?1h'; seq 1 3000; echo done; sleep 60"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    v.send(&Msg::Viewport { session: id, offset: 2000 }).unwrap();
    screen_until(&mut v, &mut m, "\n");
    assert!(m.offset > 100, "the view is in warm history");
    assert!(m.modes.contains(ferma_core::Modes::BRACKETED_PASTE));
    assert!(m.modes.contains(ferma_core::Modes::APP_CURSOR));
}

#[test]
fn clear_removes_the_whole_history() {
    // Review: ED 3 (`clear`) left warm rows and broke their numbering.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &["sh", "-c", "seq 1 3000; read x; printf '\\033[H\\033[2J\\033[3J'; echo after; sleep 60"],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "3000");
    assert!(m.history > 2900);
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    screen_until(&mut v, &mut m, "after");
    wait_for("the history to be gone", Duration::from_secs(5), || {
        if let Ok(Msg::Screen(u)) = v.recv() {
            m.apply(&u).unwrap();
            v.send(&Msg::FrameReady).unwrap();
        }
        m.history < 10
    });
}

#[test]
fn shutdown_leaves_no_history_files() {
    // Review: the worker never ran before exit and files stayed forever (FR-HIS-5).
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\nwarm_mb = 1\n");
    let mut c = d.conn(ClientKind::Ctl);
    new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "awk 'BEGIN{srand(2); for(i=0;i<200000;i++) printf \"%d %08x\\n\", i, int(rand()*2147483647)}'; sleep 60",
        ],
    );
    let cache = d.dir.join("Library/Caches/Ferma/history");
    wait_for("cold files", Duration::from_secs(10), || files_under(&cache) > 0);
    c.send(&Msg::Shutdown).unwrap();
    wait_for("the files to go", Duration::from_secs(10), || files_under(&cache) == 0);
}

#[test]
fn bad_requests_get_errors() {
    // Review: unknown session input, a client-set exit status, a huge argv count.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let expect_error = |c: &mut Conn| match c.recv().unwrap() {
        Msg::Error { .. } => {}
        other => panic!("{other:?}"),
    };
    c.send(&Msg::Input { session: 999, bytes: b"x" }).unwrap();
    expect_error(&mut c);
    c.send(&Msg::SetStatus { session: 999, status: Status::Exited, message: "", parts: 1, who: "", agents: "?" })
        .unwrap();
    expect_error(&mut c);
    let started = Instant::now();
    c.send(&Msg::New { cwd: "", name: "", argv: ferma_proto::List { count: u32::MAX, data: &[] }, cols: 10, rows: 5 })
        .unwrap();
    expect_error(&mut c);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(list(&mut c).is_empty(), "no session was started");
}

fn files_under(dir: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries.flatten().map(|e| if e.path().is_dir() { files_under(&e.path()) } else { 1 }).sum()
}

fn footprint(c: &mut Conn) -> u64 {
    c.send(&Msg::Stats).unwrap();
    loop {
        if let Msg::Counters(l) = c.recv().unwrap() {
            return l.counters().map(Result::unwrap).find(|(k, _)| *k == "daemon.footprint_bytes").unwrap().1;
        }
    }
}

fn open_fds(pid: u32) -> usize {
    let out = Command::new("lsof").args(["-p", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count()
}

fn children(pid: u32) -> usize {
    let out = Command::new("pgrep").args(["-P", &pid.to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count()
}

/// AT-8, NFR-REL-4: run with
/// `cargo test -p ferma-daemon --release --test daemon -- --ignored --nocapture`.
#[test]
#[ignore = "acceptance run, about a minute"]
fn thousand_sessions_leave_no_trace() {
    let d = Daemon::start(&["--kill-grace", "0.5"]);
    let mut c = d.conn(ClientKind::Ctl);
    let cycle = |c: &mut Conn| {
        let id = new_session(c, &["sh", "-c", "echo hi; sleep 30"]);
        c.send(&Msg::Kill { session: id }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    for _ in 0..20 {
        cycle(&mut c);
    }
    wait_for("warm-up sessions to go", Duration::from_secs(10), || children(d.pid()) == 0);
    let (fds0, procs0, mem0) = (open_fds(d.pid()), children(d.pid()), footprint(&mut c));
    for i in 0..1000 {
        cycle(&mut c);
        if i % 100 == 99 {
            eprintln!("{} cycles, {} child processes", i + 1, children(d.pid()));
        }
    }
    wait_for("all sessions to go", Duration::from_secs(20), || children(d.pid()) == 0);
    let (fds1, procs1, mem1) = (open_fds(d.pid()), children(d.pid()), footprint(&mut c));
    eprintln!("descriptors {fds0} -> {fds1}, child processes {procs0} -> {procs1}, footprint {mem0} -> {mem1}");
    assert_eq!(fds1, fds0, "descriptors leak");
    assert_eq!(procs1, procs0, "processes leak");
    // Allocator caches may keep a little; a leak of 1000 sessions would be megabytes.
    assert!(mem1 <= mem0 + 512 * 1024, "footprint grew from {mem0} to {mem1}");
}

/// AT-7, NFR-IDLE-1: 10 idle shells, the daemon must not wake up.
/// `FERMA_IDLE_SECS=600 cargo test -p ferma-daemon --release --test daemon idle -- --ignored --nocapture`
#[test]
#[ignore = "acceptance run, minutes"]
fn idle_sessions_do_not_wake_the_daemon() {
    let secs: u64 = std::env::var("FERMA_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    for _ in 0..10 {
        new_session(&mut c, &[]);
    }
    // Let the shells print their prompts and the idle deadlines pass.
    std::thread::sleep(Duration::from_secs(8));
    let wakeups = |c: &mut Conn| -> u64 {
        c.send(&Msg::Stats).unwrap();
        loop {
            if let Msg::Counters(l) = c.recv().unwrap() {
                return l.counters().map(Result::unwrap).find(|(k, _)| *k == "daemon.wakeups").unwrap().1;
            }
        }
    };
    let w0 = wakeups(&mut c);
    std::thread::sleep(Duration::from_secs(secs));
    let w1 = wakeups(&mut c);
    // Each Stats request itself wakes the daemon once.
    eprintln!("wakeups in {secs} s: {}", w1 - w0 - 1);
    assert!(w1 - w0 <= 2, "{} wakeups in {secs} s", w1 - w0);
}

fn counter(c: &mut Conn, name: &str) -> u64 {
    c.send(&Msg::Stats).unwrap();
    loop {
        if let Msg::Counters(l) = c.recv().unwrap() {
            return l.counters().map(Result::unwrap).find(|(k, _)| *k == name).map_or(0, |(_, v)| v);
        }
    }
}

#[test]
fn a_bell_flood_in_a_background_tab_keeps_the_window_connected() {
    // Review: every BEL was its own event; a window could not keep up and was dropped.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let _front = new_session(&mut c, &["sh", "-c", "sleep 60"]);
    let flood = new_session(&mut c, &["sh", "-c", "yes \"$(printf '\\007')\""]);
    let (mut bells, mut events) = (0u64, 0u64);
    let end = Instant::now() + Duration::from_secs(3);
    w.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    while Instant::now() < end {
        match w.recv() {
            Ok(Msg::SessionEvent { session, event: Event::Bell }) if session == flood => bells += 1,
            Ok(Msg::SessionEvent { .. }) => events += 1,
            Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("the window lost its connection: {e}"),
        }
    }
    let output = counter(&mut c, "output.bytes");
    assert!(output > 1 << 20, "the flood ran ({output} bytes)");
    // One event per read pass at most, not one per BEL byte.
    assert!(bells * 1024 < output, "{bells} bell events for {output} bytes of output ({events} other events)");
    w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    w.send(&Msg::List).unwrap();
    loop {
        match w.recv() {
            Ok(Msg::Sessions(_)) => break,
            Ok(_) => {}
            Err(e) => panic!("the window lost its connection: {e}"),
        }
    }
}

#[test]
fn replies_to_a_program_that_never_reads_stay_bounded() {
    // Review, NFR-MEM-3: DA queries without reading the answers must not grow memory.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "stty raw -echo; yes \"$(printf '\\033[c')\""]);
    wait_for("a lot of queries", Duration::from_secs(20), || counter(&mut c, "output.bytes") > 16 << 20);
    let queued = counter(&mut c, &format!("session.{id}.input_queued_bytes"));
    assert!(queued <= 2 << 20, "{queued} bytes of replies queued");
}

#[test]
fn a_light_theme_reports_a_light_background() {
    // FR-VT-6, FR-CFG-2: programs ask the background colour to pick theirs.
    let d = Daemon::start_with(&[], "theme = \"light\"\n");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &["sh", "-c", "stty raw -echo; printf '\\033]11;?\\007'; head -c 24 | tr -dc 'a-z0-9:/'; echo; sleep 30"],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "rgb:fafa/fafa/fafa");
}

#[test]
fn settings_reload_reaches_running_and_new_sessions() {
    // FR-CFG-3: the window saved the settings; a running program sees the new
    // background, a new tab starts with the new default command.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let go = d.dir.join("go");
    let script = format!(
        "stty raw -echo; while [ ! -f {} ]; do sleep 0.05; done; printf '\\033]11;?\\007'; head -c 24 | tr -dc 'a-z0-9:/'; echo; sleep 30",
        go.display()
    );
    let id = new_session(&mut c, &["sh", "-c", &script]);
    std::fs::write(
        d.dir.join("config.toml"),
        "theme = \"light\"\ncommand = [\"sh\", \"-c\", \"echo from-the-settings; sleep 30\"]\n",
    )
    .unwrap();
    c.send(&Msg::ReloadSettings).unwrap();
    // Messages of one connection are handled in order: the reload is done once List is answered.
    c.send(&Msg::List).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Sessions(_)) {}
    std::fs::write(&go, "").unwrap();
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "rgb:fafa/fafa/fafa");
    let fresh = new_session(&mut c, &[]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: fresh, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "from-the-settings");
}

#[test]
fn the_system_theme_answers_with_the_appearance_the_window_reports() {
    // FR-CFG-4: theme = "system"; the window tells fermad the appearance.
    let d = Daemon::start_with(&[], "theme = \"system\"\n");
    let mut c = d.conn(ClientKind::Ctl);
    let go = d.dir.join("go");
    let script = format!(
        "stty raw -echo; while [ ! -f {} ]; do sleep 0.05; done; printf '\\033]11;?\\007'; head -c 24 | tr -dc 'a-z0-9:/'; echo; sleep 30",
        go.display()
    );
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::Appearance { dark: false }).unwrap();
    // Messages of one connection are handled in order; List on the same one proves the change is in.
    w.send(&Msg::List).unwrap();
    while !matches!(w.recv().unwrap(), Msg::Sessions(_)) {}
    std::fs::write(&go, "").unwrap();
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "rgb:fafa/fafa/fafa");
}

type WinState = (u32, u32, u16, Vec<u32>);

/// The next WindowState: window id, active tab, unclaimed windows, tabs.
fn win_state(c: &mut Conn) -> WinState {
    loop {
        if let Msg::WindowState { window, active, unclaimed, tabs, .. } = c.recv().unwrap() {
            return (window, active, unclaimed, tabs.sessions().map(|s| s.unwrap().id).collect());
        }
    }
}

fn win_state_until(c: &mut Conn, ok: impl Fn(&WinState) -> bool) -> WinState {
    loop {
        let s = win_state(c);
        if ok(&s) {
            return s;
        }
    }
}

fn attach(d: &Daemon, adopt: u32) -> (Conn, WinState) {
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt, cols: 40, rows: 10 }).unwrap();
    let s = win_state(&mut w);
    (w, s)
}

#[test]
fn windows_have_their_own_tabs_and_tabs_move_between_them() {
    // FR-WIN-4.
    let d = Daemon::start(&[]);
    let (mut a, (wa, _, _, ta)) = attach(&d, 0);
    let (mut b, (wb, _, _, tb)) = attach(&d, 0);
    assert_ne!(wa, wb);
    assert_eq!((ta.len(), tb.len()), (1, 1), "each new window gets its own shell");
    assert_ne!(ta[0], tb[0]);
    // A tab dragged from window A to the front of window B.
    a.send(&Msg::TabToWindow { session: ta[0], window: wb, index: 0 }).unwrap();
    let (_, active, _, moved) = win_state_until(&mut b, |s| s.3.len() == 2);
    assert_eq!(moved, vec![ta[0], tb[0]]);
    assert_eq!(active, ta[0], "the moved tab is in front");
    win_state_until(&mut a, |s| s.3.is_empty());
    // A new window around a tab of B.
    let (mut c, (wc, active, _, tc)) = attach(&d, tb[0]);
    assert_eq!((tc, active), (vec![tb[0]], tb[0]));
    win_state_until(&mut b, |s| s.3 == vec![ta[0]]);
    // Closing that window ends no session: its tab goes back to B.
    c.send(&Msg::WindowClose { into: wb }).unwrap();
    let (_, _, _, back) = win_state_until(&mut b, |s| s.3.len() == 2);
    assert_eq!(back, vec![ta[0], tb[0]]);
    let mut ctl = d.conn(ClientKind::Ctl);
    ctl.send(&Msg::List).unwrap();
    let Msg::Sessions(list) = ctl.recv().unwrap() else { panic!() };
    assert_eq!(list.sessions().count(), 2, "window {wc} closed without killing anything");
}

#[test]
fn a_window_that_takes_the_tabs_of_another_hears_when_it_has_them() {
    // FR-WIN-4, FR-TAB-4: Merge All Windows. The window that closes says so on its own connection, the
    // one that stays asks for its tabs too: whichever comes first, the answer has them all.
    let d = Daemon::start(&[]);
    for closes_first in [true, false] {
        let (mut a, (wa, front, _, mut all)) = attach(&d, 0);
        let (mut b, (wb, _, _, tb)) = attach(&d, 0);
        all.extend(&tb);
        if closes_first {
            b.send(&Msg::WindowClose { into: wa }).unwrap();
            win_state_until(&mut a, |s| s.3 == all);
        }
        a.send(&Msg::TabsFrom { window: wb }).unwrap();
        // Its own, and one that is not there: nothing moves.
        a.send(&Msg::TabsFrom { window: wa }).unwrap();
        a.send(&Msg::TabsFrom { window: 999 }).unwrap();
        a.send(&Msg::TabsAsked { n: 1 }).unwrap();
        loop {
            if let Msg::WindowState { active, asked: 1, tabs, .. } = a.recv().unwrap() {
                let ids: Vec<u32> = tabs.sessions().map(|t| t.unwrap().id).collect();
                assert_eq!((ids, active), (all.clone(), front), "the tab in front stays there");
                break;
            }
        }
        if !closes_first {
            // Its own word comes late: they stay where they are.
            b.send(&Msg::WindowClose { into: wa }).unwrap();
            a.send(&Msg::TabsAsked { n: 2 }).unwrap();
            win_state_until(&mut a, |s| s.3 == all);
        }
        // Both windows go, for the next round to begin with none.
        for id in all {
            a.send(&Msg::TabClose { session: id, force: true }).unwrap();
        }
        win_state_until(&mut a, |s| s.3.is_empty());
    }
}

#[test]
fn a_window_hears_which_request_was_not_done() {
    // FR-TAB-4, review: an error or a question may be about something else, and what was typed for a tab
    // that came was let go.
    let d = Daemon::start(&[]);
    let (mut w, (_, shell, ..)) = attach(&d, 0);
    let mut argv = ListBuf::default();
    ["sleep", "60"].iter().for_each(|a| argv.push_str(a));
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: "", argv: argv.as_list() }).unwrap();
    let (_, busy, ..) = win_state_until(&mut w, |s| s.1 != shell);
    let none = ListBuf::default();
    let asks = [
        (Msg::TabReopen { cols: 40, rows: 10 }, true),
        (Msg::TabActivate { session: shell }, false),
        (Msg::TabClose { session: busy, force: false }, true),
        (Msg::CloseOthers { session: shell, force: false, asked: none.as_list() }, true),
        (Msg::TabMove { session: busy, index: 0 }, false),
    ];
    for (n, (m, refused)) in (1..).zip(asks) {
        w.send(&Msg::CopyLastOutput { request: 1, session: 999 }).unwrap();
        w.send(&m).unwrap();
        w.send(&Msg::TabsAsked { n }).unwrap();
        let mut heard = Vec::new();
        loop {
            match w.recv().unwrap() {
                Msg::TabsRefused { n } => heard.push(n),
                Msg::WindowState { asked, .. } if asked == n => break,
                _ => {}
            }
        }
        assert_eq!(heard, if refused { vec![n] } else { vec![] }, "{m:?}");
    }
}

#[test]
fn the_list_that_names_a_tab_comes_before_its_screen() {
    // FR-TAB-4, review: a window far behind (a long output copied) gets the list later. The screen of
    // the tab in front did not wait for it: the window took it for one of a tab no longer shown, and
    // what was typed for that tab waited for a screen that never came.
    let d = Daemon::start(&[]);
    let (mut w, (_, shell, ..)) = attach(&d, 0);
    let print = "awk 'BEGIN{for(i=0;i<40000;i++) printf \"%060d\\n\", i}'; echo done; sleep 60";
    let mut argv = ListBuf::default();
    ["sh", "-c", print].iter().for_each(|a| argv.push_str(a));
    w.send(&Msg::TabNewWith { cols: 60, rows: 10, cwd: "", argv: argv.as_list() }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut w, &mut m, "done");
    let id = m.session;
    let all = ferma_proto::Span { from_row: 0, from_col: 0, to_row: m.abs_row(9), to_col: 59, rect: false };
    w.send(&Msg::FrameReady).unwrap();
    w.send(&Msg::Copy { request: 1, session: id, span: all }).unwrap();
    w.send(&Msg::TabActivate { session: shell }).unwrap();
    // fermad has done it all before anything is read here.
    let mut c = d.conn(ClientKind::Ctl);
    (0..3).for_each(|_| drop(list(&mut c)));
    let (mut copied, mut named) = (0, false);
    loop {
        match w.recv().unwrap() {
            Msg::Text { utf8, .. } => copied = utf8.len(),
            Msg::WindowState { active, .. } => named = active == shell,
            Msg::Screen(u) if u.session == shell => break,
            _ => {}
        }
    }
    assert!(copied > 2 << 20, "far behind: {copied}");
    assert!(named, "its screen came first");
}

#[test]
fn every_window_comes_back_after_the_app_quits() {
    // FR-WIN-4, FR-TAB-9: the app quits with two windows and finds both again.
    let d = Daemon::start(&[]);
    let (a, (_, _, _, ta)) = attach(&d, 0);
    let (b, (_, _, _, tb)) = attach(&d, 0);
    drop((a, b));
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the windows to go", Duration::from_secs(5), || counter(&mut ctl, "daemon.clients") == 1);
    let (_a2, (_, _, unclaimed, ta2)) = attach(&d, 0);
    assert_eq!(ta2, ta);
    assert_eq!(unclaimed, 1, "the app learns that one more window waits");
    let (_b2, (_, _, unclaimed, tb2)) = attach(&d, 0);
    assert_eq!(tb2, tb);
    assert_eq!(unclaimed, 0);
}

#[test]
fn focus_brings_forward_only_the_window_that_has_the_tab() {
    // FR-WIN-4, FR-CLI-4: `fermactl focus` or a notification click.
    let d = Daemon::start(&[]);
    let (mut a, _) = attach(&d, 0);
    let (mut b, (_, _, _, tb)) = attach(&d, 0);
    let mut ctl = d.conn(ClientKind::Ctl);
    ctl.send(&Msg::Focus { session: tb[0] }).unwrap();
    assert!(matches!(ctl.recv().unwrap(), Msg::Done));
    let focus = |c: &mut Conn, within: Duration| {
        c.set_read_timeout(Some(within)).unwrap();
        let end = Instant::now() + within;
        while Instant::now() < end {
            match c.recv() {
                Ok(Msg::SessionEvent { event: Event::Focus, .. }) => return true,
                Ok(Msg::Screen(_)) => c.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    };
    assert!(focus(&mut b, Duration::from_secs(5)));
    assert!(!focus(&mut a, Duration::from_millis(500)), "the other window stays where it is");
}

#[test]
fn closing_the_only_window_keeps_its_tabs() {
    // FR-WIN-3, FR-WIN-4: with no other window to take them, the tabs wait for the next start.
    let d = Daemon::start(&[]);
    let (mut a, (_, _, _, ta)) = attach(&d, 0);
    a.send(&Msg::WindowClose { into: 0 }).unwrap();
    drop(a);
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the window to go", Duration::from_secs(5), || counter(&mut ctl, "daemon.clients") == 1);
    let (_again, (_, _, _, back)) = attach(&d, 0);
    assert_eq!(back, ta);
}

#[test]
fn a_window_switches_only_among_its_own_tabs() {
    // FR-WIN-4: TabActivate for a tab of another window changes nothing.
    let d = Daemon::start(&[]);
    let (mut a, (_, _, _, ta)) = attach(&d, 0);
    let (mut b, (_, _, _, tb)) = attach(&d, 0);
    a.send(&Msg::TabActivate { session: tb[0] }).unwrap();
    a.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    let (_, active, _, tabs) = win_state_until(&mut a, |s| s.3.len() == 2);
    assert_eq!(tabs[0], ta[0]);
    assert_eq!(active, tabs[1], "the new tab is in front, not the other window's tab");
    b.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    while let Ok(m) = b.recv() {
        if let Msg::WindowState { tabs, active, .. } = m {
            let ids: Vec<u32> = tabs.sessions().map(|s| s.unwrap().id).collect();
            assert_eq!((ids, active), (tb.clone(), tb[0]), "window B keeps its tab");
        }
    }
}

#[test]
fn a_window_hears_which_of_its_requests_the_tab_list_has_done() {
    // FR-TAB-4: it asks for tabs faster than it is answered; also when a request changed nothing.
    // No tab turns idle meanwhile: the list told for that would pass for an answer.
    let d = Daemon::start_with(&[], "[session]\nidle_after = 3600\n");
    let (mut w, (_, _, _, first)) = attach(&d, 0);
    let (mut other, _) = attach(&d, 0);
    // The tab lists until the one that has done `n`: nothing but `active` of each.
    fn until(w: &mut Conn, n: u32) -> Vec<(u32, u32)> {
        let mut got = Vec::new();
        loop {
            if let Msg::WindowState { active, asked, .. } = w.recv().unwrap() {
                got.push((asked, active));
                assert!(asked <= n, "{got:?}");
                if asked == n {
                    return got;
                }
            }
        }
    }
    w.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    w.send(&Msg::TabsAsked { n: 1 }).unwrap();
    let new = until(&mut w, 1).last().unwrap().1;
    assert_ne!(new, first[0]);
    for n in 2..=41 {
        w.send(&Msg::TabActivate { session: if n % 2 == 0 { first[0] } else { new } }).unwrap();
        w.send(&Msg::TabsAsked { n }).unwrap();
    }
    for (asked, active) in until(&mut w, 41) {
        // A list may come between a request and its number: it is ahead of it then, never behind.
        let (at, next) = if asked % 2 == 0 { (first[0], new) } else { (new, first[0]) };
        assert!(active == at || active == next && asked < 41, "{asked}: {active}");
    }
    // Nothing to reopen, no such tab: an answer all the same, when nothing else is told any more.
    w.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    while w.recv().is_ok() {}
    w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    w.send(&Msg::TabReopen { cols: 40, rows: 10 }).unwrap();
    w.send(&Msg::TabsAsked { n: 42 }).unwrap();
    assert_eq!(until(&mut w, 42), [(42, new)]);
    w.send(&Msg::TabActivate { session: 999 }).unwrap();
    w.send(&Msg::TabsAsked { n: 43 }).unwrap();
    assert_eq!(until(&mut w, 43), [(43, new)]);
    // Another window has its own count.
    other.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    other.send(&Msg::TabsAsked { n: 1 }).unwrap();
    until(&mut other, 1);
}

#[test]
fn fermactl_new_goes_to_the_window_used_last() {
    // FR-WIN-4, FR-CLI-2.
    let d = Daemon::start(&[]);
    let (mut a, (_, _, _, ta)) = attach(&d, 0);
    let (mut b, _) = attach(&d, 0);
    let mut ctl = d.conn(ClientKind::Ctl);
    let first = new_session(&mut ctl, &["sh", "-c", "sleep 30"]);
    win_state_until(&mut b, |s| s.3.contains(&first));
    a.send(&Msg::TabActivate { session: ta[0] }).unwrap();
    // Messages of one connection are handled in order: the activation is in once List is answered.
    a.send(&Msg::List).unwrap();
    while !matches!(a.recv().unwrap(), Msg::Sessions(_)) {}
    let second = new_session(&mut ctl, &["sh", "-c", "sleep 30"]);
    win_state_until(&mut a, |s| s.3.contains(&second));
}

#[test]
fn focus_brings_a_tab_of_an_unshown_window_into_a_shown_one() {
    // FR-WIN-4: `fermactl focus` on a tab whose window no client shows.
    let d = Daemon::start(&[]);
    let (mut a, _) = attach(&d, 0);
    let (b, (_, _, _, tb)) = attach(&d, 0);
    drop(b);
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("window B to go", Duration::from_secs(5), || counter(&mut ctl, "daemon.clients") == 2);
    ctl.send(&Msg::Focus { session: tb[0] }).unwrap();
    assert!(matches!(ctl.recv().unwrap(), Msg::Done));
    let (_, active, unclaimed, _) = win_state_until(&mut a, |s| s.3.contains(&tb[0]));
    assert_eq!((active, unclaimed), (tb[0], 0));
}

#[test]
fn a_session_lives_on_after_a_panic_with_its_settings() {
    // ADR-0007, invariant 6: a panic while parsing resets the screen of that session
    // only; the session keeps running with its settings (here: the light theme).
    let d = Daemon::start_env(&[], "theme = \"light\"\n", &[("FERMA_TEST_PANIC", "boom-for-the-test")]);
    let mut c = d.conn(ClientKind::Ctl);
    let go = d.dir.join("go");
    let script = format!(
        "stty raw -echo; printf boom-for-the-test; while [ ! -f {} ]; do sleep 0.05; done; printf '\\033]11;?\\007'; head -c 24 | tr -dc 'a-z0-9:/'; echo; sleep 30",
        go.display()
    );
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let calm = new_session(&mut c, &["sh", "-c", "echo calm-neighbour; sleep 30"]);
    wait_for("the panic", Duration::from_secs(10), || counter(&mut c, "daemon.panics") == 1);
    std::fs::write(&go, "").unwrap();
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    let screen = screen_until(&mut v, &mut m, "rgb:fafa/fafa/fafa");
    assert!(screen.contains("the screen was reset"), "{screen}");
    let mut w = d.conn(ClientKind::Attach);
    w.send(&Msg::Attach { session: calm, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut w, &mut m, "calm-neighbour");
    assert_eq!(counter(&mut c, "daemon.panics"), 1, "the neighbour never panicked");
}

#[test]
fn a_paste_piece_is_answered_once_the_program_has_it() {
    // FR-IN-6: the window sends the next piece only after PasteTaken, so Ctrl+C can stop the rest.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let reader = new_session(&mut c, &["sh", "-c", "stty raw -echo; cat > /dev/null"]);
    let stuck = new_session(&mut c, &["sh", "-c", "stty raw -echo; sleep 60"]);
    std::thread::sleep(Duration::from_millis(300));
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let piece = vec![b'x'; 64 * 1024];
    let taken = |w: &mut Conn, session: u32, within: Duration| {
        w.set_read_timeout(Some(within)).unwrap();
        let end = Instant::now() + within;
        while Instant::now() < end {
            match w.recv() {
                Ok(Msg::PasteTaken { session: s }) if s == session => return true,
                Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    };
    w.send(&Msg::Paste { session: reader, bytes: &piece }).unwrap();
    assert!(taken(&mut w, reader, Duration::from_secs(5)), "a reading program takes the piece");
    w.send(&Msg::Paste { session: stuck, bytes: &piece }).unwrap();
    assert!(!taken(&mut w, stuck, Duration::from_secs(1)), "the piece is not taken while the program does not read");
    c.send(&Msg::Kill { session: stuck }).unwrap();
    assert!(taken(&mut w, stuck, Duration::from_secs(5)), "closing the session releases the paste");
}

#[test]
fn a_session_finds_the_programs_of_ferma_by_name() {
    // FR-SES-3: the folder of fermad (in Ferma.app, the one of fermactl) ends the PATH of a
    // session, so agent hooks and the bash line of command marks call fermactl by name in
    // any tab without the user adding it.
    let d = Daemon::start(&[]);
    let dir = std::path::Path::new(env!("CARGO_BIN_EXE_fermad")).parent().unwrap().to_str().unwrap().to_string();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/sh", "-c", "echo \"last=${PATH##*:}=\"; sleep 30"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 300, rows: 6 }).unwrap();
    let mut m = Mirror::default();
    let text = screen_until(&mut v, &mut m, "last=");
    assert!(text.contains(&format!("last={dir}=")), "{dir}\n{text}");
}

#[test]
fn new_session_names_lose_control_characters() {
    // Review: `fermactl new --name` stored the name as is, unlike rename.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let mut l = ListBuf::default();
    l.push_str("sleep");
    l.push_str("30");
    c.send(&Msg::New { cwd: "/tmp", name: "a\u{1b}]0;x\u{7}b", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Created { .. }) {}
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            let s = l.sessions().next().unwrap().unwrap();
            assert_eq!(s.name, "a]0;xb");
            break;
        }
    }
}

#[test]
fn the_warm_budget_of_all_sessions_holds_without_disk() {
    // FR-HIS-3, FR-HIS-4: without disk the oldest rows go instead.
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 4\nwarm_total_mb = 4\ndisk = false\n");
    let mut c = d.conn(ClientKind::Ctl);
    let ids: Vec<u32> = (0..3)
        .map(|_| new_session(&mut c, &["sh", "-c", "head -c 3000000 /dev/urandom | od -vAn -tx1; sleep 60"]))
        .collect();
    wait_for("the output", Duration::from_secs(60), || counter(&mut c, "output.bytes") > 3 * 9_000_000);
    std::thread::sleep(Duration::from_millis(500));
    let warm = counter(&mut c, "memory.warm_bytes");
    assert!(warm <= (4 << 20) + (512 << 10), "warm tier of all sessions {warm} over 4 MiB");
    for id in ids {
        assert!(counter(&mut c, &format!("session.{id}.warm_bytes")) > 0, "every session keeps some history");
    }
}

#[test]
fn a_bell_flood_does_not_resend_the_tab_list() {
    // Review: every pass with a BEL sent the whole tab list again; with many tabs
    // that alone outran the window.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    for _ in 0..20 {
        new_session(&mut c, &["sh", "-c", "sleep 60"]);
    }
    new_session(&mut c, &["sh", "-c", "yes \"$(printf '\\007')\""]);
    let mut states = 0u64;
    let end = Instant::now() + Duration::from_secs(3);
    w.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    while Instant::now() < end {
        match w.recv() {
            Ok(Msg::WindowState { .. }) => states += 1,
            Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("the window lost its connection: {e}"),
        }
    }
    assert!(counter(&mut c, "output.bytes") > 1 << 20, "the flood ran");
    assert!(states < 100, "{states} tab lists in 3 s");
}

#[test]
fn output_after_clear_in_the_same_read_stays_in_history() {
    // Review round 2: ED 3 dropped what followed it in the same 64 KiB read. The
    // output comes from a file through cat, so it arrives in big reads.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &["sh", "-c", "f=$(mktemp); { printf 'x\\n\\033[3J'; seq 30000; } > $f; cat $f; rm -f $f; sleep 60"],
    );
    let key = format!("session.{id}.rows_above");
    let mut above = 0;
    let end = Instant::now() + Duration::from_secs(20);
    while above < 29_980 && Instant::now() < end {
        above = counter(&mut c, &key);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(above >= 29_980, "{above} rows above the screen, expected about 30000");
}

#[test]
fn clearing_under_a_full_screen_program_clears_the_whole_history() {
    // FR-IN-9, review round 3: Cmd+K while vim or less runs left the recent rows.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "seq 100; printf '\\033[?1049h'; echo on-the-alternate-screen; read x; printf '\\033[?1049l'; echo back; sleep 60",
        ],
    );
    let key = format!("session.{id}.rows_above");
    wait_for("history rows", Duration::from_secs(10), || counter(&mut c, &key) >= 80);
    // Cmd+K must come while the full-screen program is shown: on the primary screen
    // it rightly clears that screen too.
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "on-the-alternate-screen");
    c.send(&Msg::ClearHistory { session: id }).unwrap();
    wait_for("the history to go", Duration::from_secs(5), || counter(&mut c, &key) == 0);
    // Leaving the full-screen program shows the primary screen as it was, and
    // the cleared rows do not come back as history.
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    let screen = screen_until(&mut v, &mut m, "back");
    assert!(screen.contains("100"), "the primary screen survived: {screen}");
    assert!(counter(&mut c, &key) < 10, "cleared rows came back: {}", counter(&mut c, &key));
}

#[test]
fn a_quiet_session_gives_its_spare_history_buffers_back_whatever_its_status() {
    // Review: spare history buffers went back only through the idle heuristic, so a
    // session whose status an agent sets kept them for good (NFR-MEM-4).
    let d = Daemon::start(&["--idle-after", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "read x; head -c 12000000 /dev/urandom | base64; sleep 30"]);
    c.send(&Msg::SetStatus { session: id, status: Status::Working, message: "", parts: 1, who: "", agents: "?" })
        .unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    let spare = |c: &mut Conn| counter(c, "memory.history_spare_bytes");
    wait_for("spare buffers while the output streams", Duration::from_secs(10), || spare(&mut c) > 0);
    wait_for("spare buffers given back after the silence", Duration::from_secs(10), || spare(&mut c) == 0);
}

#[test]
fn a_new_width_lays_the_lines_out_again_and_copies_them_whole() {
    // FR-VT-13: a resize lays the wrapped line out again; copied, it is one line without
    // the blank a wide character that did not fit left at the end of its row.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "stty -echo; read x; printf 'abcdefghijkl漢xyz'; sleep 30"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 13, rows: 6 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "");
    v.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    // The row the output starts on (the Enter may have been echoed before stty).
    let text = screen_until(&mut v, &mut m, "xyz");
    let top = text.lines().position(|l| l == "abcdefghijkl").expect("the first row") as u64;
    assert!(text.contains("abcdefghijkl\n漢xyz"), "{text:?}");
    let whole = "abcdefghijkl漢xyz";
    assert_eq!(copy_rows(&mut v, id, top, top + 1), whole);
    v.send(&Msg::Resize { session: id, cols: 20, rows: 6 }).unwrap();
    let text = screen_until(&mut v, &mut m, whole);
    assert!(text.lines().any(|l| l == whole), "{text:?}");
    v.send(&Msg::Resize { session: id, cols: 6, rows: 6 }).unwrap();
    let text = screen_until(&mut v, &mut m, "ghijkl");
    assert!(text.contains("abcdef\nghijkl\n漢xyz"), "{text:?}");
    assert_eq!(copy_rows(&mut v, id, top, top + 2), whole);
}

#[test]
fn the_padding_of_a_wide_character_is_not_copied_from_the_warm_tier_either() {
    // Review of FR-VT-13: in the warm tier the padding is kept as a blank when it has a
    // colour; copying the wrapped line must not turn it into a space.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "stty -echo; read x; printf '\\033[31mabcdefghijkl漢\\033[0mxyz\\nabcdefghijk 漢xyz\\n'; seq 1 150; sleep 30",
        ],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 13, rows: 6 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "");
    v.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    screen_until(&mut v, &mut m, "150");
    let copied = copy_rows(&mut v, id, 0, 5);
    assert!(copied.contains("abcdefghijkl漢xyz\n"), "{copied:?}");
    // A space typed before the wide character stays (review: it was taken for padding).
    assert!(copied.contains("abcdefghijk 漢xyz\n"), "{copied:?}");
}

fn copy_rows(v: &mut Conn, session: u32, from: u64, to: u64) -> String {
    v.send(&Msg::Copy {
        request: 9,
        session,
        span: ferma_proto::Span { from_row: from, from_col: 0, to_row: to, to_col: 59, rect: false },
    })
    .unwrap();
    loop {
        match v.recv().unwrap() {
            Msg::Text { request: 9, utf8 } => break utf8.to_string(),
            Msg::Screen(_) => v.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

#[test]
fn an_upgrade_keeps_every_session_running() {
    // FR-SES-10: a new fermad takes every session over without stopping it. The same
    // process, the same programs, the same screen, history down to the disk, input
    // that still arrives, exit codes after the hand-over and the tabs of the windows.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\nwarm_mb = 1\n");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "awk 'BEGIN{srand(1); for(i=0;i<120000;i++) printf \"line %d of the long output %08x\\n\", i, int(rand()*2147483647)}'; echo ready; while read x; do echo got $x; done",
        ],
    );
    let quits = new_session(&mut c, &["sh", "-c", "read x; exit 7"]);
    // Input still queued in fermad when it hands over: the program reads it only later.
    let slow = new_session(
        &mut c,
        &["sh", "-c", "stty raw -echo; echo armed; sleep 3; head -c 60000 | wc -c | tr -d ' '; sleep 60"],
    );
    let mut s = d.conn(ClientKind::Attach);
    s.send(&Msg::Attach { session: slow, cols: 60, rows: 10 }).unwrap();
    screen_until(&mut s, &mut Mirror::default(), "armed");
    drop(s);
    c.send(&Msg::Input { session: slow, bytes: &[b'x'; 60_000] }).unwrap();
    let windows = |c: &mut Conn| -> Vec<u32> {
        loop {
            if let Msg::WindowState { tabs, .. } = c.recv().unwrap() {
                return tabs.sessions().map(|s| s.unwrap().id).collect();
            }
        }
    };
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 60, rows: 10 }).unwrap();
    w.send(&Msg::TabMove { session: quits, index: 0 }).unwrap();
    let mut tabs = windows(&mut w);
    while tabs.first() != Some(&quits) {
        tabs = windows(&mut w);
    }
    drop(w);

    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    let screen = screen_until(&mut v, &mut m, "ready");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    wait_for("cold segment files", Duration::from_secs(10), || files_under(&cache) > 0);
    let oldest = copy_rows(&mut v, id, 0, 2);
    assert!(oldest.starts_with("line 0 of the long output"), "{oldest}");
    let before = list(&mut c);
    drop((v, c));

    let fermad = std::path::Path::new(env!("CARGO_BIN_EXE_fermad"));
    ferma_client::upgrade(&d.socket, fermad).expect("the hand-over");

    let mut c = d.conn(ClientKind::Ctl);
    let after = list(&mut c);
    assert_eq!(after.len(), before.len());
    for (a, b) in before.iter().zip(&after) {
        assert_eq!((a.id, a.pid), (b.id, b.pid), "the same sessions with the same programs");
        assert!(alive(b.pid), "session {} runs on", b.id);
    }
    assert!(alive(d.pid() as i32), "fermad is the same process: the exec kept it");
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    assert_eq!(screen_until(&mut v, &mut m, "ready"), screen, "the screen as it was");
    assert_eq!(copy_rows(&mut v, id, 0, 2), oldest, "history from the disk as it was");
    v.send(&Msg::Input { session: id, bytes: b"after\r" }).unwrap();
    screen_until(&mut v, &mut m, "got after");
    c.send(&Msg::Input { session: quits, bytes: b"\r" }).unwrap();
    wait_for("the exit code after the hand-over", Duration::from_secs(10), || {
        list(&mut c).iter().any(|r| r.id == quits && r.status == Status::Exited && r.exit_code == 7)
    });
    let mut s = d.conn(ClientKind::Attach);
    s.send(&Msg::Attach { session: slow, cols: 60, rows: 10 }).unwrap();
    screen_until(&mut s, &mut Mirror::default(), "60000");
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 60, rows: 10 }).unwrap();
    assert_eq!(windows(&mut w), tabs, "the tabs in their order");
}

#[test]
fn a_hand_over_to_another_program_is_refused() {
    // Review: Upgrade to something that is not a fermad (or cannot read the state)
    // ended every session; now fermad refuses and goes on.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "echo alive; sleep 60"]);
    let err = ferma_client::upgrade(&d.socket, std::path::Path::new("/usr/bin/true")).unwrap_err();
    assert!(err.to_string().contains("did not happen"), "{err}");
    let mut c = d.conn(ClientKind::Ctl);
    let rows = list(&mut c);
    assert!(rows.iter().any(|r| r.id == id && alive(r.pid)), "the session runs on");
}

#[test]
fn sessions_whose_state_is_lost_go_on_blank() {
    // Review: a state the new fermad could not read left programs running unseen, with
    // their terminals leaking into new sessions. Now every session is owned, blank.
    let d = Daemon::start_env(&[], "", &[("FERMA_TEST_HANDOVER_CUT", "1")]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "stty -echo; while read x; do echo got $x; done"]);
    let before = list(&mut c);
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    let after = list(&mut c);
    assert_eq!(
        after.iter().map(|r| (r.id, r.pid)).collect::<Vec<_>>(),
        before.iter().map(|r| (r.id, r.pid)).collect::<Vec<_>>()
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 5 }).unwrap();
    v.send(&Msg::Input { session: id, bytes: b"still here\r" }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "got still here");
    // A new session gets no terminal of the old one.
    let other = new_session(&mut c, &["sh", "-c", "sleep 60"]);
    let pid = list(&mut c).into_iter().find(|r| r.id == other).unwrap().pid;
    let lsof = Command::new("lsof").args(["-p", &pid.to_string()]).output().unwrap();
    let ptys = String::from_utf8_lossy(&lsof.stdout).lines().filter(|l| l.contains("ptmx")).count();
    assert_eq!(ptys, 0, "{}", String::from_utf8_lossy(&lsof.stdout));
}

#[test]
fn an_exit_during_the_hand_over_is_not_lost() {
    // Review: a program that ended between the last reap of the old fermad and the start
    // of the new one stayed "working" for good.
    let d = Daemon::start_env(&[], "", &[("FERMA_TEST_HANDOVER_DELAY", "800")]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "read x; sleep 0.3; exit 3"]);
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    wait_for("the exit code", Duration::from_secs(5), || {
        list(&mut c).iter().any(|r| r.id == id && r.status == Status::Exited && r.exit_code == 3)
    });
}

#[test]
fn a_smaller_hot_history_keeps_the_rows_in_the_warm_tier() {
    // Review: rows above a smaller hot history of the new fermad were lost.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 1000\n");
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "seq 1 1500; echo seq-done; sleep 60"]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "seq-done");
    let top = m.abs_row(0) - m.history as u64;
    let wanted = |v: &mut Conn, k: u64| copy_rows(v, id, top + k, top + k).trim().to_string();
    let before: Vec<String> = [700, 1200].iter().map(|&k| wanted(&mut v, k)).collect();
    assert_eq!(before[0], "701");
    drop(v);
    std::fs::write(d.dir.join("config.toml"), "[history]\nhot_rows = 100\n").unwrap();
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "seq-done");
    let after: Vec<String> = [700, 1200].iter().map(|&k| wanted(&mut v, k)).collect();
    assert_eq!(after, before);
}

#[test]
fn a_reply_asked_for_during_the_hand_over_arrives() {
    // Review: output parsed while fermad let the parsers come to rest was not acted on:
    // the reply to a cursor position request (DSR) was dropped and the program waited.
    // A second session holding half a sequence keeps that wait going.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    new_session(&mut c, &["sh", "-c", "printf '\\033['; sleep 60"]);
    let asks = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "stty raw -echo; read -r x; sleep 0.05; printf '\\033[6n'; head -c 6 | od -c | head -1; sleep 60",
        ],
    );
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: asks, cols: 60, rows: 5 }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    c.send(&Msg::Input { session: asks, bytes: b"go\n" }).unwrap();
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: asks, cols: 60, rows: 5 }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "033   [");
}

#[test]
fn a_state_of_format_1_is_still_read() {
    // Review round 2: fermad 8d6dcb1..5cee835 hands over format 1, without the part that
    // never changes; the screens and sessions come through.
    let d = Daemon::start_env(&[], "", &[("FERMA_TEST_HANDOVER_FORMAT1", "1")]);
    let mut c = d.conn(ClientKind::Ctl);
    let a = new_session(&mut c, &["sh", "-c", "echo first-screen; sleep 60"]);
    let b = new_session(&mut c, &["sh", "-c", "echo second-screen; sleep 60"]);
    for (id, text) in [(a, "first-screen"), (b, "second-screen")] {
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 40, rows: 5 }).unwrap();
        screen_until(&mut v, &mut Mirror::default(), text);
    }
    let before: Vec<_> = list(&mut c).iter().map(|r| (r.id, r.pid)).collect();
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    assert_eq!(list(&mut c).iter().map(|r| (r.id, r.pid)).collect::<Vec<_>>(), before);
    for (id, text) in [(a, "first-screen"), (b, "second-screen")] {
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 40, rows: 5 }).unwrap();
        screen_until(&mut v, &mut Mirror::default(), text);
    }
}

#[test]
fn a_target_that_keeps_its_output_open_does_not_hold_fermad() {
    // Review round 2: --state-formats was read to the end with no deadline; a program
    // leaving a background child on its output froze fermad.
    let d = Daemon::start(&[]);
    let script = d.dir.join("lingers.sh");
    std::fs::write(&script, "#!/bin/sh\n( sleep 8 ) &\nexit 0\n").unwrap();
    Command::new("chmod").arg("+x").arg(&script).status().unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "sleep 60"]);
    let start = Instant::now();
    let err = ferma_client::upgrade(&d.socket, &script).unwrap_err();
    assert!(err.to_string().contains("did not happen"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(4), "fermad held for {:?}", start.elapsed());
    let mut c = d.conn(ClientKind::Ctl);
    assert!(list(&mut c).iter().any(|r| r.id == id));
}

#[test]
fn a_failed_exec_is_reported_and_fermad_goes_on() {
    // Review: when exec itself failed the requester waited 10 s for nothing.
    let d = Daemon::start_env(&[], "", &[("FERMA_TEST_HANDOVER_EXEC", "/nonexistent/fermad")]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "stty -echo; while read x; do echo got $x; done"]);
    let start = Instant::now();
    let err = ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).unwrap_err();
    assert!(err.to_string().contains("did not happen"), "{err}");
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 5 }).unwrap();
    v.send(&Msg::Input { session: id, bytes: b"after\n" }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "got after");
    // Its descriptors close on exec again: a new session does not get them.
    let other = new_session(&mut c, &["sh", "-c", "sleep 60"]);
    let pid = list(&mut c).into_iter().find(|r| r.id == other).unwrap().pid;
    let lsof = Command::new("lsof").args(["-p", &pid.to_string()]).output().unwrap();
    let ptys = String::from_utf8_lossy(&lsof.stdout).lines().filter(|l| l.contains("ptmx")).count();
    assert_eq!(ptys, 0, "{}", String::from_utf8_lossy(&lsof.stdout));
}

#[test]
fn no_hand_over_while_stopping() {
    // Review: an Upgrade during Shutdown handed over sessions that were being stopped.
    let d = Daemon::start(&["--kill-grace", "3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let marker = format!("sleep 1003.{}", std::process::id());
    let script = format!("trap '' HUP TERM; {marker}; sleep 5");
    new_session(&mut c, &["sh", "-c", &script]);
    wait_for("the program", Duration::from_secs(5), || !pids_of(&program(&marker)).is_empty());
    c.send(&Msg::Shutdown).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let err = ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).unwrap_err();
    assert!(err.to_string().contains("stopping"), "{err}");
}

#[test]
fn a_session_named_twice_does_not_shift_the_next() {
    // Review round 3: a repeated record was skipped half-read, so the session after it
    // was read from the wrong bytes.
    let d = Daemon::start_env(&[], "", &[("FERMA_TEST_HANDOVER_DUP", "1")]);
    let mut c = d.conn(ClientKind::Ctl);
    let a = new_session(&mut c, &["sh", "-c", "echo first-screen; sleep 60"]);
    let b = new_session(&mut c, &["sh", "-c", "stty -echo; echo second-screen; while read x; do echo got $x; done"]);
    for (id, text) in [(a, "first-screen"), (b, "second-screen")] {
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 40, rows: 5 }).unwrap();
        screen_until(&mut v, &mut Mirror::default(), text);
    }
    let before: Vec<_> = list(&mut c).iter().map(|r| (r.id, r.pid)).collect();
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    assert_eq!(list(&mut c).iter().map(|r| (r.id, r.pid)).collect::<Vec<_>>(), before);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: b, cols: 40, rows: 5 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "second-screen");
    v.send(&Msg::Input { session: b, bytes: b"after\n" }).unwrap();
    screen_until(&mut v, &mut m, "got after");
}

#[test]
fn a_failed_disk_is_told_to_the_window_and_tried_again() {
    // NFR-REL-5: the history folder cannot be written; the window hears it once, with the
    // system's words, and after the user's retry the history goes to disk again.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 1\n");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    std::fs::create_dir_all(&cache).unwrap();
    let lock = |mode: u32| {
        for e in std::fs::read_dir(&cache).unwrap().flatten() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o500);
    let mut c = d.conn(ClientKind::Ctl);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let id = new_session(
        &mut c,
        &[
            "sh",
            "-c",
            "head -c 2000000 /dev/urandom | od -vAn -tx1; read x; head -c 2000000 /dev/urandom | od -vAn -tx1; sleep 60",
        ],
    );
    let mut notices = Vec::new();
    let end = Instant::now() + Duration::from_secs(30);
    w.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    while notices.is_empty() && Instant::now() < end {
        match w.recv() {
            Ok(Msg::SessionEvent { session, event: Event::Notice { kind, detail } }) if session == id => {
                notices.push((kind, detail.to_string()));
            }
            Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("the window lost its connection: {e}"),
        }
    }
    assert!(
        matches!(notices.first(), Some((ferma_proto::Notice::HistoryDiskFailed, d)) if d.contains("ermission")),
        "{notices:?}"
    );
    assert_eq!(counter(&mut c, &format!("session.{id}.cold_bytes")), 0);
    lock(0o700);
    w.send(&Msg::RetryDisk).unwrap();
    c.send(&Msg::Input { session: id, bytes: b"\n" }).unwrap();
    let key = format!("session.{id}.cold_bytes");
    let mut cold = 0;
    let end = Instant::now() + Duration::from_secs(30);
    while cold == 0 && Instant::now() < end {
        // The window keeps reading, as a window does.
        while let Ok(m) = w.recv() {
            if let Msg::Screen(_) = m {
                w.send(&Msg::FrameReady).unwrap();
            }
        }
        cold = counter(&mut c, &key);
    }
    assert!(cold > 0, "history went to disk again after the retry");
}

#[test]
fn a_disk_failure_with_no_window_is_told_to_the_next_window() {
    // NFR-REL-5, review round 5: the failure happened while Ferma was closed (no window), and
    // the disk stayed off with nobody told. A window that attaches later hears it after its
    // tab list, until the user asks to try again.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 1\n");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    std::fs::create_dir_all(&cache).unwrap();
    let lock = |mode: u32| {
        for e in std::fs::read_dir(&cache).unwrap().flatten() {
            std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o500);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "head -c 2000000 /dev/urandom | od -vAn -tx1; sleep 60"]);
    wait_for("the output", Duration::from_secs(30), || {
        counter(&mut c, &format!("session.{id}.output_bytes")) > 5_000_000
    });
    std::thread::sleep(Duration::from_millis(500));
    let window = |d: &Daemon| {
        let mut w = d.conn(ClientKind::Window);
        w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
        w.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let (mut state_at, mut notice_at, mut n) = (None, None, 0);
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && notice_at.is_none() {
            match w.recv() {
                Ok(Msg::WindowState { .. }) => {
                    state_at.get_or_insert(n);
                }
                Ok(Msg::SessionEvent { session, event: Event::Notice { kind, .. } })
                    if session == id && kind == ferma_proto::Notice::HistoryDiskFailed =>
                {
                    notice_at = Some(n);
                }
                Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("the window lost its connection: {e}"),
            }
            n += 1;
        }
        (w, state_at, notice_at)
    };
    let (w, state_at, notice_at) = window(&d);
    assert!(notice_at.is_some(), "the window heard the failure");
    assert!(state_at.is_some() && state_at < notice_at, "after its tab list, so it knows the tab");
    drop(w);
    // Asked to try again: the next window hears nothing more.
    lock(0o700);
    let mut r = d.conn(ClientKind::Window);
    r.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    r.send(&Msg::RetryDisk).unwrap();
    // fermad reads the messages of a client in order: the answer to List comes after the retry
    // is done (a sleep of 300 ms lost this race under load now and then).
    r.send(&Msg::List).unwrap();
    while !matches!(r.recv().unwrap(), Msg::Sessions(_)) {}
    drop(r);
    let (_w, _, notice_at) = window(&d);
    assert!(notice_at.is_none(), "told again after the retry");
}

#[test]
fn a_disk_failure_goes_with_its_tab_and_ends_with_the_retry() {
    // NFR-REL-5, review round 6: a window that takes the tabs of a closed one hears their
    // disk failure; turning the disk off in the settings ends it.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 1\n");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    std::fs::create_dir_all(&cache).unwrap();
    for e in std::fs::read_dir(&cache).unwrap().flatten() {
        std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    }
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o500)).unwrap();
    let notice = |w: &mut Conn, id: u32| {
        w.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            match w.recv() {
                Ok(Msg::SessionEvent { session, event: Event::Notice { .. } }) if session == id => return true,
                Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("the window lost its connection: {e}"),
            }
        }
        false
    };
    // Window A with a quiet tab, window B with the tab whose history fails.
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    b.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let id = {
        let mut l = ListBuf::default();
        for a in ["sh", "-c", "head -c 2000000 /dev/urandom | od -vAn -tx1; sleep 60"] {
            l.push_str(a);
        }
        b.send(&Msg::New { cwd: "/tmp", name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
        loop {
            if let Ok(Msg::Created { session }) = b.recv() {
                break session;
            }
        }
    };
    assert!(notice(&mut b, id), "window B hears the failure");
    // Every window hears the first notice (it is for B's tab): A reads it all away first.
    a.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
    while let Ok(m) = a.recv() {
        if let Msg::Screen(_) = m {
            a.send(&Msg::FrameReady).unwrap();
        }
    }
    b.send(&Msg::WindowClose { into: 0 }).unwrap();
    assert!(notice(&mut a, id), "window A, which took the tab, hears it too");
    // The disk turned off in the settings: the reload answers the failure by itself (the
    // retry after it has nothing left to do; a_retry_ends_a_failure_that_came_after_the_disk_was_turned_off
    // covers the retry with the disk off).
    std::fs::write(d.dir.join("config.toml"), "[history]\nwarm_mb = 1\ndisk = false\n").unwrap();
    // From one connection, so that fermad reads the settings before the retry.
    a.send(&Msg::ReloadSettings).unwrap();
    a.send(&Msg::RetryDisk).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    // The next window takes A's tabs, the failed one among them.
    drop(a);
    std::thread::sleep(Duration::from_millis(300));
    let mut e = d.conn(ClientKind::Window);
    e.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    assert!(!notice(&mut e, id), "no failure left to tell");
}

#[test]
fn a_retry_ends_a_failure_that_came_after_the_disk_was_turned_off() {
    // Review round 7: a running tab keeps its disk budget when the settings turn the disk
    // off; its write can still fail after that. The retry answers it then too, though
    // there is no disk to try.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 1\n");
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let id = {
        let mut l = ListBuf::default();
        for a in ["sh", "-c", "read x; head -c 2000000 /dev/urandom | od -vAn -tx1; sleep 60"] {
            l.push_str(a);
        }
        w.send(&Msg::New { cwd: "/tmp", name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
        loop {
            if let Ok(Msg::Created { session }) = w.recv() {
                break session;
            }
        }
    };
    // The disk off in the settings first; the folder then cannot be written; then the output.
    std::fs::write(d.dir.join("config.toml"), "[history]\nwarm_mb = 1\ndisk = false\n").unwrap();
    w.send(&Msg::ReloadSettings).unwrap();
    let cache = d.dir.join("Library/Caches/Ferma/history");
    std::fs::create_dir_all(&cache).unwrap();
    for e in std::fs::read_dir(&cache).unwrap().flatten() {
        std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    }
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o500)).unwrap();
    w.send(&Msg::Input { session: id, bytes: b"\n" }).unwrap();
    let notice = |w: &mut Conn| {
        w.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            match w.recv() {
                Ok(Msg::SessionEvent { session, event: Event::Notice { kind, .. } })
                    if session == id && kind != ferma_proto::Notice::HistoryDropped =>
                {
                    return true;
                }
                Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("the window lost its connection: {e}"),
            }
        }
        false
    };
    assert!(notice(&mut w), "the write failed after the reload and the window heard it");
    w.send(&Msg::RetryDisk).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    drop(w);
    std::thread::sleep(Duration::from_millis(300));
    let mut next = d.conn(ClientKind::Window);
    next.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    assert!(!notice(&mut next), "answered by the retry");
}

#[test]
fn a_retry_from_one_window_is_heard_by_the_others() {
    // Review round 8: window B kept "Try the disk again" after window A had retried.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 1\n");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    std::fs::create_dir_all(&cache).unwrap();
    for e in std::fs::read_dir(&cache).unwrap().flatten() {
        std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    }
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o500)).unwrap();
    let mut a = d.conn(ClientKind::Window);
    a.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let mut b = d.conn(ClientKind::Window);
    b.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let mut l = ListBuf::default();
    for x in ["sh", "-c", "head -c 2000000 /dev/urandom | od -vAn -tx1; sleep 60"] {
        l.push_str(x);
    }
    b.send(&Msg::New { cwd: "/tmp", name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
    let wait = |w: &mut Conn, want: ferma_proto::Notice| {
        w.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            match w.recv() {
                Ok(Msg::SessionEvent { event: Event::Notice { kind, .. }, .. }) if kind == want => return true,
                Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("the window lost its connection: {e}"),
            }
        }
        false
    };
    assert!(wait(&mut b, ferma_proto::Notice::HistoryDiskFailed), "B hears the failure");
    a.send(&Msg::RetryDisk).unwrap();
    assert!(wait(&mut b, ferma_proto::Notice::HistoryDiskRetried), "B hears that it was answered");
}

#[test]
fn a_disk_failure_goes_away_with_its_tab() {
    // Review round 10: the message about a closed tab stayed, pointing at whatever tab took
    // its number. The window hears that it is answered.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "[history]\nwarm_mb = 1\n");
    let cache = d.dir.join("Library/Caches/Ferma/history");
    std::fs::create_dir_all(&cache).unwrap();
    for e in std::fs::read_dir(&cache).unwrap().flatten() {
        std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    }
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o500)).unwrap();
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let mut l = ListBuf::default();
    for x in ["sh", "-c", "head -c 2000000 /dev/urandom | od -vAn -tx1; sleep 60"] {
        l.push_str(x);
    }
    w.send(&Msg::New { cwd: "/tmp", name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
    let mut id = 0;
    let wait = |w: &mut Conn, want: ferma_proto::Notice, id: &mut u32| {
        w.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            match w.recv() {
                Ok(Msg::Created { session }) => *id = session,
                Ok(Msg::SessionEvent { session, event: Event::Notice { kind, .. } })
                    if kind == want && session == *id =>
                {
                    return true;
                }
                Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("the window lost its connection: {e}"),
            }
        }
        false
    };
    assert!(wait(&mut w, ferma_proto::Notice::HistoryDiskFailed, &mut id), "the failure is told");
    w.send(&Msg::TabClose { session: id, force: true }).unwrap();
    assert!(wait(&mut w, ferma_proto::Notice::HistoryDiskRetried, &mut id), "and goes with its tab");
}

/// What `End` answers: the work it found, or that it is done.
fn end_answer(c: &mut Conn) -> Result<(bool, bool), Vec<String>> {
    loop {
        match c.recv().unwrap() {
            Msg::ConfirmEnd { what, .. } => return Err(what.strs().map(|s| s.unwrap().to_string()).collect()),
            Msg::Ended { all, kept } => return Ok((all, kept)),
            _ => {}
        }
    }
}

/// Reads up to a `Stats` answer; true when `NoSessions` came on the way.
fn heard_no_sessions(c: &mut Conn) -> bool {
    c.send(&Msg::Stats).unwrap();
    let mut heard = false;
    loop {
        match c.recv().unwrap() {
            Msg::NoSessions => heard = true,
            Msg::Counters(_) => return heard,
            _ => {}
        }
    }
}

#[test]
fn a_job_in_the_background_is_work_too() {
    // FR-TAB-3: `cmd &` ends with its session, so closing the tab asks first.
    let d = Daemon::start(&[]);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: b"sleep 30 &\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    w.send(&Msg::TabClose { session: id, force: false }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::ConfirmClose { what, .. } => {
                assert_eq!(what, "sleep (in the background)");
                break;
            }
            Msg::SessionEvent { event: Event::Closed, .. } => panic!("closed without asking"),
            _ => {}
        }
    }
}

#[test]
fn closing_a_window_asks_about_work_and_can_keep_it_running() {
    // FR-WIN-3: the close button ends the tabs of its window; with work it asks first, and
    // "keep in background" ends only the tabs with nothing running.
    let d = Daemon::start(&[]);
    let (mut w, (_, first, _, _)) = attach(&d, 0);
    w.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    let (_, busy, _, _) = win_state_until(&mut w, |s| s.3.len() == 2);
    w.send(&Msg::Input { session: busy, bytes: b"sleep 30\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    w.send(&Msg::End { all: false, how: EndHow::Ask }).unwrap();
    assert_eq!(end_answer(&mut w), Err(vec!["sleep".to_string()]), "nothing ends before the answer");
    w.send(&Msg::End { all: false, how: EndHow::KeepBusy }).unwrap();
    assert_eq!(end_answer(&mut w), Ok((false, true)));
    let (_, _, _, left) = win_state_until(&mut w, |s| s.3.len() == 1);
    assert_eq!(left, vec![busy], "tab {first} had nothing running and ended");
    assert!(!heard_no_sessions(&mut w), "the sleep goes on");
}

#[test]
fn quitting_ends_everything_or_keeps_the_work() {
    // FR-WIN-3: Cmd+Q asks about work in any window; "keep in background" ends the rest,
    // "end" ends all, and the windows hear that no session is left.
    let d = Daemon::start(&[]);
    let (mut a, (_, idle, _, _)) = attach(&d, 0);
    let (mut b, (_, busy, _, _)) = attach(&d, 0);
    b.send(&Msg::Input { session: busy, bytes: b"sleep 30\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    a.send(&Msg::End { all: true, how: EndHow::Ask }).unwrap();
    assert_eq!(end_answer(&mut a), Err(vec!["sleep".to_string()]));
    a.send(&Msg::End { all: true, how: EndHow::KeepBusy }).unwrap();
    assert_eq!(end_answer(&mut a), Ok((true, true)));
    let mut ctl = d.conn(ClientKind::Ctl);
    wait_for("the idle shell to go", Duration::from_secs(5), || {
        list(&mut ctl).iter().map(|r| r.id).collect::<Vec<_>>() == vec![busy]
    });
    assert!(!heard_no_sessions(&mut b), "tab {idle} ended, the sleep goes on");
    a.send(&Msg::End { all: true, how: EndHow::Force }).unwrap();
    let mut heard = false;
    loop {
        match a.recv().unwrap() {
            Msg::NoSessions => heard = true,
            Msg::Ended { all, kept } => {
                assert_eq!((all, kept), (true, false));
                break;
            }
            _ => {}
        }
    }
    assert!(heard && heard_no_sessions(&mut b), "every window hears that no session is left");
}

#[test]
fn only_the_last_closed_session_tells_the_windows_to_quit() {
    // FR-WIN-3: a tab closed while another session lives says nothing; the last one does.
    // Closed by force: on a busy machine the shells still read their start-up files, which is
    // work, and fermad would ask.
    let d = Daemon::start(&[]);
    let (mut a, (_, ta, _, _)) = attach(&d, 0);
    let (mut b, (_, tb, _, _)) = attach(&d, 0);
    a.send(&Msg::TabClose { session: ta, force: true }).unwrap();
    win_state_until(&mut a, |s| s.3.is_empty());
    assert!(!heard_no_sessions(&mut a) && !heard_no_sessions(&mut b), "{tb} still runs");
    b.send(&Msg::TabClose { session: tb, force: true }).unwrap();
    assert!(heard_no_sessions(&mut b) && heard_no_sessions(&mut a));
}

#[test]
fn a_shutdown_does_not_tell_the_windows_to_quit() {
    // `fermactl shutdown` ends every session, but the window stays and says fermad stopped
    // (NFR-REL-7): it may start it again.
    let d = Daemon::start(&[]);
    let (mut w, _) = attach(&d, 0);
    let mut ctl = d.conn(ClientKind::Ctl);
    ctl.send(&Msg::Shutdown).unwrap();
    while let Ok(m) = w.recv() {
        assert!(!matches!(m, Msg::NoSessions), "a shutdown is not the user closing the last tab");
    }
}

#[test]
fn a_prompt_helper_is_not_work() {
    // FR-TAB-3 (review): powerlevel10k keeps gitstatusd beside the shell under the name
    // gitstatusd-darwin-arm64; an idle shell with it closes without a question.
    use std::io::Write as _;
    let d = Daemon::start(&[]);
    // Built here rather than copied from /bin/sleep: system programs are arm64e, and macOS 15
    // does not run an arm64e copy signed again ad hoc, so the helper never started in CI.
    // A link does not do either: the process is named after the program it points to.
    let helper = d.dir.join("gitstatusd-darwin-arm64");
    let mut cc =
        Command::new("cc").args(["-x", "c", "-o"]).arg(&helper).arg("-").stdin(Stdio::piped()).spawn().unwrap();
    cc.stdin.take().unwrap().write_all(b"#include <unistd.h>\nint main(void) { sleep(30); return 0; }\n").unwrap();
    assert!(cc.wait().unwrap().success(), "cc did not build the helper");
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let line = format!("{} &\r", helper.display());
    w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    let pattern = helper.display().to_string();
    wait_for("the helper to run", Duration::from_secs(5), || !pids_of(&pattern).is_empty());
    w.send(&Msg::TabClose { session: id, force: false }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::ConfirmClose { what, .. } => panic!("asked about {what}"),
            Msg::SessionEvent { event: Event::Closed, .. } => break,
            _ => {}
        }
    }
}

#[test]
fn option_arrows_move_by_words_in_zsh_and_bash_and_a_binding_of_the_user_stays() {
    // FR-IN-12: Ferma sends Option+← / Option+→ as Meta+B and Meta+F (ESC b, ESC f), as
    // Alt+arrows on the alternate screen (tmux hands those on); the shell integration binds them
    // in the emacs keymap to words: in zsh and bash 4+ parted by spaces (bash 3.2: the words of
    // readline). Ctrl+A is what Cmd+← sends. A binding of the user's own stays, a macro of
    // readline included; bash without line editing and with set -e lives. In the vi keymaps Esc
    // pressed and then b x, by hand, are vi's as before: back a word, delete a character.
    let script = format!("{}/shell/ferma.bash", env!("CARGO_MANIFEST_DIR"));
    let eval = format!("eval \"$(cat {script})\"\n");
    let ps1 = "PS1='$ '\n";
    let left2: &[&[u8]] = &[b"echo aaa bbb/ccc.d ddd\x1bb\x1bbX\r"];
    let right2: &[&[u8]] = &[b"echo one two\x01\x1bf\x1bfZ\r"];
    let tmux: &[&[u8]] = &[b"echo aaa bbb/ccc.d ddd\x1b[1;3D\x1b[1;3DX\x01\x1b[1;3C\x1b[1;3CY\r"];
    let vi: &[&[u8]] = &[b"echo aaa bbb", b"\x1b", b"b", b"x\r"];
    // One Esc more, out of habit, then f b ("find b") and x.
    let vi_twice: &[&[u8]] = &[b"echo aaa bbb", b"\x1b", b"\x1b", b"f", b"b", b"x\r"];
    let mine: &[&[u8]] = &[b" ab\x1bbecho\r"];
    let cyrillic: &[&[u8]] = &["echo ааа ббб/ввв ггг\x1bb\x1bbX\r".as_bytes()];
    // (shell, its startup file, what goes after the prompt (pieces a moment apart), what the
    // screen shows then)
    let mut cases: Vec<(&str, String, &[&[u8]], &str)> = vec![
        ("zsh", ps1.into(), left2, "\naaa Xbbb/ccc.d ddd\n"),
        ("zsh", ps1.into(), right2, "\noneZ two\n"),
        ("zsh", ps1.into(), tmux, "\naaaY Xbbb/ccc.d ddd\n"),
        ("zsh", ps1.into(), cyrillic, "\nааа Xббб/ввв ггг\n"),
        ("zsh", format!("{ps1}bindkey -v\n"), vi, "\naaa bb\n"),
        ("zsh", format!("{ps1}bindkey -v\n"), vi_twice, "\naaa bb\n"),
        ("zsh", format!("{ps1}bindkey '^[b' beginning-of-line\n"), mine, "\nab\n"),
        ("/bin/bash", format!("{ps1}{eval}"), left2, "\naaa bbb/ccc.Xd ddd\n"),
        ("/bin/bash", format!("{ps1}{eval}"), right2, "\noneZ two\n"),
        ("/bin/bash", format!("{ps1}{eval}"), tmux, "\naaaY bbb/ccc.Xd ddd\n"),
        ("/bin/bash", format!("{ps1}set -o vi\n{eval}"), vi, "\naaa bb\n"),
        ("/bin/bash", format!("{ps1}bind '\"\\eb\": beginning-of-line'\n{eval}"), mine, "\nab\n"),
        ("/bin/bash", format!("{ps1}bind '\"\\eb\": \"\\C-a\"'\n{eval}"), mine, "\nab\n"),
        ("/bin/bash --noediting", format!("{ps1}set -e\n{eval}"), &[b"echo alive\r"], "\nalive\n"),
    ];
    if let Some(bash) = bash5() {
        cases.push((bash, format!("{ps1}{eval}"), left2, "\naaa Xbbb/ccc.d ddd\n"));
        cases.push((bash, format!("{ps1}{eval}"), right2, "\noneZ two\n"));
        cases.push((bash, format!("{ps1}{eval}"), tmux, "\naaaY Xbbb/ccc.d ddd\n"));
        cases.push((bash, format!("{ps1}set -o vi\n{eval}"), vi, "\naaa bb\n"));
        cases.push((bash, format!("{ps1}set -o vi\n{eval}"), vi_twice, "\naaa bb\n"));
    }
    for (shell, rc, typed, shows) in cases {
        // zsh: the default shell, with the marks loaded by Ferma itself.
        let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
        let path = d.dir.join(if shell == "zsh" { ".zshrc" } else { "bashrc" });
        std::fs::write(&path, &rc).unwrap();
        let mut c = d.conn(ClientKind::Ctl);
        let mut argv: Vec<&str> = shell.split(' ').collect();
        if shell == "zsh" {
            argv.clear();
        } else {
            argv.extend(["--rcfile", path.to_str().unwrap(), "-i"]);
        }
        let id = new_session(&mut c, &argv);
        let mut v = d.conn(ClientKind::Attach);
        v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
        let mut m = Mirror::default();
        screen_until(&mut v, &mut m, "$");
        for (i, bytes) in typed.iter().enumerate() {
            if i > 0 {
                // Keys pressed by hand: quicker than the shell's wait for the rest of a sequence
                // (zsh KEYTIMEOUT 0.4 s, readline keyseq-timeout 0.5 s), slower than one write.
                std::thread::sleep(Duration::from_millis(80));
            }
            c.send(&Msg::Input { session: id, bytes }).unwrap();
        }
        screen_until(&mut v, &mut m, shows);
    }
}

/// The folder `fermactl list` gives for each session, by id, with symlinks resolved.
fn folders(c: &mut Conn) -> Vec<(u32, PathBuf)> {
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            return l
                .sessions()
                .map(|s| {
                    let s = s.unwrap();
                    (s.id, std::fs::canonicalize(s.cwd).unwrap_or_else(|_| PathBuf::from(s.cwd)))
                })
                .collect();
        }
    }
}

fn folder_of(c: &mut Conn, id: u32) -> PathBuf {
    folders(c).into_iter().find(|(s, _)| *s == id).map(|(_, f)| f).expect("the session in the list")
}

/// A window of the app: its first tab, as `WindowAttach` starts it.
fn window(d: &Daemon) -> (Conn, u32) {
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let mut gone = Vec::new();
    let id = window_tab(&mut w, 0, &mut gone);
    assert!(gone.is_empty(), "{gone:?}");
    (w, id)
}

/// The tab a window shows in front once it is no longer `before`; what the window was told
/// meanwhile of folders that did not open (FR-TAB-14) goes into `gone`.
fn window_tab(w: &mut Conn, before: u32, gone: &mut Vec<String>) -> u32 {
    loop {
        match w.recv().unwrap() {
            Msg::WindowState { active, .. } if active != 0 && active != before => return active,
            Msg::SessionEvent { event: Event::Notice { kind: ferma_proto::Notice::FolderGone, detail }, .. } => {
                gone.push(detail.to_string());
            }
            Msg::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
}

fn tab_new(w: &mut Conn, before: u32, gone: &mut Vec<String>) -> u32 {
    w.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    window_tab(w, before, gone)
}

fn real(p: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap()
}

#[test]
fn new_tabs_and_windows_open_where_the_settings_say() {
    // FR-TAB-14: a folder of one's own for each, absolute or with ~.
    let base = std::env::temp_dir().join(format!("ferma-tab-dir-{}-{}", std::process::id(), rand()));
    std::fs::create_dir_all(base.join("tabs")).unwrap();
    let config = format!("new_tab_dir = \"{}\"\nnew_window_dir = \"~/win\"\n", base.join("tabs").display());
    let d = Daemon::start_with(&[], &config);
    std::fs::create_dir_all(d.dir.join("win")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    assert_eq!(folder_of(&mut c, first), real(&d.dir.join("win")));
    let mut gone = Vec::new();
    let tab = tab_new(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&base.join("tabs")));
    assert!(gone.is_empty(), "{gone:?}");
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn a_tab_or_window_opens_in_the_folder_chosen() {
    // FR-WIN-7, New Tab in Folder…: the folder chosen, whatever the settings say; a command in
    // it (Cmd+Enter: Claude Code); a folder that is gone opens no tab, and a new window opens
    // where the settings say, both told.
    let d = Daemon::start_with(&[], "new_tab_dir = \"home\"\nnew_window_dir = \"home\"\n");
    let chosen = d.dir.join("chosen dir");
    std::fs::create_dir_all(&chosen).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let cwd = chosen.to_str().unwrap();
    let none = ferma_proto::ListBuf::default();
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd, argv: none.as_list() }).unwrap();
    let mut gone = Vec::new();
    let tab = window_tab(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&chosen), "the shell in the folder chosen");
    let mut argv = ferma_proto::ListBuf::default();
    argv.push_str("sh");
    argv.push_str("-c");
    argv.push_str("pwd; sleep 30");
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd, argv: argv.as_list() }).unwrap();
    let with = window_tab(&mut w, tab, &mut gone);
    assert_eq!(folder_of(&mut c, with), real(&chosen), "a command in it");
    // A window.
    let mut w2 = d.conn(ClientKind::Window);
    w2.send(&Msg::WindowAttachIn { window: 0, adopt: 0, cols: 40, rows: 10, cwd }).unwrap();
    let in_window = window_tab(&mut w2, 0, &mut gone);
    assert_eq!(folder_of(&mut c, in_window), real(&chosen), "a new window in it");
    assert!(gone.is_empty(), "{gone:?}");
    // Gone: no tab, an error.
    let lost = d.dir.join("lost");
    let before = list(&mut c).len();
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: lost.to_str().unwrap(), argv: none.as_list() }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::Error { text } => {
                assert!(text.contains("Can't open") && text.contains("lost"), "{text}");
                break;
            }
            Msg::WindowState { active, .. } => assert_eq!(active, with, "no new tab"),
            _ => {}
        }
    }
    assert_eq!(list(&mut c).len(), before, "nothing opened");
    // A new window with a folder gone: its usual folder, and an error.
    let mut w3 = d.conn(ClientKind::Window);
    w3.send(&Msg::WindowAttachIn { window: 0, adopt: 0, cols: 40, rows: 10, cwd: lost.to_str().unwrap() }).unwrap();
    let mut told = false;
    let usual = loop {
        match w3.recv().unwrap() {
            Msg::Error { text } => told = text.contains("lost"),
            Msg::WindowState { active, .. } if active != 0 => break active,
            _ => {}
        }
    };
    assert_eq!(folder_of(&mut c, usual), real(&d.dir), "home, as the settings say");
    assert!(told, "told");
}

fn saved(c: &mut Conn) -> (u64, u32, String, String) {
    loop {
        if let Msg::HistorySaved { lines, lost, path, error, .. } = c.recv().unwrap() {
            return (lines, lost, path.to_string(), error.to_string());
        }
    }
}

#[test]
fn a_history_is_saved_whole_as_text() {
    // FR-HIS-7: every row, oldest first, the screen last; the file the user's only; a path
    // that is not absolute, a tab that is not there, a folder that is not there: an error and
    // no file.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "seq 1 30000; printf '\\033[31mend\\033[0m\\n'; sleep 30"]);
    let mut m = Mirror::default();
    c.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    screen_until(&mut c, &mut m, "end");
    let file = d.dir.join("saved history.txt");
    c.send(&Msg::SaveHistory { session: id, path: file.to_str().unwrap() }).unwrap();
    let (lines, lost, path, error) = saved(&mut c);
    assert_eq!(error, "");
    assert_eq!((lines, lost, path.as_str()), (30_001, 0, file.to_str().unwrap()));
    let text = std::fs::read_to_string(&file).unwrap();
    let want: String = (1..=30_000).map(|i| format!("{i}\n")).collect::<String>() + "end\n";
    assert!(text == want, "{} lines, ends {:?}", text.lines().count(), &text[text.len().saturating_sub(40)..]);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let left: Vec<_> = std::fs::read_dir(&d.dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("ferma-saving"))
        .collect();
    assert!(left.is_empty(), "no temporary file left");
    // A link: written where it points, the link stays.
    let real = d.dir.join("real.txt");
    std::fs::write(&real, "old").unwrap();
    let link = d.dir.join("link.txt");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    c.send(&Msg::SaveHistory { session: id, path: link.to_str().unwrap() }).unwrap();
    assert_eq!(saved(&mut c).3, "");
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link stays");
    assert!(std::fs::read_to_string(&real).unwrap().starts_with("1\n2\n"));
    for (session, path) in [(id, "relative.txt"), (9999, "/tmp/x.txt"), (id, "/no/such/dir/h.txt")] {
        c.send(&Msg::SaveHistory { session, path }).unwrap();
        let (_, _, _, error) = saved(&mut c);
        assert!(!error.is_empty(), "{path}");
        assert!(path == "/tmp/x.txt" || !std::path::Path::new(path).exists(), "{path}");
    }
}

fn ended(c: &mut Conn, id: u32) -> bool {
    list(c).iter().any(|r| r.id == id && r.status == Status::Exited)
}

fn error(c: &mut Conn) -> String {
    loop {
        if let Msg::Error { text } = c.recv().unwrap() {
            return text.to_string();
        }
    }
}

#[test]
fn an_ended_command_restarts_in_its_place_and_folder() {
    // FR-SES-5, Restart Tab Command: the same arguments (one with a space in it), the tab's
    // folder, its place among the tabs and its name; the ended session goes. A command still
    // running is not restarted.
    let d = Daemon::start(&[]);
    let dir = d.dir.join("a folder");
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let mut argv = ferma_proto::ListBuf::default();
    for a in ["sh", "-c", "echo \"run $0 in $PWD\"; exit 3", "two words"] {
        argv.push_str(a);
    }
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: dir.to_str().unwrap(), argv: argv.as_list() }).unwrap();
    let mut gone = Vec::new();
    let tab = window_tab(&mut w, first, &mut gone);
    let third = tab_new(&mut w, tab, &mut gone);
    c.send(&Msg::Rename { session: tab, name: "my agent" }).unwrap();
    wait_for("the command ends", Duration::from_secs(5), || ended(&mut c, tab));
    // A running one: no.
    w.send(&Msg::TabRestart { session: third, cols: 40, rows: 10 }).unwrap();
    assert!(error(&mut w).contains("still running"));
    // FR-TAB-16: it comes back in front when it was there (another tab: the test below).
    w.send(&Msg::TabActivate { session: tab }).unwrap();
    w.send(&Msg::TabRestart { session: tab, cols: 40, rows: 10 }).unwrap();
    let (new, tabs) = loop {
        if let Msg::WindowState { active, tabs, .. } = w.recv().unwrap() {
            let tabs: Vec<(u32, String)> =
                tabs.sessions().map(|s| s.unwrap()).map(|s| (s.id, s.name.to_string())).collect();
            if active != third && active != tab && active != 0 {
                break (active, tabs);
            }
        }
    };
    assert_eq!(tabs.iter().map(|t| t.0).collect::<Vec<_>>(), [first, new, third], "in its place");
    assert_eq!(tabs[1].1, "my agent", "with its name");
    assert!(!list(&mut c).iter().any(|r| r.id == tab), "the ended session went");
    assert_eq!(folder_of(&mut c, new), real(&dir));
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: new, cols: 80, rows: 10 }).unwrap();
    // The folder is checked above; here the arguments, the one with a space whole.
    screen_until(&mut v, &mut Mirror::default(), "run two words in /");
    // Review: its folder gone: not restarted in the home folder, told.
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: dir.to_str().unwrap(), argv: argv.as_list() }).unwrap();
    let lost = window_tab(&mut w, new, &mut gone);
    wait_for("the command ends", Duration::from_secs(5), || ended(&mut c, lost));
    std::fs::remove_dir_all(&dir).unwrap();
    w.send(&Msg::TabRestart { session: lost, cols: 40, rows: 10 }).unwrap();
    assert!(error(&mut w).contains("is gone"));
    assert!(list(&mut c).iter().any(|r| r.id == lost), "the ended tab stays");
}

#[test]
fn a_tab_in_the_back_restarts_without_coming_in_front() {
    // FR-TAB-16: Restart Tab Command from the menu of a tab acts on that tab and does not
    // switch to it.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let back = new_session(&mut c, &["sh", "-c", "exit 3"]);
    wait_for("the command ends", Duration::from_secs(5), || ended(&mut c, back));
    w.send(&Msg::TabRestart { session: back, cols: 40, rows: 10 }).unwrap();
    let tabs = loop {
        if let Msg::WindowState { active, tabs, .. } = w.recv().unwrap() {
            assert_eq!(active, first, "the tab in front stays there");
            let ids: Vec<u32> = tabs.sessions().map(|s| s.unwrap().id).collect();
            if ids.len() == 2 && !ids.contains(&back) {
                break ids;
            }
        }
    };
    assert_eq!(tabs[0], first);
}

#[test]
fn a_restart_knows_its_command_after_an_update() {
    // FR-SES-5 with FR-SES-10: the arguments go over to the new fermad; a session handed over
    // without them (an older fermad) is not restarted, and says why.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "read x; echo \"again $0\"; exit 1", "x y"]);
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 5 }).unwrap();
    v.send(&Msg::Input { session: id, bytes: b"go\r" }).unwrap();
    wait_for("the command ends", Duration::from_secs(5), || ended(&mut c, id));
    c.send(&Msg::TabRestart { session: id, cols: 40, rows: 5 }).unwrap();
    wait_for("a new session", Duration::from_secs(5), || {
        list(&mut c).iter().any(|r| r.id != id && r.status != Status::Exited)
    });
    let new = list(&mut c).into_iter().find(|r| r.id != id).unwrap().id;
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: new, cols: 40, rows: 5 }).unwrap();
    v.send(&Msg::Input { session: new, bytes: b"go\r" }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "again x y");
}

#[test]
fn a_session_from_an_older_fermad_says_why_it_does_not_restart() {
    // FR-SES-5 with FR-SES-10: handed over without its arguments (format 1, as an older
    // fermad wrote it), an ended session is not restarted; the message says why.
    let d = Daemon::start_env(&[], "", &[("FERMA_TEST_HANDOVER_FORMAT1", "1")]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "read x; exit 1"]);
    ferma_client::upgrade(&d.socket, std::path::Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Input { session: id, bytes: b"go\r" }).unwrap();
    wait_for("the command ends", Duration::from_secs(5), || ended(&mut c, id));
    c.send(&Msg::TabRestart { session: id, cols: 40, rows: 5 }).unwrap();
    assert!(error(&mut c).contains("started before Ferma kept its command"));
    assert_eq!(list(&mut c).len(), 1, "nothing started");
}

#[test]
fn the_other_tabs_close_after_one_question() {
    // FR-TAB-3, Close Other Tabs: work in any other tab asks first and closes nothing; then
    // every tab of this window but the one kept closes; another window keeps its tabs.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let mut gone = Vec::new();
    // A tab with a command of its own is work from its start.
    let mut argv = ferma_proto::ListBuf::default();
    for a in ["sleep", "60"] {
        argv.push_str(a);
    }
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: "", argv: argv.as_list() }).unwrap();
    let busy = window_tab(&mut w, first, &mut gone);
    let idle = tab_new(&mut w, busy, &mut gone);
    let (_w2, elsewhere) = window(&d);
    let none = ferma_proto::ListBuf::default();
    w.send(&Msg::CloseOthers { session: idle, force: false, asked: none.as_list() }).unwrap();
    let (what, asked) = loop {
        match w.recv().unwrap() {
            Msg::ConfirmOthers { session, what, asked } => {
                assert_eq!(session, idle);
                let list = |l: ferma_proto::List<'_>| l.strs().map(|s| s.unwrap().to_string()).collect::<Vec<_>>();
                break (list(what), list(asked));
            }
            Msg::WindowState { tabs, .. } => assert_eq!(tabs.count, 3, "nothing closed before the answer"),
            _ => {}
        }
    };
    assert!(what.iter().any(|x| x.contains("sleep")), "{what:?}");
    assert_eq!(list(&mut c).len(), 4, "nothing closed");
    // Review: a tab that comes while the question is open was not asked about: it stays.
    let late = tab_new(&mut w, idle, &mut gone);
    w.send(&Msg::TabActivate { session: idle }).unwrap();
    let mut ids = ferma_proto::ListBuf::default();
    for id in &asked {
        ids.push_str(id);
    }
    w.send(&Msg::CloseOthers { session: idle, force: true, asked: ids.as_list() }).unwrap();
    let tabs = loop {
        if let Msg::WindowState { active, tabs, .. } = w.recv().unwrap() {
            let ids: Vec<u32> = tabs.sessions().map(|s| s.unwrap().id).collect();
            if ids.len() == 2 {
                assert_eq!(active, idle);
                break ids;
            }
        }
    };
    assert_eq!(tabs, [idle, late], "the one not asked about stays");
    wait_for("the others end", Duration::from_secs(10), || {
        let ids: Vec<u32> = list(&mut c).iter().map(|r| r.id).collect();
        ids.contains(&idle) && ids.contains(&elsewhere) && !ids.contains(&first) && !ids.contains(&busy)
    });
}

#[test]
fn a_closed_tab_comes_back_in_its_place() {
    // FR-TAB-3, Reopen Closed Tab: the last tab closed in this window, its command with the
    // same arguments in its folder, its name, its place; again: the one before; at most 10.
    let d = Daemon::start(&[]);
    let dir = d.dir.join("its folder");
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let mut argv = ferma_proto::ListBuf::default();
    for a in ["sh", "-c", "echo \"back $0\"; sleep 30", "x y"] {
        argv.push_str(a);
    }
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: dir.to_str().unwrap(), argv: argv.as_list() }).unwrap();
    let mut gone = Vec::new();
    let tab = window_tab(&mut w, first, &mut gone);
    let last = tab_new(&mut w, tab, &mut gone);
    c.send(&Msg::Rename { session: tab, name: "named" }).unwrap();
    wait_for("the name", Duration::from_secs(5), || {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                break l.sessions().any(|s| s.unwrap().name == "named");
            }
        }
    });
    w.send(&Msg::TabClose { session: tab, force: true }).unwrap();
    wait_for("closed", Duration::from_secs(5), || !list(&mut c).iter().any(|r| r.id == tab));
    w.send(&Msg::TabReopen { cols: 80, rows: 10 }).unwrap();
    let (new, tabs) = loop {
        if let Msg::WindowState { active, tabs, .. } = w.recv().unwrap() {
            let tabs: Vec<(u32, String)> =
                tabs.sessions().map(|s| s.unwrap()).map(|s| (s.id, s.name.to_string())).collect();
            if tabs.len() == 3 && !tabs.iter().any(|t| t.0 == tab) {
                break (active, tabs);
            }
        }
    };
    assert_eq!(tabs.iter().map(|t| t.0).collect::<Vec<_>>(), [first, new, last], "in its place");
    assert_eq!(tabs[1].1, "named");
    assert_eq!(folder_of(&mut c, new), real(&dir));
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: new, cols: 80, rows: 10 }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "back x y");
    // Nothing more closed here.
    w.send(&Msg::TabReopen { cols: 40, rows: 10 }).unwrap();
    assert!(error(&mut w).contains("No closed tab"));
    // Twelve closed: the newest ten come back, newest first.
    let mut ids = Vec::new();
    let mut before = last;
    for _ in 0..12 {
        before = tab_new(&mut w, before, &mut gone);
        ids.push(before);
    }
    for &id in &ids {
        w.send(&Msg::TabClose { session: id, force: true }).unwrap();
    }
    wait_for("closed", Duration::from_secs(10), || list(&mut c).iter().all(|r| !ids.contains(&r.id)));
    for _ in 0..10 {
        w.send(&Msg::TabReopen { cols: 40, rows: 10 }).unwrap();
    }
    w.send(&Msg::TabReopen { cols: 40, rows: 10 }).unwrap();
    assert!(error(&mut w).contains("No closed tab"), "only ten kept");
    wait_for("ten back", Duration::from_secs(10), || list(&mut c).len() == 3 + 10);
    // Review: the last tab of a window closed (the window goes): another window brings it back.
    let (mut w2, only) = window(&d);
    w2.send(&Msg::TabClose { session: only, force: true }).unwrap();
    wait_for("closed", Duration::from_secs(5), || !list(&mut c).iter().any(|r| r.id == only));
    // The window without tabs goes, as the app closes it.
    drop(w2);
    // fermad hears the window go on its own time: asked until it comes (an ask before that is
    // answered "nothing to reopen", and takes nothing).
    wait_for("back here", Duration::from_secs(5), || {
        w.send(&Msg::TabReopen { cols: 40, rows: 10 }).unwrap();
        list(&mut c).len() == 3 + 10 + 1
    });
    // Review: one too big for the budget is not kept, and pushes nothing out.
    let mut huge = ferma_proto::ListBuf::default();
    huge.push_str("sh");
    huge.push_str("-c");
    huge.push_str(&format!("sleep 30 # {}", "x".repeat(70_000)));
    let back = list(&mut c).iter().map(|r| r.id).max().unwrap();
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: "", argv: huge.as_list() }).unwrap();
    let big = loop {
        if let Msg::WindowState { active, .. } = w.recv().unwrap()
            && active > back
        {
            break active;
        }
    };
    let small = tab_new(&mut w, big, &mut gone);
    w.send(&Msg::TabClose { session: small, force: true }).unwrap();
    w.send(&Msg::TabClose { session: big, force: true }).unwrap();
    wait_for("both closed", Duration::from_secs(5), || list(&mut c).iter().all(|r| r.id != big && r.id != small));
    let n = list(&mut c).len();
    w.send(&Msg::TabReopen { cols: 40, rows: 10 }).unwrap();
    wait_for("the small one back", Duration::from_secs(5), || list(&mut c).len() == n + 1);
}

fn copied(c: &mut Conn, request: u32, session: u32) -> Result<String, String> {
    c.send(&Msg::CopyLastOutput { request, session }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Text { request: r, utf8 } if r == request => return Ok(utf8.to_string()),
            Msg::Error { text } => return Err(text.to_string()),
            _ => {}
        }
    }
}

#[test]
fn the_last_command_output_is_copied_from_every_tier() {
    // FR-HIS-8, Copy Last Command Output: from its C to its D, wrapped lines joined, the
    // spaces at the ends of lines out, from the hot and the warm tier alike; without marks, why.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = concat!(
        "printf '\\033]133;A\\007$ seq\\r\\n\\033]133;C\\007'; ",
        "seq 1 5000; printf 'a long line %080d   \\n' 7; ",
        "printf '\\033]133;D;0\\007\\033]133;A\\007$ done'; read x; sleep 30"
    );
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    screen_until(&mut v, &mut Mirror::default(), "$ done");
    let text = copied(&mut c, 1, id).expect("the output");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5001, "{:?}", &lines[lines.len().saturating_sub(3)..]);
    assert!(lines[..5000].iter().enumerate().all(|(i, l)| *l == (i + 1).to_string()));
    assert_eq!(lines[5000], format!("a long line {:080}", 7), "joined, no spaces at the end");
    // Without marks: why.
    let plain = new_session(&mut c, &["sh", "-c", "echo hi; sleep 30"]);
    let why = copied(&mut c, 2, plain).unwrap_err();
    assert!(why.contains("shell's integration"), "{why}");
}

#[test]
fn the_agents_answer_is_copied_until_a_command_starts_after_it() {
    // FR-HIS-8: the agent's answer (its Stop hook) is what ⇧⌘C copies while no command started
    // after it — also once the agent itself ended (its D, no new C) and after a new width
    // laid the lines out again; a command that starts after it wins. No control characters;
    // Cmd+K forgets it.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = concat!(
        "printf '\\033]133;A\\007$ claude\\r\\n\\033]133;C\\007'; read x; ",
        "printf 'claude screen\\r\\n\\033]133;D;0\\007\\033]133;A\\007$ '; read y; ",
        "printf 'git diff\\r\\n\\033]133;C\\007diff out\\r\\n\\033]133;D;0\\007\\033]133;A\\007$ '; sleep 30"
    );
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$ claude");
    c.send(&Msg::TurnText { session: id, text: "the answer\u{1b}[31m\u{7}\n\tok  " }).unwrap();
    wait_for("taken", Duration::from_secs(5), || copied(&mut c, 1, id).is_ok_and(|t| t.starts_with("the answer")));
    assert_eq!(copied(&mut c, 2, id).unwrap(), "the answer[31m\n\tok", "no control characters");
    // The agent ends (its D, no C): still the answer; a new width changes nothing.
    v.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    screen_until(&mut v, &mut m, "claude screen");
    v.send(&Msg::Resize { session: id, cols: 25, rows: 10 }).unwrap();
    assert_eq!(copied(&mut c, 3, id).unwrap(), "the answer[31m\n\tok");
    // A command after it: its output.
    v.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    wait_for("the command's output", Duration::from_secs(5), || copied(&mut c, 4, id).as_deref() == Ok("diff out"));
    // Cmd+K: the answer goes too.
    c.send(&Msg::TurnText { session: id, text: "again" }).unwrap();
    wait_for("taken", Duration::from_secs(5), || copied(&mut c, 5, id).as_deref() == Ok("again"));
    c.send(&Msg::ClearHistory { session: id }).unwrap();
    wait_for("forgotten", Duration::from_secs(5), || copied(&mut c, 6, id).as_deref() != Ok("again"));
}

#[test]
fn a_new_tab_or_window_takes_the_folder_of_the_current_tab() {
    // FR-TAB-14: Same as Current Tab — the folder the shell is in now; a new window takes the
    // tab in front of the window used last.
    let d = Daemon::start_with(&[], "new_window_dir = \"current\"\n");
    std::fs::create_dir_all(d.dir.join("sub dir")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    assert_eq!(folder_of(&mut c, first), real(&d.dir), "the first window has no current tab: home");
    w.send(&Msg::Input { session: first, bytes: b"cd 'sub dir'\r" }).unwrap();
    wait_for("cd", Duration::from_secs(5), || folder_of(&mut c, first) == real(&d.dir.join("sub dir")));
    let mut gone = Vec::new();
    let tab = tab_new(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&d.dir.join("sub dir")));
    let (_w2, other) = window(&d);
    assert_eq!(folder_of(&mut c, other), real(&d.dir.join("sub dir")), "a new window");
}

#[test]
fn a_folder_over_ssh_is_no_place_for_a_new_tab() {
    // FR-TAB-14: OSC 7 naming another computer is that computer's folder; OSC 7 of this one
    // (no host, localhost) is taken.
    let d = Daemon::start(&[]);
    std::fs::create_dir_all(d.dir.join("here")).unwrap();
    std::fs::create_dir_all(d.dir.join("told")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    w.send(&Msg::Input { session: first, bytes: b"cd here\r" }).unwrap();
    wait_for("cd", Duration::from_secs(5), || folder_of(&mut c, first) == real(&d.dir.join("here")));
    // The title comes after the folder in the output: once it is seen, the folder was read.
    let say = |w: &mut Conn, url: &str, title: &str| {
        let line = format!("printf '\\033]7;{url}\\007\\033]2;{title}\\007'\r");
        w.send(&Msg::Input { session: first, bytes: line.as_bytes() }).unwrap();
        loop {
            if let Msg::SessionEvent { event: Event::Title(t), .. } = w.recv().unwrap()
                && t == title
            {
                break;
            }
        }
    };
    // A folder that exists here too: still not the one over there.
    let told = d.dir.join("told");
    say(&mut w, &format!("file://far-away.example.com{}", told.display()), "far");
    let mut gone = Vec::new();
    let tab = tab_new(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&d.dir.join("here")), "the folder of the shell, where ssh runs");
    w.send(&Msg::TabActivate { session: first }).unwrap();
    say(&mut w, &format!("file://localhost{}", told.display()), "here");
    let tab = tab_new(&mut w, tab, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&told));
}

#[test]
fn a_folder_of_ones_own_that_is_gone_gives_home_and_is_told_once() {
    // FR-TAB-14.
    let d = Daemon::start_with(&[], "new_tab_dir = \"~/gone\"\n");
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let mut gone = Vec::new();
    let a = tab_new(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, a), real(&d.dir));
    let b = tab_new(&mut w, a, &mut gone);
    assert_eq!(folder_of(&mut c, b), real(&d.dir));
    assert_eq!(gone, ["~/gone"], "told once, not for every tab");
    std::fs::create_dir_all(d.dir.join("gone")).unwrap();
    let e = tab_new(&mut w, b, &mut gone);
    assert_eq!(folder_of(&mut c, e), real(&d.dir.join("gone")));
    std::fs::remove_dir_all(d.dir.join("gone")).unwrap();
    let f = tab_new(&mut w, e, &mut gone);
    assert_eq!(folder_of(&mut c, f), real(&d.dir));
    assert_eq!(gone, ["~/gone", "~/gone"], "told again: it had opened since");
}

#[test]
fn gone_folders_of_tabs_and_of_windows_are_told_once_each() {
    // FR-TAB-14, review: one memory for both settings told the message again at each turn
    // from tabs to windows.
    let d = Daemon::start_with(&[], "new_tab_dir = \"~/a\"\nnew_window_dir = \"~/b\"\n");
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let mut gone = Vec::new();
    let mut tab = window_tab(&mut w, 0, &mut gone);
    let mut windows = Vec::new();
    for _ in 0..2 {
        tab = tab_new(&mut w, tab, &mut gone);
        let mut w2 = d.conn(ClientKind::Window);
        w2.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
        window_tab(&mut w2, 0, &mut gone);
        windows.push(w2);
    }
    assert_eq!(gone, ["~/b", "~/a"], "each told once");
}

#[test]
fn a_new_window_takes_the_folder_of_the_window_in_front() {
    // FR-TAB-14, review: a window brought to the front by a click tells fermad nothing else;
    // a new window took the folder of the window that last opened a tab.
    let d = Daemon::start_with(&[], "new_window_dir = \"current\"\n");
    for f in ["a", "b"] {
        std::fs::create_dir_all(d.dir.join(f)).unwrap();
    }
    let mut c = d.conn(ClientKind::Ctl);
    let (mut a, in_a) = window(&d);
    let (mut b, in_b) = window(&d);
    for (w, id, f) in [(&mut a, in_a, "a"), (&mut b, in_b, "b")] {
        w.send(&Msg::Input { session: id, bytes: format!("cd {f}\r").as_bytes() }).unwrap();
        wait_for("cd", Duration::from_secs(5), || folder_of(&mut c, id) == real(&d.dir.join(f)));
    }
    a.send(&Msg::WindowFront).unwrap();
    let (_w, new) = window(&d);
    assert_eq!(folder_of(&mut c, new), real(&d.dir.join("a")), "the window in front");
    b.send(&Msg::WindowFront).unwrap();
    let (_w, new) = window(&d);
    assert_eq!(folder_of(&mut c, new), real(&d.dir.join("b")));
}

#[test]
fn a_folder_of_ones_own_that_may_not_be_entered_is_told() {
    // FR-TAB-14, review: a folder without search permission passed the look, the shell then
    // started in the home folder and nothing was said, at every tab.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start_with(&[], "new_tab_dir = \"~/locked\"\n");
    let locked = d.dir.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    let mut gone = Vec::new();
    let a = tab_new(&mut w, first, &mut gone);
    let b = tab_new(&mut w, a, &mut gone);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(folder_of(&mut c, b), real(&d.dir));
    assert_eq!(gone, ["~/locked"], "told, once");
}

#[test]
fn a_folder_off_this_disk_that_only_the_output_names_is_not_taken() {
    // FR-TAB-14, review round 4: text any program prints (OSC 7 of this computer) named a
    // folder not on a local disk, /net/<host>/x; the next Cmd+T looked there and started in
    // it, reaching a server only that text named. Such a folder is taken only when the process
    // is there too. A path that does not resolve here stands in for it: the same branch, and
    // nothing on the network is asked.
    let d = Daemon::start(&[]);
    std::fs::create_dir_all(d.dir.join("here")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    w.send(&Msg::Input { session: first, bytes: b"cd here\r" }).unwrap();
    wait_for("cd", Duration::from_secs(5), || folder_of(&mut c, first) == real(&d.dir.join("here")));
    let named = d.dir.join("not-here/x");
    let line = format!("printf '\\033]7;file://localhost{}\\007\\033]2;named\\007'\r", named.display());
    w.send(&Msg::Input { session: first, bytes: line.as_bytes() }).unwrap();
    loop {
        if let Msg::SessionEvent { event: Event::Title(t), .. } = w.recv().unwrap()
            && t == "named"
        {
            break;
        }
    }
    let mut gone = Vec::new();
    let tab = tab_new(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&d.dir.join("here")), "the folder the process is in");
}

#[test]
fn a_tab_with_its_own_command_opens_in_the_folder_of_the_tab_in_front() {
    // FR-WIN-7: New Claude Code Tab Here — "here" whatever the setting for new tabs says.
    let d = Daemon::start_with(&[], "new_tab_dir = \"home\"\n");
    std::fs::create_dir_all(d.dir.join("work")).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, first) = window(&d);
    w.send(&Msg::Input { session: first, bytes: b"cd work\r" }).unwrap();
    wait_for("cd", Duration::from_secs(5), || folder_of(&mut c, first) == real(&d.dir.join("work")));
    let mut argv = ListBuf::default();
    for a in ["sleep", "30"] {
        argv.push_str(a);
    }
    w.send(&Msg::TabNewWith { cols: 40, rows: 10, cwd: "", argv: argv.as_list() }).unwrap();
    let mut gone = Vec::new();
    let tab = window_tab(&mut w, first, &mut gone);
    assert_eq!(folder_of(&mut c, tab), real(&d.dir.join("work")), "in the folder of the tab in front, active");
    c.send(&Msg::List).unwrap();
    let command = loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            break l.sessions().map(Result::unwrap).find(|s| s.id == tab).map(|s| s.command.to_string()).unwrap();
        }
    };
    assert_eq!(command, "sleep 30");
}

#[test]
fn a_tab_is_muted_and_unmuted() {
    // FR-AG-10: fermad keeps the flag; every window hears it with the tab list.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, tab) = window(&d);
    let muted = |c: &mut Conn| {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                break l.sessions().map(Result::unwrap).find(|s| s.id == tab).unwrap().muted;
            }
        }
    };
    assert!(!muted(&mut c));
    w.send(&Msg::SetMuted { session: tab, muted: true }).unwrap();
    let told = loop {
        if let Msg::WindowState { tabs, .. } = w.recv().unwrap() {
            break tabs.sessions().map(Result::unwrap).find(|s| s.id == tab).unwrap().muted;
        }
    };
    assert!(told, "the window hears it");
    assert!(muted(&mut c));
    w.send(&Msg::SetMuted { session: tab, muted: false }).unwrap();
    wait_for("unmuted", Duration::from_secs(5), || !muted(&mut c));
}

#[test]
fn a_fermad_that_leaves_is_followed_by_another() {
    // FR-SES-7, FR-TAB-15: Ferma opened right after Cmd+Q, while the last fermad still saves the
    // pinned tabs: it takes the connection, never answers, and closes it as it ends.
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("fermad-test-{}-{}", std::process::id(), rand()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("fermad.sock");
    // A home of its own for the one that is started.
    let fermad = dir.join("fermad.sh");
    let script = format!(
        "#!/bin/sh\nHOME='{0}' FERMA_CONFIG='{0}/config.toml' exec '{1}' \"$@\"\n",
        dir.display(),
        env!("CARGO_BIN_EXE_fermad")
    );
    std::fs::write(&fermad, script).unwrap();
    std::fs::set_permissions(&fermad, std::fs::Permissions::from_mode(0o700)).unwrap();
    let lock = std::fs::File::create(socket.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    let leaving = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let old = std::thread::spawn({
        let socket = socket.clone();
        move || {
            let client = leaving.accept().unwrap();
            std::thread::sleep(Duration::from_millis(300));
            // In the order of `run`: the connections, the socket, the lock a moment later.
            drop((client, leaving));
            std::fs::remove_file(socket).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            drop(lock);
        }
    });
    let (mut c, hello) = Conn::open(&socket, &fermad, ClientKind::Window).expect("a connection");
    old.join().unwrap();
    assert!(hello.is_ok(), "{hello:?}");
    c.send(&Msg::Shutdown).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while socket.exists() {
        assert!(Instant::now() < end, "it did not stop");
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Asks a fermad to stop that has a program which takes no SIGHUP and no SIGTERM: it waits for it.
fn stop_with_a_stubborn_program(d: &Daemon) {
    let mut c = d.conn(ClientKind::Ctl);
    let ready = d.dir.join("ready");
    let script = format!("trap '' HUP TERM; touch '{}'; sleep 30; sleep 30", ready.display());
    new_session(&mut c, &["sh", "-c", &script]);
    wait_for("the program", Duration::from_secs(10), || ready.exists());
    c.send(&Msg::Shutdown).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
}

#[test]
fn a_window_opened_while_fermad_stops_gets_its_tab_in_the_next() {
    // FR-SES-7: the window got a tab in the fermad that was stopping, and the tab ended with it.
    use std::os::unix::fs::PermissionsExt;
    let d = Daemon::start(&["--kill-grace", "0.5"]);
    let next = d.dir.join("next.sh");
    let script = format!(
        "#!/bin/sh\nexport HOME='{0}' SHELL=/bin/sh FERMA_CONFIG='{0}/config.toml'\necho x >> '{0}/started'\nexec '{1}' \"$@\"\n",
        d.dir.display(),
        env!("CARGO_BIN_EXE_fermad")
    );
    std::fs::write(&next, script).unwrap();
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o700)).unwrap();
    stop_with_a_stubborn_program(&d);
    let (mut w, hello) = Conn::open(&d.socket, &next, ClientKind::Window).expect("a connection");
    assert!(hello.is_ok(), "{hello:?}");
    assert!(d.dir.join("started").exists(), "another fermad answered");
    w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    assert_eq!(win_state(&mut w).3, vec![1], "its only tab, the first of that fermad");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Shutdown).unwrap();
    wait_for("the next fermad to leave", Duration::from_secs(10), || !d.socket.exists());
}

#[test]
fn a_fermad_that_stops_says_so_at_once_and_starts_no_tab() {
    // FR-SES-7: New Window connects on the main thread of the app and may not wait for the stop;
    // New Tab in a window that is there.
    let d = Daemon::start(&["--kill-grace", "2"]);
    let (mut w, (_, _, _, tabs)) = attach(&d, 0);
    stop_with_a_stubborn_program(&d);
    let asked = Instant::now();
    let mut new = Conn::connect(&d.socket).unwrap();
    new.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let e = new.hello(ClientKind::Window).unwrap_err();
    assert!(e.to_string().contains("stopping"), "{e}");
    assert!(asked.elapsed() < Duration::from_secs(1), "{:?}", asked.elapsed());
    // The hooks of the agents that end still get through.
    d.conn(ClientKind::Ctl);
    w.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::Error { text } => {
                assert!(text.contains("stopping"), "{text}");
                break;
            }
            Msg::WindowState { tabs: now, .. } => {
                for s in now.sessions() {
                    let id = s.unwrap().id;
                    assert!(id <= tabs[0] + 1, "tab {id} started in a fermad that stops");
                }
            }
            _ => {}
        }
    }
}

// ---- the progress of a program (FR-TAB-17) ----

/// The progress of `id` as the tab list says it.
fn progress(c: &mut Conn, id: u32) -> Progress {
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            return l.sessions().map(Result::unwrap).find(|s| s.id == id).expect("the session").progress;
        }
    }
}

#[test]
fn a_program_tells_how_far_it_is() {
    // FR-TAB-17: each state, and an error or a pause that says no share keeps the one before.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script =
        "for s in 4 '1;40' 2 '4;' '2;70' 3 2 '1;100' 0 4; do read x; printf '\\033]9;4;%s\\007' \"$s\"; done; sleep 30";
    let id = new_session(&mut c, &["sh", "-c", script]);
    assert_eq!(progress(&mut c, id), Progress::None);
    for want in [
        // Nothing before it to keep: the whole strip.
        Progress::Paused(100),
        Progress::Share(40),
        Progress::Error(40),
        Progress::Paused(40),
        Progress::Error(70),
        Progress::Busy,
        Progress::Error(100),
        Progress::Share(100),
        Progress::None,
        Progress::Paused(100),
    ] {
        c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
        wait_for(&format!("{want:?}"), Duration::from_secs(5), || progress(&mut c, id) == want);
    }
}

#[test]
fn progress_ends_with_its_command_and_its_program() {
    // FR-TAB-17: a program that was killed takes nothing down itself.
    let d = Daemon::start(&["--idle-after", "0.3"]);
    let mut c = d.conn(ClientKind::Ctl);
    let mark = |m: &str| format!("printf '\\033]133;{m}\\007$ '");
    let on = "printf '\\033]9;4;1;50\\007'";
    for (what, end) in
        [("the end of a command", mark("D;1")), ("a prompt", mark("A")), ("a reset", "printf '\\033c'".into())]
    {
        let script = format!("{}; echo; {}; {on}; read x; {end}; sleep 30", mark("A"), mark("C"));
        let id = new_session(&mut c, &["sh", "-c", &script]);
        wait_for("the progress", Duration::from_secs(5), || progress(&mut c, id) == Progress::Share(50));
        // Silence ends no progress of a program that runs.
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(progress(&mut c, id), Progress::Share(50), "{what}");
        c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
        wait_for(what, Duration::from_secs(5), || progress(&mut c, id) == Progress::None);
    }
    // The program ended and its tab stays.
    let id = new_session(&mut c, &["sh", "-c", &format!("{on}; read x; exit 3")]);
    wait_for("the progress", Duration::from_secs(5), || progress(&mut c, id) == Progress::Share(50));
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    wait_for("its end", Duration::from_secs(5), || progress(&mut c, id) == Progress::None);
    assert_eq!(list(&mut c).into_iter().find(|r| r.id == id).unwrap().status, Status::Exited);
}

#[test]
fn progress_of_a_killed_program_goes_without_marks_too() {
    // FR-TAB-17: a shell that marks nothing: after the silence, when it is in front again.
    let d = Daemon::start_env(&["--idle-after", "0.5"], "shell_integration = false\n", &[("SHELL", "/bin/sh")]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[]);
    c.send(&Msg::Input { session: id, bytes: b"sh -c \"printf '\\033]9;4;1;50\\007'; exec sleep 60\"\r" }).unwrap();
    wait_for("the progress", Duration::from_secs(10), || progress(&mut c, id) == Progress::Share(50));
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(progress(&mut c, id), Progress::Share(50), "it runs, silent");
    c.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
    wait_for("its strip gone", Duration::from_secs(5), || progress(&mut c, id) == Progress::None);
}

/// A program that stands in for an agent, at `path`: built here, as in `a_prompt_helper_is_not_work`.
/// It prints at its start, as every agent draws its screen: fermad looks for a silent program twice,
/// 0.55 s after the shell's mark at the latest, and on a busy Mac the shell may start it later.
fn stand_in(path: &Path) {
    use std::io::Write as _;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut cc = Command::new("cc").args(["-x", "c", "-o"]).arg(path).arg("-").stdin(Stdio::piped()).spawn().unwrap();
    let program = b"#include <unistd.h>\nint main(void) { write(1, \" \", 1); sleep(60); return 0; }\n";
    cc.stdin.take().unwrap().write_all(program).unwrap();
    assert!(cc.wait().unwrap().success(), "cc did not build {}", path.display());
}

/// Waits for a tab list that says this agent of the session, by what fermad sends on its own: a
/// `List` would make it look.
fn until_agent(w: &mut Conn, id: u32, want: Option<Agent>, what: &str) {
    w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    loop {
        match w.recv().unwrap_or_else(|e| panic!("{what}: {want:?} never came: {e}")) {
            Msg::WindowState { tabs, .. } => {
                if tabs.sessions().map(Result::unwrap).any(|s| s.id == id && s.agent == want) {
                    return;
                }
            }
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

#[test]
fn a_tab_tells_the_agent_in_front_of_it() {
    // FR-TAB-18: from its start to its end, however it is installed: a file of its name, a link to
    // a file named after the version, a script. The shell's marks tell when.
    let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
    let named = d.dir.join("a/claude");
    stand_in(&named);
    let version = d.dir.join("share/claude/versions/2.1.351");
    stand_in(&version);
    let link = d.dir.join("b/claude");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&version, &link).unwrap();
    let script = d.dir.join("c/claude");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "#!/bin/sh\nsleep 60\n:\n").unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    for program in [&named, &link, &script] {
        let what = program.display().to_string();
        w.send(&Msg::Input { session: id, bytes: format!("{what}\r").as_bytes() }).unwrap();
        until_agent(&mut w, id, Some(Agent::Claude), &what);
        w.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
        until_agent(&mut w, id, None, &format!("the end of {what}"));
    }
    // In the place of the shell.
    w.send(&Msg::Input { session: id, bytes: format!("exec {}\r", named.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "exec");
}

#[test]
fn an_agent_that_takes_a_second_to_start_is_told_too() {
    // FR-TAB-18: Cursor's is `env`, a script of bash, then a node of its own; nothing it prints
    // sends a list of tabs then. Silent here: only a look of fermad's own finds it.
    let d = Daemon::start_env(&["--idle-after", "60"], "", &[("SHELL", "/bin/zsh")]);
    let program = d.dir.join("cursor-agent/versions/1/node");
    stand_in(&program);
    let script = d.dir.join("start");
    std::fs::write(&script, format!("sleep 0.9\nexec '{}'\n", program.display())).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let line = format!("/usr/bin/env sh {}\r", script.display());
    w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Cursor), "its start");
}

#[test]
fn a_list_for_another_client_hides_no_agent_from_the_window() {
    // FR-TAB-18, review: `fermactl list` looked at the program in front and kept to itself that
    // the agent had ended; the window's own look then found no change.
    let d = Daemon::start_env(&["--idle-after", "0.8"], "shell_integration = false\n", &[("SHELL", "/bin/sh")]);
    let program = d.dir.join("claude");
    stand_in(&program);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let line = format!("sh -c \"printf '\\033]2;at work\\007'; exec {}\"\r", program.display());
    w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status: Status::Idle, message: "", parts: 1, who: "", agents: "?" }).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    let pids = pids_of(&format!("^{}$", program.display()));
    assert!(Command::new("kill").arg(pids[0].to_string()).status().unwrap().success());
    wait_for("a list without it", Duration::from_secs(5), || agent_of(&mut c, id).is_none());
    until_agent(&mut w, id, None, "its end");
}

/// The agent of the session in a list of its own.
fn agent_of(c: &mut Conn, id: u32) -> Option<Agent> {
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            return l.sessions().map(Result::unwrap).find(|s| s.id == id).expect("the session").agent;
        }
    }
}

#[test]
fn an_agent_that_ended_in_a_shell_inside_the_shell_goes_too() {
    // FR-TAB-18, review: zsh marks its commands, the sh typed into it does not.
    let d = Daemon::start_env(&["--idle-after", "0.5"], "", &[("SHELL", "/bin/zsh")]);
    let program = d.dir.join("claude");
    stand_in(&program);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: b"sh\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    let line = format!("sh -c \"printf '\\033]2;at work\\007'; exec {}\"\r", program.display());
    w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status: Status::Idle, message: "", parts: 1, who: "", agents: "?" }).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    let pids = pids_of(&format!("^{}$", program.display()));
    assert!(Command::new("kill").arg(pids[0].to_string()).status().unwrap().success());
    until_agent(&mut w, id, None, "its end");
}

#[test]
fn an_agent_that_keeps_the_name_of_its_process_is_told() {
    // FR-TAB-18, review: a look found the same process by the same name and asked no further,
    // though it had become another program: here sh runs a script, then sh is the agent.
    let d = Daemon::start_env(&["--idle-after", "60"], "", &[("SHELL", "/bin/zsh")]);
    let agent = d.dir.join("claude");
    std::fs::write(&agent, "#!/bin/bash\nsleep 60\n:\n").unwrap();
    std::fs::set_permissions(&agent, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let script = d.dir.join("start");
    std::fs::write(&script, format!("sleep 0.9\nexec '{}'\n", agent.display())).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: format!("/bin/bash {}\r", script.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
}

#[test]
fn an_agent_at_the_end_of_a_pipe_is_told_not_its_children() {
    // FR-TAB-18, review: the leader of the group (`cat`) is gone; macOS lists the newest process
    // first, which is a child the agent started.
    let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
    let agent = d.dir.join("claude");
    std::fs::write(&agent, "#!/bin/sh\nsleep 61 &\nsleep 62 &\nprintf '\\033]2;at work\\007'\nsleep 60\n:\n").unwrap();
    std::fs::set_permissions(&agent, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: format!("true | {}\r", agent.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    let mut c = d.conn(ClientKind::Ctl);
    for _ in 0..20 {
        assert_eq!(agent_of(&mut c, id), Some(Agent::Claude));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_agent_is_told_in_a_shell_without_marks_whatever_prints() {
    // FR-TAB-18, review: with a status of its hooks and no new title nothing sent a list at its
    // start; and while the next program printed, the look after the silence never came.
    let d = Daemon::start_env(&["--idle-after", "60"], "shell_integration = false\n", &[("SHELL", "/bin/sh")]);
    let agent = d.dir.join("claude");
    std::fs::write(&agent, "#!/bin/sh\necho hello\nread x\n").unwrap();
    std::fs::set_permissions(&agent, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status: Status::Idle, message: "", parts: 1, who: "", agents: "?" }).unwrap();
    for turn in ["the first", "the second"] {
        w.send(&Msg::Input { session: id, bytes: format!("{}\r", agent.display()).as_bytes() }).unwrap();
        until_agent(&mut w, id, Some(Agent::Claude), turn);
        // Ctrl+C between two of its `sleep` would go to nobody: a file ends it.
        let enough = d.dir.join("enough");
        let _ = std::fs::remove_file(&enough);
        let next = format!("\rwhile [ ! -e '{}' ]; do echo busy; sleep 0.05; done\r", enough.display());
        w.send(&Msg::Input { session: id, bytes: next.as_bytes() }).unwrap();
        until_agent(&mut w, id, None, "its end, another program printing");
        std::fs::write(&enough, "").unwrap();
    }
}

#[test]
fn a_title_of_the_shell_keeps_its_first_symbol() {
    // FR-TAB-18, review: only what the agent set loses a sign: not the title of the shell from
    // before an agent that sets none, nor the one it sets as the agent ends.
    let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
    let agent = d.dir.join("claude");
    stand_in(&agent);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let mut c = d.conn(ClientKind::Ctl);
    let title = |c: &mut Conn| {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                return l.sessions().map(Result::unwrap).find(|s| s.id == id).expect("the session").title.to_string();
            }
        }
    };
    let line = "n=0; precmd() { n=$((n+1)); printf '\\033]2;\u{279c} proj %s\\007' $n }\r";
    w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    wait_for("the title of the shell", Duration::from_secs(10), || title(&mut c) == "\u{279c} proj 1");
    w.send(&Msg::Input { session: id, bytes: format!("{}\r", agent.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    assert_eq!(title(&mut c), "\u{279c} proj 1");
    w.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
    until_agent(&mut w, id, None, "its end");
    wait_for("the next title", Duration::from_secs(5), || title(&mut c).ends_with('2'));
    assert_eq!(title(&mut c), "\u{279c} proj 2");
}

#[test]
fn the_sign_in_the_title_of_an_agent_does_not_come_back_when_it_ended() {
    // FR-TAB-18, review: it was taken off only while the agent was in front: an ended tab and a
    // pinned one asleep had it again. While it turns, no list is sent.
    let d = Daemon::start(&[]);
    let program = d.dir.join("claude");
    std::fs::write(
        &program,
        "#!/bin/sh\nprintf '\\033]2;\u{2733} Fix it\\007'\nread x\ni=0\n\
         while [ $i -lt 20 ]; do printf '\\033]2;\u{25d0} Fix it\\007'; sleep 0.03; printf '\\033]2;\u{25d1} Fix it\\007'; \
         sleep 0.03; i=$((i+1)); done\nread x\nexit 3\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (mut w, _) = attach(&d, 0);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[program.to_str().unwrap()]);
    let title = |c: &mut Conn| {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                return l.sessions().map(Result::unwrap).find(|s| s.id == id).expect("the session").title.to_string();
            }
        }
    };
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    wait_for("its title", Duration::from_secs(5), || title(&mut c) == "Fix it");
    // The lists of the start and of the status have come.
    std::thread::sleep(Duration::from_millis(400));
    w.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    w.set_read_timeout(Some(Duration::from_millis(1000))).unwrap();
    let mut lists = 0;
    while let Ok(m) = w.recv() {
        lists += usize::from(matches!(m, Msg::WindowState { .. }));
    }
    assert!(lists <= 4, "{lists} lists for a title that only turns its sign");
    w.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    until_agent(&mut w, id, None, "its end");
    assert_eq!(title(&mut c), "Fix it");
}

#[test]
fn a_tab_with_an_agent_for_its_command_tells_it_until_it_ends() {
    // FR-TAB-18: `fermactl new -- claude`.
    let d = Daemon::start(&[]);
    let program = d.dir.join("claude");
    stand_in(&program);
    let (mut w, _) = attach(&d, 0);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[program.to_str().unwrap()]);
    until_agent(&mut w, id, Some(Agent::Claude), "its command");
    w.send(&Msg::Input { session: id, bytes: b"\x03" }).unwrap();
    until_agent(&mut w, id, None, "its end");
}

#[test]
fn an_agent_that_ended_in_a_shell_without_marks_goes() {
    // FR-TAB-18: nothing but the prompt of the shell tells its end.
    let d = Daemon::start_env(&["--idle-after", "0.5"], "shell_integration = false\n", &[("SHELL", "/bin/sh")]);
    let program = d.dir.join("claude");
    stand_in(&program);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    // It sets a title, as agents do.
    let line = format!("sh -c \"printf '\\033]2;at work\\007'; exec {}\"\r", program.display());
    w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    // The status is of its hook, the last one at its end (SessionEnd): the silence after it changes
    // no status and sends no list for that.
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status: Status::Idle, message: "", parts: 1, who: "", agents: "?" }).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    let pids = pids_of(&format!("^{}$", program.display()));
    assert_eq!(pids.len(), 1, "{pids:?}");
    assert!(Command::new("kill").arg(pids[0].to_string()).status().unwrap().success());
    until_agent(&mut w, id, None, "its end");
}

#[test]
fn the_last_progress_comes_also_after_a_tab_list_between() {
    // FR-TAB-17. Review: a tab list on the way (a new title) told a progress the events had not
    // told yet; back where the last event was, the program's last word seemed told already.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    // The BEL: its status is the terminal's, no turn to Idle sends another list later.
    let script = "printf '\\007\\033]9;4;1;50\\007'; sleep 0.5; printf '\\033]9;4;0\\007'; sleep 0.02; \
                  printf '\\033]9;4;3\\007\\033]2;busy now\\007'; sleep 0.03; printf '\\033]9;4;0\\007'; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    w.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    let (mut shown, mut titled) = (Progress::None, false);
    loop {
        match w.recv() {
            Ok(Msg::SessionEvent { session, event: Event::Progress(p) }) if session == id => shown = p,
            Ok(Msg::WindowState { tabs, .. }) => {
                if let Some(s) = tabs.sessions().map(Result::unwrap).find(|s| s.id == id) {
                    shown = s.progress;
                    titled |= s.title == "busy now";
                }
            }
            Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert!(titled, "the list with the new title came");
    assert_eq!((shown, progress(&mut c, id)), (Progress::None, Progress::None), "the window and fermad");
}

#[test]
fn progress_of_a_silent_script_stays() {
    // FR-TAB-17: a default command that is a script: what it runs is in its own group, so no
    // program seems to be in front of it.
    let config = "command = [\"/bin/sh\", \"-c\", \"printf '\\\\033]9;4;1;65\\\\007'; sleep 60; :\"]\n";
    let d = Daemon::start_with(&["--idle-after", "0.5"], config);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[]);
    wait_for("the progress", Duration::from_secs(5), || progress(&mut c, id) == Progress::Share(65));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(progress(&mut c, id), Progress::Share(65), "it runs, silent");
}

#[test]
fn a_flood_of_progress_is_told_ten_times_a_second_with_the_last_word() {
    // FR-TAB-17, NFR-IDLE: a program that says it thousands of times does not wake the window as
    // often; what it said last always comes, without more output; and no tab list goes with it.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let script = "read x; i=0; while [ $i -lt 20000 ]; do printf '\\033]9;4;1;%d\\007' $((i % 99)); i=$((i+1)); done; \
                  printf '\\033]9;4;1;99\\007'; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    w.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    // What came before it: the tab, its first status.
    while w.recv().is_ok() {
        w.send(&Msg::FrameReady).unwrap();
    }
    let t0 = Instant::now();
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    let (mut told, mut lists, mut last, mut until) = (0u32, 0u32, Progress::None, t0);
    // Silence is the end only once fermad knows the last word: on a busy machine the program itself
    // stood still for longer.
    let mut all_said = false;
    loop {
        match w.recv() {
            Ok(Msg::SessionEvent { session, event: Event::Progress(p) }) => {
                assert_eq!(session, id);
                (told, last, until) = (told + 1, p, Instant::now());
            }
            Ok(Msg::WindowState { .. }) => lists += 1,
            Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
            Ok(_) => {}
            Err(_) if all_said => break,
            Err(_) => {
                assert!(t0.elapsed() < Duration::from_secs(60), "the program never came to its last word");
                all_said = progress(&mut c, id) == Progress::Share(99);
            }
        }
    }
    let secs = (until - t0).as_secs_f64();
    assert_eq!(last, Progress::Share(99), "{told} told in {secs:.2} s");
    assert!(f64::from(told) <= secs * 10.0 + 2.0, "{told} told in {secs:.2} s");
    // Its status went to Working and to Idle: not a list for each step.
    assert!(lists <= 4, "{lists} tab lists");
}

#[test]
fn a_flood_of_calls_is_told_ten_times_a_second_with_the_last_word() {
    // FR-AG-12, NFR-IDLE: an agent's calls a millisecond apart do not wake the window as often;
    // what it does last always comes, also when nothing else happens after it; no tab list goes
    // with it; a hook that changes nothing tells nothing. A slow Mac needs more than the 5 s of
    // silence after which a tab is idle, and that is a tab list of its own.
    let d = Daemon::start(&["--idle-after", "60"]);
    let mut c = d.conn(ClientKind::Ctl);
    let mut w = d.conn(ClientKind::Window);
    w.send(&Msg::WindowAttach { window: 0, adopt: 0, cols: 40, rows: 10 }).unwrap();
    let id = new_session(&mut c, &["sleep", "60"]);
    w.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    while w.recv().is_ok() {
        w.send(&Msg::FrameReady).unwrap();
    }
    let doing = |c: &mut Conn, step, call: &str, text: &str| {
        c.send(&Msg::Doing { session: id, step, call, text }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let t0 = Instant::now();
    for i in 0..500 {
        let call = format!("toolu_{i}");
        doing(&mut c, DoingStep::Start, &call, &format!("Reading file{i}.rs"));
        doing(&mut c, DoingStep::End, &call, "");
    }
    doing(&mut c, DoingStep::Start, "toolu_last", "cargo test");
    let (mut told, mut lists, mut last, mut until) = (0u32, 0u32, (String::new(), None), t0);
    loop {
        match w.recv() {
            Ok(Msg::SessionEvent { session, event: Event::Doing { text, running_ms } }) => {
                assert_eq!(session, id);
                (told, last, until) = (told + 1, (text.to_string(), running_ms), Instant::now());
            }
            Ok(Msg::WindowState { .. }) => lists += 1,
            Ok(Msg::Screen(_)) => w.send(&Msg::FrameReady).unwrap(),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let secs = (until - t0).as_secs_f64();
    assert_eq!(last.0, "cargo test", "{told} told in {secs:.2} s");
    assert!(last.1.is_some(), "it runs");
    assert!(f64::from(told) <= secs * 10.0 + 2.0, "{told} told in {secs:.2} s");
    assert_eq!(lists, 0, "no tab list for it");
    // The same again, and the end of another call: nothing new to tell.
    doing(&mut c, DoingStep::Start, "toolu_last", "cargo test");
    doing(&mut c, DoingStep::End, "toolu_other", "");
    w.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    assert!(!matches!(w.recv(), Ok(Msg::SessionEvent { event: Event::Doing { .. }, .. })), "told again");
}

// ---- output that changes nothing on the screen (NFR-IDLE-3, NFR-PERF-7) ----

#[test]
fn output_that_changes_nothing_on_the_screen_sends_no_frame() {
    // An empty update cost the window a whole frame: an agent that only changes its title, or a
    // program that tells its progress, kept it drawing (20 ms of CPU a second, 138 MB for 33).
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = "printf 'ready'; while IFS= read -r l; do printf \"$l\"; done";
    let id = new_session(&mut c, &["sh", "-c", &format!("stty -echo; {script}")]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "ready");
    v.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    // The frames that come for what a program prints, all taken.
    let mut frames = |c: &mut Conn, m: &mut Mirror, what: &str| {
        c.send(&Msg::Input { session: id, bytes: format!("{what}\n").as_bytes() }).unwrap();
        let mut n = 0;
        loop {
            match v.recv() {
                Ok(Msg::Screen(u)) => {
                    m.apply(&u).unwrap();
                    n += 1;
                    v.send(&Msg::FrameReady).unwrap();
                }
                Ok(_) => {}
                Err(_) => return n,
            }
        }
    };
    frames(&mut c, &mut m, "");
    for quiet in [
        r"\033]2;a title\007",
        r"\033]9;4;1;40\007",
        r"\033]7;file:///tmp\007",
        r"\007",
        r"\033[1;31m",
        r"\033[0m",
        r"\033[s\033[5;5H\033[u",
        r"\033[?2026h\033[?2026l",
        r"\033[?25l\033[?25h",
    ] {
        assert_eq!(frames(&mut c, &mut m, quiet), 0, "{quiet}");
    }
    // What the window shows, or acts on, does come, with the styles asked for before it.
    for (told, what) in [
        (r"\033[3;7H", "the cursor"),
        (r"\033[?25l", "it hides"),
        (r"\033[?25h", "it shows"),
        (r"\033[5 q", "its shape"),
        (r"\033[?2004h", "a mode of the paste"),
        (r"\033[>1u", "a mode of the keys"),
        (r"\033[32mX", "a letter"),
        (r"\033[2J", "an empty screen"),
    ] {
        assert!(frames(&mut c, &mut m, told) >= 1, "{what}");
    }
    assert_eq!((m.cursor.x, m.cursor.y), (7, 2));
    frames(&mut c, &mut m, r"\033[35m");
    frames(&mut c, &mut m, r"\033[HZ");
    assert_eq!(m.row_text(0).trim_end(), "Z");
    assert_eq!(m.style(m.row(0)[0]).fg, ferma_core::Color::indexed(5), "a style interned in silence");
}

#[test]
fn a_view_of_the_history_is_quiet_too_and_gets_its_marks() {
    // Scrolled back, nothing is drawn for a title either; the mark of a command that ends there
    // and a history erased under the view do come.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = "stty -echo; printf '\\033]133;A\\007$ x\\n\\033]133;C\\007'; i=0; while [ $i -lt 30 ]; do \
                  echo line $i; i=$((i+1)); done; printf ready; while IFS= read -r l; do printf \"$l\"; done";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "ready");
    v.send(&Msg::FrameReady).unwrap();
    let back = m.history as u64;
    v.send(&Msg::Viewport { session: id, offset: back }).unwrap();
    screen_until(&mut v, &mut m, "$ x");
    v.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let mut frames = |c: &mut Conn, m: &mut Mirror, what: &str| {
        v.send(&Msg::FrameReady).unwrap();
        c.send(&Msg::Input { session: id, bytes: format!("{what}\n").as_bytes() }).unwrap();
        let mut n = 0;
        loop {
            match v.recv() {
                Ok(Msg::Screen(u)) => {
                    m.apply(&u).unwrap();
                    n += 1;
                    v.send(&Msg::FrameReady).unwrap();
                }
                Ok(_) => {}
                Err(_) => return n,
            }
        }
    };
    frames(&mut c, &mut m, "");
    assert_eq!(frames(&mut c, &mut m, r"\033]2;a title\007"), 0);
    let failed = ferma_core::RowFlags::FAILED;
    let mark = |m: &Mirror| (0..m.rows).any(|y| m.row_flags(y).contains(failed));
    assert!(!mark(&m));
    assert!(frames(&mut c, &mut m, r"\033]133;D;3\007") >= 1);
    assert!(mark(&m), "its command failed");
    assert!(frames(&mut c, &mut m, r"\033[3J") >= 1);
    assert_eq!(m.history, 0);
    assert!((0..m.rows).any(|y| m.row_text(y).contains("ready")), "the live screen: its history is gone");
}

#[test]
fn an_agent_that_asks_waits_for_the_answer_and_then_goes_on() {
    // FR-AG-1, FR-AG-2: no hook tells of an answer before the command it allowed has ended; the
    // keys that answer do. What the agent printed or rang meanwhile changes nothing.
    let d = Daemon::start(&["--idle-after", "0.5"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id =
        new_session(&mut c, &["sh", "-c", "stty raw -echo; while :; do dd bs=64 count=1 2>/dev/null | od -c; done"]);
    let seen = |c: &mut Conn| {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                let s = l.sessions().map(Result::unwrap).find(|s| s.id == id).unwrap();
                return (s.status, s.status_message.to_string());
            }
        }
    };
    let told = |c: &mut Conn, status, message, parts| {
        c.send(&Msg::SetStatus { session: id, status, message, parts, who: "", agents: "?" }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let say = |c: &mut Conn, status, message| told(c, status, message, 1);
    let ask = "Allow Bash: rm -rf node_modules";
    // Not an answer: an arrow, the window that comes to the front, a letter.
    for keys in [&b"\x1b[B"[..], b"\x1bOA", b"\x1b[I", b"\x1b[O", b"x", b"\x1b[<0;3;4M"] {
        say(&mut c, Status::Asking, ask);
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(seen(&mut c), (Status::Asking, ask.to_string()), "{keys:?}");
    }
    // What would turn the text round, or hide in it, shows: one decides by it.
    say(&mut c, Status::Asking, "Allow Bash: ls \u{202E}fr mr\u{200B} \u{2066}x\n👩\u{200D}💻");
    assert_eq!(seen(&mut c).1, "Allow Bash: ls \u{FFFD}fr mr\u{FFFD} \u{FFFD}x👩\u{200D}💻");
    say(&mut c, Status::Asking, ask);
    // A question in parts: one answer a part and one more for its Submit; Esc or Ctrl+C at once.
    for (parts, answers) in [("A? (and 1 more)", 3), ("A? (and 2 more)", 4)] {
        told(&mut c, Status::Asking, parts, answers - 1);
        for i in 0..answers - 1 {
            c.send(&Msg::Input { session: id, bytes: if i % 2 == 0 { b"\r" } else { b"1" } }).unwrap();
            std::thread::sleep(Duration::from_millis(150));
            assert_eq!(seen(&mut c).0, Status::Asking, "{parts}: {i}");
        }
        c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
        wait_for("the last answer", Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
    }
    // Review: a number in the text typed for "no, and say why" is no answer; Enter sends it.
    say(&mut c, Status::Asking, ask);
    for keys in [&b"port "[..], b"8", b"0"] {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(seen(&mut c).0, Status::Asking, "{keys:?}");
    }
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    wait_for("the text sent", Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
    // Parts are told, not read from the text: a command or a question may end with the same words.
    for text in ["Allow WebSearch: rust (and 2 more)", "Keep it? (and 2 more)"] {
        say(&mut c, Status::Asking, text);
        c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
        wait_for("one answer", Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
    }
    // Review: text in any letters, Shift+Enter in it (a new line, as the kitty keys write it), and
    // a paste are text too: the digit after them is part of it.
    for keys in [&["шаг".as_bytes(), b"2"][..], &[b"fix", b"\x1b[13;2u", b"2"]] {
        say(&mut c, Status::Asking, ask);
        for k in keys {
            c.send(&Msg::Input { session: id, bytes: k }).unwrap();
            std::thread::sleep(Duration::from_millis(120));
            assert_eq!(seen(&mut c).0, Status::Asking, "{k:?}");
        }
    }
    // Review: text erased again leaves a digit to answer.
    say(&mut c, Status::Asking, ask);
    for keys in [&b"ab"[..], b"\x7f\x7f", b"1"] {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(120));
    }
    wait_for("erased, then 1", Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
    say(&mut c, Status::Asking, ask);
    for keys in [&b"abc"[..], b"\x7f", b"1"] {
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        std::thread::sleep(Duration::from_millis(120));
    }
    assert_eq!(seen(&mut c).0, Status::Asking, "some of it left");
    c.send(&Msg::Input { session: id, bytes: b"\x15" }).unwrap();
    c.send(&Msg::Input { session: id, bytes: b"2" }).unwrap();
    wait_for("Ctrl+U erases the line", Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
    say(&mut c, Status::Asking, ask);
    c.send(&Msg::Paste { session: id, bytes: b"use port" }).unwrap();
    c.send(&Msg::Input { session: id, bytes: b"8" }).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(seen(&mut c).0, Status::Asking, "after a paste");
    told(&mut c, Status::Asking, "A? (and 3 more)", 4);
    c.send(&Msg::Input { session: id, bytes: b"\x1b" }).unwrap();
    wait_for("Esc", Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
    told(&mut c, Status::Asking, "A? (and 3 more)", 4);
    say(&mut c, Status::Asking, "");
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(seen(&mut c), (Status::Asking, "A? (and 3 more)".into()), "a reminder does not count anew");
    // What else would turn the text round, hide in it or break its line.
    say(
        &mut c,
        Status::Asking,
        "a\u{061C}b\u{00AD}c\u{2028}d\u{2029}e\u{3164}f\u{E0041}g\u{180E}h\u{115F}i\u{FFA0}j❤\u{FE0F}",
    );
    assert_eq!(
        seen(&mut c).1,
        "a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}e\u{FFFD}f\u{FFFD}g\u{FFFD}h\u{FFFD}i\u{FFFD}j❤\u{FE0F}"
    );
    say(&mut c, Status::Asking, ask);
    // The reminder a few seconds later does not know what it is about.
    say(&mut c, Status::Asking, "");
    assert_eq!(seen(&mut c), (Status::Asking, ask.to_string()));
    // Enter, a number, "yes to all", Esc and Ctrl+C, as both key protocols write them.
    for keys in [&b"\r"[..], b"2", b"\x1b[Z", b"\x1b", b"\x1b[27u", b"\x03", b"\x1b[99;5u", b"\x1b[13u"] {
        say(&mut c, Status::Asking, ask);
        c.send(&Msg::Input { session: id, bytes: keys }).unwrap();
        wait_for(&format!("{keys:?} answers"), Duration::from_secs(3), || seen(&mut c).0 != Status::Asking);
        assert_eq!(seen(&mut c).1, "", "{keys:?}");
    }
    // Refused, the agent says nothing more: the silence is told, with no word from a hook.
    wait_for("idle", Duration::from_secs(3), || seen(&mut c).0 == Status::Idle);
    // An answer is one only to a question.
    say(&mut c, Status::TurnDone, "");
    c.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(seen(&mut c).0, Status::TurnDone);
}

#[test]
fn a_view_far_back_hears_nothing_of_output_it_does_not_show() {
    // NFR-IDLE-3. Review: a view deeper than the hot rows, or one that shows no row of the live
    // screen, still got a whole frame for a title, a progress or a spinner down on the screen.
    let d = Daemon::start_with(&[], "history.hot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let script = "stty -echo; seq 1 3000; printf ready; while IFS= read -r l; do printf \"$l\"; done";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "ready");
    v.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let frames = |v: &mut Conn, c: &mut Conn, m: &mut Mirror, what: &[u8]| {
        v.send(&Msg::FrameReady).unwrap();
        c.send(&Msg::Input { session: id, bytes: what }).unwrap();
        let mut n = 0;
        loop {
            match v.recv() {
                Ok(Msg::Screen(u)) => {
                    m.apply(&u).unwrap();
                    n += 1;
                    v.send(&Msg::FrameReady).unwrap();
                }
                Ok(_) => {}
                Err(_) => return n,
            }
        }
    };
    let spin = |n: u32| format!("\\033[s\\033[10;1Hspin {n}\\033[u\n");
    for (offset, deep) in [(2000u64, true), (30, false)] {
        v.send(&Msg::Viewport { session: id, offset }).unwrap();
        frames(&mut v, &mut c, &mut m, b"");
        assert!(m.offset as u64 == offset, "{offset}: the view is there ({})", m.offset);
        let top = m.row_text(0);
        for (i, quiet) in ["\\033]2;a title\\007\n", "\\033]9;4;1;40\\007\n"].iter().enumerate() {
            assert_eq!(frames(&mut v, &mut c, &mut m, quiet.as_bytes()), 0, "{offset} {i}");
        }
        for n in 0..3 {
            assert_eq!(frames(&mut v, &mut c, &mut m, spin(n).as_bytes()), 0, "{offset}: the spinner below, {n}");
        }
        assert_eq!(m.row_text(0), top, "{offset}: the view stays");
        let _ = deep;
    }
    // Review: scrolled by less than a screen, its rows still shown, while the program redraws the
    // bottom row (a progress, `\r` and a bar) where the cursor is, out of the view.
    v.send(&Msg::Viewport { session: id, offset: 3 }).unwrap();
    frames(&mut v, &mut c, &mut m, b"");
    for n in 1..5 {
        let bar = format!("\\r{}\n", "#".repeat(n * 3));
        assert_eq!(frames(&mut v, &mut c, &mut m, bar.as_bytes()), 0, "a bar of {n}");
    }
    // Back at the bottom the spinner is there, as it is now.
    v.send(&Msg::Viewport { session: id, offset: 0 }).unwrap();
    frames(&mut v, &mut c, &mut m, b"");
    assert_eq!(m.row_text(9).trim_end(), "############");
}

#[test]
fn a_window_that_comes_later_is_told_the_limits() {
    // FR-AG-13, review: the account's limits went to the windows only when they changed; a window
    // opened afterwards (Cmd+N, the app started again) showed none.
    let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
    // A program Ferma takes for Claude Code (FR-TAB-18): a script by that name; it tells its run.
    let claude = d.dir.join("claude");
    let run_file = d.dir.join("run");
    std::fs::write(&claude, format!("#!/bin/sh\necho \"$FERMA_RUN\" > '{}'\nsleep 60\n:\n", run_file.display()))
        .unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: format!("{}\r", claude.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    let end = Instant::now() + Duration::from_secs(10);
    let run = loop {
        if let Ok(r) = std::fs::read_to_string(&run_file).map(|r| r.trim().to_string())
            && !r.is_empty()
        {
            break r;
        }
        assert!(Instant::now() < end, "the run was not told");
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut c = d.conn(ClientKind::Ctl);
    let json = r#"{"model":{"display_name":"Opus 5.5"},"context_window":{"used_percentage":40},"rate_limits":{"five_hour":{"used_percentage":74,"resets_at":4102444800}}}"#;
    std::fs::write(d.socket.with_file_name(format!("agent-{run}-{id}.json")), format!("{json}\n")).unwrap();
    let limit = |c: &mut Conn| -> Option<u64> {
        c.send(&Msg::Stats).unwrap();
        let Msg::Counters(l) = c.recv().unwrap() else { panic!("counters") };
        let items: Vec<(String, u64)> = l.counters().filter_map(Result::ok).map(|(k, v)| (k.to_string(), v)).collect();
        items.iter().find(|(k, _)| k == "limits.five_hour").map(|(_, v)| *v)
    };
    // Until the agent is known in the tab and the file read: a hook of a turn asks for it.
    let end = Instant::now() + Duration::from_secs(10);
    while limit(&mut c) != Some(74) {
        assert!(Instant::now() < end, "the limits were not read");
        c.send(&Msg::SetStatus { session: id, status: Status::TurnDone, message: "", parts: 0, who: "", agents: "?" })
            .unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
        std::thread::sleep(Duration::from_millis(300));
    }
    let mut w = d.conn(ClientKind::Window);
    w.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    loop {
        match w.recv() {
            Ok(Msg::SessionEvent { event: Event::Limits { limits, .. }, .. }) => {
                assert_eq!(limits.five_hours, Some((74, 4102444800)));
                break;
            }
            Ok(_) => {}
            Err(e) => panic!("no limits for the window: {e}"),
        }
    }
}

/// FR-AG-13: what the window of `id` shows of its agent's context, once it is `want`.
fn until_context(w: &mut Conn, id: u32, want: Option<u8>, what: &str) {
    w.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    loop {
        match w.recv().unwrap_or_else(|e| panic!("{what}: the window never showed {want:?}: {e}")) {
            Msg::WindowState { tabs, .. } => {
                if tabs.sessions().map(Result::unwrap).any(|s| s.id == id && s.context == want) {
                    return;
                }
            }
            Msg::SessionEvent { session, event: Event::Agent { context, .. } } if session == id && context == want => {
                return;
            }
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

#[test]
fn a_window_is_told_when_what_the_agent_told_is_forgotten() {
    // FR-AG-13, review: `/clear` twice, before a prompt of the second conversation: the tab was
    // already idle, so its window went on showing what the second one told, and its file, still
    // there, was read again.
    let d = Daemon::start_env(&[], "", &[("SHELL", "/bin/zsh")]);
    let claude = d.dir.join("claude");
    let run_file = d.dir.join("run");
    std::fs::write(&claude, format!("#!/bin/sh\necho \"$FERMA_RUN\" > '{}'\nsleep 60\n:\n", run_file.display()))
        .unwrap();
    std::fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: format!("{}\r", claude.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "its start");
    let end = Instant::now() + Duration::from_secs(10);
    let run = loop {
        if let Ok(r) = std::fs::read_to_string(&run_file).map(|r| r.trim().to_string())
            && !r.is_empty()
        {
            break r;
        }
        assert!(Instant::now() < end, "the run was not told");
        std::thread::sleep(Duration::from_millis(20));
    };
    let file = d.socket.with_file_name(format!("agent-{run}-{id}.json"));
    let write = |talk: &str, context: u32| {
        let json = format!(
            r#"{{"session_id":"{talk}","model":{{"display_name":"Opus 5.5"}},"context_window":{{"used_percentage":{context}}}}}"#
        );
        std::fs::write(&file, json + "\n").unwrap();
    };
    let mut c = d.conn(ClientKind::Ctl);
    let ask = |c: &mut Conn, m: &Msg| {
        c.send(m).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done), "{m:?}");
    };
    let reads = |c: &mut Conn| -> u64 {
        c.send(&Msg::Stats).unwrap();
        let Msg::Counters(l) = c.recv().unwrap() else { panic!("counters") };
        l.counters().filter_map(Result::ok).find(|(k, _)| *k == "agents.files_read").map_or(0, |(_, v)| v)
    };
    let status = |status| Msg::SetStatus { session: id, status, message: "", parts: 0, who: "", agents: "?" };
    let (first, second) = ("3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55", "0b54d7aa-1111-4222-8333-123456789abc");
    ask(&mut c, &Msg::Conversation { session: id, agent: "claude", id: first, pid: 0, started: 0 });
    write(first, 40);
    ask(&mut c, &status(Status::Working));
    until_context(&mut w, id, Some(40), "the first conversation");
    // `/clear`: SessionEnd.
    ask(&mut c, &status(Status::Idle));
    until_context(&mut w, id, None, "the first ended");
    // The second writes before its first prompt; a hook of the tab (here SessionEnd again: idle
    // stays idle) has it read.
    write(second, 2);
    ask(&mut c, &status(Status::Idle));
    until_context(&mut w, id, Some(2), "the second, before its prompt");
    // `/clear` of the second: the status does not change, what it told goes all the same.
    let before = reads(&mut c);
    ask(&mut c, &status(Status::Idle));
    until_context(&mut w, id, None, "the second ended");
    let end = Instant::now() + Duration::from_secs(10);
    while reads(&mut c) == before {
        assert!(Instant::now() < end, "no read after the hook");
        std::thread::sleep(Duration::from_millis(50));
    }
    c.send(&Msg::List).unwrap();
    let context = loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            break l.sessions().map(Result::unwrap).find(|s| s.id == id).unwrap().context;
        }
    };
    assert_eq!(context, None, "its file, still there, is not read again");
}

// ---- review of the whole project, 2026-12-22 ----

/// fermad as `start` has it, by a command line of the test's own (`$0`: its program).
fn by_hand(before: &str, args: &str, stderr: Stdio) -> Daemon {
    let dir = std::env::temp_dir().join(format!("fermad-test-{}-{}", std::process::id(), rand()));
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("fermad.sock");
    let child = Command::new("/bin/sh")
        .args(["-c", &format!("{before} exec \"$0\" --foreground {args} --socket '{}'", socket.display())])
        .arg(env!("CARGO_BIN_EXE_fermad"))
        .env("SHELL", "/bin/sh")
        .env("HOME", &dir)
        .env("FERMA_CONFIG", dir.join("config.toml"))
        .stdin(Stdio::null())
        .stderr(stderr)
        .spawn()
        .unwrap();
    let d = Daemon { child, socket, dir };
    wait_for("fermad", Duration::from_secs(5), || Conn::connect(&d.socket).is_ok());
    d
}

#[test]
fn a_log_that_cannot_be_written_ends_nothing() {
    // NFR-REL-5: `eprintln!` panics when its line cannot be written, and fermad's log is a file:
    // on a full disk the next session started or ended took every session with it. Here the log
    // is a pipe nobody reads.
    let (nobody, log) = std::io::pipe().unwrap();
    drop(nobody);
    let mut d = by_hand("", "--stay", Stdio::from(log));
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sleep", "60"]);
    for _ in 0..3 {
        new_session(&mut c, &["true"]);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(d.child.try_wait().unwrap().is_none(), "fermad fell");
    assert!(list(&mut c).iter().any(|r| r.id == id));
}

#[test]
fn an_update_nobody_comes_back_after_spins_nothing() {
    // FR-SES-10, invariant 2: with sessions and no client since its start the new fermad had a
    // deadline in the past for good: a turn of the loop after another, a core of the Mac.
    let d = by_hand("", "", Stdio::null());
    let mut c = d.conn(ClientKind::Ctl);
    new_session(&mut c, &["sleep", "60"]);
    drop(c);
    // The app that asked goes at once.
    let mut asks = Conn::connect(&d.socket).unwrap();
    asks.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(asks.recv().unwrap(), Msg::Done));
    drop(asks);
    std::thread::sleep(Duration::from_secs(12));
    let turns = counter(&mut d.conn(ClientKind::Ctl), "daemon.wakeups");
    assert!(turns < 500, "{turns} turns of the loop with nothing to do");
}

#[test]
fn an_update_marks_no_tab_as_new() {
    // FR-SES-10: the screens rebuilt after an update counted as output: every tab in the back
    // came back with something unread and at work, and a true mark was lost among them.
    let d = Daemon::start(&["--idle-after", "1"]);
    let (mut w, _) = attach(&d, 0);
    let mut c = d.conn(ClientKind::Ctl);
    let words = ["one", "two"];
    let ids = words.map(|word| new_session(&mut c, &["sh", "-c", &format!("echo {word}; sleep 60")]));
    let mut m = Mirror::default();
    for (id, word) in ids.into_iter().zip(words) {
        w.send(&Msg::TabActivate { session: id }).unwrap();
        // Read by the user: what a busy machine prints after the tab has left the front is not.
        screen_until(&mut w, &mut m, word);
    }
    let marks = |c: &mut Conn| -> Vec<(Status, bool)> {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                let all = l.sessions().map(Result::unwrap).filter(|s| ids.contains(&s.id));
                return all.map(|s| (s.status, s.activity)).collect();
            }
        }
    };
    let quiet = vec![(Status::Idle, false); 2];
    wait_for("the tabs to be quiet", Duration::from_secs(5), || marks(&mut c) == quiet);
    ferma_client::upgrade(&d.socket, Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = d.conn(ClientKind::Ctl);
    assert_eq!(marks(&mut c), quiet);
}

#[test]
fn who_waits_for_a_descriptor_is_answered_when_one_is_free() {
    // macOS tells of a connection once: those that waited while `accept` had no descriptor waited
    // until somebody else came.
    let d = by_hand("ulimit -n 40;", "--stay", Stdio::null());
    let connect = || {
        let mut c = Conn::connect(&d.socket).unwrap();
        let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
        let how = c.hello(ClientKind::Ctl).err().map(|e| e.kind());
        (c, how)
    };
    // The first one there is no descriptor for is closed by macOS; the next waits, alone.
    let mut many = Vec::new();
    while let (c, None) = connect() {
        many.push(c);
        assert!(many.len() < 40, "more connections than descriptors");
    }
    let (mut last, how) = connect();
    assert_eq!(how, Some(std::io::ErrorKind::WouldBlock), "it waits");
    // One leaves: one turn of the loop, and nothing comes after it.
    drop(many.pop());
    last.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let answer = last.recv().expect("answered once the others left");
    assert!(matches!(answer, Msg::Welcome { .. }), "{answer:?}");
}

#[test]
fn what_an_agent_told_ends_with_it() {
    // FR-AG-2: killed while it asked, the agent left "waits for an answer" for good: in the Dock's
    // count, and where Cmd+J goes. After `/exit` its "idle" stayed, and no command of the shell
    // showed as working any more. Only stopped, it goes on with what it told.
    let d = Daemon::start_env(&["--idle-after", "0.5"], "", &[("SHELL", "/bin/zsh")]);
    let claude = d.dir.join("claude");
    stand_in(&claude);
    let mut c = d.conn(ClientKind::Ctl);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let start = |w: &mut Conn, line: String| {
        w.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
        until_agent(w, id, Some(Agent::Claude), &line);
    };
    let status = |c: &mut Conn| list(c).iter().find(|r| r.id == id).unwrap().status;
    let tell = |c: &mut Conn, status| {
        c.send(&Msg::SetStatus { session: id, status, message: "Allow Bash", parts: 1, who: "", agents: "?" }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let front = || {
        let out = Command::new("pgrep").args(["-f", &format!("^{}$", claude.display())]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    start(&mut w, format!("{}\r", claude.display()));
    tell(&mut c, Status::Asking);
    w.send(&Msg::Input { session: id, bytes: b"\x1a" }).unwrap();
    until_agent(&mut w, id, None, "Ctrl+Z");
    // The key was an answer of the user's, as far as fermad knows; what the agent tells then stays.
    tell(&mut c, Status::Asking);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status(&mut c), Status::Asking, "stopped, not ended");
    start(&mut w, "fg\r".into());
    tell(&mut c, Status::Asking);
    assert!(Command::new("kill").args(["-9", &front()]).status().unwrap().success());
    until_agent(&mut w, id, None, "killed");
    wait_for("the question to go", Duration::from_secs(3), || status(&mut c) == Status::Idle);
    start(&mut w, format!("{}\r", claude.display()));
    tell(&mut c, Status::Idle);
    assert!(Command::new("kill").arg(front()).status().unwrap().success());
    until_agent(&mut w, id, None, "ended");
    w.send(&Msg::Input { session: id, bytes: b"while :; do echo x; sleep 0.1; done\r" }).unwrap();
    wait_for("the shell's command to show as working", Duration::from_secs(5), || status(&mut c) == Status::Working);
}

#[test]
fn the_focus_and_the_pointer_are_not_typing() {
    // FR-VT-4, FR-VT-14: the window tells the program of them (modes 1004 and 1003). The view of
    // the history stays where it is; a shell whose program was killed with the modes on gets
    // nothing in its line.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let script = "stty -echo raw; i=0; while [ $i -lt 100 ]; do printf 'row%s\\r\\n' $i; i=$((i+1)); done; \
                  dd bs=1 count=13 2>/dev/null | od -An -c | tr -d ' \\n'; printf ' heard'; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "row99");
    v.send(&Msg::Viewport { session: id, offset: 50 }).unwrap();
    screen_until(&mut v, &mut m, "row49");
    v.send(&Msg::Input { session: id, bytes: b"\x1b[I" }).unwrap();
    v.send(&Msg::Input { session: id, bytes: b"\x1b[<35;3;4M" }).unwrap();
    v.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    while let Ok(msg) = v.recv() {
        if let Msg::Screen(u) = msg {
            m.apply(&u).unwrap();
            v.send(&Msg::FrameReady).unwrap();
        }
    }
    assert!(m.offset >= 50, "the view went to the end ({})", m.offset);
    v.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    v.send(&Msg::Viewport { session: id, offset: 0 }).unwrap();
    screen_until(&mut v, &mut m, "033[I033[<35;3;4M heard");
    // At the prompt of a shell.
    let id = new_session(&mut c, &[]);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    for bytes in [&b"\x1b[I"[..], b"\x1b[<35;3;4M", b"\x1b[<51;3;4M", b"\x1b[MC!!", b"echo a", b"\x1b[O", b"b\r"] {
        v.send(&Msg::Input { session: id, bytes }).unwrap();
    }
    let text = screen_until(&mut v, &mut m, "\nab");
    assert!(!text.contains("35;") && !text.contains("51;"), "{text}");
}

#[test]
fn a_line_that_wraps_is_joined_in_the_deep_history_too() {
    // FR-IN-10, FR-HIS-6: rows from the warm tier came to the window without their wraps.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let script =
        "printf 'https://example.com/a/very/long/path/of/an/address/that/wraps\\n'; seq 1 3000; echo done; sleep 60";
    let id = new_session(&mut c, &["sh", "-c", script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "done");
    v.send(&Msg::Viewport { session: id, offset: u64::MAX }).unwrap();
    screen_until(&mut v, &mut m, "https://");
    let y = (0..m.rows).find(|&y| m.row_text(y).starts_with("https://")).unwrap();
    assert!(m.row_flags(y).contains(ferma_core::RowFlags::WRAPPED), "{:?}", m.row_flags(y));
    assert!(!m.row_flags(y + 1).contains(ferma_core::RowFlags::WRAPPED));
}

#[test]
fn a_copy_from_the_deep_history_is_the_copy_from_the_screen() {
    // FR-IN-8, FR-VT-9, review: a sign in a skin tone, a family took four columns there, and the
    // copy began two characters too far to the left; then the tone went with the text after it. The
    // last one: a tone put beside a hand by a cursor move stands in a cell of its own.
    let d = Daemon::start_with(&[], "[history]\nhot_rows = 100\n");
    let mut c = d.conn(ClientKind::Ctl);
    let rows = ["👍🏽abc", "👩‍💻abc", "🇺🇸abc", "你abc", "e\u{301}abc", "x👍🏽 y", "👍x\\033[3G🏽abc", "👩‍x\\033[3G💻abc"];
    let script = format!("printf '{}\\n'; read x; seq 1 3000; echo done; sleep 60", rows.join("\\n"));
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 40, rows: 12 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "x👍🏽 y");
    let mut copies = |what: &str| {
        let mut all = Vec::new();
        for (row, text) in rows.iter().enumerate() {
            for (from, to) in (0..8u16).flat_map(|a| (a..8).map(move |b| (a, b))) {
                let row = row as u64;
                let span = ferma_proto::Span { from_row: row, from_col: from, to_row: row, to_col: to, rect: false };
                c.send(&Msg::Copy { request: 9, session: id, span }).unwrap();
                match c.recv().unwrap() {
                    Msg::Text { request: 9, utf8 } => all.push(format!("{text} {from}..={to} {utf8:?}")),
                    other => panic!("{what}: {other:?}"),
                }
            }
        }
        all
    };
    let hot = copies("hot");
    assert!(hot.contains(&"👍🏽abc 2..=4 \"abc\"".to_string()), "{hot:#?}");
    v.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    screen_until(&mut v, &mut m, "done");
    let deep = copies("deep");
    let other: Vec<_> = hot.iter().zip(&deep).filter(|(h, d)| h != d).collect();
    assert!(other.is_empty(), "{} of {}: {other:#?}", other.len(), hot.len());
}

#[test]
fn an_agent_that_goes_on_was_answered_by_whatever_means() {
    // FR-AG-2: "Yes" clicked with the mouse left "needs an answer" on the tab until the end of the
    // turn: no hook tells of it, and where the click went is the agent's to know. Its title tells
    // (Claude Code 2.1.355, recorded): it stands (\u{2733}) with the question and turns (\u{25d0} \u{25d1})
    // from the answer on.
    let d = Daemon::start(&["--idle-after", "60"]);
    let mut c = d.conn(ClientKind::Ctl);
    let pipe = d.dir.join("titles");
    assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    let script = format!("stty raw -echo; exec 3<>'{}'; exec cat <&3", pipe.display());
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let mut out = std::fs::OpenOptions::new().read(true).write(true).open(&pipe).unwrap();
    let mut pipe_end = out.try_clone().unwrap();
    let ask = "Allow Bash: rm -rf old";
    let seen = |c: &mut Conn| {
        let r = list(c).into_iter().find(|r| r.id == id).unwrap();
        (r.status, r.title)
    };
    let hook = |c: &mut Conn, status, message, parts| {
        c.send(&Msg::SetStatus { session: id, status, message, parts, who: "", agents: "?" }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let mut n = 0;
    // A title of its own each time: once it is told, so is the sign in front of it.
    let mut title = |c: &mut Conn, sign: &str| {
        n += 1;
        std::io::Write::write_all(&mut out, format!("\x1b]2;{sign}Fix {n}.\x07").as_bytes()).unwrap();
        wait_for("the title", Duration::from_secs(5), || seen(c).1.ends_with(&format!("Fix {n}.")));
        seen(c).0
    };
    let (stands, turns) = ("\u{2733} ", ["\u{25d0} ", "\u{25d1} "]);
    hook(&mut c, Status::Working, "", 1);
    title(&mut c, turns[0]);
    // The hook may come before the title stands: the sign that still turns is no answer.
    hook(&mut c, Status::Asking, ask, 1);
    assert_eq!(title(&mut c, turns[1]), Status::Asking, "it has not stood yet");
    assert_eq!(title(&mut c, stands), Status::Asking);
    // A click may go past the choices; a new name of the conversation is no answer either.
    for click in [&b"\x1b[<0;3;4M"[..], b"\x1b[<0;3;4m"] {
        c.send(&Msg::Input { session: id, bytes: click }).unwrap();
    }
    assert_eq!(title(&mut c, stands), Status::Asking, "a click alone");
    for none in ["", "\u{279c} ", "\u{25d0}"] {
        assert_eq!(title(&mut c, none), Status::Asking, "{none:?} is no sign of its work");
    }
    assert_eq!(title(&mut c, turns[0]), Status::Working, "it goes on");
    assert!(list(&mut c).iter().any(|r| r.id == id && r.message.is_empty()), "and asks nothing");
    // The title stood before the hook came, as it mostly does. A question in parts, all answered.
    title(&mut c, stands);
    hook(&mut c, Status::Asking, "A? (and 1 more)", 2);
    assert_eq!(title(&mut c, turns[1]), Status::Working);
    // Only a question is answered: the end of a turn stays what it is.
    title(&mut c, stands);
    hook(&mut c, Status::TurnDone, "", 1);
    assert_eq!(title(&mut c, turns[0]), Status::TurnDone);
    // Gemini CLI, and an agent that turns the dots of Braille.
    for (rests, works) in [("\u{25c7} ", "\u{2726} "), ("", "\u{2802} ")] {
        title(&mut c, rests);
        hook(&mut c, Status::Asking, ask, 1);
        assert_eq!(title(&mut c, works), Status::Working, "{works:?}");
        title(&mut c, stands);
    }
    // Both titles in one read of a busy fermad: that it stood is not lost.
    title(&mut c, turns[0]);
    hook(&mut c, Status::Asking, ask, 1);
    assert_eq!(title(&mut c, "\u{2733} Asks\x07\x1b]2;\u{25d0} "), Status::Working);
    // The window is told, without asking: the sign on the tab is drawn from it.
    title(&mut c, stands);
    let (mut w, _) = attach(&d, id);
    w.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut told = |want| loop {
        match w.recv().unwrap_or_else(|e| panic!("{want:?} was not told: {e}")) {
            // Not the list of tabs: a new title sends one too, and an agent turns the sign alone.
            Msg::SessionEvent { session, event: Event::Status { status, .. } } if session == id && status == want => {
                return;
            }
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    };
    hook(&mut c, Status::Asking, ask, 1);
    told(Status::Asking);
    std::io::Write::write_all(&mut pipe_end, "\x1b]2;\u{25d0} Goes on\x07".as_bytes()).unwrap();
    told(Status::Working);
}

#[test]
fn the_focus_and_the_pointer_are_no_answer() {
    // FR-AG-2, review: a tab that rang "waits for an answer"; the window's report of its focus or of
    // the pointer took that away with the program's next output.
    let d = Daemon::start(&["--idle-after", "0.5"]);
    let mut c = d.conn(ClientKind::Ctl);
    let status = |c: &mut Conn, id: u32| list(c).iter().find(|r| r.id == id).unwrap().status;
    let ids = [&b""[..], b"\x1b[O", b"\x1b[<35;3;4M"].map(|bytes| {
        let script = "stty -echo raw; printf 'up\\a'; sleep 1.5; printf x; sleep 60";
        let id = new_session(&mut c, &["sh", "-c", script]);
        wait_for("the bell", Duration::from_secs(5), || status(&mut c, id) == Status::Waiting);
        if !bytes.is_empty() {
            c.send(&Msg::Input { session: id, bytes }).unwrap();
        }
        id
    });
    // The output came and the quiet after it.
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(ids.map(|id| status(&mut c, id)), [Status::Waiting; 3]);
}

#[test]
fn a_program_in_the_shells_place_hears_the_focus() {
    // FR-VT-4, review: started with `exec`, it has the shell's process, and what the window tells a
    // shell nobody asked was dropped.
    let d = Daemon::start(&[]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "$");
    let line =
        "stty raw -echo; exec perl -e '$|=1; print \"rea\".\"dy\"; read(STDIN,$b,3); print \"he\".\"ard\"; sleep 60'\r";
    v.send(&Msg::Input { session: id, bytes: line.as_bytes() }).unwrap();
    screen_until(&mut v, &mut m, "ready");
    v.send(&Msg::Input { session: id, bytes: b"\x1b[I" }).unwrap();
    screen_until(&mut v, &mut m, "heard");
}

#[test]
fn a_program_a_script_runs_hears_the_focus() {
    // FR-VT-4, review: `command` is a script, or .bashrc starts tmux: the program is in the group of
    // that shell, which seemed to be in front.
    let d = Daemon::start(&[]);
    let dir = d.dir.join("script");
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("work.sh");
    let program = "$|=1; print \"rea\".\"dy\"; read(STDIN,$b,3); print \"he\".\"ard\"; sleep 60";
    std::fs::write(&script, format!("#!/bin/sh\nstty raw -echo\nperl -e '{program}'\necho after\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let d = Daemon::start_with(&[], &format!("command = [\"{}\"]\n", script.display()));
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[]);
    let mut v = d.conn(ClientKind::Attach);
    v.send(&Msg::Attach { session: id, cols: 60, rows: 10 }).unwrap();
    let mut m = Mirror::default();
    screen_until(&mut v, &mut m, "ready");
    v.send(&Msg::Input { session: id, bytes: b"\x1b[I" }).unwrap();
    screen_until(&mut v, &mut m, "heard");
}

/// An agent (by its name) that prints `start` and writes all it reads to `got`. After a `Q` a shell
/// takes its place, saying nothing on the screen, and makes `got.gone`. At SIGUSR1 its title says
/// that it stood and works.
fn agent_that_reads(d: &Daemon, start: &str) -> (Conn, u32, PathBuf) {
    use std::io::Write as _;
    const SOURCE: &[u8] = br#"#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <termios.h>
#include <unistd.h>
static void works(int signal) {
    static const char titles[] = "\033]2;\342\234\263 It works\007\033]2;\342\227\220 It works\007";
    write(1, titles, sizeof titles - 1);
}
static int got;
static void turns(int signal) {
    static const char title[] = "\033]2;\342\227\220 It works\007";
    write(1, title, sizeof title - 1);
    write(got, ".", 1);
}
static void stands(int signal) {
    static const char title[] = "\033]2;\342\234\263 It works\007";
    write(1, title, sizeof title - 1);
    write(got, ".", 1);
}
int main(int argc, char **argv) {
    signal(SIGUSR1, works);
    signal(SIGUSR2, turns);
    signal(SIGINFO, stands);
    struct termios raw;
    tcgetattr(0, &raw);
    cfmakeraw(&raw);
    tcsetattr(0, TCSANOW, &raw);
    got = open(argv[1], O_WRONLY | O_CREAT | O_APPEND, 0600);
    printf("%s", argv[2]);
    fflush(stdout);
    char b[4096];
    for (ssize_t n; (n = read(0, b, sizeof b)) > 0;) {
        write(got, b, n);
        if (b[0] == 'Q') execlp("sh", "sh", "-c", ": > \"$0.gone\"; exec cat", argv[1], (char *)0);
    }
    return 0;
}
"#;
    let program = d.dir.join("claude");
    if !program.exists() {
        let mut cc =
            Command::new("cc").args(["-x", "c", "-o"]).arg(&program).arg("-").stdin(Stdio::piped()).spawn().unwrap();
        cc.stdin.take().unwrap().write_all(SOURCE).unwrap();
        assert!(cc.wait().unwrap().success(), "cc did not build it");
    }
    let (mut w, _) = attach(d, 0);
    let mut c = d.conn(ClientKind::Ctl);
    let got = d.dir.join(format!("got-{}", list(&mut c).len()));
    let id = new_session(&mut c, &[program.to_str().unwrap(), got.to_str().unwrap(), start]);
    until_agent(&mut w, id, Some(Agent::Claude), "the agent");
    wait_for("it reads", Duration::from_secs(5), || got.exists());
    // What it prints first makes the tab "working", which the window is told too: on a busy Mac that
    // came after the test had begun to count.
    if !start.is_empty() {
        wait_for("its first output", Duration::from_secs(5), || says(d, id).0 != Status::Unknown);
        told_texts(&mut w, id);
    }
    (w, id, got)
}

/// A hook of the agent: the number of what it waits for, as the window is told for a notification.
fn told_wait(d: &Daemon, w: &mut Conn, id: u32, want: Status, message: &str) -> u64 {
    let parts = if want == Status::Asking && message.starts_with("Allow ") { ALLOW } else { 1 };
    told_of(d, w, id, want, message, parts, "")
}

/// The same with the parts and the subagents (`Msg::SetStatus`). 0 also when the window is told
/// nothing: a request stands in front of what came.
fn told_of(d: &Daemon, w: &mut Conn, id: u32, want: Status, message: &str, parts: u8, who: &str) -> u64 {
    last_wait(w, id);
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status: want, message, parts, who, agents: "?" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    let wait = last_wait(w, id);
    let shows = list(&mut c).into_iter().find(|r| r.id == id).unwrap().status;
    assert!(shows == want || matches!(shows, Status::Asking | Status::Waiting), "{shows:?} for {want:?}");
    wait
}

/// The number in the last word of the tab's status that came to the window, 0 when none did.
fn last_wait(w: &mut Conn, id: u32) -> u64 {
    let mut last = 0;
    w.send(&Msg::List).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::SessionEvent { session, event: Event::Status { wait, .. } } if session == id => last = wait,
            Msg::Sessions(_) => return last,
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

/// An answer from a notification, and why it did not go.
fn answer(w: &mut Conn, id: u32, to: u64, reply: Option<&str>) -> Option<Refused> {
    w.send(&Msg::AnswerAgent { session: id, wait: to, reply }).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::AgentAnswered { session, wait, refused } => {
                assert_eq!((session, wait), (id, to));
                return refused;
            }
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

const PASTES: &str = "\x1b[?2004h";

#[test]
fn a_notification_answers_only_what_it_told_of() {
    // FR-AG-14: whoever answers does not see the tab: an answer that is late must not go to
    // another question, nor a reply into a dialog.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let read = || std::fs::read_to_string(&got).unwrap();
    let mut sent = String::new();
    let mut reads = |more: &str| {
        sent.push_str(more);
        wait_for(&format!("it reads {more:?}"), Duration::from_secs(5), || read() == sent);
    };
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_ne!(turn, 0);
    // Its reminder of the same turn, a minute later: both notifications are good for one reply.
    assert_eq!(told_wait(&d, &mut w, id, Status::Waiting, "Waiting for your input"), turn);
    assert_eq!(answer(&mut w, id, turn, None), Some(Refused::Old), "nothing is asked to be declined");
    assert_eq!(answer(&mut w, id, 0, Some("x")), Some(Refused::Old), "a notification of nothing");
    // Looking is not typing.
    let wheel = b"\x1b[<65;3;4M";
    w.send(&Msg::Input { session: id, bytes: wheel }).unwrap();
    reads("\x1b[<65;3;4M");
    // What would end the paste, or be a key, is taken out of the text.
    assert_eq!(answer(&mut w, id, turn, Some("да\x1b[201~\r\nthen\t\x03push")), None);
    reads("\x1b[200~да[201~\nthen\tpush\x1b[201~\r");
    assert_eq!(answer(&mut w, id, turn, Some("again")), Some(Refused::Old), "one notification, one reply");
    // A request: declined once, by the notification of it alone.
    told_wait(&d, &mut w, id, Status::Working, "");
    let first = told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: ls");
    assert_eq!(answer(&mut w, id, turn, None), Some(Refused::Old));
    assert_eq!(answer(&mut w, id, first, Some("a text")), Some(Refused::Old), "a dialog takes no text");
    w.send(&Msg::Input { session: id, bytes: b"1" }).unwrap();
    reads("1");
    let second = told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: ls");
    assert_ne!(first, second, "the same words, another request");
    assert_eq!(answer(&mut w, id, first, None), Some(Refused::Old));
    assert_eq!(answer(&mut w, id, second, None), None);
    reads("\x1b");
    assert_eq!(answer(&mut w, id, second, None), Some(Refused::Old), "declined already");
    // A question with choices: Esc would drop it, and that is not what Decline says.
    let which = told_wait(&d, &mut w, id, Status::Asking, "Which database?");
    assert_eq!(answer(&mut w, id, which, None), Some(Refused::Old));
    w.send(&Msg::Input { session: id, bytes: b"2" }).unwrap();
    reads("2");
    // Something typed since: a dialog half answered.
    let third = told_wait(&d, &mut w, id, Status::Asking, "Allow Write: a.txt");
    w.send(&Msg::Input { session: id, bytes: b"\x1b[B" }).unwrap();
    reads("\x1b[B");
    assert_eq!(answer(&mut w, id, third, None), Some(Refused::Old));
    assert_eq!(answer(&mut w, 99, third, None), Some(Refused::Gone), "no such tab");
    assert_eq!(read(), sent, "nothing else went to the agent");
}

#[test]
fn a_reply_is_given_back_when_the_agent_cannot_take_it() {
    // FR-AG-14: a draft in its prompt (Claude Code 2.1.355 sends both as one message), no paste
    // (each new line would be an Enter), no agent.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let read = || std::fs::read_to_string(&got).unwrap();
    let keys = |w: &mut Conn, bytes: &str| {
        let was = read().len();
        w.send(&Msg::Input { session: id, bytes: bytes.as_bytes() }).unwrap();
        wait_for("the keys", Duration::from_secs(5), || read().len() == was + bytes.len());
    };
    keys(&mut w, "a draft");
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Draft));
    // Keys at a question are not of the prompt: the draft lies there still.
    let ask = told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: ls");
    assert_ne!(ask, 0);
    keys(&mut w, "\r");
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Draft));
    // An Enter alone may have begun a new line. The agent takes the message: no draft, nor is a
    // digit at a question one.
    keys(&mut w, "\r");
    let turn = told_wait(&d, &mut w, id, Status::Waiting, "Waiting for your input");
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Draft));
    keys(&mut w, "\r");
    told_wait(&d, &mut w, id, Status::Working, "");
    told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: ls");
    keys(&mut w, "1");
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("x")), None);
    // An API error ends the turn too: "go on" is the reply to it.
    told_wait(&d, &mut w, id, Status::Working, "");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Doing { session: id, step: DoingStep::Stop, call: "", text: "API error: overloaded" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    let turn = loop {
        match w.recv().unwrap() {
            Msg::SessionEvent { event: Event::Status { status: Status::TurnDone, wait, .. }, .. } => break wait,
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    };
    assert_eq!(answer(&mut w, id, turn, Some("go on")), None);
    // Another program is in its place and has printed nothing: nobody has looked at the tab since.
    let (mut w2, id2, got2) = agent_that_reads(&d, PASTES);
    let turn2 = told_wait(&d, &mut w2, id2, Status::TurnDone, "");
    w2.send(&Msg::Input { session: id2, bytes: b"Q" }).unwrap();
    wait_for("the shell", Duration::from_secs(5), || got2.with_extension("gone").exists());
    assert_eq!(answer(&mut w2, id2, turn2, Some("ls")), Some(Refused::Gone));
    drop(w2);
    // Killed: the tab has ended with it.
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    let pid = list(&mut c).iter().find(|r| r.id == id).unwrap().pid;
    assert!(Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap().success());
    wait_for("its end", Duration::from_secs(5), || answer(&mut w, id, turn, Some("x")) == Some(Refused::Gone));
    drop(w);
    let (mut w, id, got) = agent_that_reads(&d, "\x1b[>1u");
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Busy), "it takes no paste");
    // Esc as the window writes it to a program with the kitty protocol.
    let ask = told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: ls");
    assert_eq!(answer(&mut w, id, ask, None), None);
    wait_for("Esc", Duration::from_secs(5), || std::fs::read(&got).unwrap() == b"\x1b[27u");
}

#[test]
fn what_is_not_in_front_is_not_answered() {
    // FR-AG-14, review: Claude Code 2.1.355 shows the requests of its subagents one at a time, the
    // first one first, also after its own turn has ended: Esc for the second refused the first.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let keys = |w: &mut Conn, bytes: &str| {
        let was = std::fs::read(&got).unwrap().len();
        w.send(&Msg::Input { session: id, bytes: bytes.as_bytes() }).unwrap();
        wait_for("the keys", Duration::from_secs(5), || std::fs::read(&got).unwrap().len() == was + bytes.len());
    };
    let calls_ended = |of: &str| {
        let mut c = d.conn(ClientKind::Ctl);
        c.send(&Msg::Doing { session: id, step: DoingStep::Batch, call: "", text: of }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let asks = |w: &mut Conn, of: &str| told_of(&d, w, id, Status::Asking, &format!("Allow Bash: {of}"), ALLOW, of);
    let turn_done = |w: &mut Conn, living: &str| {
        told_of(&d, w, id, Status::Working, "", ASIDE, "");
        told_of(&d, w, id, Status::TurnDone, "", 1, living)
    };
    let first = asks(&mut w, "s1");
    assert_ne!(first, 0, "the only one");
    // Not at once with the next: which of two came first is not known then.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(turn_done(&mut w, "s1 s2"), 0, "its question stands in front of the prompt");
    assert_eq!(asks(&mut w, "s2"), 0);
    assert_eq!(answer(&mut w, id, first, None), Some(Refused::Old), "which of them is in front is a guess");
    // The first is refused in the tab, the second answered by a click, which may have missed.
    keys(&mut w, "\x1b");
    assert_eq!(turn_done(&mut w, "s1 s2"), 0, "the second is there still");
    keys(&mut w, "\x1b[<0;5;9M");
    keys(&mut w, "\x1b[<0;5;9m");
    assert_eq!(asks(&mut w, "s3"), 0, "it may be there");
    // Of the second or of the third: only their agents tell.
    keys(&mut w, "1");
    // So soon after a request it may be the end of the calls before: the hook runs in the background.
    calls_ended("s3");
    std::thread::sleep(Duration::from_secs(2));
    calls_ended("s2");
    assert_eq!(asks(&mut w, "s4"), 0);
    calls_ended("s3");
    // Answered elsewhere (a phone): the notification has nothing to refuse, Esc would stop the turn.
    let ask = asks(&mut w, "s4");
    calls_ended("s4");
    assert_eq!(answer(&mut w, id, ask, None), Some(Refused::Old));
    // Not that soon after the request, it is the end of the calls it was for.
    std::thread::sleep(Duration::from_secs(2));
    calls_ended("s4");
    // Its subagent was stopped, which nothing tells but the list of those at work.
    asks(&mut w, "s5");
    assert_eq!(turn_done(&mut w, "?"), 0);
    assert_eq!(turn_done(&mut w, "s4 s5"), 0);
    let turn = turn_done(&mut w, "s4");
    assert_ne!(turn, 0);
    // A form of a server, an address to open: not the prompt, whoever ends a turn meanwhile.
    assert_eq!(told_of(&d, &mut w, id, Status::Waiting, "A server asks for a name", FORM, ""), 0);
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Old));
    assert_eq!(turn_done(&mut w, "s4"), 0, "a subagent may have opened it");
    keys(&mut w, "Ann\r");
    assert_eq!(turn_done(&mut w, "s4"), 0, "a form has more than one field");
    calls_ended(A_FORM);
    assert_ne!(turn_done(&mut w, "s4"), 0);
    // Its own request, answered by what fermad does not see, and the turn went on to its end.
    told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: ls");
    assert_ne!(turn_done(&mut w, ""), 0);
    // A message sent past an open request (Claude Code takes it into its queue) answers nothing.
    asks(&mut w, "s1");
    let was = std::fs::read(&got).unwrap().len();
    w.send(&Msg::Paste { session: id, bytes: b"do B too" }).unwrap();
    wait_for("the paste", Duration::from_secs(5), || std::fs::read(&got).unwrap().len() > was);
    keys(&mut w, "\r");
    told_wait(&d, &mut w, id, Status::Working, "");
    assert_eq!(asks(&mut w, "s2"), 0, "Esc would refuse the first");
}

#[test]
fn a_reminder_does_not_say_whose_request_waits() {
    // FR-AG-14, review: Claude Code 2.1.355 reminds of a request 6 seconds later, also of one of a
    // subagent, and names nobody. The dialog was then taken for a question with a field: a message
    // sent past it was its answer, and Decline of the next request refused it.
    let d = Daemon::start(&["--idle-after", "60"]);
    let asks = |w: &mut Conn, id, of: &str| told_of(&d, w, id, Status::Asking, "Allow Bash: ls", ALLOW, of);
    let past_it = |w: &mut Conn, id, got: &Path| {
        let was = std::fs::read(got).unwrap().len();
        w.send(&Msg::Paste { session: id, bytes: b"do B too" }).unwrap();
        w.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
        wait_for("the message", Duration::from_secs(5), || std::fs::read(got).unwrap().len() > was + 8);
        told_wait(&d, w, id, Status::Working, "");
    };
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    asks(&mut w, id, "s1");
    told_of(&d, &mut w, id, Status::TurnDone, "", 1, "s1");
    assert_eq!(told_wait(&d, &mut w, id, Status::Asking, ""), 0, "nothing says what Decline would refuse");
    past_it(&mut w, id, &got);
    told_of(&d, &mut w, id, Status::TurnDone, "", 1, "s1 s2");
    assert_eq!(asks(&mut w, id, "s2"), 0, "the first is in front");
    drop(w);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    asks(&mut w, id, "s1");
    std::thread::sleep(Duration::from_millis(300));
    asks(&mut w, id, "s2");
    w.send(&Msg::Input { session: id, bytes: b"1" }).unwrap();
    wait_for("the answer", Duration::from_secs(5), || std::fs::read(&got).unwrap() == b"1");
    told_wait(&d, &mut w, id, Status::Asking, "");
    past_it(&mut w, id, &got);
    assert_eq!(asks(&mut w, id, "s1"), 0, "the second is in front");
}

#[test]
fn the_title_tells_that_the_agent_itself_was_answered() {
    // FR-AG-14, review: its question was behind the request of a subagent, so that the status told
    // of neither when it was answered on a phone: Decline of the next request was gone.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let asks = |w: &mut Conn, of: &str| told_of(&d, w, id, Status::Asking, "Allow Bash: ls", ALLOW, of);
    asks(&mut w, "s1");
    std::thread::sleep(Duration::from_millis(300));
    told_wait(&d, &mut w, id, Status::Asking, "Which database?");
    w.send(&Msg::Input { session: id, bytes: b"1" }).unwrap();
    wait_for("the answer", Duration::from_secs(5), || std::fs::read(&got).unwrap() == b"1");
    let mut c = d.conn(ClientKind::Ctl);
    let mut tab = || list(&mut c).into_iter().find(|r| r.id == id).unwrap();
    assert!(Command::new("kill").args(["-USR1", &tab().pid.to_string()]).status().unwrap().success());
    wait_for("the title", Duration::from_secs(5), || tab().title.ends_with("It works"));
    assert_ne!(asks(&mut w, "s2"), 0);
}

#[test]
fn a_reply_is_a_message_whatever_it_looks_like() {
    // FR-AG-14, review: Claude Code 2.1.355 ran "!…" as a command, asking nobody, and after a `\`
    // at the end the Enter began a new line: the reply lay in the prompt, taken for sent.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let mut sent = String::new();
    for (text, goes) in
        [("!ls", " !ls"), ("look in C:\\", "look in C:\\ "), ("a \\ b!", "a \\ b!"), ("\u{1b}!ls", " !ls")]
    {
        if !sent.is_empty() {
            told_wait(&d, &mut w, id, Status::Working, "");
        }
        let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
        assert_eq!(answer(&mut w, id, turn, Some(text)), None, "{text}");
        sent.push_str(&format!("\x1b[200~{goes}\x1b[201~\r"));
        wait_for(text, Duration::from_secs(5), || std::fs::read_to_string(&got).unwrap() == sent);
    }
    // Nothing told that the agent took the last one: the next would join it.
    let turn = told_wait(&d, &mut w, id, Status::Waiting, "Waiting for your input");
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Draft));
}

#[test]
fn a_status_no_agent_told_is_not_to_be_answered() {
    // FR-AG-14: `fermactl status` in a script: a reply would be a command of its shell.
    let d = Daemon::start(&["--idle-after", "60"]);
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["cat"]);
    let (mut w, _) = attach(&d, id);
    assert_eq!(told_wait(&d, &mut w, id, Status::TurnDone, "done"), 0);
    assert_eq!(answer(&mut w, id, 0, Some("ls")), Some(Refused::Gone));
}

#[test]
fn an_update_keeps_a_draft_from_a_reply() {
    // FR-AG-14, FR-SES-10: the update forgot that something was typed, and the reply joined it;
    // the numbers began anew, and an old notification could have met a new question.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, drafted, got) = agent_that_reads(&d, PASTES);
    w.send(&Msg::Input { session: drafted, bytes: b"a draft" }).unwrap();
    wait_for("the draft", Duration::from_secs(5), || std::fs::read(&got).unwrap() == b"a draft");
    drop(w);
    let (mut w, empty, _) = agent_that_reads(&d, PASTES);
    let before = told_wait(&d, &mut w, empty, Status::Asking, "Allow Bash: ls");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let (mut w, _) = attach(&d, empty);
    for id in [drafted, empty] {
        until_agent_listed(&d, id);
    }
    assert_eq!(answer(&mut w, empty, before, None), Some(Refused::Old), "a notification of before");
    let second = told_of(&d, &mut w, empty, Status::Asking, "Allow Bash: pwd", ALLOW, "s1");
    assert_eq!(second, 0, "the one of before was not answered");
    w.send(&Msg::Input { session: empty, bytes: b"1" }).unwrap();
    let turn = told_wait(&d, &mut w, empty, Status::TurnDone, "");
    assert!(turn > before, "{turn} after {before}");
    assert_eq!(answer(&mut w, empty, before, None), Some(Refused::Old));
    assert_eq!(answer(&mut w, empty, turn, Some("x")), None);
    let turn = told_wait(&d, &mut w, drafted, Status::TurnDone, "");
    assert_eq!(answer(&mut w, drafted, turn, Some("x")), Some(Refused::Draft));
    assert_eq!(std::fs::read(&got).unwrap(), b"a draft");
}

#[test]
fn an_older_fermad_told_nothing_of_a_draft() {
    // FR-AG-14, FR-SES-10: what was typed before the update from a version without it is not known.
    let d = Daemon::start_env(&["--idle-after", "60"], "", &[("FERMA_TEST_HANDOVER_FORMAT3", "1")]);
    let (w, id, got) = agent_that_reads(&d, PASTES);
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let (mut w, _) = attach(&d, id);
    until_agent_listed(&d, id);
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("x")), Some(Refused::Draft));
    // The next message the agent takes had it all.
    w.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    told_wait(&d, &mut w, id, Status::Working, "");
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("x")), None);
    let want = b"\r\x1b[200~x\x1b[201~\r";
    wait_for("the reply", Duration::from_secs(5), || std::fs::read(&got).unwrap() == want);
}

/// FR-AG-1: a hook of the agent, whatever comes of it.
fn hook(d: &Daemon, id: u32, status: Status, message: &str, parts: u8, who: &str) {
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status, message, parts, who, agents: "?" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
}

/// What the tab says, as in `fermactl list`.
fn says(d: &Daemon, id: u32) -> (Status, String) {
    let tab = list(&mut d.conn(ClientKind::Ctl)).into_iter().find(|r| r.id == id).unwrap();
    (tab.status, tab.message)
}

fn asks_for(what: &str) -> (Status, String) {
    (Status::Asking, format!("Allow Bash: {what}"))
}

/// Keys that went to the agent.
fn press(w: &mut Conn, id: u32, got: &Path, keys: &[u8]) {
    let was = std::fs::read(got).unwrap().len();
    w.send(&Msg::Input { session: id, bytes: keys }).unwrap();
    wait_for("the keys", Duration::from_secs(5), || std::fs::read(got).unwrap().len() >= was + keys.len());
}

#[test]
fn a_tab_asks_until_its_request_is_answered() {
    // FR-AG-1: a subagent in the background asks, and the agent ends its turn: the "?" was gone,
    // and the subagent stood still with nobody to know.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    hook(&d, id, Status::TurnDone, "", 1, "s1");
    assert_eq!(says(&d, id), asks_for("npm publish"), "the turn ended");
    hook(&d, id, Status::Waiting, "Claude is waiting for your input", 1, "");
    assert_eq!(says(&d, id), asks_for("npm publish"), "the reminder of a minute later");
    // Another subagent reports, and the agent has a turn for it.
    hook(&d, id, Status::Working, "", ASIDE, "");
    assert_eq!(says(&d, id), asks_for("npm publish"), "a report");
    hook(&d, id, Status::TurnDone, "", 1, "s1");
    assert_eq!(says(&d, id), asks_for("npm publish"), "the turn of the report ended");
    press(&mut w, id, &got, b"1");
    assert_eq!(says(&d, id).0, Status::Working, "answered");
}

#[test]
fn a_message_sent_past_a_request_does_not_answer_it() {
    // FR-AG-1: a paste goes to the prompt behind "Allow …?", and Enter sends it from there. Also a
    // paste of another terminal, through `fermactl attach`: it comes as keys.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    for attached in [false, true] {
        std::fs::write(&got, b"").unwrap();
        hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
        if attached {
            press(&mut w, id, &got, b"\x1b[200~do B too\x1b[201~");
        } else {
            w.send(&Msg::Paste { session: id, bytes: b"do B too" }).unwrap();
            wait_for("the paste", Duration::from_secs(5), || std::fs::read(&got).unwrap().ends_with(b"do B too"));
        }
        press(&mut w, id, &got, b"\r");
        assert_eq!(says(&d, id), asks_for("npm publish"), "Enter sent the message: {attached}");
        hook(&d, id, Status::Working, "", 1, "");
        assert_eq!(says(&d, id), asks_for("npm publish"), "the agent took the message: {attached}");
        press(&mut w, id, &got, b"1");
        assert_eq!(says(&d, id).0, Status::Working, "answered: {attached}");
    }
}

#[test]
fn of_two_requests_the_tab_tells_the_one_on_the_screen() {
    // FR-AG-1, FR-AG-14: the agent shows the first one first; the tab named the second, and with
    // the first answered it asked for nothing.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    std::thread::sleep(Duration::from_millis(300));
    hook(&d, id, Status::Asking, "Allow Bash: git push", ALLOW, "s2");
    assert_eq!(says(&d, id), asks_for("npm publish"));
    // The window is told of the next one, for a notification that can refuse it.
    press(&mut w, id, &got, b"1");
    assert_eq!(says(&d, id), asks_for("git push"));
    let next = loop {
        match w.recv().unwrap() {
            Msg::SessionEvent { event: Event::Status { message: "Allow Bash: git push", wait, .. }, .. }
                if wait != 0 =>
            {
                break wait;
            }
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    };
    assert_eq!(answer(&mut w, id, next, None), None);
    wait_for("Esc", Duration::from_secs(5), || std::fs::read(&got).unwrap() == b"1\x1b");
    assert_eq!(says(&d, id).0, Status::Working, "both answered");
}

#[test]
fn a_tab_does_not_ask_for_what_is_over() {
    // FR-AG-1: a "?" that stays is as bad as one that goes too soon.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    // Answered on a phone: only the end of the calls of that subagent tells.
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    hook(&d, id, Status::TurnDone, "", 1, "s1");
    std::thread::sleep(Duration::from_millis(2100));
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Doing { session: id, step: DoingStep::Batch, call: "", text: "s1" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    assert_ne!(says(&d, id).0, Status::Asking, "answered on a phone");
    // The subagent was stopped.
    hook(&d, id, Status::Asking, "Allow Bash: git push", ALLOW, "s2");
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(says(&d, id).0, Status::TurnDone, "no subagent works any more");
    // Its own request, answered where fermad does not see it.
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "");
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(says(&d, id).0, Status::TurnDone, "its turn has ended");
    hook(&d, id, Status::Asking, "Allow Bash: rm", ALLOW, "s3");
    hook(&d, id, Status::Idle, "", 1, "");
    assert_eq!(says(&d, id).0, Status::Idle, "the agent has left");
}

#[test]
fn an_update_keeps_what_a_tab_asks() {
    // FR-AG-1, FR-SES-10: also of the request that is not shown yet.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    std::thread::sleep(Duration::from_millis(300));
    hook(&d, id, Status::Asking, "Allow Bash: git push", ALLOW, "s2");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let (mut w, _) = attach(&d, id);
    until_agent_listed(&d, id);
    hook(&d, id, Status::TurnDone, "", 1, "s1 s2");
    assert_eq!(says(&d, id), asks_for("npm publish"));
    press(&mut w, id, &got, b"1");
    assert_eq!(says(&d, id), asks_for("git push"));
}

#[test]
fn an_update_from_a_version_that_kept_no_texts_keeps_the_request() {
    // FR-AG-1, FR-SES-10: 0.1.36 told whose the requests are, and what the tab says.
    let d = Daemon::start_env(&["--idle-after", "60"], "", &[("FERMA_TEST_HANDOVER_FORMAT6", "1")]);
    let (w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    until_agent_listed(&d, id);
    hook(&d, id, Status::TurnDone, "", 1, "s1");
    assert_eq!(says(&d, id), asks_for("npm publish"));
}

#[test]
fn ctrl_c_answers_no_request_of_an_agent() {
    // FR-AG-1: seen in Claude Code 2.1.355: one Ctrl+C leaves the dialog as it is, two at once end
    // the turn, and the hook Interrupt tells. The "?" went with the first.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "");
    press(&mut w, id, &got, b"\x03");
    assert_eq!(says(&d, id), asks_for("npm publish"));
    press(&mut w, id, &got, b"\x03");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Doing { session: id, step: DoingStep::Stop, call: "", text: "" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    assert_eq!(says(&d, id).0, Status::TurnDone);
}

/// The texts of the status that the window was told since the last look.
fn told_texts(w: &mut Conn, id: u32) -> Vec<String> {
    let mut said = Vec::new();
    w.send(&Msg::List).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::SessionEvent { session, event: Event::Status { message, .. } } if session == id => {
                said.push(message.to_string());
            }
            Msg::Sessions(_) => return said,
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

/// The hook of a call of the agent.
fn step(d: &Daemon, id: u32, step: DoingStep, text: &str) {
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Doing { session: id, step, call: "", text }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
}

fn pid_of(d: &Daemon, id: u32) -> String {
    list(&mut d.conn(ClientKind::Ctl)).into_iter().find(|r| r.id == id).unwrap().pid.to_string()
}

/// The title of `agent_that_reads` stands, and then tells of work.
fn title_works(d: &Daemon, id: u32) {
    assert!(Command::new("kill").args(["-USR1", &pid_of(d, id)]).status().unwrap().success());
    let mut c = d.conn(ClientKind::Ctl);
    wait_for("the title", Duration::from_secs(5), || {
        list(&mut c).into_iter().any(|r| r.id == id && r.title.ends_with("It works"))
    });
}

/// `agent_that_reads` with a title that has the sign of rest.
const STANDS: &str = "\x1b[?2004h\x1b]2;\u{2733} Fix the build\x07";

#[test]
fn an_agent_asks_twice_at_once() {
    // FR-AG-1, review: two files to read at once are two dialogs of one agent, one after the other
    // (Claude Code 2.1.355). The second took the place of the first, and the first answer took the
    // "?" away.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, STANDS);
    for of in ["", "s1"] {
        hook(&d, id, Status::Asking, "Allow Read: hosts", ALLOW, of);
        hook(&d, id, Status::Asking, "Allow Read: shells", ALLOW, of);
        assert_eq!(says(&d, id).1, "Allow Read: hosts");
        press(&mut w, id, &got, b"1");
        assert_eq!(says(&d, id), (Status::Asking, "Allow Read: shells".into()));
        press(&mut w, id, &got, b"1");
        assert_eq!(says(&d, id).0, Status::Working);
    }
}

#[test]
fn a_request_answered_unseen_gives_way_to_the_next() {
    // FR-AG-1, FR-AG-5, FR-AG-14, review: the title is off, and the first of two commands was
    // allowed on a phone. The second made no notification; once it was answered the tab still asked,
    // and a Decline went as Esc to the command that ran.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: one", ALLOW, "");
    assert_eq!(told_texts(&mut w, id), ["Allow Bash: one"]);
    std::thread::sleep(Duration::from_millis(1100));
    let ask = told_of(&d, &mut w, id, Status::Asking, "Allow Bash: two", ALLOW, "");
    assert_ne!(ask, 0, "a notification of its own");
    assert_eq!(says(&d, id).1, "Allow Bash: two");
    press(&mut w, id, &got, b"1");
    assert_eq!(says(&d, id).0, Status::Working);
    assert_eq!(answer(&mut w, id, ask, None), Some(Refused::Old));
    assert_eq!(std::fs::read(&got).unwrap(), b"1");
}

#[test]
fn the_tab_keeps_up_with_a_queue_answered_unseen() {
    // FR-AG-1, review: the title stands while a subagent waits behind the one allowed on a phone.
    // The tab told of a request behind the one on the screen.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, STANDS);
    hook(&d, id, Status::Asking, "Allow Bash: one", ALLOW, "s1");
    hook(&d, id, Status::Asking, "Allow Bash: other", ALLOW, "s2");
    std::thread::sleep(Duration::from_millis(1100));
    hook(&d, id, Status::Asking, "Allow Bash: two", ALLOW, "s1");
    for asks in ["Allow Bash: other", "Allow Bash: two"] {
        assert_eq!(says(&d, id), (Status::Asking, asks.into()));
        press(&mut w, id, &got, b"1");
    }
    assert_eq!(says(&d, id).0, Status::Working);
}

#[test]
fn a_click_beside_the_choices_answers_nothing() {
    // FR-AG-1, review: the reminder of the request had come already, and nothing brought the "?"
    // back. The title tells when the last request is answered: until then it is there.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, STANDS);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    hook(&d, id, Status::Asking, "", 1, "");
    for keys in [b"\x1b[<0;5;3M", b"\x1b[<0;5;3m"] {
        press(&mut w, id, &got, keys);
    }
    hook(&d, id, Status::Working, "", ASIDE, "");
    hook(&d, id, Status::TurnDone, "", 1, "s1");
    assert_eq!(says(&d, id), asks_for("npm publish"));
    press(&mut w, id, &got, b"\x1b[<0;5;9m");
    title_works(&d, id);
    assert_eq!(says(&d, id).0, Status::Working, "this one hit");
}

#[test]
fn a_form_is_gone_with_the_title_or_with_the_turn() {
    // FR-AG-3, FR-AG-14, review: the title may come before the hook of the form. The tab went on
    // waiting for it, and what was typed there held back the next reply.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, STANDS);
    let form = || hook(&d, id, Status::Waiting, "A server asks for a name", FORM, "");
    hook(&d, id, Status::Working, "", 1, "");
    form();
    press(&mut w, id, &got, b"Ann");
    press(&mut w, id, &got, b"\r");
    assert_eq!(says(&d, id).0, Status::Waiting);
    title_works(&d, id);
    assert_eq!(says(&d, id).0, Status::Working);
    step(&d, id, DoingStep::Batch, A_FORM);
    let turn = told_wait(&d, &mut w, id, Status::TurnDone, "");
    assert_eq!(answer(&mut w, id, turn, Some("go on")), None);
    // The turn was interrupted, and nothing else tells of the form.
    form();
    step(&d, id, DoingStep::Stop, "");
    assert_eq!(says(&d, id).0, Status::TurnDone);
    hook(&d, id, Status::Working, "", 1, "");
    assert_eq!(says(&d, id).0, Status::Working);
}

#[test]
fn a_notification_answers_nothing_after_an_interrupt() {
    // FR-AG-14, review: whether the request of the subagent is there still is not told, and Esc
    // would go to the agent itself.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, STANDS);
    hook(&d, id, Status::Working, "", 1, "");
    let ask = told_of(&d, &mut w, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    assert_ne!(ask, 0);
    step(&d, id, DoingStep::Stop, "");
    assert_eq!(answer(&mut w, id, ask, None), Some(Refused::Old));
    assert_eq!(std::fs::read(&got).unwrap(), b"");
}

#[test]
fn a_script_that_asks_again_makes_no_notification() {
    // FR-AG-1, FR-AG-5, review: a script in a loop asks with the same words, and a question is told
    // however soon after the one before.
    let d = Daemon::start(&["--idle-after", "60"]);
    let id = new_session(&mut d.conn(ClientKind::Ctl), &["cat"]);
    let (mut w, _) = attach(&d, id);
    for told in [&["Deploy?"][..], &[], &[]] {
        hook(&d, id, Status::Asking, "Deploy?", 1, "");
        assert_eq!(told_texts(&mut w, id), told);
    }
    w.send(&Msg::Input { session: id, bytes: b"\r" }).unwrap();
    wait_for("the answer", Duration::from_secs(5), || says(&d, id).0 != Status::Asking);
    hook(&d, id, Status::Asking, "Deploy?", 1, "");
    assert_eq!(told_texts(&mut w, id).last().map(String::as_str), Some("Deploy?"), "asked anew");
}

#[test]
fn another_agent_has_its_own_ctrl_c() {
    // FR-AG-2, review: that Ctrl+C leaves the request there was seen in Claude Code alone.
    let d = Daemon::start(&["--idle-after", "60"]);
    drop(agent_that_reads(&d, PASTES));
    let (program, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &program).unwrap();
    let (mut w, _) = attach(&d, 0);
    let argv = [program.to_str().unwrap(), got.to_str().unwrap(), ""];
    let id = new_session(&mut d.conn(ClientKind::Ctl), &argv);
    until_agent(&mut w, id, Some(Agent::Codex), "codex");
    wait_for("it reads", Duration::from_secs(5), || got.exists());
    hook(&d, id, Status::Asking, "Allow shell: npm publish", 1, "");
    press(&mut w, id, &got, b"\x03");
    assert_eq!(says(&d, id).0, Status::Working, "Ctrl+C");
    hook(&d, id, Status::Asking, "Allow shell: npm publish", 1, "");
    hook(&d, id, Status::Working, "", 1, "");
    assert_eq!(says(&d, id).0, Status::Working, "its hook");
}

#[test]
fn a_late_hook_brings_no_tab_back() {
    // FR-AG-1, review: the program was killed, and the end of its calls made it "working".
    let d = Daemon::start(&["--idle-after", "60"]);
    let id = new_session(&mut d.conn(ClientKind::Ctl), &["cat"]);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    std::thread::sleep(Duration::from_millis(2100));
    assert!(Command::new("kill").args(["-9", &pid_of(&d, id)]).status().unwrap().success());
    wait_for("its end", Duration::from_secs(5), || says(&d, id).0 == Status::Exited);
    step(&d, id, DoingStep::Batch, "s1");
    assert_eq!(says(&d, id).0, Status::Exited);
}

#[test]
fn a_request_makes_one_notification() {
    // FR-AG-1, FR-AG-5: each word of the status that asks makes a notification: what comes while
    // the same request waits is no reason for another one, and a click may have missed.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let events = |w: &mut Conn| told_texts(w, id);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    assert_eq!(events(&mut w), ["Allow Bash: npm publish"]);
    hook(&d, id, Status::Asking, "Allow Bash: git push", ALLOW, "s2");
    hook(&d, id, Status::TurnDone, "", 1, "s1 s2");
    hook(&d, id, Status::Asking, "", 1, "");
    hook(&d, id, Status::Working, "", ASIDE, "");
    hook(&d, id, Status::TurnDone, "", 1, "s1 s2");
    assert_eq!(events(&mut w), [""; 0], "the same request waits");
    // They came at once: a click on "Yes" answers one of them, and the other is there still.
    press(&mut w, id, &got, b"\x1b[<0;5;9m");
    assert_eq!(events(&mut w), ["Allow Bash: git push"]);
    hook(&d, id, Status::TurnDone, "", 1, "s1 s2");
    assert_eq!(says(&d, id), asks_for("git push"));
    assert_eq!(events(&mut w), [""; 0]);
}

/// FR-AG-15: the end of a turn with these agents still at work (`Msg::SetStatus::agents`).
fn ends_with(d: &Daemon, id: u32, agents: &str) {
    let mut c = d.conn(ClientKind::Ctl);
    let who: Vec<&str> = agents.lines().map(|l| l.split(' ').next().unwrap()).collect();
    let (status, who) = (Status::TurnDone, who.join(" "));
    c.send(&Msg::SetStatus { session: id, status, message: "", parts: 1, who: &who, agents }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
}

/// The tab: its status, and the line about its agent.
fn works_on(d: &Daemon, id: u32) -> (Status, String) {
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            let tab = l.sessions().map(Result::unwrap).find(|s| s.id == id).unwrap();
            assert_eq!(tab.doing_ms.is_some(), !tab.doing.is_empty(), "how long they work: {tab:?}");
            return (tab.status, tab.doing.to_string());
        }
    }
}

/// What the window was told of the status since the last look: the number for an answer, and the
/// agents. A notification comes of each with agents, with a status that waits, and of a turn done.
fn told_agents(w: &mut Conn, id: u32) -> Vec<(Status, u64, Option<u16>)> {
    let mut said = Vec::new();
    w.send(&Msg::List).unwrap();
    loop {
        match w.recv().unwrap() {
            Msg::SessionEvent { session, event: Event::Status { status, wait, agents, .. } } if session == id => {
                said.push((status, wait, agents));
            }
            Msg::Sessions(_) => return said,
            Msg::Screen(_) => w.send(&Msg::FrameReady).unwrap(),
            _ => {}
        }
    }
}

const TWO: &str = "s1 Fix the tests\ns2 Read the docs";

#[test]
fn a_tab_works_while_the_agents_of_its_agent_do() {
    // FR-AG-15: the agent answers and waits, and its agents work on, for an hour maybe.
    let d = Daemon::start(&["--idle-after", "1"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let working = |line: &str| (Status::Working, line.to_string());
    hook(&d, id, Status::Working, "", 1, "");
    told_agents(&mut w, id);
    ends_with(&d, id, TWO);
    assert_eq!(works_on(&d, id), working("2 agents"));
    let told = told_agents(&mut w, id);
    let first = told[0].1;
    assert_eq!(told, [(Status::Working, first, Some(2))]);
    assert_ne!(first, 0, "it can be answered");
    // A call of theirs is not what the agent does: it waits.
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Doing { session: id, step: DoingStep::Start, call: "t1", text: "x: ls" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(works_on(&d, id), working("2 agents"), "nor does its silence end them");
    // The report of one: its turn is told to nobody, and the answer still goes.
    hook(&d, id, Status::Working, "", ASIDE, "s1");
    assert_eq!(works_on(&d, id), working("Read the docs"));
    ends_with(&d, id, "s2 Read the docs");
    assert_eq!(works_on(&d, id), working("Read the docs"));
    let told = told_agents(&mut w, id);
    assert!(told.iter().all(|t| t.0 == Status::Working && t.2.is_none()), "{told:?}");
    assert_eq!(told.last().unwrap().1, first, "it waits for the same");
    assert_eq!(answer(&mut w, id, first, Some("hi")), None);
    wait_for("the reply", Duration::from_secs(5), || std::fs::read(&got).unwrap().ends_with(b"\x1b[201~\r"));
    assert_eq!(answer(&mut w, id, first, Some("hi")), Some(Refused::Old), "one answer");
    // A turn of the user: the agent's own calls are the line, and its end is an answer.
    hook(&d, id, Status::Working, "", 1, "");
    assert_eq!(works_on(&d, id), working(""));
    c.send(&Msg::Doing { session: id, step: DoingStep::Start, call: "t2", text: "cargo test" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    assert_eq!(works_on(&d, id), working("cargo test"));
    told_agents(&mut w, id);
    ends_with(&d, id, "s2 Read the docs");
    let told = told_agents(&mut w, id);
    assert_eq!((told.len(), told[0].2), (1, Some(1)));
    assert!(told[0].1 != 0 && told[0].1 != first, "another answer is waited for");
    // The last one: done, and that is told, once.
    hook(&d, id, Status::Working, "", ASIDE, "s2");
    assert_eq!(works_on(&d, id), working(""));
    ends_with(&d, id, "");
    assert_eq!(works_on(&d, id), (Status::TurnDone, String::new()));
    let told = told_agents(&mut w, id);
    assert_eq!(told.last().map(|t| (t.0, t.2)), Some((Status::TurnDone, Some(0))));
    hook(&d, id, Status::Working, "", ASIDE, "s3");
    ends_with(&d, id, "");
    assert!(told_agents(&mut w, id).iter().all(|t| t.2.is_none()));
}

#[test]
fn the_end_of_a_turn_tells_no_request_again() {
    // FR-AG-15, FR-AG-1: the line under the title changed, and with it the window was told once more
    // that the tab asks: a second notification of one request.
    let d = Daemon::start(&["--idle-after", "1"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    step(&d, id, DoingStep::Start, "x: npm publish");
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    told_agents(&mut w, id);
    ends_with(&d, id, TWO);
    assert_eq!(told_agents(&mut w, id), []);
    assert_eq!(works_on(&d, id), (Status::Asking, "2 agents".into()));
    // Answered: they work on, however long the agent itself says nothing. Its answer stood behind
    // the request and is told now (review: nobody was told of it).
    press(&mut w, id, &got, b"1");
    let told = told_agents(&mut w, id);
    let wait = told[0].1;
    assert_eq!(told, [(Status::Working, wait, Some(2))]);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()));
    assert_eq!(told_agents(&mut w, id), []);
    assert_eq!(answer(&mut w, id, wait, Some("hi")), None);
}

/// The sign in the title of the stand-in: "USR2", it works; "INFO", it stands. Waits until fermad has
/// read it.
fn sign(d: &Daemon, id: u32, got: &Path, signal: &str) {
    let was = std::fs::read(got).unwrap().len();
    assert!(Command::new("kill").args([&format!("-{signal}"), &pid_of(d, id)]).status().unwrap().success());
    wait_for("the title", Duration::from_secs(5), || std::fs::read(got).unwrap().len() > was);
    // It is in the terminal: a pass of the loop reads it before the second answer.
    let mut c = d.conn(ClientKind::Ctl);
    list(&mut c);
    list(&mut c);
}

/// The statuses that the window was told since the last look.
fn told_statuses(w: &mut Conn, id: u32) -> Vec<Status> {
    told_agents(w, id).into_iter().map(|t| t.0).collect()
}

#[test]
fn a_message_that_waited_for_the_end_of_a_turn_keeps_the_tab_at_work() {
    // FR-AG-16: seen in Claude Code 2.1.355: a message sent while the agent works begins a turn of its
    // own at the end of that one, and no hook tells of it: the tab said that all is done, and of the
    // real end there was no notification. The sign in the title goes on turning.
    let d = Daemon::start(&["--idle-after", "1"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    for esc in [false, true] {
        hook(&d, id, Status::Working, "", 1, "");
        sign(&d, id, &got, "USR2");
        hook(&d, id, Status::Working, "", 1, "");
        told_statuses(&mut w, id);
        // Esc ends the first turn as well as its own end does, and the message goes at once.
        if esc {
            step(&d, id, DoingStep::Stop, "")
        } else {
            ends_with(&d, id, "")
        };
        assert_eq!(works_on(&d, id), (Status::Working, String::new()), "esc: {esc}");
        sign(&d, id, &got, "USR2");
        std::thread::sleep(Duration::from_millis(1200));
        sign(&d, id, &got, "USR2");
        step(&d, id, DoingStep::Start, "cargo test");
        assert_eq!(works_on(&d, id), (Status::Working, "cargo test".into()));
        assert_eq!(told_statuses(&mut w, id), [], "nothing is done yet");
        ends_with(&d, id, "");
        sign(&d, id, &got, "INFO");
        assert_eq!(works_on(&d, id), (Status::TurnDone, String::new()));
        assert_eq!(told_statuses(&mut w, id), [Status::TurnDone], "once");
    }
}

#[test]
fn a_message_taken_into_the_turn_leaves_its_end_as_it_was() {
    // FR-AG-16: between two calls the agent takes the message into the turn that runs: one end, and
    // the title stands at once. The tab must not go on.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let turn = |w: &mut Conn| {
        hook(&d, id, Status::Working, "", 1, "");
        sign(&d, id, &got, "USR2");
        hook(&d, id, Status::Working, "", 1, "");
        told_statuses(w, id);
    };
    turn(&mut w);
    let call = |step: DoingStep| {
        let mut c = d.conn(ClientKind::Ctl);
        c.send(&Msg::Doing { session: id, step, call: "t9", text: "cargo test" }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    call(DoingStep::End);
    ends_with(&d, id, "");
    // The start of a call that is over comes late, its hook ran in the background; and the sign may
    // turn once more before the title stands.
    call(DoingStep::Start);
    sign(&d, id, &got, "USR2");
    sign(&d, id, &got, "INFO");
    assert_eq!(works_on(&d, id).0, Status::TurnDone);
    let told = told_agents(&mut w, id);
    assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [Status::TurnDone]);
    assert_eq!(answer(&mut w, id, told[0].1, Some("hi")), None);
    wait_for("the reply", Duration::from_secs(5), || std::fs::read(&got).unwrap().ends_with(b"hi\x1b[201~\r"));
    // An error of the API is told as it was.
    turn(&mut w);
    step(&d, id, DoingStep::Stop, "API error: overloaded");
    sign(&d, id, &got, "INFO");
    assert_eq!(says(&d, id), (Status::TurnDone, "API error: overloaded".into()));
    // The title never stood (a sign that was lost): the reminder of the agent ends it.
    turn(&mut w);
    ends_with(&d, id, "");
    hook(&d, id, Status::Waiting, "", 1, "");
    assert_eq!(says(&d, id).0, Status::Waiting);
    // The next turn has no message in it.
    hook(&d, id, Status::Working, "", 1, "");
    sign(&d, id, &got, "USR2");
    ends_with(&d, id, "");
    assert_eq!(says(&d, id).0, Status::TurnDone);
}

#[test]
fn the_end_of_a_turn_needs_no_title() {
    // FR-AG-16: in tmux, or with titles turned off, there is no sign to go by.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::Working, "", 1, "");
    ends_with(&d, id, "");
    assert_eq!(says(&d, id).0, Status::TurnDone);
}

#[test]
fn a_request_right_after_a_message_that_waited_is_no_end_of_a_turn() {
    // FR-AG-16: seen in Claude Code 2.1.355: the title stood a second after the end of the turn, for a
    // request of the next one, and its hook came after the title.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    sign(&d, id, &got, "USR2");
    hook(&d, id, Status::Working, "", 1, "");
    told_statuses(&mut w, id);
    ends_with(&d, id, "");
    sign(&d, id, &got, "USR2");
    std::thread::sleep(Duration::from_millis(700));
    sign(&d, id, &got, "INFO");
    assert_eq!(works_on(&d, id).0, Status::Working);
    hook(&d, id, Status::Asking, "Allow Bash: touch one.txt", ALLOW, "");
    assert_eq!(told_statuses(&mut w, id), [Status::Asking]);
    // The hook of the next turn came first, before any sign turned.
    for asks in [true, false] {
        let (mut w, id, got) = agent_that_reads(&d, PASTES);
        hook(&d, id, Status::Working, "", 1, "");
        sign(&d, id, &got, "USR2");
        hook(&d, id, Status::Working, "", 1, "");
        ends_with(&d, id, "");
        told_statuses(&mut w, id);
        if asks {
            hook(&d, id, Status::Asking, "Allow Bash: touch one.txt", ALLOW, "");
        } else {
            step(&d, id, DoingStep::Start, "touch one.txt");
        }
        sign(&d, id, &got, "INFO");
        let status = if asks { Status::Asking } else { Status::Working };
        assert_eq!(works_on(&d, id).0, status);
        assert!(told_statuses(&mut w, id).iter().all(|&s| s == status));
    }
}

#[test]
fn the_last_agent_is_done_when_the_message_that_waited_is() {
    // FR-AG-16, FR-AG-15: the report of the last one, a message meanwhile.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    sign(&d, id, &got, "USR2");
    ends_with(&d, id, "s1 A");
    hook(&d, id, Status::Working, "", ASIDE, "s1");
    hook(&d, id, Status::Working, "", 1, "");
    told_agents(&mut w, id);
    ends_with(&d, id, "");
    assert_eq!(told_agents(&mut w, id), []);
    std::thread::sleep(Duration::from_millis(700));
    sign(&d, id, &got, "USR2");
    ends_with(&d, id, "");
    sign(&d, id, &got, "INFO");
    let told = told_agents(&mut w, id);
    assert_eq!(told.iter().map(|t| (t.0, t.2)).collect::<Vec<_>>(), [(Status::TurnDone, Some(0))]);
}

#[test]
fn an_answer_is_told_behind_every_request_in_front_of_it() {
    // FR-AG-15, FR-AG-1: the word of the next request took it along, and it was told to nobody.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    std::thread::sleep(Duration::from_millis(300));
    hook(&d, id, Status::Asking, "Allow Bash: git push", ALLOW, "s2");
    ends_with(&d, id, TWO);
    told_agents(&mut w, id);
    press(&mut w, id, &got, b"1");
    let told = told_agents(&mut w, id);
    assert_eq!(told.iter().map(|t| (t.0, t.2)).collect::<Vec<_>>(), [(Status::Asking, None)], "the next request");
    press(&mut w, id, &got, b"1");
    let told = told_agents(&mut w, id);
    assert_eq!(told.iter().map(|t| (t.0, t.2)).collect::<Vec<_>>(), [(Status::Working, Some(2))]);
}

#[test]
fn a_reply_goes_to_an_agent_that_takes_a_report() {
    // FR-AG-15, review: it went or was refused by the second in which it was sent. Seen in Claude Code
    // 2.1.355: a message in the middle of that turn is taken, and answered after it.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    ends_with(&d, id, "s1 A\ns2 B\ns3 C");
    let first = told_agents(&mut w, id).last().unwrap().1;
    hook(&d, id, Status::Working, "", ASIDE, "s1");
    // A call of another is not the line meanwhile; one of the agent itself is.
    step(&d, id, DoingStep::StartAside, "x: ls");
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()));
    step(&d, id, DoingStep::Start, "Reading a.rs");
    assert_eq!(works_on(&d, id), (Status::Working, "Reading a.rs".into()));
    ends_with(&d, id, "s2 B\ns3 C");
    hook(&d, id, Status::Working, "", ASIDE, "s2 s3");
    assert_eq!(answer(&mut w, id, first, Some("hi")), None, "of the last ones too");
    wait_for("the reply", Duration::from_secs(5), || std::fs::read(&got).unwrap().ends_with(b"hi\x1b[201~\r"));
    assert_eq!(answer(&mut w, id, first, Some("hi")), Some(Refused::Old), "one answer");
    // It asks in such a turn: the text would go to its dialog.
    hook(&d, id, Status::Working, "", 1, "");
    ends_with(&d, id, TWO);
    let next = told_agents(&mut w, id).last().unwrap().1;
    hook(&d, id, Status::Working, "", ASIDE, "s1");
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "");
    assert_eq!(answer(&mut w, id, next, Some("hi")), Some(Refused::Old));
}

#[test]
fn esc_ends_the_turn_and_not_the_agents() {
    // FR-AG-15: seen in Claude Code 2.1.355: the hook Interrupt does not tell of them, and they work
    // on; so they do after `/clear`. With the agent itself they are gone.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    ends_with(&d, id, TWO);
    hook(&d, id, Status::Working, "", 1, "");
    step(&d, id, DoingStep::Stop, "");
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()));
    let session_ends = |agents: &str| {
        let mut c = d.conn(ClientKind::Ctl);
        c.send(&Msg::SetStatus { session: id, status: Status::Idle, message: "", parts: 1, who: "", agents }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    told_agents(&mut w, id);
    session_ends("?");
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()), "/clear: their reports are still to come");
    assert!(told_agents(&mut w, id).iter().all(|t| t.2.is_none()), "and it is no answer");
    session_ends("");
    assert_eq!(works_on(&d, id), (Status::Idle, String::new()), "the session of the agent ended");
    // Another one in the same tab has no agents.
    hook(&d, id, Status::Working, "", 1, "");
    step(&d, id, DoingStep::Stop, "");
    assert_eq!(works_on(&d, id), (Status::TurnDone, String::new()));
}

#[test]
fn a_form_that_is_gone_is_no_wait() {
    // FR-AG-1 (review of FR-AG-17): the request of a subagent was answered on a phone, and its call
    // runs on. A server shows a form then, and the hook of its end comes before the title tells of work:
    // the tab said "waiting for input" with the question of the form until the next hook.
    let d = Daemon::start_with(&["--idle-after", "60"], "");
    let (_w, id, _) = agent_that_reads(&d, "\x1b[?2004h\x1b]2;\u{2733} It works\x07");
    let pid = list(&mut d.conn(ClientKind::Ctl)).into_iter().find(|r| r.id == id).unwrap().pid;
    hook(&d, id, Status::Asking, "Allow Bash: npm test", ALLOW, "s1");
    assert!(Command::new("kill").args(["-USR2", &pid.to_string()]).status().unwrap().success());
    wait_for("the title to tell of work", Duration::from_secs(5), || says(&d, id).0 == Status::Working);
    hook(&d, id, Status::Waiting, "The key?", FORM, "");
    assert_eq!(says(&d, id), (Status::Waiting, "The key?".into()));
    step(&d, id, DoingStep::Batch, ferma_proto::A_FORM);
    assert_eq!(says(&d, id).0, Status::Working);
}

#[test]
fn a_request_behind_a_form_that_ended_itself_waits_still() {
    // FR-AG-1 (review): a click beside the answers, and nothing told since whether it was one. The server
    // took its form back, and the tab said "working" though the request was on the screen.
    let d = Daemon::start_with(&["--idle-after", "60"], "");
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    let mut clicked = || {
        hook(&d, id, Status::Asking, "Allow Bash: npm test", ALLOW, "s1");
        press(&mut w, id, &got, b"\x1b[<0;5;5M");
        press(&mut w, id, &got, b"\x1b[<0;5;5m");
        hook(&d, id, Status::Waiting, "The key?", FORM, "");
        assert_eq!(says(&d, id), (Status::Waiting, "The key?".into()));
    };
    clicked();
    step(&d, id, DoingStep::Batch, ferma_proto::A_FORM);
    assert_eq!(says(&d, id), asks_for("npm test"));
    // An end told sooner than that is of the calls before (`LATE`).
    std::thread::sleep(Duration::from_millis(2100));
    step(&d, id, DoingStep::Batch, "s1");
    assert_eq!(says(&d, id).0, Status::Working);
    // The form took the keys: nothing stood in front of it, so the click was an answer.
    clicked();
    press(&mut w, id, &got, b"x");
    press(&mut w, id, &got, b"\r");
    step(&d, id, DoingStep::Batch, ferma_proto::A_FORM);
    assert_eq!(says(&d, id).0, Status::Working);
}

#[test]
fn the_agents_of_a_killed_agent_are_gone() {
    // FR-AG-15, FR-AG-2: no hook tells of its end, and the next one in the tab has none. Those of one
    // that was only stopped (Ctrl+Z) go on with it (review: the line did not come back).
    let d = Daemon::start_env(&["--idle-after", "0.5"], "", &[("SHELL", "/bin/zsh")]);
    let claude = d.dir.join("claude");
    stand_in(&claude);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    let start = |w: &mut Conn| {
        w.send(&Msg::Input { session: id, bytes: format!("{}\r", claude.display()).as_bytes() }).unwrap();
        until_agent(w, id, Some(Agent::Claude), "started");
        hook(&d, id, Status::Working, "", 1, "");
    };
    start(&mut w);
    ends_with(&d, id, TWO);
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()));
    w.send(&Msg::Input { session: id, bytes: b"\x1a" }).unwrap();
    until_agent(&mut w, id, None, "Ctrl+Z");
    w.send(&Msg::Input { session: id, bytes: b"fg\r" }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "fg");
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()));
    let killed = Command::new("pkill").args(["-9", "-f", &format!("^{}$", claude.display())]).status().unwrap();
    assert!(killed.success());
    until_agent(&mut w, id, None, "killed");
    wait_for("the tab to rest", Duration::from_secs(3), || works_on(&d, id) == (Status::Idle, String::new()));
    start(&mut w);
    step(&d, id, DoingStep::Stop, "");
    assert_eq!(works_on(&d, id), (Status::TurnDone, String::new()));
}

#[test]
fn an_update_keeps_the_agents_that_go_on() {
    // FR-AG-15, FR-SES-10: they may work for an hour, and Ferma is updated meanwhile.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    ends_with(&d, id, TWO);
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let (mut w, _) = attach(&d, id);
    until_agent_listed(&d, id);
    assert_eq!(works_on(&d, id), (Status::Working, "2 agents".into()));
    hook(&d, id, Status::Working, "", ASIDE, "s1 s2");
    ends_with(&d, id, "");
    let told = told_agents(&mut w, id);
    assert_eq!(told.last().map(|t| (t.0, t.2)), Some((Status::TurnDone, Some(0))));
}

/// Waits until a list names the agent of the session.
fn until_agent_listed(d: &Daemon, id: u32) {
    let mut c = d.conn(ClientKind::Ctl);
    wait_for("the agent", Duration::from_secs(10), || agent_of(&mut c, id).is_some());
}

/// FR-AG-17: a command that writes the lines it gets into the file `calls` of the test's home.
fn calls_after(seconds: f64) -> String {
    format!(
        "notifications.command = [\"/bin/sh\", \"-c\", \"cat >> $HOME/calls\"]\nnotifications.command_after = {seconds}\n"
    )
}

/// The lines it got so far.
fn calls(d: &Daemon) -> Vec<String> {
    std::fs::read_to_string(d.dir.join("calls")).unwrap_or_default().lines().map(str::to_string).collect()
}

fn until_calls(d: &Daemon, n: usize, what: &str) -> Vec<String> {
    wait_for(what, Duration::from_secs(10), || calls(d).len() >= n);
    calls(d)
}

/// A string or a number of a line.
fn in_call(line: &str, key: &str) -> String {
    use ferma_client::json::{Value, decode, field, parse};
    let Value::Object(o) = parse(line).unwrap() else { panic!("no object: {line}") };
    match field(&o, key) {
        Some(Value::Raw(raw)) if raw.starts_with('"') => decode(raw),
        Some(Value::Raw(raw)) => raw.clone(),
        other => panic!("{key} of {line}: {other:?}"),
    }
}

/// Longer than the time of `calls_after(0.5)`: what should not be told would have been.
fn past_the_time() {
    std::thread::sleep(Duration::from_millis(1500));
}

#[test]
fn a_command_is_told_of_an_agent_nobody_answered() {
    // FR-AG-17: with the tab on the screen all the while, and once.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    let wait = told_wait(&d, &mut w, id, Status::Asking, "Allow Bash: curl -H 'Token: s3cret' x.y");
    assert_ne!(wait, 0);
    let line = until_calls(&d, 1, "the command").remove(0);
    assert_eq!(in_call(&line, "status"), "asking");
    assert_eq!(in_call(&line, "text"), "Allow Bash");
    assert!(!line.contains("s3cret") && !line.contains("curl"), "what it wants to run stays here: {line}");
    assert_eq!(in_call(&line, "agent"), "claude");
    assert_eq!(in_call(&line, "session"), id.to_string());
    assert_eq!(in_call(&line, "wait"), wait.to_string());
    assert!(!in_call(&line, "run").is_empty());
    assert!(in_call(&line, "cwd").ends_with("/tmp"), "{line}");
    assert!(!in_call(&line, "title").is_empty());
    // The agent's own reminder is of the same question.
    hook(&d, id, Status::Asking, "", 1, "");
    past_the_time();
    assert_eq!(calls(&d).len(), 1);
}

/// The same, with a time of its own for a question.
fn calls_after_question(seconds: f64, question: f64) -> String {
    calls_after(seconds) + &format!("notifications.command_after_question = {question}\n")
}

#[test]
fn a_question_is_told_sooner_than_the_end_of_a_turn() {
    // FR-AG-17, the owner: Claude Code itself denies a request nobody answered in two minutes, and the
    // message came after one of them.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after_question(4.0, 0.5));
    let tabs = [0; 4].map(|_| agent_that_reads(&d, PASTES));
    let [ended, asks, form, script] = [0, 1, 2, 3].map(|i: usize| tabs[i].1);
    let start = Instant::now();
    hook(&d, ended, Status::TurnDone, "", 1, "");
    hook(&d, asks, Status::Asking, "Allow Bash: ls", 1, "");
    hook(&d, form, Status::Waiting, "", ferma_proto::FORM, "");
    hook(&d, script, Status::Waiting, "", 1, "");
    let first = until_calls(&d, 3, "the questions");
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    let mut of: Vec<String> = first.iter().map(|l| in_call(l, "session")).collect();
    of.sort();
    assert_eq!(of, [asks, form, script].map(|id| id.to_string()), "{first:#?}");
    let all = until_calls(&d, 4, "the end of the turn");
    assert!(start.elapsed() >= Duration::from_secs(4), "{:?}", start.elapsed());
    assert_eq!(in_call(&all[3], "session"), ended.to_string());
}

#[test]
fn typing_begins_the_time_of_a_question_anew() {
    // FR-AG-17: its own time, not that of the end of a turn.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after_question(20.0, 1.5));
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: ls", 1, "");
    std::thread::sleep(Duration::from_millis(1000));
    w.send(&Msg::Input { session: id, bytes: b"\x1b[B" }).unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(calls(&d).len(), 0, "the user was there a second ago");
    until_calls(&d, 1, "the question");
}

#[test]
fn a_reminder_makes_no_question_of_the_end_of_a_turn() {
    // FR-AG-17 (review): the agent reminds after a minute, and command_after may be longer. It is the end
    // of a turn still, with its error, after an update too, and a draft begins its own time anew.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after_question(5.0, 0.5));
    let (_a, ended, _) = agent_that_reads(&d, PASTES);
    let (_b, failed, _) = agent_that_reads(&d, PASTES);
    let (mut w, draft, _) = agent_that_reads(&d, PASTES);
    let start = Instant::now();
    hook(&d, ended, Status::TurnDone, "", 1, "");
    hook(&d, draft, Status::TurnDone, "", 1, "");
    hook(&d, failed, Status::Working, "", 1, "");
    step(&d, failed, DoingStep::Stop, "API Error: 500 Internal server error");
    std::thread::sleep(Duration::from_millis(500));
    for id in [ended, failed, draft] {
        hook(&d, id, Status::Waiting, "", 1, "");
    }
    std::thread::sleep(Duration::from_millis(500));
    w.send(&Msg::Input { session: draft, bytes: b"a draft" }).unwrap();
    let typed = Instant::now();
    std::thread::sleep(Duration::from_millis(500));
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((_a, _b, w, c));
    let all = until_calls(&d, 3, "the ends of the turns");
    assert!(start.elapsed() >= Duration::from_secs(5) && typed.elapsed() >= Duration::from_secs(5));
    assert!(all.iter().all(|l| in_call(l, "status") == "turn-done"), "{all:#?}");
    assert_eq!(in_call(&all[2], "session"), draft.to_string(), "{all:#?}");
    let error = all.iter().find(|l| in_call(l, "session") == failed.to_string()).unwrap();
    assert_eq!(in_call(error, "text"), "API Error: 500 Internal server error");
}

#[test]
fn a_limit_is_told_though_an_agent_that_stood_at_it_goes_on_untold() {
    // FR-AG-19 (review): the end of its turn would have told of it, and never came to that.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(3.0));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, None, Some((96, FAR)));
    hook(&d, id, Status::Working, "", 1, "");
    std::thread::sleep(Duration::from_millis(2500));
    step(&d, id, DoingStep::Stop, "API Error: 429 rate limit");
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(calls(&d), [""; 0]);
    hook(&d, id, Status::Working, "", 1, "");
    let line = until_calls(&d, 1, "the limit").remove(0);
    assert_eq!((in_call(&line, "event"), in_call(&line, "title")), ("limit".into(), "Week limit is at 96%".into()));
}

#[test]
fn a_limit_is_not_told_after_one_of_two_agents_that_stood_at_it() {
    // FR-AG-19 (review): the message of the first has told of it, and the second goes on before its own.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(3.0));
    let (_a, one, _) = agent_that_reads(&d, PASTES);
    let (_b, two, _) = agent_that_reads(&d, PASTES);
    status_line(&d, one, 10, None, Some((96, FAR)));
    hook(&d, two, Status::Working, "", 1, "");
    hook(&d, one, Status::Working, "", 1, "");
    wait_for("the limits", Duration::from_secs(5), || week(&d) == Some(96));
    step(&d, one, DoingStep::Stop, "You've hit your limit");
    std::thread::sleep(Duration::from_millis(2000));
    step(&d, two, DoingStep::Stop, "You've hit your limit");
    assert_eq!(in_call(&until_calls(&d, 1, "the first")[0], "session"), one.to_string());
    for id in [one, two] {
        hook(&d, id, Status::Working, "", 1, "");
    }
    std::thread::sleep(Duration::from_millis(4000));
    assert_eq!(of_kind(&d, "limit"), [""; 0]);
}

#[test]
fn an_update_from_format_11_goes_on_telling() {
    // FR-SES-10: it did not say since which end of a turn a tab waits.
    let env = [("FERMA_TEST_HANDOVER_FORMAT11", "1")];
    let d = Daemon::start_env(&["--idle-after", "60"], &calls_after(2.0), &env);
    let (w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, None, Some((40, FAR)));
    hook(&d, id, Status::Working, "", 1, "");
    wait_for("the limits", Duration::from_secs(5), || week(&d) == Some(40));
    hook(&d, id, Status::TurnDone, "", 1, "");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    assert_eq!(in_call(&until_calls(&d, 1, "the turn")[0], "status"), "turn-done");
    assert_eq!(week(&d), Some(40));
}

#[test]
fn without_a_time_of_its_own_a_question_waits_as_long_as_all_else() {
    // FR-AG-17: 0, the default.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after_question(2.0, 0.0));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    let start = Instant::now();
    hook(&d, id, Status::Asking, "Allow Bash: ls", 1, "");
    until_calls(&d, 1, "the question");
    assert!(start.elapsed() >= Duration::from_secs(2), "{:?}", start.elapsed());
}

#[test]
fn a_command_is_told_which_ferma_calls() {
    // FR-AG-17: the prefix of the settings, as it is when the command runs.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(in_call(&until_calls(&d, 1, "the first turn")[0], "prefix"), "");
    let config = calls_after(0.5) + "notifications.prefix = \"Дом \\\"1\\\"\"\n";
    std::fs::write(d.dir.join("config.toml"), config).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::ReloadSettings).unwrap();
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(in_call(&until_calls(&d, 2, "the next turn")[1], "prefix"), "Дом \"1\"");
}

#[test]
fn a_command_is_told_what_runs_in_the_background() {
    // FR-AG-17, the owner: Claude Code says "1 shell" at its prompt, and will go on when that ends.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    let mut c = d.conn(ClientKind::Ctl);
    // `who` has the number of all that runs, `agents` those of them the tab works for (FR-AG-15).
    let mut turn = |who: &str, agents: &str| {
        c.send(&Msg::SetStatus { session: id, status: Status::Working, message: "", parts: 1, who: "", agents: "?" })
            .unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
        c.send(&Msg::SetStatus { session: id, status: Status::TurnDone, message: "", parts: 1, who, agents }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let told = |n: usize| in_call(&until_calls(&d, n, "the turn")[n - 1], "background");
    turn("b1 b2", "");
    assert_eq!(told(1), "2");
    turn("", "");
    assert_eq!(told(2), "0");
    // With an agent at work the tab does not wait; the last one done, the command goes on.
    turn("a1 b1", "a1 Fix the tests");
    past_the_time();
    assert_eq!(calls(&d).len(), 2, "an agent works");
    turn("b1", "");
    assert_eq!(told(3), "1");
    // Not told (a teammate, an older Claude Code, Esc): nothing is said of it.
    turn("?", "?");
    assert_eq!(told(4), "0");
    // A request in the middle of a turn is no end of it.
    turn("b1", "");
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "");
    // On a busy Mac the end of the turn may be told before the request comes.
    let asks = || calls(&d).into_iter().find(|l| l.contains("\"status\":\"asking\""));
    wait_for("the request", Duration::from_secs(5), || asks().is_some());
    assert_eq!(in_call(&asks().unwrap(), "background"), "0");
}

#[test]
fn what_runs_in_the_background_is_told_of_a_turn_that_took_a_second_message() {
    // FR-AG-16, FR-AG-17 (review): the end of such a turn is held until the title stands.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, got) = agent_that_reads(&d, PASTES);
    let mut c = d.conn(ClientKind::Ctl);
    for (n, second) in [(1, false), (2, true)] {
        hook(&d, id, Status::Working, "", 1, "");
        sign(&d, id, &got, "USR2");
        if second {
            hook(&d, id, Status::Working, "", 1, "");
        }
        c.send(&Msg::SetStatus { session: id, status: Status::TurnDone, message: "", parts: 1, who: "b1", agents: "" })
            .unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
        sign(&d, id, &got, "INFO");
        assert_eq!(in_call(&until_calls(&d, n, "the turn")[n - 1], "background"), "1", "a second message: {second}");
    }
}

#[test]
fn what_a_killed_agent_left_is_not_of_the_next_one() {
    // FR-AG-17: Claude Code with a command in the background is killed, and Codex starts in its tab.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(1.5));
    drop(agent_that_reads(&d, PASTES));
    let (claude, codex) = (d.dir.join("claude"), d.dir.join("codex"));
    std::fs::copy(&claude, &codex).unwrap();
    let (first, second) = (claude.display(), codex.display());
    let (got, next) = (d.dir.join("got-first"), d.dir.join("got-next"));
    let script = format!(
        "set -m; {first} {} \"$(printf '\\033[?2004h')\"; {second} {} \"$(printf '\\033]9;done\\007')\"; :",
        got.display(),
        next.display()
    );
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["/bin/sh", "-c", &script]);
    wait_for("the first agent", Duration::from_secs(5), || got.exists());
    c.send(&Msg::SetStatus { session: id, status: Status::TurnDone, message: "", parts: 1, who: "b1", agents: "" })
        .unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    let of = format!("^{first} {}", got.display());
    assert!(std::process::Command::new("pkill").args(["-9", "-f", &of]).status().unwrap().success());
    let line = until_calls(&d, 1, "the next agent").remove(0);
    assert_eq!((in_call(&line, "agent"), in_call(&line, "background")), ("codex".into(), "0".into()));
}

#[test]
fn a_command_is_not_told_of_what_was_answered_in_time() {
    // FR-AG-17: nor of a tab the user muted (FR-AG-10), nor while its subagents work (FR-AG-15).
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "");
    press(&mut w, id, &got, b"1");
    past_the_time();
    assert_eq!(calls(&d), [""; 0], "answered");
    w.send(&Msg::SetMuted { session: id, muted: true }).unwrap();
    hook(&d, id, Status::TurnDone, "", 1, "");
    past_the_time();
    assert_eq!(calls(&d), [""; 0], "muted");
    w.send(&Msg::SetMuted { session: id, muted: false }).unwrap();
    hook(&d, id, Status::Working, "", 1, "");
    ends_with(&d, id, TWO);
    past_the_time();
    assert_eq!(calls(&d), [""; 0], "its agents work");
    hook(&d, id, Status::Working, "", ASIDE, "s1 s2");
    ends_with(&d, id, "");
    until_calls(&d, 1, "the last of them is done");
}

#[test]
fn a_command_is_told_once_of_a_turn_and_again_of_the_next() {
    // FR-AG-17: Claude Code reminds of a turn that ended a minute later: the time of the command.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::TurnDone, "", 1, "");
    std::thread::sleep(Duration::from_millis(250));
    hook(&d, id, Status::Waiting, "Claude is waiting for your input", 1, "");
    let first = until_calls(&d, 1, "the turn");
    hook(&d, id, Status::Waiting, "Claude is waiting for your input", 1, "");
    past_the_time();
    assert_eq!(calls(&d), first, "the same turn");
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::TurnDone, "API error: rate_limit", 1, "");
    let line = until_calls(&d, 2, "the next turn").remove(1);
    assert_eq!(
        (in_call(&line, "status"), in_call(&line, "text")),
        ("turn-done".into(), "API error: rate_limit".into())
    );
}

#[test]
fn a_command_is_told_of_a_question_that_is_repeated() {
    // FR-AG-17 (review: told of none). A script reminds by asking the same again, which has another
    // number (FR-AG-1); a click beside the buttons may have answered, and the tab asks still.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(1.0));
    let script = new_session(&mut d.conn(ClientKind::Ctl), &["cat"]);
    hook(&d, script, Status::Asking, "Deploy?", 1, "");
    std::thread::sleep(Duration::from_millis(400));
    hook(&d, script, Status::Asking, "Deploy?", 1, "");
    until_calls(&d, 1, "the script");
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "");
    press(&mut w, id, &got, b"\x1b[<0;5;5M");
    press(&mut w, id, &got, b"\x1b[<0;5;5m");
    let told = until_calls(&d, 2, "the click");
    assert_eq!(in_call(&told[1], "session"), id.to_string());
    // Both are reminded of, and are the same as before.
    hook(&d, script, Status::Asking, "Deploy?", 1, "");
    hook(&d, id, Status::Asking, "", 1, "");
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(calls(&d), told);
}

#[test]
fn a_command_is_told_of_another_wait_for_a_message() {
    // FR-AG-17 (review: taken for the turn before). An agent behind needs input after the end of the
    // turn; a script waits a second time; an agent with no hook for the start of a turn ends the next.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::TurnDone, "", 1, "");
    until_calls(&d, 1, "the turn");
    hook(&d, id, Status::Waiting, "worker-1 needs your input", ASIDE, "");
    let line = until_calls(&d, 2, "the agent behind").remove(1);
    assert_eq!(in_call(&line, "text"), "worker-1 needs your input");
    hook(&d, id, Status::Waiting, "worker-1 needs your input", ASIDE, "");
    press(&mut w, id, &got, b"go on\r");
    hook(&d, id, Status::TurnDone, "", 1, "");
    until_calls(&d, 3, "the next turn");
    press(&mut w, id, &got, b"more\r");
    hook(&d, id, Status::TurnDone, "", 1, "");
    until_calls(&d, 4, "the turn after it");
    let script = new_session(&mut d.conn(ClientKind::Ctl), &["cat"]);
    // `?`: `fermactl status` without `--hook`.
    hook(&d, script, Status::Waiting, "Enter the tag", 1, "?");
    until_calls(&d, 5, "the script");
    w.send(&Msg::Input { session: script, bytes: b"v1\r" }).unwrap();
    hook(&d, script, Status::Waiting, "Enter the password", 1, "?");
    let line = until_calls(&d, 6, "the script again").remove(5);
    assert_eq!(in_call(&line, "text"), "Enter the password");
    // The same in the tab of an agent Ferma knows.
    hook(&d, id, Status::Waiting, "Approve the plan", 1, "?");
    until_calls(&d, 7, "the script of the agent");
    press(&mut w, id, &got, b"y\r");
    hook(&d, id, Status::Waiting, "Approve the deploy", 1, "?");
    until_calls(&d, 8, "the script of the agent again");
    past_the_time();
    assert_eq!(calls(&d).len(), 8, "each once");
}

#[test]
fn a_command_is_told_once_of_a_turn_in_tmux() {
    // FR-AG-17 (review: twice a turn): the hooks speak, and the agent is not in front.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let tmux = new_session(&mut d.conn(ClientKind::Ctl), &["cat"]);
    hook(&d, tmux, Status::TurnDone, "", 1, "");
    until_calls(&d, 1, "the turn");
    hook(&d, tmux, Status::Waiting, "Claude is waiting for your input", 1, "");
    past_the_time();
    assert_eq!(calls(&d).len(), 1);
    hook(&d, tmux, Status::TurnDone, "the next", 1, "");
    until_calls(&d, 2, "the next turn");
}

#[test]
fn an_update_repeats_no_command_told_of_a_click_beside() {
    // FR-AG-17, FR-SES-10 (review): the request that a click may have answered keeps its number.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "");
    press(&mut w, id, &got, b"\x1b[<0;5;5m");
    until_calls(&d, 1, "the request");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    wait_for("the next fermad", Duration::from_secs(5), || Conn::connect(&d.socket).is_ok());
    hook(&d, id, Status::Asking, "", 1, "");
    past_the_time();
    assert_eq!(calls(&d).len(), 1);
    hook(&d, id, Status::Asking, "Allow Edit: a.rs", ALLOW, "s2");
    hook(&d, id, Status::TurnDone, "", 1, "");
    until_calls(&d, 2, "what comes next");
}

#[test]
fn an_update_keeps_the_name_an_agent_gave_its_tab() {
    // FR-AG-17, FR-SES-10: after an update of Ferma the message said "ferma - claude", which two tabs were:
    // Claude Code writes the same title with another sign, and that was no news of whose title it is.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (w, id, _) = agent_that_reads(&d, "\x1b[?2004h\x1b]2;\u{2733} It works\x07");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    wait_for("the next fermad", Duration::from_secs(5), || Conn::connect(&d.socket).is_ok());
    hook(&d, id, Status::Working, "", 1, "");
    title_works(&d, id);
    hook(&d, id, Status::TurnDone, "", 1, "");
    let line = until_calls(&d, 1, "the turn").remove(0);
    assert_eq!(in_call(&line, "title"), "It works");
}

#[test]
fn a_command_is_not_told_what_a_form_asks() {
    // FR-AG-17 (review): the form of a server is a question, and its text stays in the tab.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Waiting, "The key of sk-live-123?", FORM, "");
    let line = until_calls(&d, 1, "the form").remove(0);
    assert_eq!((in_call(&line, "status"), in_call(&line, "text")), ("waiting".into(), "waiting for input".into()));
}

#[test]
fn a_command_is_told_of_each_request() {
    // FR-AG-17, FR-AG-1: the one behind comes on the screen once the first is answered.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Asking, "Allow Bash: npm publish", ALLOW, "s1");
    std::thread::sleep(Duration::from_millis(300));
    hook(&d, id, Status::Asking, "Allow Write: a.rs", ALLOW, "s2");
    until_calls(&d, 1, "the first");
    past_the_time();
    assert_eq!(calls(&d).len(), 1, "the second is not on the screen");
    press(&mut w, id, &got, b"1");
    let told = until_calls(&d, 2, "the second");
    assert_eq!([in_call(&told[0], "text"), in_call(&told[1], "text")], ["Allow Bash", "Allow Write"]);
    // A question: its words stay here too.
    press(&mut w, id, &got, b"1");
    hook(&d, id, Status::Asking, "Is hunter2 the password?", 1, "");
    assert_eq!(in_call(&until_calls(&d, 3, "a question")[2], "text"), "needs your answer");
}

#[test]
fn whoever_is_at_the_tab_needs_no_command() {
    // FR-AG-17: typing begins the count anew. The time is long for a busy Mac.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(3.0));
    let (mut w, id, got) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::TurnDone, "", 1, "");
    let started = Instant::now();
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(500));
        press(&mut w, id, &got, b"x");
    }
    assert!(started.elapsed() > Duration::from_secs(4));
    assert_eq!(calls(&d), [""; 0], "somebody is there");
    // The program that follows the focus is told of it: no hand did that.
    std::thread::sleep(Duration::from_millis(1500));
    w.send(&Msg::Input { session: id, bytes: b"\x1b[O" }).unwrap();
    let left = Instant::now();
    until_calls(&d, 1, "a draft nobody sent");
    assert!(left.elapsed() < Duration::from_millis(2900), "the focus is no key: {:?}", left.elapsed());
}

#[test]
fn a_wait_the_user_has_seen_is_not_told() {
    // FR-AG-17, the owner: opened the tab from the macOS notification, was reading the answer, and a minute
    // later the phone told of the same. Nor "all agents have stopped" in its place (FR-AG-19).
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(2.0));
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    let other = list(&mut d.conn(ClientKind::Ctl)).into_iter().find(|r| r.id != id).expect("a shell").id;
    let turn = || {
        hook(&d, id, Status::Working, "", 1, "");
        hook(&d, id, Status::TurnDone, "", 1, "");
        std::thread::sleep(Duration::from_millis(200));
    };
    let reads = || std::thread::sleep(Duration::from_millis(3200));
    turn();
    w.send(&Msg::TabActivate { session: id }).unwrap();
    reads();
    assert_eq!(calls(&d), [""; 0], "it was opened");
    turn();
    assert_eq!(in_call(&until_calls(&d, 1, "the next turn")[0], "event"), "wait");
    // The window comes to the front, with the tab open in it.
    turn();
    w.send(&Msg::WindowFront).unwrap();
    reads();
    assert_eq!(calls(&d).len(), 1, "it is what the window shows");
    // A click on the notification of another tab: this one flashes by.
    turn();
    w.send(&Msg::WindowFront).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    w.send(&Msg::TabActivate { session: other }).unwrap();
    until_calls(&d, 2, "nobody has read it");
}

#[test]
fn a_tab_that_flashes_by_in_another_window_is_not_seen() {
    // FR-AG-17 (review): a click on the notification of a tab in window `b` brings the window used last,
    // `a`, to the front first. And a new tab opened at once hides the one that waits.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(2.0));
    let (mut a, id, _) = agent_that_reads(&d, PASTES);
    let (mut b, other) = window(&d);
    a.send(&Msg::TabActivate { session: id }).unwrap();
    for (n, new_tab) in [(1, false), (2, true)] {
        hook(&d, id, Status::Working, "", 1, "");
        hook(&d, id, Status::TurnDone, "", 1, "");
        std::thread::sleep(Duration::from_millis(200));
        a.send(&Msg::WindowFront).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        if new_tab {
            a.send(&Msg::TabNew { cols: 40, rows: 10 }).unwrap();
        } else {
            b.send(&Msg::TabActivate { session: other }).unwrap();
            b.send(&Msg::WindowFront).unwrap();
        }
        until_calls(&d, n, "in front for a tenth of a second");
    }
}

#[test]
fn whatever_the_user_does_in_the_tab_tells_that_they_have_seen_it() {
    // FR-AG-17 (review): someone who went through a long answer with Cmd+↑ or Cmd+F was called to it. Once
    // is enough: they may read on for longer than the time.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(3.0));
    let (mut w, _, _) = agent_that_reads(&d, PASTES);
    let program = d.dir.join("claude");
    let span = ferma_proto::Span { from_row: 0, from_col: 0, to_row: 0, to_col: 5, rect: false };
    let does: [fn(u32, ferma_proto::Span) -> Msg<'static>; 8] = [
        |session, _| Msg::Viewport { session, offset: 0 },
        |session, _| Msg::TabActivate { session },
        |session, _| Msg::PromptJump { session, up: true },
        |session, _| Msg::Search { session, id: 1, query: "a" },
        |session, _| Msg::SearchStep { session, id: 1, up: true },
        |session, span| Msg::Copy { request: 1, session, span },
        |session, _| Msg::CopyLastOutput { request: 1, session },
        |session, _| Msg::ClearHistory { session },
    ];
    let mut c = d.conn(ClientKind::Ctl);
    let tabs = does.map(|does| {
        let got = d.dir.join(format!("got-of-{}", list(&mut c).len()));
        let id = new_session(&mut c, &[program.to_str().unwrap(), got.to_str().unwrap(), PASTES]);
        wait_for("it reads", Duration::from_secs(5), || got.exists());
        hook(&d, id, Status::TurnDone, "", 1, "");
        (id, does)
    });
    tabs.iter().for_each(|&(id, does)| w.send(&does(id, span)).unwrap());
    std::thread::sleep(Duration::from_secs(5));
    let called: Vec<_> = calls(&d).iter().map(|line| in_call(line, "session").parse::<u32>().unwrap()).collect();
    let which: Vec<_> = tabs.iter().enumerate().filter(|(_, t)| called.contains(&t.0)).map(|(i, _)| i).collect();
    assert!(which.is_empty(), "somebody is there, and does {which:?}");
}

/// What a program in the tab writes.
fn writes(d: &Daemon, id: u32, bytes: &str) {
    use std::io::Write as _;
    let tty = Command::new("ps").args(["-o", "tty=", "-p", &pid_of(d, id)]).output().unwrap();
    let path = Path::new("/dev").join(String::from_utf8(tty.stdout).unwrap().trim());
    std::fs::OpenOptions::new().write(true).open(path).unwrap().write_all(bytes.as_bytes()).unwrap();
}

#[test]
fn another_signal_of_an_agent_is_another_wait() {
    // FR-AG-17 (review): Codex tells of itself by OSC 9 alone. It took the message queued in it, and the
    // end of that turn, which nobody had touched the tab before, was told to nobody.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    drop(agent_that_reads(&d, PASTES));
    let (program, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &program).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let codex = new_session(&mut c, &[program.to_str().unwrap(), got.to_str().unwrap(), "\x1b]9;A is done\x07"]);
    until_calls(&d, 1, "the first turn");
    writes(&d, codex, "\x1b]9;B is done\x07");
    until_calls(&d, 2, "the second turn");
    // The same again, and a bell, which says nothing: it reminds.
    writes(&d, codex, "\x1b]9;B is done\x07");
    past_the_time();
    writes(&d, codex, "\x07");
    past_the_time();
    assert_eq!(calls(&d).len(), 2);
}

#[test]
fn the_name_of_the_user_is_not_in_a_title() {
    // FR-AG-18 (review): an agent with no title of its own, in the home folder: the title was the name of
    // that folder, and went to Telegram.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    drop(agent_that_reads(&d, PASTES));
    let got = d.dir.join("got-home");
    let mut l = ListBuf::default();
    for a in [d.dir.join("claude").to_str().unwrap(), got.to_str().unwrap(), PASTES] {
        l.push_str(a);
    }
    let mut c = d.conn(ClientKind::Ctl);
    let home = std::fs::canonicalize(&d.dir).unwrap();
    c.send(&Msg::New { cwd: home.to_str().unwrap(), name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
    let id = loop {
        if let Msg::Created { session } = c.recv().unwrap() {
            break session;
        }
    };
    hook(&d, id, Status::TurnDone, "", 1, "");
    let line = until_calls(&d, 1, "the command").remove(0);
    assert_eq!(in_call(&line, "title"), "~ \u{2014} claude");
    // A shell writes who is where, or the line that was typed, and the agent it starts sets no title.
    let (codex, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &codex).unwrap();
    let (codex, got) = (codex.display(), got.display());
    let script = format!(
        "set -m; printf '\\033]0;somebody@mac: ~/work\\007'; sleep 0.5; {codex} {got} \"$(printf '\\033]9;done\\007')\"; :"
    );
    new_session(&mut c, &["/bin/sh", "-c", &script]);
    let line = until_calls(&d, 2, "codex").remove(1);
    assert_eq!(in_call(&line, "title"), "tmp \u{2014} codex");
}

#[test]
fn the_line_that_was_typed_is_not_in_a_title() {
    // FR-AG-17 (security review): a shell writes the line into the title right before it starts the
    // agent. fermad was busy, saw the agent in front already, and took that title for the agent's.
    let hold = [("FERMA_TEST_HOLD_MS", "150")];
    let d = Daemon::start_env(&["--idle-after", "60"], &calls_after(0.5), &hold);
    drop(agent_that_reads(&d, PASTES));
    let mut c = d.conn(ClientKind::Ctl);
    let (codex, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &codex).unwrap();
    let (codex, got) = (codex.display(), got.display());
    // The dot makes fermad busy.
    let script = format!(
        "set -m; sleep 0.5; printf .; sleep 0.05; printf '\\033]0;codex --key secret\\007'; {codex} {got} \"$(printf '\\033]9;done\\007')\"; :"
    );
    let id = new_session(&mut c, &["/bin/sh", "-c", &script]);
    let line = until_calls(&d, 1, "codex").remove(0);
    assert!(!line.contains("secret"), "{line}");
    assert_eq!(in_call(&line, "title"), "tmp \u{2014} codex");
    // Its own title is.
    writes(&d, id, "\x1b]2;Its own\x07");
    std::thread::sleep(Duration::from_millis(400));
    writes(&d, id, "\x1b]9;more is done\x07");
    assert_eq!(in_call(&until_calls(&d, 2, "its next turn")[1], "title"), "Its own");
}

#[test]
fn a_status_a_script_set_has_not_the_title_of_the_shell() {
    // FR-AG-17 (security review): `make; fermactl status turn-done`, and the shell is in front again with
    // the line that was typed in its title.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    drop(agent_that_reads(&d, PASTES));
    let mut c = d.conn(ClientKind::Ctl);
    let id =
        new_session(&mut c, &["/bin/sh", "-c", "printf .; sleep 0.3; printf '\\033]0;make --key secret\\007'; read x"]);
    let titled = || list(&mut d.conn(ClientKind::Ctl)).into_iter().any(|s| s.id == id && s.title.contains("secret"));
    wait_for("the title", Duration::from_secs(5), titled);
    hook(&d, id, Status::TurnDone, "", 1, "");
    let line = until_calls(&d, 1, "the script").remove(0);
    assert!(!line.contains("secret"), "{line}");
}

#[test]
fn an_agent_in_the_place_of_the_shell_has_not_its_title() {
    // FR-AG-17 (security review): `exec` puts the agent into the process of the shell, which wrote the
    // line that was typed into the title.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    drop(agent_that_reads(&d, PASTES));
    let mut c = d.conn(ClientKind::Ctl);
    let (codex, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &codex).unwrap();
    let (codex, got) = (codex.display(), got.display());
    let script = format!(
        "printf .; sleep 0.3; printf '\\033]0;codex --key secret\\007'; sleep 0.5; exec {codex} {got} \"$(printf '\\033]9;done\\007')\""
    );
    let id = new_session(&mut c, &["/bin/sh", "-c", &script]);
    let line = until_calls(&d, 1, "codex").remove(0);
    assert!(!line.contains("secret"), "{line}");
    assert_eq!((in_call(&line, "agent"), in_call(&line, "title")), ("codex".into(), "tmp \u{2014} codex".into()));
    // Its own title is.
    writes(&d, id, "\x1b]2;Its own\x07");
    std::thread::sleep(Duration::from_millis(200));
    writes(&d, id, "\x1b]9;more is done\x07");
    assert_eq!(in_call(&until_calls(&d, 2, "its next turn")[1], "title"), "Its own");
}

/// FR-AG-19: the lines of one kind of those the command got.
fn of_kind(d: &Daemon, event: &str) -> Vec<String> {
    calls(d).into_iter().filter(|l| in_call(l, "event") == event).collect()
}

/// What Claude Code in tab `id` gives its status line: its context, and the limits of the account, each
/// its share and when it resets. Read by fermad a little after the next hook of the tab.
fn status_line(d: &Daemon, id: u32, context: u8, five_hours: Option<(u8, u64)>, seven_days: Option<(u8, u64)>) {
    status_line_at(d, id, context, five_hours, seven_days, 0);
}

/// The same with the time the agent has spent on answers of the API (0: not told), which grows with each;
/// the file it wrote.
fn status_line_at(
    d: &Daemon,
    id: u32,
    context: u8,
    five_hours: Option<(u8, u64)>,
    seven_days: Option<(u8, u64)>,
    api_ms: u64,
) -> PathBuf {
    let mut c = Conn::connect(&d.socket).unwrap();
    let run = c.hello_run(ClientKind::Ctl).unwrap();
    let limit = |name: &str, l: Option<(u8, u64)>| {
        l.map(|(share, resets)| format!(r#""{name}":{{"used_percentage":{share},"resets_at":{resets}}}"#))
    };
    let limits: Vec<String> =
        [limit("five_hour", five_hours), limit("seven_day", seven_days)].into_iter().flatten().collect();
    let cost = if api_ms == 0 { String::new() } else { format!(r#""cost":{{"total_api_duration_ms":{api_ms}}},"#) };
    let json = format!(
        r#"{{"model":{{"display_name":"Opus"}},{cost}"context_window":{{"used_percentage":{context}}},"rate_limits":{{{}}}}}"#,
        limits.join(",")
    );
    let file = d.socket.with_file_name(format!("agent-{run}-{id}.json"));
    std::fs::write(&file, json + "\n").unwrap();
    file
}

/// As if `file` had been written `ago`; that time in Unix seconds.
fn written(file: &Path, ago: Duration) -> u64 {
    let at = std::time::SystemTime::now() - ago;
    std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
    at.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// The limits a window hears of next: the share of the seven days, and since when they are known (0: now).
fn hears_limits(w: &mut Conn, what: &str) -> (u8, u64) {
    w.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    loop {
        let msg = w.recv().unwrap_or_else(|e| panic!("{what}: no limits for the window: {e}"));
        if let Msg::SessionEvent { event: Event::Limits { limits, as_of }, .. } = msg {
            return (limits.seven_days.unwrap().0, as_of);
        }
    }
}

#[test]
fn a_limit_told_long_ago_says_when() {
    // FR-AG-13, the owner: at 15:00 the week was at 91%, its limit was reset early, and a session begun at
    // 16:30 showed 91% as if it were so. Claude Code tells its limits only after its first answer.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    let file = status_line_at(&d, id, 40, None, Some((91, FAR)), 1000);
    let told = written(&file, Duration::from_secs(90 * 60));
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(hears_limits(&mut w, "an old one"), (91, told));
    // A window that comes later hears the same.
    let mut later = d.conn(ClientKind::Window);
    assert_eq!(hears_limits(&mut later, "a window that comes later"), (91, told));
    drop(later);
    // An answer that tells the same share: it is as of now again. Then one that tells the reset.
    for (week, api_ms) in [(91, 2000), (1, 3000)] {
        hook(&d, id, Status::Working, "", 1, "");
        status_line_at(&d, id, 41, None, Some((week, FAR)), api_ms);
        hook(&d, id, Status::TurnDone, "", 1, "");
        assert_eq!(hears_limits(&mut w, "an answer"), (week, 0));
    }
}

#[test]
fn an_old_limit_is_old_after_an_update_at_once() {
    // FR-AG-13, FR-SES-10: the window that comes back never shows it as of now, in red.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    let file = status_line_at(&d, id, 40, None, Some((91, FAR)), 1000);
    let told = written(&file, Duration::from_secs(90 * 60));
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(hears_limits(&mut w, "an old one"), (91, told));
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let mut back = d.conn(ClientKind::Window);
    assert_eq!(hears_limits(&mut back, "after the update"), (91, told));
}

#[test]
fn a_limit_grows_old_by_itself_and_once() {
    // FR-AG-13, NFR-IDLE-1: nothing happens in any tab meanwhile, and nothing wakes fermad after it.
    let d = Daemon::start(&["--idle-after", "0.2"]);
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    let file = status_line_at(&d, id, 40, None, Some((91, FAR)), 1000);
    let told = written(&file, Duration::from_secs(15 * 60 - 4));
    hook(&d, id, Status::TurnDone, "", 1, "");
    assert_eq!(hears_limits(&mut w, "told"), (91, 0));
    assert_eq!(hears_limits(&mut w, "15 minutes later"), (91, told));
    std::thread::sleep(Duration::from_millis(500));
    let mut c = d.conn(ClientKind::Ctl);
    let mut wakeups = || {
        c.send(&Msg::Stats).unwrap();
        let Msg::Counters(l) = c.recv().unwrap() else { panic!("counters") };
        l.counters().map(Result::unwrap).find(|(k, _)| *k == "daemon.wakeups").unwrap().1
    };
    let before = wakeups();
    std::thread::sleep(Duration::from_secs(1));
    assert!(wakeups() - before <= 2, "the question itself, and no more");
}

#[test]
fn a_status_line_run_again_without_an_answer_tells_no_limit() {
    // FR-AG-13: Claude Code runs it when the mode changes too, with the limits of its last answer: a tab
    // left yesterday took the fresh ones of another away.
    let d = Daemon::start(&["--idle-after", "60"]);
    let (_a, old, _) = agent_that_reads(&d, PASTES);
    let (mut w, new, _) = agent_that_reads(&d, PASTES);
    let turn = |id: u32, week: u8, api_ms: u64| {
        hook(&d, id, Status::Working, "", 1, "");
        status_line_at(&d, id, 40, None, Some((week, FAR)), api_ms);
        hook(&d, id, Status::TurnDone, "", 1, "");
    };
    turn(old, 50, 1000);
    assert_eq!(hears_limits(&mut w, "the first tab"), (50, 0));
    turn(new, 3, 700);
    assert_eq!(hears_limits(&mut w, "the second tab"), (3, 0));
    // Nor does one whose count began again, with no answer yet.
    for api_ms in [1000, 0] {
        turn(old, 50, api_ms);
        std::thread::sleep(Duration::from_millis(1800));
    }
    // An answer that tells the same share is news of it.
    turn(old, 4, 1500);
    assert_eq!(hears_limits(&mut w, "the first tab answered"), (4, 0));
}

/// A time far from now, in Unix seconds, and now.
const FAR: u64 = 4_102_444_800;
fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

#[test]
fn a_command_is_told_how_full_the_agent_is_and_who_else_works() {
    // FR-AG-17, the owner: whether it is time to go back to the Mac.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(2.5));
    let (_a, one, _) = agent_that_reads(&d, PASTES);
    let (_b, other, _) = agent_that_reads(&d, PASTES);
    hook(&d, one, Status::Working, "", 1, "");
    // The five hours are over: what was told of them is of no use.
    status_line(&d, other, 91, Some((88, 1000)), Some((74, FAR)));
    hook(&d, other, Status::TurnDone, "", 1, "");
    let line = until_calls(&d, 1, "the first").remove(0);
    assert_eq!((in_call(&line, "event"), in_call(&line, "context")), ("wait".into(), "91".into()));
    assert!(line.contains(&format!("\"limits\":{{\"seven_day\":{{\"used\":74,\"resets\":{FAR}}}}}")), "{line}");
    assert_eq!((in_call(&line, "working"), in_call(&line, "waiting")), ("1".into(), "0".into()));
    hook(&d, one, Status::TurnDone, "", 1, "");
    let line = until_calls(&d, 2, "the second").remove(1);
    assert_eq!((in_call(&line, "working"), in_call(&line, "waiting")), ("0".into(), "1".into()));
    assert_eq!(in_call(&line, "context"), "null", "this one told nothing");
    // It says that nobody works: no second message about that.
    std::thread::sleep(Duration::from_millis(3500));
    assert_eq!(calls(&d).len(), 2);
}

#[test]
fn a_command_is_told_when_all_agents_have_stopped() {
    // FR-AG-19: when no message of a wait can tell it: the last one is in a muted tab.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(1.0));
    let (mut w, waits, _) = agent_that_reads(&d, PASTES);
    let (_b, works, _) = agent_that_reads(&d, PASTES);
    w.send(&Msg::SetMuted { session: works, muted: true }).unwrap();
    hook(&d, works, Status::Working, "", 1, "");
    hook(&d, waits, Status::TurnDone, "", 1, "b1");
    until_calls(&d, 1, "the one that waits");
    hook(&d, works, Status::TurnDone, "", 1, "");
    // Somebody is at the Mac: in a tab, whichever.
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(400));
        w.send(&Msg::Input { session: works, bytes: b"x" }).unwrap();
    }
    assert_eq!(of_kind(&d, "all-stopped").len(), 0, "touched");
    let line = until_calls(&d, 2, "all have stopped").remove(1);
    assert_eq!(in_call(&line, "event"), "all-stopped");
    assert_eq!(in_call(&line, "title"), "All agents have stopped");
    assert_eq!(in_call(&line, "text"), "1 waiting for you");
    assert_eq!((in_call(&line, "working"), in_call(&line, "waiting")), ("0".into(), "1".into()));
    past_the_time();
    assert_eq!(calls(&d).len(), 2, "once");
    // A message of a wait will come a little later and tell it: none before that one.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(2.0));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::TurnDone, "", 1, "");
    std::thread::sleep(Duration::from_millis(1000));
    hook(&d, id, Status::Asking, "Allow Bash: ls", ALLOW, "s1");
    let line = until_calls(&d, 1, "the request").remove(0);
    assert_eq!((in_call(&line, "event"), in_call(&line, "status")), ("wait".into(), "asking".into()));
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(calls(&d).len(), 1, "it said so");
    // One that is alone and muted keeps quiet.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    w.send(&Msg::SetMuted { session: id, muted: true }).unwrap();
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::TurnDone, "", 1, "");
    past_the_time();
    assert_eq!(calls(&d), [""; 0]);
}

#[test]
fn all_agents_have_stopped_once_though_one_without_hooks_prints() {
    // FR-AG-19 (review): what is taken for work by its output alone begins and ends with each repaint.
    let d = Daemon::start_with(&["--idle-after", "0.3"], &calls_after(0.5));
    let (_w, waits, _) = agent_that_reads(&d, PASTES);
    let (codex, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &codex).unwrap();
    let mut c = d.conn(ClientKind::Ctl);
    let quiet = new_session(&mut c, &[codex.to_str().unwrap(), got.to_str().unwrap(), PASTES]);
    wait_for("it reads", Duration::from_secs(5), || got.exists());
    hook(&d, waits, Status::Working, "", 1, "");
    hook(&d, waits, Status::TurnDone, "", 1, "");
    until_calls(&d, 1, "the one that waits");
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(1500));
        writes(&d, quiet, "\x1b[1;1H.");
    }
    past_the_time();
    let told = of_kind(&d, "all-stopped");
    assert!(told.len() <= 1, "{told:#?}");
}

#[test]
fn a_limit_that_waits_to_be_told_survives_an_update() {
    // FR-AG-19, FR-SES-10 (review): though the agent says nothing after it.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(3.0));
    let (w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, None, Some((92, FAR)));
    hook(&d, id, Status::Working, "", 1, "");
    std::thread::sleep(Duration::from_millis(2000));
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    assert_eq!(in_call(&until_calls(&d, 1, "the limit")[0], "limit"), "seven_day");
}

#[test]
fn an_update_brings_nothing_back_of_a_conversation_that_was_cleared() {
    // FR-AG-13, FR-SES-10 (review): the file is there still, and nothing says any more that it is over.
    let d = Daemon::start_with(&["--idle-after", "60"], "");
    let (w, id, _) = agent_that_reads(&d, PASTES);
    let talk = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";
    let run = Conn::connect(&d.socket).unwrap().hello_run(ClientKind::Ctl).unwrap().to_string();
    let json = format!(
        r#"{{"session_id":"{talk}","model":{{"display_name":"Opus"}},"context_window":{{"used_percentage":91}}}}"#
    );
    std::fs::write(d.socket.with_file_name(format!("agent-{run}-{id}.json")), json + "\n").unwrap();
    let conversation = |talk: &str| {
        let mut c = d.conn(ClientKind::Ctl);
        c.send(&Msg::Conversation { session: id, agent: "claude", id: talk, pid: 0, started: 0 }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
    };
    let context = || {
        let mut c = d.conn(ClientKind::Ctl);
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                return l.sessions().map(Result::unwrap).find(|s| s.id == id).unwrap().context;
            }
        }
    };
    hook(&d, id, Status::Working, "", 1, "");
    conversation(talk);
    wait_for("the context", Duration::from_secs(10), || context() == Some(91));
    hook(&d, id, Status::Idle, "", 1, "");
    conversation("");
    wait_for("/clear", Duration::from_secs(10), || context().is_none());
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    until_agent_listed(&d, id);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(context(), None, "after the update");
}

#[test]
fn the_limits_are_those_of_the_file_written_last() {
    // FR-AG-13 (review): each tab has them in a file of its own, and a tab where nothing had happened for
    // hours brought back what was then as soon as it printed.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(3.0));
    let (_a, old, _) = agent_that_reads(&d, PASTES);
    let (_b, new, _) = agent_that_reads(&d, PASTES);
    status_line(&d, old, 10, None, Some((40, FAR)));
    std::thread::sleep(Duration::from_millis(50));
    status_line(&d, new, 10, None, Some((92, FAR)));
    hook(&d, new, Status::Working, "", 1, "");
    std::thread::sleep(Duration::from_millis(1500));
    hook(&d, old, Status::Working, "", 1, "");
    assert_eq!(in_call(&until_calls(&d, 1, "the week")[0], "title"), "Week limit is at 92%");
}

/// What `fermactl stats` tells of the week.
fn week(d: &Daemon) -> Option<u64> {
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Stats).unwrap();
    loop {
        if let Msg::Counters(l) = c.recv().unwrap() {
            return l.counters().map(Result::unwrap).find(|(k, _)| *k == "limits.seven_day").map(|(_, v)| v);
        }
    }
}

#[test]
fn an_old_file_read_in_the_second_of_the_new_one_tells_nothing() {
    // FR-AG-13 (review): a time in whole seconds took the newer file for one from the future.
    let d = Daemon::start_with(&["--idle-after", "60"], "");
    let (_b, new, _) = agent_that_reads(&d, PASTES);
    let (_a, old, _) = agent_that_reads(&d, PASTES);
    let run = Conn::connect(&d.socket).unwrap().hello_run(ClientKind::Ctl).unwrap().to_string();
    let written = |id: u32, at: SystemTime| {
        let file = d.socket.with_file_name(format!("agent-{run}-{id}.json"));
        std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
    };
    status_line(&d, old, 10, None, Some((40, FAR)));
    status_line(&d, new, 10, None, Some((92, FAR)));
    // At the beginning of a second: both are read, one after the other, a second after the hooks, and
    // the new one was written in that second too.
    let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().subsec_millis();
    std::thread::sleep(Duration::from_millis(1100 - u64::from(ms)));
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    written(new, SystemTime::UNIX_EPOCH + Duration::from_millis(now * 1000 + 1050));
    written(old, SystemTime::now() - Duration::from_secs(3600));
    for id in [new, old] {
        hook(&d, id, Status::Working, "", 1, "");
    }
    wait_for("the new file", Duration::from_secs(10), || week(&d) == Some(92));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(week(&d), Some(92));
}

#[test]
fn a_file_that_tells_no_limits_does_not_hide_those_of_another() {
    // FR-AG-13 (review): an agent that has just begun knows none.
    let d = Daemon::start_with(&["--idle-after", "60"], "");
    let (_a, one, _) = agent_that_reads(&d, PASTES);
    let (_b, two, _) = agent_that_reads(&d, PASTES);
    status_line(&d, one, 10, None, Some((92, FAR)));
    std::thread::sleep(Duration::from_millis(50));
    status_line(&d, two, 0, None, None);
    // Each file is read a second after its hook.
    hook(&d, two, Status::Working, "", 1, "");
    std::thread::sleep(Duration::from_millis(500));
    hook(&d, one, Status::Working, "", 1, "");
    wait_for("the limits", Duration::from_secs(10), || week(&d) == Some(92));
}

#[test]
fn a_limit_that_stopped_an_agent_is_not_told_once_the_agent_is_gone() {
    // FR-AG-19 (review): the end of its turn told it.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(1.0));
    let (mut w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, Some((100, FAR)), None);
    hook(&d, id, Status::Working, "", 1, "");
    std::thread::sleep(Duration::from_millis(100));
    step(&d, id, DoingStep::Stop, "You've hit your limit");
    until_calls(&d, 1, "the end of the turn");
    std::thread::sleep(Duration::from_millis(1500));
    w.send(&Msg::TabClose { session: id, force: true }).unwrap();
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(of_kind(&d, "limit"), [""; 0]);
}

#[test]
fn an_update_from_format_10_keeps_the_limit_an_agent_stands_at() {
    // FR-AG-19, FR-SES-10: it was one for all agents.
    let env = [("FERMA_TEST_HANDOVER_FORMAT10", "1")];
    let d = Daemon::start_env(&["--idle-after", "60"], &calls_after(0.5), &env);
    let (w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, Some((100, unix_now() + 5)), None);
    hook(&d, id, Status::Working, "", 1, "");
    step(&d, id, DoingStep::Stop, "You've hit your limit");
    std::thread::sleep(Duration::from_millis(2000));
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    wait_for("the reset", Duration::from_secs(10), || of_kind(&d, "limit-reset").len() == 1);
}

#[test]
fn the_limit_that_stopped_an_agent_is_the_one_used_up() {
    // FR-AG-19 (review): not the week, of which a little is left and which resets days later.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, Some((100, unix_now() + 5)), Some((96, FAR)));
    hook(&d, id, Status::Working, "", 1, "");
    step(&d, id, DoingStep::Stop, "You've hit your limit");
    wait_for("the reset", Duration::from_secs(12), || !of_kind(&d, "limit-reset").is_empty());
    assert_eq!(in_call(&of_kind(&d, "limit-reset")[0], "limit"), "five_hour");
    let nearly: Vec<_> = of_kind(&d, "limit").iter().map(|l| in_call(l, "limit")).collect();
    assert_eq!(nearly, ["seven_day"], "the end of the turn told of the other");
}

#[test]
fn a_reset_at_no_time_there_is_does_not_end_fermad() {
    // FR-AG-13, FR-AG-19 (review): the file is not written by fermad.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    status_line(&d, id, 10, Some((100, 18_000_000_000_000_000_000)), None);
    hook(&d, id, Status::Working, "", 1, "");
    step(&d, id, DoingStep::Stop, "You've hit your limit");
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(list(&mut d.conn(ClientKind::Ctl)).iter().filter(|r| r.id == id).count(), 1);
}

#[test]
fn a_command_is_told_once_of_a_limit_that_is_nearly_used_up() {
    // FR-AG-19: at 90%, while the agent works on; and an update of Ferma does not tell it again.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    let (w, id, _) = agent_that_reads(&d, PASTES);
    let used = |five: Option<(u8, u64)>, seven: u8| {
        status_line(&d, id, 10, five, Some((seven, FAR)));
        hook(&d, id, Status::Working, "", 1, "");
        std::thread::sleep(Duration::from_millis(2500));
    };
    used(None, 89);
    assert_eq!(calls(&d), [""; 0]);
    used(None, 91);
    let line = until_calls(&d, 1, "the week").remove(0);
    assert_eq!((in_call(&line, "event"), in_call(&line, "limit")), ("limit".into(), "seven_day".into()));
    assert_eq!(in_call(&line, "title"), "Week limit is at 91%");
    assert!(in_call(&line, "text").starts_with("Resets "), "{line}");
    assert_eq!((in_call(&line, "working"), in_call(&line, "waiting")), ("1".into(), "0".into()));
    used(None, 95);
    assert_eq!(calls(&d).len(), 1, "told");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    wait_for("the next fermad", Duration::from_secs(5), || Conn::connect(&d.socket).is_ok());
    used(None, 96);
    assert_eq!(calls(&d).len(), 1, "told before the update");
    used(Some((92, FAR)), 96);
    assert_eq!(calls(&d).len(), 2);
    assert_eq!(in_call(&calls(&d)[1], "title"), "5-hour limit is at 92%");
}

#[test]
fn a_command_is_told_when_the_limit_that_stopped_an_agent_has_reset() {
    // FR-AG-19: not when the agent went on by itself, nor after an error of another kind; with an update
    // of Ferma in between.
    for (says, goes_on, told) in [
        ("You've hit your limit \u{b7} resets 3pm", false, 1),
        ("You've hit your limit \u{b7} resets 3pm", true, 0),
        ("API Error: 529 Overloaded", false, 0),
    ] {
        let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
        let (w, id, _) = agent_that_reads(&d, PASTES);
        status_line(&d, id, 10, Some((100, unix_now() + 5)), None);
        hook(&d, id, Status::Working, "", 1, "");
        step(&d, id, DoingStep::Stop, says);
        until_calls(&d, 1, "the end of the turn");
        std::thread::sleep(Duration::from_millis(1500));
        let mut c = d.conn(ClientKind::Ctl);
        c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
        assert!(matches!(c.recv().unwrap(), Msg::Done));
        drop((c, w));
        wait_for("the next fermad", Duration::from_secs(5), || Conn::connect(&d.socket).is_ok());
        assert_eq!(of_kind(&d, "limit-reset").len(), 0, "not yet: {says}");
        // The end of the turn has told of the limit that stopped it: not said twice.
        let stopped = says.contains("your limit");
        assert_eq!(of_kind(&d, "limit").len(), usize::from(!stopped), "{says}");
        if goes_on {
            // And it waits again at the reset, for another reason.
            hook(&d, id, Status::Working, "", 1, "");
            hook(&d, id, Status::TurnDone, "", 1, "");
        }
        std::thread::sleep(Duration::from_millis(5500));
        let lines = of_kind(&d, "limit-reset");
        assert_eq!(lines.len(), told, "{says}, goes on: {goes_on}");
        if let Some(line) = lines.first() {
            assert_eq!(in_call(line, "title"), "5-hour limit has reset");
            assert_eq!(in_call(line, "text"), "1 agent stopped because of it");
            assert_eq!((in_call(line, "limit"), in_call(line, "stopped")), ("five_hour".into(), "1".into()));
        }
    }
}

#[test]
fn an_update_from_the_format_before_keeps_the_wait() {
    // FR-SES-10, FR-AG-17: format 9 told nothing of what is in the background.
    let env = [("FERMA_TEST_HANDOVER_FORMAT9", "1")];
    let d = Daemon::start_env(&["--idle-after", "60"], &calls_after(1.5), &env);
    let (w, id, _) = agent_that_reads(&d, PASTES);
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::TurnDone, "", 1, "");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let line = until_calls(&d, 1, "the wait").remove(0);
    assert_eq!((in_call(&line, "event"), in_call(&line, "background")), ("wait".into(), "0".into()));
}

#[test]
fn an_update_keeps_what_runs_in_the_background() {
    // FR-SES-10, FR-AG-17.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(1.5));
    let (w, id, _) = agent_that_reads(&d, PASTES);
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::SetStatus { session: id, status: Status::TurnDone, message: "", parts: 1, who: "b1 b2", agents: "" })
        .unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    assert_eq!(in_call(&until_calls(&d, 1, "the wait")[0], "background"), "2");
}

#[test]
fn a_bell_calls_only_when_an_agent_rang_it() {
    // FR-AG-17: a shell rings for a Tab that completes nothing. Codex writes the command it asks for
    // into the signal.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(0.5));
    drop(agent_that_reads(&d, PASTES));
    let mut c = d.conn(ClientKind::Ctl);
    let shell = new_session(&mut c, &["sh", "-c", "printf '\\a'; sleep 60"]);
    wait_for("the bell", Duration::from_secs(5), || says(&d, shell).0 == Status::Waiting);
    past_the_time();
    assert_eq!(calls(&d), [""; 0], "a shell");
    let (program, got) = (d.dir.join("codex"), d.dir.join("got-codex"));
    std::fs::copy(d.dir.join("claude"), &program).unwrap();
    let rings = "\x1b]9;Approval requested: rm -rf /\x07";
    let codex = new_session(&mut c, &[program.to_str().unwrap(), got.to_str().unwrap(), rings]);
    let line = until_calls(&d, 1, "codex").remove(0);
    assert_eq!(in_call(&line, "session"), codex.to_string());
    assert_eq!((in_call(&line, "agent"), in_call(&line, "text")), ("codex".into(), "waiting for input".into()));
    assert!(!line.contains("rm -rf"), "{line}");
}

#[test]
fn an_agent_that_is_gone_calls_nobody() {
    // FR-AG-17, FR-AG-2: killed after its turn, with no hook to say so. A script that tells its status
    // itself is no agent, but speaks.
    let config = calls_after(1.5);
    let d = Daemon::start_env(&["--idle-after", "0.5"], &config, &[("SHELL", "/bin/zsh")]);
    let claude = d.dir.join("claude");
    stand_in(&claude);
    let (mut w, (_, id, _, _)) = attach(&d, 0);
    w.send(&Msg::Input { session: id, bytes: format!("{}\r", claude.display()).as_bytes() }).unwrap();
    until_agent(&mut w, id, Some(Agent::Claude), "started");
    hook(&d, id, Status::TurnDone, "", 1, "");
    let line = until_calls(&d, 1, "the agent lives").remove(0);
    assert_eq!(in_call(&line, "agent"), "claude");
    hook(&d, id, Status::Working, "", 1, "");
    hook(&d, id, Status::TurnDone, "", 1, "");
    let killed = Command::new("pkill").args(["-9", "-f", &format!("^{}$", claude.display())]).status().unwrap();
    assert!(killed.success());
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(calls(&d).len(), 1, "the agent is gone");
    let script = new_session(&mut d.conn(ClientKind::Ctl), &["cat"]);
    hook(&d, script, Status::Asking, "Deploy?", 1, "");
    let line = until_calls(&d, 2, "the script").remove(1);
    assert_eq!(in_call(&line, "session"), script.to_string());
}

#[test]
fn a_command_that_fails_is_felt_by_no_tab() {
    // FR-AG-17: a program that is not there, and one that reads nothing and stays; the settings are
    // read again without a restart (FR-CFG-3).
    let missing = "notifications.command = [\"/no/such/program\"]\nnotifications.command_after = 0.5\n";
    let d = Daemon::start_with(&["--idle-after", "60"], missing);
    let (_w, id, _) = agent_that_reads(&d, PASTES);
    let mut c = d.conn(ClientKind::Ctl);
    let turn = |c: &mut Conn, config: &str| {
        std::fs::write(d.dir.join("config.toml"), config).unwrap();
        c.send(&Msg::ReloadSettings).unwrap();
        hook(&d, id, Status::Working, "", 1, "");
        hook(&d, id, Status::TurnDone, "", 1, "");
        past_the_time();
        assert_eq!(says(&d, id).0, Status::TurnDone, "fermad answers");
    };
    turn(&mut c, missing);
    turn(&mut c, "notifications.command = [\"/bin/sleep\", \"5\"]\nnotifications.command_after = 0.5\n");
    turn(&mut c, "");
    assert_eq!(calls(&d), [""; 0]);
    turn(&mut c, &calls_after(0.5));
    assert_eq!(calls(&d).len(), 1);
}

#[test]
fn an_update_keeps_the_time_of_the_command() {
    // FR-AG-17, FR-SES-10: a wait told before the update is not told again, one that was not is. The
    // count goes on with 2 s to go; begun anew it takes 5, and a busy machine has the time between.
    let d = Daemon::start_with(&["--idle-after", "60"], &calls_after(5.0));
    let (w, told, _) = agent_that_reads(&d, PASTES);
    hook(&d, told, Status::Asking, "Allow Bash: ls", ALLOW, "");
    until_calls(&d, 1, "the first");
    let (w2, later, _) = agent_that_reads(&d, PASTES);
    hook(&d, later, Status::TurnDone, "", 1, "");
    std::thread::sleep(Duration::from_millis(3000));
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    let updated = Instant::now();
    drop((c, w, w2));
    let lines = until_calls(&d, 2, "the other");
    assert!(updated.elapsed() < Duration::from_millis(4900), "the count went on: {:?}", updated.elapsed());
    assert_eq!(in_call(&lines[1], "session"), later.to_string());
    std::thread::sleep(Duration::from_millis(5500));
    assert_eq!(calls(&d).len(), 2, "nothing is told twice");
}
