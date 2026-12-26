//! Pinned tabs (FR-TAB-15, FR-SES-12, FR-HIS-9): a real fermad that quits, is killed and
//! starts again on the same folders.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ferma_client::Conn;
use ferma_proto::{ClientKind, EndHow, Event, Frame, ListBuf, Mirror, Msg, Notice, Progress, Status};

/// The group of the quick terminal (FR-TAB-19), on the same bench: it is pinned, killed and
/// handed over as any other.
mod quick;

/// A home of its own, where fermad runs one time after another.
struct Home {
    dir: PathBuf,
    env: Vec<(String, String)>,
    args: Vec<String>,
    child: Option<Child>,
}

impl Home {
    fn new(config: &str) -> Home {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fermad-pin-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), config).unwrap();
        let mut h = Home {
            dir,
            // Saves as soon as the output is silent; the pause between two saves has its own test.
            env: vec![("FERMA_TEST_SAVE_GAP_MS".into(), "50".into())],
            args: vec!["--idle-after".into(), "0.1".into(), "--kill-grace".into(), "0.3".into()],
            child: None,
        };
        h.start();
        h
    }

    fn socket(&self) -> PathBuf {
        self.dir.join("fermad.sock")
    }

    fn start(&mut self) {
        assert!(self.child.is_none());
        let child = Command::new(env!("CARGO_BIN_EXE_fermad"))
            .args(["--foreground", "--stay", "--socket"])
            .arg(self.socket())
            .args(&self.args)
            .env("SHELL", "/bin/sh")
            .env("HOME", &self.dir)
            .env("FERMA_CONFIG", self.dir.join("config.toml"))
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stderr(if std::env::var_os("FERMA_TEST_LOG").is_some() { Stdio::inherit() } else { Stdio::null() })
            .spawn()
            .unwrap();
        self.child = Some(child);
        wait_for("fermad", || Conn::connect(&self.socket()).is_ok());
        // It listens before it has read the pinned tabs: started is when it answers.
        list(&mut self.conn(ClientKind::Ctl));
    }

    fn conn(&self, kind: ClientKind) -> Conn {
        let mut c = Conn::connect(&self.socket()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.hello(kind).unwrap();
        c
    }

    fn pid(&self) -> i32 {
        self.child.as_ref().unwrap().id() as i32
    }

    fn gone(&mut self) {
        let mut child = self.child.take().unwrap();
        wait_for("fermad to leave", || child.try_wait().unwrap().is_some());
    }

    /// `fermactl shutdown`, as a quit that ends everything.
    fn shut_down(&mut self) {
        let mut c = self.conn(ClientKind::Ctl);
        c.send(&Msg::Shutdown).unwrap();
        self.gone();
    }

    fn kill9(&mut self) {
        Command::new("kill").args(["-9", &self.pid().to_string()]).status().unwrap();
        self.gone();
    }

    /// The folders of the pinned tabs on disk.
    fn folders(&self) -> Vec<PathBuf> {
        let root = self.dir.join("Library/Application Support/Ferma/pinned");
        let mut out = Vec::new();
        for hash in std::fs::read_dir(root).into_iter().flatten().flatten() {
            for e in std::fs::read_dir(hash.path()).into_iter().flatten().flatten() {
                // One being emptied has another name for a moment.
                let name = e.file_name().to_string_lossy().into_owned();
                if e.path().is_dir() && !name.starts_with("wiped-") {
                    out.push(e.path());
                }
            }
        }
        out.sort();
        out
    }

    fn list_exists(&self) -> bool {
        let root = self.dir.join("Library/Application Support/Ferma/pinned");
        std::fs::read_dir(root).into_iter().flatten().flatten().any(|h| h.path().join("tabs.state").exists())
    }

    fn root_of(&self, folder: &Path) -> PathBuf {
        folder.parent().unwrap().to_path_buf()
    }

    fn list_file(&self) -> PathBuf {
        let root = self.dir.join("Library/Application Support/Ferma/pinned");
        let hash = std::fs::read_dir(root).unwrap().flatten().next().unwrap().path();
        hash.join("tabs.state")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if self.child.is_some() {
            if let Ok(mut c) = Conn::connect(&self.socket()) {
                let _ = c.hello(ClientKind::Ctl);
                let _ = c.send(&Msg::Shutdown);
            }
            let mut child = self.child.take().unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            while child.try_wait().is_ok_and(|s| s.is_none()) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn alive(pid: i32) -> bool {
    pid > 0 && Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().unwrap().success()
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: u32,
    pid: i32,
    name: String,
    cwd: String,
    status: Status,
    pinned: bool,
    asleep: bool,
    muted: bool,
    title: String,
    conversation: String,
    resumable: bool,
}

fn row(s: ferma_proto::SessionInfo<'_>) -> Row {
    Row {
        id: s.id,
        pid: s.pid,
        name: s.name.into(),
        cwd: s.cwd.into(),
        status: s.status,
        pinned: s.pinned,
        asleep: s.asleep,
        muted: s.muted,
        title: s.display_title(),
        conversation: s.conversation.into(),
        resumable: s.resumable,
    }
}

fn list(c: &mut Conn) -> Vec<Row> {
    c.send(&Msg::List).unwrap();
    loop {
        if let Msg::Sessions(l) = c.recv().unwrap() {
            return l.sessions().map(|s| row(s.unwrap())).collect();
        }
    }
}

fn new_session(c: &mut Conn, argv: &[&str]) -> u32 {
    let mut l = ListBuf::default();
    argv.iter().for_each(|a| l.push_str(a));
    c.send(&Msg::New { cwd: "/private/tmp", name: "", argv: l.as_list(), cols: 60, rows: 10 }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Created { session } => return session,
            Msg::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
}

fn pin(c: &mut Conn, session: u32, pinned: bool) -> Result<(), String> {
    c.send(&Msg::SetPinned { session, pinned }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Done => return Ok(()),
            Msg::Error { text } => return Err(text.into()),
            _ => {}
        }
    }
}

/// A window with its last tab list and screen.
struct Window {
    c: Conn,
    m: Mirror,
    id: u32,
    active: u32,
    tabs: Vec<Row>,
    closed: Vec<u32>,
    notices: Vec<(u32, Notice, String)>,
    others: Vec<(u32, Frame)>,
    own: Frame,
    /// The windows no client shows, as the last list counted them; the quick terminal has tabs.
    unclaimed: u16,
    quick: bool,
    /// The group went to another window, or the quick terminal is off.
    gone: bool,
    /// The tabs it was told to come forward with, and the messages of agents it heard.
    focused: Vec<u32>,
    said: Vec<(u32, String)>,
}

enum Got {
    Screen,
    Tabs,
    Ended { kept: bool },
    ConfirmClose { what: String, pinned: bool, lines: u64 },
    ConfirmEnd { what: Vec<String>, pinned: u32 },
    ConfirmUnsaved { tabs: u32, error: String },
    NoSessions,
    Done,
    Error(String),
    Text(String),
    Other,
}

impl Window {
    fn open(h: &Home) -> Window {
        let mut w = Window::blank(h);
        w.attach(0);
        w
    }

    /// Connected, and no window yet.
    fn blank(h: &Home) -> Window {
        Window {
            c: h.conn(ClientKind::Window),
            m: Mirror::default(),
            id: 0,
            active: 0,
            tabs: Vec::new(),
            closed: Vec::new(),
            notices: Vec::new(),
            others: Vec::new(),
            own: Frame::default(),
            unclaimed: 0,
            quick: false,
            gone: false,
            focused: Vec::new(),
            said: Vec::new(),
        }
    }

    fn attach(&mut self, window: u32) {
        self.c.send(&Msg::WindowAttach { window, adopt: 0, cols: 60, rows: 10 }).unwrap();
        while !matches!(self.next(), Got::Tabs) {}
    }

    fn next(&mut self) -> Got {
        let (shown, tabs) = (self.text(), self.tabs.clone());
        let got = match self.c.recv().unwrap_or_else(|e| panic!("{e}; the screen:\n{shown}\n{tabs:?}")) {
            Msg::Screen(u) => {
                self.m.apply(&u).unwrap();
                Got::Screen
            }
            Msg::WindowState { window, active, tabs, unclaimed, .. } => {
                (self.id, self.unclaimed) = (window, unclaimed);
                self.active = active;
                self.tabs = tabs.sessions().map(|s| row(s.unwrap())).collect();
                Got::Tabs
            }
            Msg::WindowPlaces { own, others, quick } => {
                (self.own, self.quick) = (own, quick);
                self.others = others.frames().map(|f| f.unwrap()).collect();
                Got::Other
            }
            Msg::QuickGone => {
                self.gone = true;
                Got::Other
            }
            Msg::SessionEvent { session, event: Event::Focus } => {
                self.focused.push(session);
                Got::Other
            }
            Msg::SessionEvent { session, event: Event::Status { message, .. } } => {
                self.said.push((session, message.into()));
                Got::Other
            }
            Msg::SessionEvent { session, event: Event::Closed } => {
                self.closed.push(session);
                Got::Other
            }
            Msg::SessionEvent { session, event: Event::Notice { kind, detail } } => {
                let n = (session, kind, detail.to_string());
                self.notices.push(n);
                Got::Other
            }
            Msg::Ended { kept, .. } => Got::Ended { kept },
            Msg::ConfirmClose { what, pinned, lines, .. } => Got::ConfirmClose { what: what.into(), pinned, lines },
            Msg::ConfirmEnd { what, pinned, .. } => {
                Got::ConfirmEnd { what: what.strs().map(|s| s.unwrap().to_string()).collect(), pinned }
            }
            Msg::ConfirmUnsaved { tabs, error, .. } => Got::ConfirmUnsaved { tabs, error: error.into() },
            Msg::NoSessions => Got::NoSessions,
            Msg::Done => Got::Done,
            Msg::Error { text } => Got::Error(text.into()),
            Msg::Text { utf8, .. } => Got::Text(utf8.to_string()),
            _ => Got::Other,
        };
        if matches!(got, Got::Screen) {
            self.c.send(&Msg::FrameReady).unwrap();
        }
        got
    }

    /// Pins through the window's own connection: its frames go on meanwhile.
    fn pin(&mut self, session: u32, pinned: bool) -> Result<(), String> {
        self.send(&Msg::SetPinned { session, pinned });
        loop {
            match self.next() {
                Got::Done => return Ok(()),
                Got::Error(e) => return Err(e),
                _ => {}
            }
        }
    }

    fn text(&self) -> String {
        (0..self.m.rows).map(|y| self.m.row_text(y)).collect::<Vec<_>>().join("\n")
    }

    fn until(&mut self, what: &str, ok: impl Fn(&Window) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !ok(self) {
            assert!(Instant::now() < end, "never {what}:\n{}\n{:?}", self.text(), self.tabs);
            self.next();
        }
    }

    fn shows(&mut self, needle: &str) -> String {
        self.until(&format!("showed {needle:?}"), |w| w.text().contains(needle));
        self.text()
    }

    fn send(&mut self, m: &Msg<'_>) {
        self.c.send(m).unwrap();
    }

    fn type_in(&mut self, s: &str) {
        let session = self.active;
        self.send(&Msg::Input { session, bytes: s.as_bytes() });
    }

    fn show(&mut self, id: u32) {
        self.send(&Msg::TabActivate { session: id });
        self.until("changed the tab", |w| w.active == id && w.m.session == id);
    }

    /// The shell in front is at its prompt: before that its start-up files are work like any
    /// other, and closing the tab would ask about them.
    fn prompt(&mut self) {
        self.until("had a prompt", |w| w.m.session == w.active && w.text().trim_end().ends_with('$'));
    }

    /// One more tab with a shell at its prompt.
    fn tab(&mut self) -> u32 {
        let n = self.tabs.len() + 1;
        self.send(&Msg::TabNew { cols: 60, rows: 10 });
        self.until("had one more tab", |w| w.tabs.len() == n);
        self.prompt();
        self.active
    }

    fn ids(&self) -> Vec<u32> {
        self.tabs.iter().map(|t| t.id).collect()
    }

    /// The text of absolute rows `from..=to` of the tab in front.
    fn rows(&mut self, from: u64, to: u64) -> String {
        let session = self.active;
        let span = ferma_proto::Span { from_row: from, from_col: 0, to_row: to, to_col: 500, rect: false };
        self.send(&Msg::Copy { request: 1, session, span });
        // What comes meanwhile is kept: a change of the tabs is told once.
        loop {
            if let Got::Text(t) = self.next() {
                return t;
            }
        }
    }

    /// The same, once everything the tab printed has reached the disk.
    fn quit(&mut self) {
        self.send(&Msg::End { all: true, how: EndHow::Force });
        loop {
            match self.next() {
                Got::Ended { kept: false } => return,
                Got::ConfirmUnsaved { error, .. } => panic!("not saved: {error}"),
                _ => {}
            }
        }
    }
}

fn bytes_in(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.metadata().map_or(0, |m| m.len())).sum()
}

/// When each file of a folder was last written.
fn stamps(dir: &Path) -> Vec<(String, std::time::SystemTime, u64)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), m.modified().ok()?, m.len()))
        })
        .collect();
    v.sort();
    v
}

const COUNT: &str = "i=0; while [ $i -lt 4000 ]; do echo row $i of the output; i=$((i+1)); done; echo all d''one";

#[test]
fn a_pinned_shell_comes_back_with_its_history_and_a_new_shell() {
    // FR-TAB-15, FR-SES-12, FR-HIS-9, scenario P-1.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.type_in(&format!("cd /private/tmp; {COUNT}\r"));
    w.shows("all done");
    let mut c = h.conn(ClientKind::Ctl);
    c.send(&Msg::Rename { session: id, name: "api" }).unwrap();
    pin(&mut c, id, true).unwrap();
    w.until("showed the pin", |w| w.tabs.iter().any(|t| t.pinned && t.name == "api"));
    let old = w.tabs[0].clone();
    let first = w.rows(0, 60);
    assert!(first.contains("row 3 of the output"), "{first}");
    w.quit();
    drop((w, c));
    h.shut_down();
    assert!(!alive(old.pid), "its shell is gone");
    assert_eq!(h.folders().len(), 1);

    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    let tabs = list(&mut c);
    assert_eq!(tabs.len(), 1);
    assert!(tabs[0].pinned && tabs[0].asleep && tabs[0].pid == 0, "asleep until it is shown: {tabs:?}");
    assert_eq!((tabs[0].name.as_str(), tabs[0].cwd.as_str()), ("api", "/private/tmp"));

    let mut w = Window::open(&h);
    assert_eq!(w.tabs.len(), 1, "no shell beside it");
    let text = w.shows("new shell");
    assert!(text.contains("all done") && text.contains("saved "), "{text}");
    w.until("had a shell", |w| w.tabs[0].pid > 0 && !w.tabs[0].asleep);
    assert_eq!(w.rows(0, 60), first, "the oldest rows are as they were");
    w.type_in("echo $((40+2)) $PWD\r");
    let text = w.shows("42 /private/tmp");
    assert!(text.contains("all done"), "the new shell goes on under the old rows: {text}");
    assert_eq!(w.tabs[0].id, w.active);
}

#[test]
fn kill_dash_nine_loses_nothing_that_was_saved() {
    // NFR-REL-8, scenario P-3.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in(&format!("{COUNT}\r"));
    w.shows("all done");
    // Silence: it is saved. Then more output right before the kill.
    let folder = h.folders()[0].clone();
    std::thread::sleep(Duration::from_millis(600));
    assert!(folder.join("screen.state").exists());
    let first = w.rows(0, 30);
    w.type_in("i=0; while :; do echo late $i; i=$((i+1)); done\r");
    w.shows("late ");
    h.kill9();
    drop(w);
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    assert_eq!(w.rows(0, 30), first);
    // Every row once and in order, whatever the kill cut off.
    let all = w.rows(0, 5000);
    let numbers: Vec<u32> =
        all.lines().filter_map(|l| l.strip_prefix("row ")?.split(' ').next()?.parse().ok()).collect();
    assert!(numbers.len() >= 4000 && numbers.windows(2).all(|p| p[1] == p[0] + 1), "{} rows", numbers.len());
    assert!(!all.contains("unavailable"));
}

#[test]
fn looked_at_and_closed_it_stays_as_it_was() {
    // FR-SES-12: no line and no prompt more, nothing written.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.pin(w.active, true).unwrap();
    w.type_in("echo the only output\r");
    w.shows("\nthe only output");
    w.quit();
    drop(w);
    h.shut_down();
    let folder = h.folders()[0].clone();
    let before = stamps(&folder);
    let mut seen = Vec::new();
    for _ in 0..3 {
        h.start();
        let mut w = Window::open(&h);
        w.shows("new shell");
        w.until("had a prompt", |w| w.text().lines().last().is_some() && w.text().matches("$").count() >= 2);
        std::thread::sleep(Duration::from_millis(400));
        seen.push(w.text());
        w.quit();
        drop(w);
        h.shut_down();
        assert_eq!(stamps(&folder), before);
    }
    assert_eq!(seen[0], seen[2]);
    assert_eq!(seen[2].matches("new shell").count(), 1, "{}", seen[2]);
}

#[test]
fn many_pinned_tabs_start_one_shell() {
    // Scenario P-2, D-1.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    let mut ids = vec![w.active];
    for _ in 0..5 {
        ids.push(w.tab());
    }
    let order = w.ids();
    for &id in &order {
        w.pin(id, true).unwrap();
    }
    w.show(order[2]);
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("had six tabs", |w| w.tabs.len() == 6);
    w.shows("new shell");
    w.until("had one shell", |w| w.tabs.iter().filter(|t| t.pid > 0).count() == 1);
    assert_eq!(w.tabs.iter().position(|t| t.id == w.active), Some(2), "the tab in front is the one that was");
    assert_eq!(w.tabs.iter().filter(|t| t.asleep).count(), 5);
    // Another one wakes when it is shown, with its number kept.
    let last = w.tabs[5].id;
    w.show(last);
    w.shows("new shell");
    w.until("had two shells", |w| w.tabs.iter().filter(|t| t.pid > 0).count() == 2);
    assert_eq!(w.tabs[5].id, last);
}

#[test]
fn a_tab_with_a_command_of_its_own_waits_for_enter() {
    // FR-SES-12, D-3, scenario P-5.
    let mut h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let marker = h.dir.join("runs");
    let id = new_session(&mut c, &["sh", "-c", &format!("echo x >> {}; echo serving; sleep 100", marker.display())]);
    pin(&mut c, id, true).unwrap();
    let mut w = Window::open(&h);
    w.shows("serving");
    let pid = w.tabs[0].pid;
    w.quit();
    drop((w, c));
    h.shut_down();
    assert!(!alive(pid));
    h.start();
    let mut w = Window::open(&h);
    let text = w.shows("Enter");
    assert!(text.contains("serving") && text.contains("again in /private/tmp"), "{text}");
    assert!(w.tabs[0].asleep);
    w.type_in("abc");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 1, "nothing ran by itself");
    w.type_in("\r");
    w.until("ran", |w| w.tabs[0].pid > 0 && !w.tabs[0].asleep);
    w.until("said it again", |w| w.text().matches("serving").count() == 2);
    assert!(!w.text().contains("Enter"), "the hint went: {}", w.text());
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 2);
    assert_eq!(w.tabs.len(), 1);
}

#[test]
fn exit_leaves_the_tab_and_enter_starts_a_new_shell() {
    // FR-TAB-15, scenario P-4: no NoSessions, no Closed.
    let h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("echo before the end; exit\r");
    let text = w.shows("Enter");
    assert!(text.contains("before the end"), "{text}");
    w.until("slept", |w| w.tabs.len() == 1 && w.tabs[0].asleep);
    assert!(w.closed.is_empty());
    w.type_in("\r");
    w.until("had a shell", |w| w.tabs[0].pid > 0 && !w.tabs[0].asleep);
    // Not the bare number: the prompt has the name of the Mac, and one of CI had 42 in its name.
    w.type_in("echo the answer is $((6*7))\r");
    let text = w.shows("answer is 42");
    assert!(text.contains("before the end") && !text.contains("Enter"), "{text}");
    assert_eq!(w.active, id);
}

#[test]
fn a_command_that_failed_keeps_its_mark_and_runs_again_in_place() {
    // FR-SES-5 for a pinned tab: Restart Tab Command keeps the history.
    let h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", "echo tried; exit 3"]);
    pin(&mut c, id, true).unwrap();
    let mut w = Window::open(&h);
    let text = w.shows("code 3");
    assert!(text.contains("Enter"), "{text}");
    assert!(w.tabs[0].status == Status::Exited && !w.tabs[0].asleep);
    w.send(&Msg::TabRestart { session: id, cols: 60, rows: 10 });
    w.until("ran twice", |w| w.text().matches("tried").count() == 2);
    assert_eq!(w.ids(), [id]);
}

#[test]
fn the_shells_start_up_files_do_not_erase_what_was_saved() {
    // FR-SES-12: `clear` in them; after the first key it erases, on disk too.
    let mut h = Home::new("");
    h.shut_down();
    let rc = h.dir.join("rc");
    std::fs::write(&rc, "").unwrap();
    h.env.push(("ENV".into(), rc.display().to_string()));
    h.env.push(("LC_FERMA_TEST_ENV".into(), "1".into()));
    h.start();
    let mut w = Window::open(&h);
    w.pin(w.active, true).unwrap();
    // Enough for blocks of it to be on disk.
    w.type_in(&format!("{}\r", COUNT.replace("4000", "12000")));
    w.shows("all done");
    w.quit();
    drop(w);
    h.shut_down();
    // A shell whose start clears everything: a command of one's own as the default shell.
    std::fs::write(
        h.dir.join("config.toml"),
        "command = [\"/bin/sh\", \"-c\", \"printf '\\\\033[H\\\\033[2J\\\\033[3J'; echo cleared; exec /bin/sh\"]\n",
    )
    .unwrap();
    h.start();
    let mut w = Window::open(&h);
    w.shows("cleared");
    assert!(w.rows(0, 12_100).contains("row 11999 of the output"), "the saved rows are above");
    assert!(w.rows(0, 20).contains("row 3 of the output"));
    let folder = h.folders()[0].clone();
    assert!(folder.join("seg000000.fz").exists());
    w.type_in("printf '\\033[H\\033[2J\\033[3J'; echo gone $((1+1))\r");
    w.shows("gone 2");
    wait_for("the files to go", || !folder.join("seg000000.fz").exists());
    wait_for("the new state", || folder.join("screen.state").exists());
    h.kill9();
    drop(w);
    h.start();
    let mut w = Window::open(&h);
    w.shows("cleared");
    assert!(!w.rows(0, 15_000).contains("of the output"), "what was erased does not come back");
}

#[test]
fn clear_history_goes_to_the_disk_at_once() {
    // FR-IN-9, FR-HIS-9, scenario P-9: Cmd+K.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    // Enough for blocks of it to be on disk.
    w.type_in(&format!("echo secret-token; {}\r", COUNT.replace("4000", "12000")));
    w.shows("all done");
    let folder = h.folders()[0].clone();
    // Both are there before: what is not there yet cannot be seen to go.
    wait_for("a saved state", || folder.join("screen.state").exists() && folder.join("seg000000.fz").exists());
    w.send(&Msg::ClearHistory { session: id });
    w.until("was empty", |w| !w.text().contains("all done"));
    wait_for("the files to go", || !folder.join("seg000000.fz").exists());
    wait_for("the empty tab on disk", || folder.join("screen.state").exists());
    h.kill9();
    drop(w);
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    let all = w.rows(0, 15_000);
    assert!(!all.contains("secret-token") && !all.contains("of the output"), "{all}");
    assert!(w.tabs[0].pinned, "the tab stays pinned");
}

#[test]
fn closing_a_pinned_tab_asks_and_deletes_its_history() {
    // FR-TAB-15, D-2, scenario P-7.
    let h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.tab();
    w.show(id);
    w.type_in(&format!("{COUNT}\r"));
    w.shows("all done");
    w.pin(id, true).unwrap();
    wait_for("a folder", || h.folders().len() == 1);
    w.send(&Msg::TabClose { session: id, force: false });
    let (what, lines) = loop {
        if let Got::ConfirmClose { what, pinned, lines } = w.next() {
            assert!(pinned);
            break (what, lines);
        }
    };
    assert!(what.is_empty() && (4000..4020).contains(&lines), "{what:?} {lines}");
    assert_eq!(h.folders().len(), 1, "nothing is deleted before the answer");
    w.send(&Msg::TabClose { session: id, force: true });
    w.until("closed it", |w| w.tabs.len() == 1 && !w.ids().contains(&id));
    wait_for("the folder to go", || h.folders().is_empty());
    // Reopen Closed Tab: an ordinary tab, without the history.
    w.send(&Msg::TabReopen { cols: 60, rows: 10 });
    w.until("had it back", |w| w.tabs.len() == 2);
    assert!(w.tabs.iter().all(|t| !t.pinned));
}

#[test]
fn a_tab_asleep_is_closed_renamed_muted_and_unpinned_like_any_other() {
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    for _ in 2..=4 {
        w.tab();
    }
    let ids = w.ids();
    for &id in &ids {
        w.pin(id, true).unwrap();
    }
    w.show(ids[1]);
    w.type_in("echo unpin me later\r");
    w.shows("\nunpin me later");
    w.show(ids[0]);
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("had four tabs", |w| w.tabs.len() == 4);
    let ids = w.ids();
    let mut c = h.conn(ClientKind::Ctl);
    c.send(&Msg::Rename { session: ids[2], name: "renamed" }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    w.send(&Msg::SetMuted { session: ids[2], muted: true });
    w.until("told both", |w| w.tabs[2].name == "renamed" && w.tabs[2].muted && w.tabs[2].asleep);
    // Closing one asleep asks too.
    w.send(&Msg::TabClose { session: ids[3], force: false });
    loop {
        if let Got::ConfirmClose { pinned, .. } = w.next() {
            assert!(pinned);
            break;
        }
    }
    w.send(&Msg::TabClose { session: ids[3], force: true });
    w.until("closed it", |w| w.tabs.len() == 3);
    wait_for("its folder to go", || h.folders().len() == 3);
    // Unpinned asleep: an ordinary tab that ended, with its history, after the pinned ones.
    w.pin(ids[1], false).unwrap();
    w.until("unpinned it", |w| w.tabs.iter().filter(|t| t.pinned).count() == 2);
    assert_eq!(w.ids(), [ids[0], ids[2], ids[1]]);
    wait_for("its folder to go", || h.folders().len() == 2);
    w.show(ids[1]);
    w.shows("unpin me later");
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    let tabs = list(&mut c);
    assert_eq!(tabs.len(), 2, "{tabs:?}");
    assert!(tabs[1].name == "renamed" && tabs[1].muted, "kept through a run: {tabs:?}");
}

#[test]
fn pinned_tabs_stand_first_whatever_moves() {
    // FR-TAB-15: the border of the two parts.
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    for _ in 2..=5 {
        w.tab();
    }
    let t = w.ids();
    w.pin(t[3], true).unwrap();
    w.pin(t[1], true).unwrap();
    w.until("put them first", |w| w.ids() == [t[3], t[1], t[0], t[2], t[4]]);
    // Within its part a tab goes where it is told, over the border to the border.
    w.send(&Msg::TabMove { session: t[3], index: 4 });
    w.until("kept it pinned", |w| w.ids() == [t[1], t[3], t[0], t[2], t[4]]);
    w.send(&Msg::TabMove { session: t[4], index: 0 });
    w.until("kept it out", |w| w.ids() == [t[1], t[3], t[4], t[0], t[2]]);
    w.send(&Msg::TabMove { session: t[2], index: 3 });
    w.until("moved it", |w| w.ids() == [t[1], t[3], t[4], t[2], t[0]]);
    w.pin(t[1], false).unwrap();
    w.until("put it first of the others", |w| w.ids() == [t[3], t[1], t[4], t[2], t[0]]);
    // Close Other Tabs leaves the pinned one.
    let none = ListBuf::default();
    w.send(&Msg::CloseOthers { session: t[0], force: false, asked: none.as_list() });
    w.until("kept the pinned one", |w| w.ids() == [t[3], t[0]]);
}

#[test]
fn closing_the_others_from_a_tab_in_the_back_leaves_a_pinned_front_there() {
    // FR-TAB-16: the menu of a tab does not switch to it; the tab in front is pinned and stays.
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let pinned = w.active;
    let (keep, _gone) = (w.tab(), w.tab());
    w.pin(pinned, true).unwrap();
    w.show(pinned);
    let none = ListBuf::default();
    w.send(&Msg::CloseOthers { session: keep, force: false, asked: none.as_list() });
    w.until("closed the third", |w| w.ids() == [pinned, keep]);
    assert_eq!(w.active, pinned);
    // With the one in front among the closed, the tab of the menu comes in front, as before.
    let front = w.tab();
    w.send(&Msg::CloseOthers { session: keep, force: false, asked: none.as_list() });
    w.until("closed the front", |w| w.ids() == [pinned, keep] && w.active != front);
    assert_eq!(w.active, keep);
}

#[test]
fn the_last_window_closed_puts_its_pinned_tabs_to_sleep() {
    // FR-TAB-15, FR-WIN-3: the red button of the last window, then Ferma quits.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("echo kept for later\r");
    w.shows("\nkept for later");
    w.tab();
    let pids: Vec<i32> = w.tabs.iter().map(|t| t.pid).collect();
    w.send(&Msg::End { all: false, how: EndHow::Ask });
    let (mut ended, mut none) = (false, false);
    while !(ended && none) {
        match w.next() {
            Got::Ended { kept } => ended = !kept,
            Got::NoSessions => none = true,
            _ => {}
        }
    }
    wait_for("their shells to end", || pids.iter().all(|&p| !alive(p)));
    // Ferma opened again at once: the same fermad gives the tab back.
    drop(w);
    let mut w = Window::open(&h);
    assert_eq!(w.ids(), [id]);
    w.shows("kept for later");
    w.shows("new shell");
    h.shut_down();
}

#[test]
fn one_of_two_windows_closed_gives_its_pinned_tabs_to_the_other() {
    // FR-TAB-15, D-4: with their programs.
    let h = Home::new("");
    let mut a = Window::open(&h);
    let mut b = Window::open(&h);
    let (pinned, plain) = (b.active, a.active);
    b.pin(pinned, true).unwrap();
    b.type_in("sleep 100\r");
    b.until("ran", |b| !b.tabs.is_empty());
    std::thread::sleep(Duration::from_millis(300));
    b.tab();
    b.send(&Msg::End { all: false, how: EndHow::Ask });
    loop {
        match b.next() {
            Got::Ended { kept } => {
                assert!(!kept);
                break;
            }
            Got::ConfirmEnd { what, .. } => panic!("asked about {what:?}: nothing pinned ends here"),
            _ => {}
        }
    }
    a.until("had it first", |a| a.ids() == [pinned, plain]);
    assert!(a.tabs[0].pid > 0 && !a.tabs[0].asleep);
}

#[test]
fn work_in_a_pinned_tab_is_asked_about_and_can_go_on() {
    // FR-WIN-3 with FR-TAB-15.
    let h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let busy = new_session(&mut c, &["sleep", "100"]);
    pin(&mut c, busy, true).unwrap();
    let mut w = Window::open(&h);
    w.tab();
    let shell = w.active;
    w.pin(shell, true).unwrap();
    w.send(&Msg::End { all: true, how: EndHow::Ask });
    loop {
        if let Got::ConfirmEnd { what, pinned } = w.next() {
            assert_eq!((what, pinned), (vec!["sleep".to_string()], 1));
            break;
        }
    }
    w.send(&Msg::End { all: true, how: EndHow::KeepBusy });
    loop {
        if let Got::Ended { kept } = w.next() {
            assert!(kept);
            break;
        }
    }
    let tabs = list(&mut c);
    let of = |id: u32| tabs.iter().find(|t| t.id == id).unwrap().clone();
    assert!(of(busy).pid > 0 && !of(busy).asleep, "work goes on: {tabs:?}");
    assert!(of(shell).asleep && of(shell).pid == 0, "no work: asleep: {tabs:?}");
}

#[test]
fn fermactl_kill_ends_the_program_and_leaves_the_tab() {
    let h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    let pid = w.tabs[0].pid;
    let mut c = h.conn(ClientKind::Ctl);
    c.send(&Msg::Kill { session: id }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    wait_for("the shell to end", || !alive(pid));
    let tabs = list(&mut c);
    assert!(tabs.len() == 1 && tabs[0].id == id && tabs[0].asleep, "{tabs:?}");
    // Nothing runs in it any more: said, not done in silence.
    c.send(&Msg::Kill { session: id }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Error { .. }));
}

#[test]
fn the_progress_of_a_program_does_not_outlive_it() {
    // FR-TAB-17. Review: killed, the program of a pinned tab left its strip, which then stood
    // over the next run.
    let h = Home::new("");
    let mut w = Window::open(&h);
    let mut c = h.conn(ClientKind::Ctl);
    let once = h.dir.join("once");
    let script =
        format!("[ -f '{0}' ] || printf '\\033]9;4;1;50\\007'; touch '{0}'; echo up; exec sleep 60", once.display());
    let id = new_session(&mut c, &["/bin/sh", "-c", &script]);
    w.show(id);
    w.pin(id, true).unwrap();
    let progress = |c: &mut Conn| {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                let s = l.sessions().map(Result::unwrap).find(|s| s.id == id).unwrap();
                return (s.progress, s.pid);
            }
        }
    };
    wait_for("its progress", || progress(&mut c).0 == Progress::Share(50));
    c.send(&Msg::Kill { session: id }).unwrap();
    wait_for("its end", || progress(&mut c).1 == 0);
    assert_eq!(progress(&mut c).0, Progress::None, "the program is gone");
    w.type_in("\r");
    wait_for("the next run", || progress(&mut c).1 != 0);
    assert_eq!(progress(&mut c).0, Progress::None, "the next one said nothing");
}

#[test]
fn a_full_screen_program_leaves_its_last_frame_and_no_modes() {
    // Review focus 2, AT-5.
    let mut h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let script = "echo before the editor; printf '\\033[?1049h\\033[?1000h\\033[?2004h\\033[Hthe last frame\\r\\nof the editor'; sleep 100";
    let id = new_session(&mut c, &["sh", "-c", script]);
    pin(&mut c, id, true).unwrap();
    let mut w = Window::open(&h);
    w.shows("of the editor");
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let text = w.shows("Enter");
    let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("no {s:?} in {text}"));
    assert!(at("before the editor") < at("the last frame"));
    assert!(at("of the editor") < at("saved "));
    let plain = ferma_core::Terminal::new(60, 10, Default::default()).modes().raw();
    assert_eq!(w.m.modes.raw(), plain, "no mouse, no bracketed paste, no alternate screen");
}

#[test]
fn a_flood_right_before_the_end_is_kept_whole() {
    // Review focus 3, NFR-PERF-15: pinned in the middle of it.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.type_in("i=0; while [ $i -lt 60000 ]; do echo row $i of the output padded to be longer; i=$((i+1)); done; echo all d''one\r");
    w.shows("row 1");
    w.pin(w.active, true).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while !w.text().contains("all done") {
        assert!(Instant::now() < end);
        w.next();
    }
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    let all = w.rows(0, 70_000);
    let numbers: Vec<u32> =
        all.lines().filter_map(|l| l.strip_prefix("row ")?.split(' ').next()?.parse().ok()).collect();
    assert_eq!(numbers.len(), 60_000);
    assert!(numbers.windows(2).all(|p| p[1] == p[0] + 1) && !all.contains("unavailable"));
}

#[test]
fn windows_come_back_where_they_were() {
    // FR-TAB-15: places; a window without pinned tabs does not come back.
    let mut h = Home::new("");
    let mut a = Window::open(&h);
    let mut b = Window::open(&h);
    let mut c = Window::open(&h);
    let place = |x: i32| Frame { x, y: 50, w: 900, h: 600 };
    for (w, x) in [(&mut a, 10), (&mut b, 20), (&mut c, 30)] {
        w.send(&Msg::WindowFrame { frame: place(x) });
    }
    a.pin(a.active, true).unwrap();
    c.pin(c.active, true).unwrap();
    a.quit();
    drop((a, b, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("had its tab", |w| w.tabs.len() == 1);
    assert_eq!(w.own, place(10));
    assert_eq!(w.others.iter().map(|o| o.1).collect::<Vec<_>>(), [place(30)]);
    let other = w.others[0].0;
    let mut v = h.conn(ClientKind::Window);
    v.send(&Msg::WindowAttach { window: other, adopt: 0, cols: 60, rows: 10 }).unwrap();
    loop {
        if let Msg::WindowState { window, tabs, .. } = v.recv().unwrap() {
            assert_eq!((window, tabs.count), (other, 1));
            break;
        }
    }
}

#[test]
fn a_damaged_file_takes_one_tab_not_all() {
    // Review focus 5, NFR-REL-6.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.tab();
    let ids = w.ids();
    for (i, &id) in ids.iter().enumerate() {
        w.show(id);
        // Enough for a block of history on disk, outside the saved state.
        w.type_in(&format!("{} number {i}\r", COUNT.replace("4000", "9000")));
        w.shows(&format!("all done number {i}"));
        w.pin(id, true).unwrap();
    }
    w.quit();
    drop(w);
    h.shut_down();
    let folders = h.folders();
    // The screen of the first is damaged: its rows on disk are still there.
    let state = folders[0].join("screen.state");
    let mut bytes = std::fs::read(&state).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&state, bytes).unwrap();
    h.start();
    let mut w = Window::open(&h);
    w.until("had both tabs", |w| w.tabs.len() == 2);
    let ids = w.ids();
    w.show(ids[0]);
    w.shows("could not be read");
    w.show(ids[1]);
    w.shows("all done number 1");
    w.quit();
    drop(w);
    h.shut_down();
    // The list is damaged: it is made again from the folders.
    std::fs::write(h.list_file(), b"FRMP\x01 not a list").unwrap();
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    let tabs = list(&mut c);
    assert_eq!(tabs.iter().filter(|t| t.pinned).count(), 2);
    // The one whose both files are damaged still has the rows that are in its segments.
    let mut w = Window::open(&h);
    w.show(tabs[0].id);
    w.shows("could not be read");
    assert!(w.rows(0, 30).contains("row 3 of the output"));
}

#[test]
fn files_of_a_newer_ferma_are_left_alone() {
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.pin(w.active, true).unwrap();
    w.quit();
    drop(w);
    h.shut_down();
    let file = h.list_file();
    let mut newer = std::fs::read(&file).unwrap();
    newer[4] = 200;
    std::fs::write(&file, &newer).unwrap();
    let folder = h.folders()[0].clone();
    let before = stamps(&folder);
    h.start();
    let mut w = Window::open(&h);
    assert!(!w.tabs[0].pinned, "an ordinary new tab");
    let e = w.pin(w.active, true).unwrap_err();
    assert!(e.contains("newer"), "{e}");
    w.quit();
    drop(w);
    h.shut_down();
    assert_eq!(std::fs::read(&file).unwrap(), newer);
    assert_eq!(stamps(&folder), before);
}

#[test]
fn without_disk_history_a_tab_is_pinned_without_its_history() {
    // FR-HIS-9: `history.disk = false` is stronger than a pin.
    let mut h = Home::new("[history]\ndisk = false\n");
    let mut w = Window::open(&h);
    w.pin(w.active, true).unwrap();
    w.type_in(&format!("{COUNT}\r"));
    w.shows("all done");
    w.quit();
    drop(w);
    h.shut_down();
    assert_eq!(h.folders().iter().map(|f| bytes_in(f)).sum::<u64>(), 0, "nothing of the output is on disk");
    h.start();
    let mut w = Window::open(&h);
    w.until("had its tab", |w| w.tabs.len() == 1 && w.tabs[0].pinned);
    w.until("had a shell", |w| w.tabs[0].pid > 0);
    assert!(!w.text().contains("all done"));
}

#[test]
fn a_state_that_cannot_be_saved_is_asked_about_before_the_end() {
    // FR-HIS-9, 5.4 of the design: Quit Anyway or Cancel.
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    wait_for("a folder", || h.folders().len() == 1 && h.folders()[0].join("screen.state").exists());
    let folder = h.folders()[0].clone();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    w.type_in("echo not on disk yet\r");
    w.shows("\nnot on disk yet");
    w.send(&Msg::End { all: true, how: EndHow::Force });
    loop {
        match w.next() {
            Got::ConfirmUnsaved { tabs, error } => {
                assert!(tabs == 1 && !error.is_empty(), "{error}");
                break;
            }
            Got::Ended { .. } => panic!("ended without a word"),
            _ => {}
        }
    }
    let mut c = h.conn(ClientKind::Ctl);
    assert!(list(&mut c)[0].pid > 0, "nothing ended: {:?}", list(&mut c));
    w.send(&Msg::End { all: true, how: EndHow::Unsaved });
    loop {
        if let Got::Ended { kept } = w.next() {
            assert!(!kept);
            break;
        }
    }
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn near_its_limit_a_pinned_tab_says_so_once() {
    // FR-HIS-9, D-8.
    let mut h = Home::new("[history]\ncold_mb = 2\n");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    let noise = "head -c 2600000 /dev/urandom | base64; echo all d''one\r";
    w.type_in(noise);
    w.until("told of the limit", |w| w.notices.iter().any(|n| n.1 == Notice::HistoryNearLimit));
    w.shows("all done");
    w.type_in(noise);
    w.until("printed it twice", |w| w.m.offset == 0 && !w.text().is_empty());
    // However slow the disk is: the oldest go as the newest come there.
    let mut c = h.conn(ClientKind::Ctl);
    wait_for("the blocks on disk", || counter(&mut c, &format!("session.{id}.warm_bytes")) < 300_000);
    drop(c);
    w.type_in("echo e$((1+1))nd\r");
    w.shows("e2nd");
    let told = |w: &Window| w.notices.iter().filter(|n| n.0 == id && n.1 == Notice::HistoryNearLimit).count();
    assert_eq!(told(&w), 1, "{:?}", w.notices);
    // Whatever row is the oldest by now: a slow disk still takes blocks, and old ones go.
    let all = w.rows(w.m.first_abs, w.m.first_abs + 1_000_000);
    let top = all.lines().next().unwrap_or_default();
    assert!(top.contains("older lines removed"), "{top}");
    w.quit();
    drop(w);
    h.shut_down();
    // The limit is of the history; blocks a slow disk had not taken are in the state.
    let files = stamps(&h.folders()[0]);
    let history: u64 = files.iter().filter(|f| f.0.starts_with("seg")).map(|f| f.2).sum();
    assert!(history <= 2 << 20, "{files:?}");
    // Not again after a start.
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    w.type_in("head -c 300000 /dev/urandom | base64; echo all d''one\r");
    w.shows("all done");
    assert_eq!(told(&w), 0);
}

#[test]
fn an_update_keeps_the_pin_the_mute_and_the_tabs_asleep() {
    // FR-SES-10 with FR-TAB-15: format 4 of the hand-over.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.tab();
    let ids = w.ids();
    for &id in &ids {
        w.pin(id, true).unwrap();
    }
    w.show(ids[0]);
    w.type_in("echo first tab\r");
    w.shows("\nfirst tab");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("had both tabs", |w| w.tabs.len() == 2);
    let ids = w.ids();
    w.shows("new shell");
    w.send(&Msg::SetMuted { session: ids[0], muted: true });
    w.type_in("echo second life\r");
    w.shows("\nsecond life");
    w.until("had its shell", |w| w.tabs[0].pid > 0 && w.tabs[0].muted);
    let before = w.tabs.clone();
    drop(w);
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut w = Window::open(&h);
    w.until("had both tabs", |w| w.tabs.len() == 2);
    let same = |t: &Row| (t.id, t.pid, t.pinned, t.asleep, t.muted);
    assert_eq!(w.tabs.iter().map(same).collect::<Vec<_>>(), before.iter().map(same).collect::<Vec<_>>());
    w.shows("second life");
    w.type_in("echo third life\r");
    w.shows("\nthird life");
    w.quit();
    drop(w);
    h.child.as_mut().unwrap();
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("third life");
    assert!(w.text().contains("second life"), "{}", w.text());
}

#[test]
fn pinned_tabs_at_rest_wake_no_one_and_write_nothing() {
    // NFR-IDLE-5.
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.pin(w.active, true).unwrap();
    w.type_in("echo quiet now\r");
    w.shows("\nquiet now");
    std::thread::sleep(Duration::from_millis(1500));
    let wakeups = |c: &mut Conn| {
        c.send(&Msg::Stats).unwrap();
        loop {
            if let Msg::Counters(l) = c.recv().unwrap() {
                return l.counters().map(|x| x.unwrap()).find(|x| x.0 == "daemon.wakeups").unwrap().1;
            }
        }
    };
    let mut c = h.conn(ClientKind::Ctl);
    let before = (wakeups(&mut c), stamps(&h.folders()[0]));
    std::thread::sleep(Duration::from_secs(2));
    // One wakeup is the question itself.
    assert!(wakeups(&mut c) - before.0 <= 1);
    assert_eq!(stamps(&h.folders()[0]), before.1);
}

#[test]
fn a_folder_only_a_program_named_is_not_where_the_tab_wakes() {
    // FR-TAB-14 with FR-SES-12: output is text any program may print. A folder of a server it
    // names is not kept as the tab's own, so no look at it is made when the tab wakes.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("cd /private/tmp; printf '\\033]7;file:///net/nowhere.invalid/share\\007'; echo told $((1+1))\r");
    w.shows("told 2");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    assert_eq!(list(&mut c)[0].cwd, "/private/tmp", "where the shell was");
    let mut w = Window::open(&h);
    let text = w.shows("new shell");
    assert!(!text.contains("is gone"), "{text}");
    w.prompt();
    w.type_in("pwd\r");
    w.shows("\n/private/tmp");
    // The same when the shell ends in the tab: its process can no longer be asked.
    w.type_in("printf '\\033]7;file:///net/nowhere.invalid/share\\007'; exit\r");
    w.shows("Enter");
    w.type_in("\r");
    w.until("had a shell", |w| w.tabs[0].pid > 0 && !w.tabs[0].asleep);
    w.prompt();
    w.type_in("echo at $PWD\r");
    w.shows("\nat /private/tmp");
}

#[test]
fn the_folder_of_pinned_tabs_is_private_and_out_of_backups_whoever_made_it() {
    // NFR-SEC-2, D-5: also a folder that was there before, with other rights and no mark.
    use std::os::unix::fs::PermissionsExt;
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    wait_for("the list", || h.list_exists());
    let root = h.list_file().parent().unwrap().to_path_buf();
    let mark = |p: &Path| {
        let o = Command::new("/usr/bin/xattr").arg(p).output().unwrap();
        String::from_utf8_lossy(&o.stdout).contains("com_apple_backup_excludeItem")
    };
    assert!(mark(&root));
    let spoil = || {
        Command::new("/usr/bin/xattr").args(["-c"]).arg(&root).status().unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!mark(&root));
    };
    let right = |what: &str| {
        assert!(mark(&root), "{what}");
        assert_eq!(std::fs::metadata(&root).unwrap().permissions().mode() & 0o777, 0o700, "{what}");
    };
    // At the next pin.
    spoil();
    let other = w.tab();
    w.pin(other, true).unwrap();
    right("after a pin");
    // At the next start.
    w.quit();
    drop(w);
    h.shut_down();
    spoil();
    h.start();
    right("after a start");
}

// ---- found by the review ----

impl Home {
    fn root(&self) -> PathBuf {
        self.list_file().parent().unwrap().to_path_buf()
    }
}

#[test]
fn an_update_from_a_ferma_that_knows_no_pins_keeps_the_saved_tabs() {
    // Section 8 of the design: back to an older version and forward again. The older fermad
    // hands its sessions over in format 3; the tabs saved before it are still on disk.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("echo from before the downgrade\r");
    w.shows("\nfrom before the downgrade");
    w.quit();
    drop(w);
    h.shut_down();
    let root = h.root();
    let aside = h.dir.join("aside");
    std::fs::rename(&root, &aside).unwrap();
    h.env.push(("FERMA_TEST_HANDOVER_FORMAT3".into(), "1".into()));
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    let live = new_session(&mut c, &["sleep", "100"]);
    std::fs::rename(&aside, &root).unwrap();
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = h.conn(ClientKind::Ctl);
    let tabs = list(&mut c);
    assert!(tabs.iter().any(|t| t.id == live && !t.pinned), "{tabs:?}");
    let back: Vec<&Row> = tabs.iter().filter(|t| t.pinned).collect();
    assert_eq!(back.len(), 1, "{tabs:?}");
    // In a window that is there, so that it is seen without a restart of the app.
    let mut w = Window::open(&h);
    assert!(w.ids().contains(&live) && w.tabs[0].pinned, "{:?}", w.tabs);
    w.send(&Msg::WindowFrame { frame: Frame { x: 1, y: 2, w: 300, h: 200 } });
    w.show(back[0].id);
    w.shows("from before the downgrade");
    w.send(&Msg::End { all: true, how: EndHow::Force });
    while !matches!(w.next(), Got::Ended { .. }) {}
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("from before the downgrade");
}

#[test]
fn text_that_looks_like_the_hint_is_not_taken_away() {
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("echo first; echo Press Enter to continue; echo below it\r");
    w.shows("\nbelow it");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("had a shell", |w| w.tabs[0].pid > 0);
    w.prompt();
    let text = w.text();
    assert!(text.contains("\nPress Enter to continue\nbelow it") && text.contains("new shell"), "{text}");
}

/// The wakeups of fermad so far.
fn wakeups(c: &mut Conn) -> u64 {
    counter(c, "daemon.wakeups")
}

fn counter(c: &mut Conn, name: &str) -> u64 {
    c.send(&Msg::Stats).unwrap();
    loop {
        if let Msg::Counters(l) = c.recv().unwrap() {
            return l.counters().map(|x| x.unwrap()).find(|x| x.0 == name).unwrap_or_else(|| panic!("no {name}")).1;
        }
    }
}

#[test]
fn an_exit_that_could_not_be_saved_is_tried_again_and_asked_about() {
    // FR-HIS-9, 5.4: the shell left, the disk took nothing; no busy loop, no silent loss.
    use std::os::unix::fs::PermissionsExt;
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    wait_for("a saved state", || h.folders().len() == 1 && h.folders()[0].join("screen.state").exists());
    let folder = h.folders()[0].clone();
    std::thread::sleep(Duration::from_millis(400));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    w.type_in("echo the last words; exit\r");
    w.shows("Enter");
    w.until("heard of it", |w| w.notices.iter().any(|n| n.1 == Notice::HistoryDiskFailed));
    let mut c = h.conn(ClientKind::Ctl);
    let before = wakeups(&mut c);
    std::thread::sleep(Duration::from_secs(1));
    let woke = wakeups(&mut c) - before;
    assert!(woke < 200, "{woke} wakeups in a second: a busy loop");
    // Another tab in front: the one that is not on disk stays in memory.
    let other = w.tab();
    std::thread::sleep(Duration::from_millis(200));
    w.show(id);
    w.shows("the last words");
    w.show(other);
    w.send(&Msg::End { all: true, how: EndHow::Force });
    loop {
        match w.next() {
            Got::ConfirmUnsaved { tabs, .. } => {
                assert_eq!(tabs, 1);
                break;
            }
            Got::Ended { .. } => panic!("ended without a word"),
            _ => {}
        }
    }
    // Room again: the next try saves it.
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("the last words");
}

#[test]
fn a_tab_the_list_does_not_name_comes_back() {
    // The disk took the tab's own files and not the list, or fermad was killed between the two.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let first = w.active;
    w.pin(first, true).unwrap();
    wait_for("the list", || h.list_exists());
    std::thread::sleep(Duration::from_millis(200));
    let old = std::fs::read(h.list_file()).unwrap();
    let second = w.tab();
    w.pin(second, true).unwrap();
    w.type_in("echo not in the list\r");
    w.shows("\nnot in the list");
    w.quit();
    drop(w);
    h.shut_down();
    std::fs::write(h.list_file(), old).unwrap();
    h.start();
    let mut w = Window::open(&h);
    w.until("had both", |w| w.tabs.len() == 2 && w.tabs.iter().all(|t| t.pinned));
    let ids = w.ids();
    w.show(ids[1]);
    w.shows("not in the list");
    // One that was closed does not: its folder went first.
    w.send(&Msg::TabClose { session: ids[1], force: true });
    w.until("closed it", |w| w.tabs.len() == 1);
    wait_for("its folder to go", || h.folders().len() == 1);
    let gone = h.folders();
    h.kill9();
    drop(w);
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    assert_eq!(list(&mut c).len(), 1, "{gone:?}");
}

#[test]
fn a_window_finds_its_pinned_tabs_again_after_fermad_was_killed() {
    // The app stays open: each window asks for the number it had.
    let mut h = Home::new("");
    let a = Window::open(&h);
    let mut b = Window::open(&h);
    b.prompt();
    b.pin(b.active, true).unwrap();
    b.type_in("echo in the second window\r");
    b.shows("\nin the second window");
    // The tab and the list that names it, however slow the disk is.
    let holds = |bytes: &[u8], what: &str| bytes.windows(what.len()).any(|w| w == what.as_bytes());
    wait_for("both on disk", || {
        let Some(folder) = h.folders().into_iter().next() else { return false };
        let state = ferma_history::read_state(&folder).unwrap_or_default();
        let list = std::fs::read(h.root_of(&folder).join("tabs.state")).unwrap_or_default();
        holds(&state, "in the second window") && holds(&list, folder.file_name().unwrap().to_str().unwrap())
    });
    let (first, second) = (a.id, b.id);
    assert_ne!(first, second);
    h.kill9();
    drop((a, b));
    h.start();
    let mut b = Window::blank(&h);
    b.attach(second);
    b.shows("in the second window");
    assert!(b.id == second && b.tabs[0].pinned);
    let mut a = Window::blank(&h);
    a.attach(first);
    assert!(a.tabs.iter().all(|t| !t.pinned) && a.id != second, "{:?}", a.tabs);
}

#[test]
fn a_panic_costs_the_screen_and_not_the_history() {
    // ADR-0007 with FR-HIS-9.
    let mut h = Home::new("");
    h.shut_down();
    h.env.push(("FERMA_TEST_PANIC".into(), "BOOM-NOW".into()));
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in(&format!("{}\r", COUNT.replace("4000", "9000")));
    w.shows("all done");
    w.type_in("printf 'BOOM-%s\\n' NOW\r");
    w.shows("internal error");
    assert!(w.rows(0, 30).contains("row 3 of the output"), "{}", w.rows(0, 30));
    w.type_in("echo goes on\r");
    w.shows("\ngoes on");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    assert!(w.rows(0, 30).contains("row 3 of the output"));
}

#[test]
fn turning_the_disk_off_stops_the_saving_and_loses_nothing() {
    // FR-HIS-4 with FR-TAB-15: from then on nothing more is written; what was saved stays.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("echo public words\r");
    w.shows("\npublic words");
    std::thread::sleep(Duration::from_millis(600));
    let folder = h.folders()[0].clone();
    std::fs::write(h.dir.join("config.toml"), "[history]\ndisk = false\n").unwrap();
    w.send(&Msg::ReloadSettings);
    std::thread::sleep(Duration::from_millis(300));
    let before = stamps(&folder);
    w.type_in(&format!("echo private words; {}\r", COUNT.replace("4000", "9000")));
    w.shows("all done");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(stamps(&folder), before, "nothing more goes to disk");
    // Ended and left, it stays in memory while Ferma runs.
    w.type_in("echo still here; exit\r");
    w.shows("Enter");
    w.tab();
    std::thread::sleep(Duration::from_millis(300));
    w.show(id);
    w.until("had a shell", |w| w.tabs[0].pid > 0);
    w.shows("still here");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("public words");
    assert!(!w.rows(0, 9000).contains("private words"));
}

#[test]
fn after_exit_the_next_shell_starts_where_the_last_one_was() {
    // A shell that names no folder (OSC 7): only its process knew.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("cd /private/var/tmp\r");
    // fermad looks where the process is when somebody asks (a shell without marks).
    let mut c = h.conn(ClientKind::Ctl);
    wait_for("it to be there", || list(&mut c)[0].cwd == "/private/var/tmp");
    drop(c);
    w.type_in("exit\r");
    w.shows("Enter");
    w.tab();
    w.show(id);
    w.until("had a shell", |w| w.tabs[0].pid > 0);
    w.prompt();
    w.type_in("echo at $PWD\r");
    w.shows("\nat /private/var/tmp");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    assert_eq!(list(&mut h.conn(ClientKind::Ctl))[0].cwd, "/private/var/tmp");
}

#[test]
fn a_look_at_a_shell_that_has_just_ended_does_not_lose_its_folder() {
    // FR-TAB-15: between the end of the shell and the moment fermad heard of it, the list of tabs
    // took the folder where the shell had started for the last one.
    for _ in 0..3 {
        let h = Home::new("");
        let mut w = Window::open(&h);
        w.prompt();
        w.pin(w.active, true).unwrap();
        w.type_in("cd /private/var/tmp\r");
        let mut c = h.conn(ClientKind::Ctl);
        wait_for("it to be there", || list(&mut c)[0].cwd == "/private/var/tmp");
        w.type_in("exit\r");
        // Asked without a pause while it ends (`wait_for` sleeps): one of them is in that moment.
        let end = Instant::now() + Duration::from_secs(10);
        while list(&mut c)[0].pid != 0 {
            assert!(Instant::now() < end, "the shell did not end");
        }
        assert_eq!(list(&mut c)[0].cwd, "/private/var/tmp");
    }
}

#[test]
fn try_again_tells_when_it_fails_again() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    wait_for("a saved state", || h.folders().len() == 1 && h.folders()[0].join("screen.state").exists());
    let folder = h.folders()[0].clone();
    std::thread::sleep(Duration::from_millis(300));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    w.type_in("echo one\r");
    let told = |w: &Window| w.notices.iter().filter(|n| n.1 == Notice::HistoryDiskFailed).count();
    w.until("heard of it", |w| told(w) == 1);
    w.send(&Msg::RetryDisk);
    w.until("heard of it again", |w| told(w) == 2);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn what_is_printed_while_ferma_quits_is_kept() {
    // Between the save and the end of the program: the rows up to its end are there.
    let mut h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    // The first at once: 50 pauses of 2 ms take a program in the background up to 10 s.
    let ticks = "i=0; while :; do echo tick $i; i=$((i+1)); [ $i -le 50 ] || sleep 0.002; done";
    let id = new_session(&mut c, &["sh", "-c", ticks]);
    pin(&mut c, id, true).unwrap();
    let mut w = Window::open(&h);
    w.shows("tick 50");
    let last = |t: &str| t.lines().filter_map(|l| l.strip_prefix("tick ")?.trim().parse::<u32>().ok()).max();
    w.quit();
    let seen = last(&w.text()).unwrap();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let text = w.shows("Enter");
    assert!(last(&text).unwrap() >= seen, "{seen} was on the screen: {text}");
}

#[test]
fn an_update_keeps_what_enter_does() {
    // FR-SES-10: a tab whose shell left does not start one by itself after an update.
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("echo bye; exit\r");
    w.shows("Enter");
    // The window is open during an update and connects again after it.
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let id = w.id;
    let mut w = Window::blank(&h);
    w.attach(id);
    let text = w.shows("Enter");
    std::thread::sleep(Duration::from_millis(300));
    assert!(w.tabs[0].pid == 0 && text.matches("Enter").count() == 1, "{text}");
    w.type_in("\r");
    w.until("had a shell", |w| w.tabs[0].pid > 0);
    w.prompt();
    assert!(!w.text().contains("Enter"), "{}", w.text());
}

#[test]
fn a_tab_asleep_restarted_from_its_menu_shows_where_the_new_run_begins() {
    let mut h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let a = new_session(&mut c, &["sh", "-c", "echo serving; sleep 100"]);
    let b = new_session(&mut c, &["sh", "-c", "echo other; sleep 100"]);
    pin(&mut c, a, true).unwrap();
    pin(&mut c, b, true).unwrap();
    let mut w = Window::open(&h);
    w.until("had both", |w| w.tabs.len() == 2);
    w.show(a);
    w.shows("serving");
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("had both", |w| w.tabs.len() == 2);
    let back = *w.ids().iter().find(|&&id| id != w.active).unwrap();
    w.send(&Msg::TabRestart { session: back, cols: 60, rows: 10 });
    w.until("ran in the back", |w| w.tabs.iter().any(|t| t.id == back && t.pid > 0));
    assert_ne!(w.active, back);
    w.show(back);
    let text = w.text();
    assert!(text.contains("saved ") && !text.contains("Enter"), "{text}");
}

#[test]
fn the_last_tab_closed_asleep_quits_ferma() {
    // FR-WIN-3: no tab is left in any window, whether a program ran in the last one or not.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    let id = list(&mut c)[0].id;
    let mut w = Window::blank(&h);
    // A window without the tab: it is only an entry in fermad.
    w.send(&Msg::List);
    while !matches!(w.next(), Got::Other) {}
    w.send(&Msg::TabClose { session: id, force: true });
    while !matches!(w.next(), Got::NoSessions) {}
    wait_for("the folder to go", || h.folders().is_empty());
}

#[test]
fn two_windows_closed_at_once_both_hear_the_end() {
    // Close All: each window asks while the other one's tabs are still being saved.
    let h = Home::new("");
    let (mut a, mut b) = (Window::open(&h), Window::open(&h));
    for (w, word) in [(&mut a, "one"), (&mut b, "two")] {
        w.prompt();
        w.pin(w.active, true).unwrap();
        w.type_in(&format!("echo window {word}\r"));
        w.shows(&format!("\nwindow {word}"));
    }
    let mut c = h.conn(ClientKind::Ctl);
    new_session(&mut c, &["sleep", "100"]);
    a.send(&Msg::End { all: true, how: EndHow::Force });
    b.send(&Msg::End { all: true, how: EndHow::Force });
    while !matches!(a.next(), Got::Ended { .. }) {}
    while !matches!(b.next(), Got::Ended { .. }) {}
}

#[test]
fn a_window_that_left_while_its_tabs_were_saved_gets_no_answer_in_another_one() {
    let h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let mut a = Window::open(&h);
    a.prompt();
    a.pin(a.active, true).unwrap();
    a.type_in(&format!("{}\r", COUNT.replace("4000", "9000")));
    a.shows("all done");
    a.send(&Msg::End { all: true, how: EndHow::Force });
    drop(a);
    // Takes the number the first one had, once fermad knows that it has left.
    wait_for("the first one to leave", || counter(&mut c, "daemon.clients") == 1);
    let mut b = Window::open(&h);
    b.shows("all done");
    let end = Instant::now() + Duration::from_millis(500);
    while Instant::now() < end {
        // The answer to this one comes in any case.
        b.send(&Msg::List);
        assert!(!matches!(b.next(), Got::Ended { .. } | Got::ConfirmUnsaved { .. } | Got::NoSessions));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(b.rows(0, 30).contains("row 3 of the output"));
}

#[test]
fn a_tab_at_rest_that_is_cleared_still_says_what_enter_does() {
    // FR-IN-9 with FR-TAB-15.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("echo to be erased; exit\r");
    w.shows("Enter");
    w.send(&Msg::ClearHistory { session: id });
    w.until("cleared it", |w| !w.text().contains("to be erased") && w.text().contains("Enter"));
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let text = w.shows("new shell");
    assert!(!text.contains("erased") && !text.contains("Press"), "{text}");
}

// ---- found by the second review ----

#[test]
fn an_update_with_the_disk_turned_off_keeps_what_was_saved() {
    // FR-HIS-4, FR-SES-10: the next fermad took the history for an ordinary one and deleted it.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("echo public words\r");
    w.shows("\npublic words");
    std::thread::sleep(Duration::from_millis(600));
    let folder = h.folders()[0].clone();
    std::fs::write(h.dir.join("config.toml"), "[history]\ndisk = false\n").unwrap();
    w.send(&Msg::ReloadSettings);
    std::thread::sleep(Duration::from_millis(300));
    let before = stamps(&folder);
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut w = Window::open(&h);
    w.shows("public words");
    w.quit();
    drop(w);
    h.shut_down();
    assert_eq!(stamps(&folder), before, "neither written nor deleted");
    h.start();
    let mut w = Window::open(&h);
    w.shows("public words");
    // Closing the tab still deletes it.
    w.send(&Msg::TabClose { session: w.active, force: true });
    wait_for("the folder to go", || h.folders().is_empty());
}

/// Tests give a program 0.6 s to end, and a busy Mac kills zsh while it writes its history: the next
/// one waits up to 10 s for the lock that is left (`.zsh_history.LOCK`). No file, no lock.
const NO_HISTORY: &str = "unset HISTFILE\n";

/// A home whose shell is zsh with Ferma's marks and this prompt.
fn zsh_home(prompt: &str) -> Home {
    let mut h = Home::new("");
    h.shut_down();
    h.env.push(("SHELL".into(), "/bin/zsh".into()));
    std::fs::write(h.dir.join(".zshrc"), format!("{NO_HISTORY}PS1={prompt}\nunsetopt BG_NICE\n")).unwrap();
    h.start();
    h
}

#[test]
fn what_a_job_printed_under_an_empty_prompt_comes_back() {
    // FR-SES-12: only a prompt nothing followed goes; `npm run dev &` prints under it.
    for (script, ends) in [
        // Goes on; ended, zsh tells it and draws the prompt again; ended in the middle of a line.
        ("sleep 1; for i in 1 2 3 4 5; do echo \"GET /page/$i 200\"; done; sleep 1000", false),
        ("sleep 0.7; for i in 1 2 3 4 5; do echo \"GET /page/$i 200\"; done", true),
        ("sleep 1; printf 'GET /page/3 200, GET /page/5 200'; sleep 1000", false),
    ] {
        let mut h = zsh_home("'%% '");
        std::fs::write(h.dir.join("server.sh"), script).unwrap();
        let mut w = Window::open(&h);
        w.until("prompt", |w| w.text().trim_end().ends_with('%'));
        w.pin(w.active, true).unwrap();
        w.type_in("sh ~/server.sh &\r");
        w.shows("GET /page/5 200");
        if ends {
            w.shows("done");
        }
        std::thread::sleep(Duration::from_millis(300));
        w.quit();
        drop(w);
        h.shut_down();
        h.start();
        let mut w = Window::open(&h);
        w.shows("new shell");
        assert!(w.text().contains("GET /page/3 200"), "{script}: {}", w.text());
    }
}

#[test]
fn an_empty_prompt_goes_whatever_its_shape() {
    // FR-SES-12: one line, two, two under an empty one (starship).
    for (prompt, shape) in [("'%% '", "%"), ("$'~/dir\\n> '", ">"), ("$'\\n~/dir\\n> '", ">")] {
        let mut h = zsh_home(prompt);
        let mut w = Window::open(&h);
        w.until("prompt", |w| w.text().trim_end().ends_with(shape));
        w.pin(w.active, true).unwrap();
        w.type_in("echo the last command\r");
        w.until("ran it", |w| w.text().contains("\nthe last command") && w.text().trim_end().ends_with(shape));
        std::thread::sleep(Duration::from_millis(300));
        w.quit();
        drop(w);
        h.shut_down();
        h.start();
        let mut w = Window::open(&h);
        let text = w.shows("new shell");
        let rows: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let at = rows.iter().position(|r| r.contains("new shell")).unwrap();
        assert_eq!(rows[at - 1], "the last command", "{prompt}: {text}");
    }
}

#[test]
fn a_screen_redrawn_with_its_history_erased_is_not_saved_every_time() {
    // NFR-PERF-14, FR-HIS-9: how agents draw (ED 3 with every frame). Erased at once; the new
    // state waits for the pause between saves.
    let mut h = Home::new("");
    h.shut_down();
    h.env = vec![("FERMA_TEST_SAVE_GAP_MS".into(), "700".into())];
    // A silence is longer than the pause between two frames on any machine, as it is for a user.
    h.args = vec!["--idle-after".into(), "3".into(), "--kill-grace".into(), "0.3".into()];
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    // The command is in the state as well: not with the word it prints.
    let id = new_session(
        &mut c,
        &["sh", "-c", "echo SEC''RET; sleep 1; while :; do printf '\\033[2J\\033[3J\\033[Hframe'; sleep 0.05; done"],
    );
    pin(&mut c, id, true).unwrap();
    let holds = |h: &Home| {
        let state = h.folders().first().and_then(|f| ferma_history::read_state(f));
        state.map(|s| s.windows(6).any(|w| w == b"SECRET"))
    };
    wait_for("a saved state", || holds(&h) == Some(true));
    let file = h.folders()[0].join("screen.state");
    wait_for("the erased to go", || holds(&h) != Some(true));
    wait_for("the next state", || file.exists());
    let (mut seen, mut last) = (0, None);
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        use std::os::unix::fs::MetadataExt;
        let now = std::fs::metadata(&file).ok().map(|m| (m.ino(), m.mtime_nsec()));
        if now.is_some() && now != last {
            (seen, last) = (seen + 1, now);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!((1..=7).contains(&seen), "{seen} saves in 3 s");
}

#[test]
fn windows_closed_together_ask_about_the_work_in_their_pinned_tabs() {
    // FR-WIN-3: each took the other for the window its pinned tabs go on in.
    let h = Home::new("");
    let (mut a, mut b) = (Window::open(&h), Window::open(&h));
    for w in [&mut a, &mut b] {
        w.prompt();
        w.pin(w.active, true).unwrap();
        w.type_in("sleep 1000\r");
    }
    std::thread::sleep(Duration::from_millis(500));
    a.send(&Msg::End { all: false, how: EndHow::Ask });
    b.send(&Msg::End { all: false, how: EndHow::Ask });
    while !matches!(a.next(), Got::Ended { .. }) {}
    loop {
        match b.next() {
            Got::ConfirmEnd { what, pinned } => {
                assert_eq!((what.len(), pinned), (2, 2), "the tabs of both: {what:?}");
                break;
            }
            Got::Ended { .. } => panic!("the programs go on with no window"),
            _ => {}
        }
    }
    b.send(&Msg::End { all: false, how: EndHow::Force });
    while !matches!(b.next(), Got::NoSessions) {}
    let tabs = list(&mut h.conn(ClientKind::Ctl));
    assert!(tabs.len() == 2 && tabs.iter().all(|t| t.pinned && t.pid == 0), "{tabs:?}");
}

// ---- found by the third review ----

#[test]
fn killed_while_an_agent_redraws_the_tab_comes_back_with_its_text() {
    // NFR-REL-8: a program that erases the history with every frame (ED 3) left nothing on disk
    // nearly all the time. One that erases once in longer than the gap has its files go at once,
    // so the short gap is still longer than a busy machine holds the program up.
    for gap in ["3000", "60000"] {
        let mut h = Home::new("");
        h.shut_down();
        h.env = vec![("FERMA_TEST_SAVE_GAP_MS".into(), gap.into()), ("FERMA_TEST_FRAME_PAUSE_MS".into(), "150".into())];
        h.start();
        let mut w = Window::open(&h);
        w.prompt();
        w.pin(w.active, true).unwrap();
        let script = h.dir.join("agent.sh");
        std::fs::write(
            &script,
            "while :; do printf '\\033[2J\\033[3J\\033[H'; i=0; while [ $i -lt 60 ]; do echo \"answer $i\"; i=$((i+1)); \
             done; sleep 0.25; done",
        )
        .unwrap();
        w.type_in(&format!("sh {}\r", script.display()));
        w.shows("answer 59");
        std::thread::sleep(Duration::from_millis(1500));
        // The first one after the first frame is written by now, or a slow disk takes longer.
        let file = h.folders()[0].join("screen.state");
        wait_for("a state", || file.exists());
        // Longer than the short gap: one state takes the place of another meanwhile.
        let end = Instant::now() + Duration::from_millis(3500);
        while Instant::now() < end {
            assert!(file.exists(), "gap {gap}: a state is there all the time");
            std::thread::sleep(Duration::from_millis(3));
        }
        drop(w);
        h.kill9();
        h.start();
        let mut w = Window::open(&h);
        // A whole frame: its end is right above the line of the new shell.
        let text = w.shows("new shell");
        assert!(text.contains("answer 58\nanswer 59\n── saved "), "gap {gap}: {text}");
    }
}

#[test]
fn what_is_drawn_after_an_erasing_is_saved_at_the_next_silence() {
    // A long answer drawn anew once: the state made at once holds its beginning, and the next
    // one does not wait for the minute between two saves.
    let mut h = Home::new("");
    h.shut_down();
    h.env = vec![("FERMA_TEST_SAVE_GAP_MS".into(), "60000".into())];
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    w.type_in("printf '\\033[2J\\033[3J\\033[H'; echo begins; sleep 0.3; echo the end of it all\r");
    w.shows("\nthe end of it all");
    let holds = || {
        let state = h.folders().first().and_then(|f| ferma_history::read_state(f)).unwrap_or_default();
        state.windows(17).filter(|w| *w == b"the end of it all").count() > 0
    };
    wait_for("the whole of it on disk", holds);
}

#[test]
fn a_tab_whose_folder_was_being_emptied_stays() {
    // Cmd+K, and fermad is killed in the middle of it; a full disk takes this way too.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("echo to be erased\r");
    w.shows("\nto be erased");
    w.quit();
    drop(w);
    h.shut_down();
    let folder = h.folders()[0].clone();
    let name = folder.file_name().unwrap().to_str().unwrap().to_string();
    std::fs::rename(&folder, folder.with_file_name(format!("wiped-{name}"))).unwrap();
    h.start();
    let mut w = Window::open(&h);
    w.until("its tab", |w| w.tabs.len() == 1 && w.tabs[0].pinned);
    let text = w.shows("new shell");
    assert!(!text.contains("to be erased") && !text.contains("could not be read"), "{text}");
    assert_eq!(h.folders(), [folder]);
}

#[test]
fn the_erased_does_not_stay_on_disk_when_saving_is_turned_off() {
    // FR-IN-9, FR-HIS-4: erased again within a minute, the old state waits for the new one; with
    // `history.disk = false` none comes.
    for (erased_first, updated) in [(true, false), (true, true), (false, false)] {
        let mut h = Home::new("");
        h.shut_down();
        h.env = vec![("FERMA_TEST_SAVE_GAP_MS".into(), "60000".into())];
        // `sleep 0.02` below is no silence, on a slow machine neither.
        h.args = vec!["--idle-after".into(), "1.5".into(), "--kill-grace".into(), "0.3".into()];
        h.start();
        let mut w = Window::open(&h);
        w.prompt();
        w.pin(w.active, true).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        w.type_in("printf '\\033[2J\\033[3J\\033[H'; echo SEC''RET\r");
        w.shows("SECRET");
        let holds = |h: &Home| {
            let state = h.folders().first().and_then(|f| ferma_history::read_state(f)).unwrap_or_default();
            state.windows(6).any(|w| w == b"SECRET")
        };
        wait_for("it on disk", || holds(&h));
        let off = |w: &mut Window| {
            std::fs::write(h.dir.join("config.toml"), "[history]\ndisk = false\n").unwrap();
            w.send(&Msg::ReloadSettings);
        };
        if !erased_first {
            off(&mut w);
            std::thread::sleep(Duration::from_millis(300));
        }
        // Never silent: nothing would be saved for a minute.
        w.type_in("printf '\\033[2J\\033[3J\\033[H'; while :; do echo goes on; sleep 0.02; done\r");
        w.until("erased it", |w| w.text().contains("goes on\ngoes on") && !w.text().contains("SECRET"));
        if erased_first {
            assert!(holds(&h), "it waits");
            if updated {
                ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
                w = Window::open(&h);
                assert!(holds(&h), "it waits in the next fermad");
            }
            off(&mut w);
        }
        wait_for("the erased to leave the disk", || !holds(&h));
    }
}

#[test]
fn a_tab_left_after_exit_wakes_when_it_is_shown_again_however_slow_the_disk_is() {
    // FR-SES-12: what Enter did here depended on whether the state was on disk by then.
    use std::os::unix::fs::PermissionsExt;
    let mut h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let own = new_session(&mut c, &["sh", "-c", "echo serving; sleep 100"]);
    pin(&mut c, own, true).unwrap();
    let mut w = Window::open(&h);
    let shell = w.tab();
    w.pin(shell, true).unwrap();
    wait_for("two saved states", || {
        h.folders().len() == 2 && h.folders().iter().all(|f| f.join("screen.state").exists())
    });
    // The disk takes nothing more: both stay in memory.
    let mode = |n: u32| {
        h.folders().iter().for_each(|f| std::fs::set_permissions(f, std::fs::Permissions::from_mode(n)).unwrap());
    };
    mode(0o500);
    w.type_in("echo the last words; exit\r");
    // While it is in front nothing starts by itself.
    w.shows("Enter");
    std::thread::sleep(Duration::from_millis(200));
    assert!(w.tabs.iter().any(|t| t.id == shell && t.pid == 0));
    w.show(own);
    w.show(shell);
    w.until("had a shell", |w| w.tabs.iter().any(|t| t.id == shell && t.pid > 0));
    w.prompt();
    let text = w.text();
    assert!(text.contains("\nthe last words\n") && !text.contains("Enter"), "{text}");
    // One with a command of its own still waits for Enter, and says so once.
    c.send(&Msg::Kill { session: own }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
    w.show(own);
    let text = w.shows("Enter");
    assert!(text.contains("serving") && text.matches("Enter").count() == 1, "{text}");
    assert!(w.tabs.iter().any(|t| t.id == own && t.pid == 0));
    mode(0o700);
    w.send(&Msg::RetryDisk);
    w.quit();
    drop((w, c));
    h.shut_down();
}

#[test]
fn quitting_in_the_middle_of_a_frame_keeps_a_whole_one() {
    // Review, round 4: a long answer drawn anew, Cmd+Q meanwhile.
    let mut h = Home::new("");
    h.shut_down();
    // The real pause between two saves: one shorter than a frame takes every erasing for the
    // first, and on a slow disk none of the saves ends before the next erasing. A busy machine
    // draws the frame for longer than fermad waits for its end (`FRAME_MAX`), and holds the program
    // up in the middle for longer than `FRAME_PAUSE`: neither is tested here. The next frame begins
    // right after that pause: whatever is saved once more then has a half of it.
    h.env = vec![
        ("FERMA_TEST_SAVE_GAP_MS".into(), "60000".into()),
        ("FERMA_TEST_FRAME_MAX_MS".into(), "30000".into()),
        ("FERMA_TEST_FRAME_PAUSE_MS".into(), "150".into()),
    ];
    h.start();
    let script = h.dir.join("agent.sh");
    std::fs::write(
        &script,
        "while :; do awk 'BEGIN { printf \"\\033[2J\\033[3J\\033[H\"; for (i = 0; i < 40000; i++) print \"answer\", i }'; \
         sleep 0.16; done",
    )
    .unwrap();
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    for k in 0..8 {
        w.type_in(&format!("sh {}\r", script.display()));
        w.shows("answer 39999");
        std::thread::sleep(Duration::from_millis(300 + 17 * k));
        w.quit();
        drop(w);
        h.shut_down();
        h.start();
        w = Window::open(&h);
        w.shows("new shell");
        w.prompt();
        let from = w.m.first_abs;
        // Its first rows and its last: half a frame has only one of the two.
        let top = w.rows(from, from + 1);
        assert!(top.starts_with("answer 0\nanswer 1"), "quit {k}: {top}");
        let text = w.text();
        assert!(text.contains("answer 39998\nanswer 39999\n"), "quit {k}: {text}");
    }
}

// ---- found by the fifth review ----

#[test]
fn room_on_the_disk_again_is_enough_for_the_history_to_go_on() {
    // NFR-REL-5: the message went away with the next save, and the blocks were not written any
    // more: what had no room in memory was lost without a word.
    use std::os::unix::fs::PermissionsExt;
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    wait_for("a saved state", || h.folders().first().is_some_and(|f| f.join("screen.state").exists()));
    let folder = h.folders()[0].clone();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    w.type_in(&format!("{}\r", COUNT.replace("4000", "12000")));
    w.until("heard of it", |w| w.notices.iter().any(|n| n.1 == Notice::HistoryDiskFailed));
    w.until("printed it", |w| w.text().contains("all done"));
    let mut c = h.conn(ClientKind::Ctl);
    let name = format!("session.{id}.cold_bytes");
    assert_eq!(counter(&mut c, &name), 0);
    // Nobody presses Try Again.
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    w.until("heard that it works", |w| w.notices.last().is_some_and(|n| n.1 == Notice::HistoryDiskRetried));
    wait_for("the history on disk", || counter(&mut c, &name) > 0);
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    let all = w.rows(0, 13_000);
    assert!((0..12_000).all(|i| all.contains(&format!("row {i} of the output\n"))));
}

#[test]
fn turning_the_disk_on_saves_what_a_tab_said_last_while_it_was_off() {
    let mut h = Home::new("[history]\ndisk = false\n");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.type_in("echo the last words; exit\r");
    w.shows("Enter");
    std::fs::write(h.dir.join("config.toml"), "").unwrap();
    w.send(&Msg::ReloadSettings);
    wait_for("it on disk", || h.folders().first().is_some_and(|f| f.join("screen.state").exists()));
    // It still says what Enter does, and nothing started.
    assert!(w.shows("Enter").contains("the last words") && w.tabs[0].pid == 0);
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let text = w.shows("new shell");
    assert!(text.contains("\nthe last words\n") && !text.contains("Press Enter"), "{text}");
}

#[test]
fn a_tab_asleep_says_so_to_fermactl_and_once_to_who_comes_back() {
    let mut h = Home::new("");
    let mut c = h.conn(ClientKind::Ctl);
    let own = new_session(&mut c, &["sh", "-c", "echo serving; sleep 100"]);
    pin(&mut c, own, true).unwrap();
    let mut w = Window::open(&h);
    w.tab();
    w.show(own);
    w.shows("serving");
    w.quit();
    drop((w, c));
    h.shut_down();
    // With the disk off it stays in memory once it was shown.
    std::fs::write(h.dir.join("config.toml"), "[history]\ndisk = false\n").unwrap();
    h.start();
    let mut c = h.conn(ClientKind::Ctl);
    let own = list(&mut c)[0].id;
    c.send(&Msg::Input { session: own, bytes: b"x" }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Error { text } => {
                assert!(text.contains("asleep"), "{text}");
                break;
            }
            Msg::Done => panic!("typed into a tab asleep"),
            _ => {}
        }
    }
    let mut w = Window::open(&h);
    w.shows("Enter");
    let other = w.tab();
    for _ in 0..3 {
        w.show(own);
        w.show(other);
    }
    w.show(own);
    let text = w.shows("Enter");
    assert_eq!((text.matches("── saved").count(), text.matches("Enter").count()), (1, 1), "{text}");
}

// ---- found by the sixth review ----

#[test]
fn a_match_found_before_older_rows_came_back_is_no_other_row() {
    // FR-HIS-6, NFR-REL-5: rows dropped while the disk took nothing leave one row when the older
    // ones are in reach again, and those have other numbers then.
    let h = Home::new("[history]\nwarm_mb = 1\n");
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    let print = |name: &str, rows: u32, needle: u32| {
        let path = h.dir.join(name);
        let row = "printf \"%08x%08x%08x%08x%08x\\n\", rand()*2^32, rand()*2^32, rand()*2^32, rand()*2^32, rand()*2^32";
        let text = format!(
            "awk 'BEGIN {{ for (i = 0; i < {rows}; i++) if (i == {needle}) print \"needle\"; else {row} }}'\necho {name} is done\n"
        );
        std::fs::write(&path, text).unwrap();
        format!("sh {}\r", path.display())
    };
    w.type_in(&print("first", 60_000, 50_000));
    w.shows("first is done");
    let mut c = h.conn(ClientKind::Ctl);
    wait_for("it on disk", || counter(&mut c, &format!("session.{id}.cold_bytes")) > 1 << 20);
    w.send(&Msg::Search { session: id, id: 1, query: "needle" });
    let found = |w: &mut Window| loop {
        match w.c.recv().unwrap() {
            Msg::SearchFound { total, done: true, .. } => return (total, 0),
            Msg::SearchHit { row, len, .. } => return (row, len),
            Msg::Screen(u) => {
                w.m.apply(&u).unwrap();
                w.c.send(&Msg::FrameReady).unwrap();
            }
            _ => {}
        }
    };
    assert_eq!(found(&mut w).0, 1);
    for disk in ["disk = false\n", ""] {
        std::fs::write(h.dir.join("config.toml"), format!("[history]\nwarm_mb = 1\n{disk}")).unwrap();
        w.send(&Msg::ReloadSettings);
        if !disk.is_empty() {
            w.type_in(&print("second", 60_000, 60_001));
            w.shows("second is done");
        }
    }
    // The older rows are in reach, with one that says what is missing.
    wait_for("the older rows", || counter(&mut c, &format!("session.{id}.rows_above")) > 60_000);
    w.send(&Msg::SearchStep { session: id, id: 1, up: true });
    let (row, len) = found(&mut w);
    assert!(len == 0 || w.rows(row, row).contains("needle"), "row {row}: {}", w.rows(row, row));
    // Searched again it is there.
    w.send(&Msg::Search { session: id, id: 2, query: "needle" });
    assert_eq!(found(&mut w).0, 1);
    w.send(&Msg::SearchStep { session: id, id: 2, up: true });
    let (row, len) = found(&mut w);
    assert!(len == 6 && w.rows(row, row).contains("needle"), "row {row}: {}", w.rows(row, row));
}

#[test]
fn fermad_held_up_is_no_pause_of_the_program() {
    // FR-TAB-15: a save waits for the end of a frame and takes silence for it. fermad that was
    // held up itself (a busy Mac) has not listened: the rest of the frame waits in the PTY.
    // A frame is 20 pieces, one every 20 ms or so, and fermad looks every 200 ms. The machine may
    // hold the program up as well, and macOS stretches the timers of what runs in the background:
    // a frame that did pause says nothing of fermad. The program measures its pauses by itself,
    // and such a try is made again.
    let mut h = Home::new("");
    let script = h.dir.join("agent.pl");
    let paused = h.dir.join("paused");
    std::fs::write(
        &script,
        r#"use Time::HiRes qw(time sleep);
$| = 1;
while (1) {
  print "\033[2J\033[3J\033[H";
  my $last = time;
  for my $i (0..99) {
    print "answer $i\n";
    next if $i % 5 != 4;
    sleep 0.02;
    if (time - $last > 0.15) { open my $f, '>>', $ARGV[1]; print $f "$i\n"; close $f }
    $last = time;
  }
  print "the end of $ARGV[0]\n";
  sleep 0.6;
}
"#,
    )
    .unwrap();
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    w.quit();
    drop(w);
    h.shut_down();
    h.env = vec![
        ("FERMA_TEST_SAVE_GAP_MS".into(), "60000".into()),
        ("FERMA_TEST_FRAME_MAX_MS".into(), "8000".into()),
        ("FERMA_TEST_FRAME_PAUSE_MS".into(), "120".into()),
        ("FERMA_TEST_HOLD_MS".into(), "200".into()),
    ];
    let (mut whole, mut tries) = (0, 0);
    while whole < 2 {
        assert!(tries < 12, "the program paused in nearly every frame: {whole} tries of {tries} count");
        let run = tries;
        tries += 1;
        h.start();
        let mut w = Window::open(&h);
        w.prompt();
        w.type_in(&format!("/usr/bin/perl {} {run} {}\r", script.display(), paused.display()));
        w.shows(&format!("the end of {run}"));
        let _ = std::fs::remove_file(&paused);
        // Into the middle of the next frame: it begins 200 to 400 ms after this one is shown, and
        // takes half a second.
        std::thread::sleep(Duration::from_millis(450 + 80 * whole));
        w.quit();
        drop(w);
        h.shut_down();
        h.start();
        let mut w = Window::open(&h);
        w.shows("new shell");
        let from = w.m.first_abs;
        let text = w.rows(from, from + 200);
        let end = format!("answer 98\nanswer 99\nthe end of {run}\n");
        if text.starts_with("answer 0\nanswer 1\n") && text.contains(&end) {
            whole += 1;
        } else {
            assert!(paused.exists(), "quit {run}, and the program did not pause: {text}");
        }
        w.quit();
        drop(w);
        h.shut_down();
    }
}

#[test]
fn a_folder_another_computer_named_is_not_where_the_tab_wakes() {
    // FR-TAB-14, FR-TAB-15: the tab of `ssh` says where its shell is, there. A folder of the same
    // name here is not it, also when the connection ends right after.
    let h = Home::new("");
    let folder = h.dir.join("same-name");
    std::fs::create_dir(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let mut c = h.conn(ClientKind::Ctl);
    let mut tabs = |host: &str| -> Vec<u32> {
        let script = format!("sleep 0.5; printf '\\033]7;file://{host}{}\\007'", folder.display());
        (0..6)
            .map(|_| {
                let id = new_session(&mut c, &["sh", "-c", &script]);
                pin(&mut c, id, true).unwrap();
                id
            })
            .collect()
    };
    let (there, here) = (tabs("elsewhere.invalid"), tabs(""));
    // Nobody asks meanwhile: an answer looks at the folders again.
    std::thread::sleep(Duration::from_millis(1500));
    for t in list(&mut c) {
        assert_eq!(t.pid, 0);
        assert!(there.contains(&t.id) || here.contains(&t.id));
        assert_eq!(Path::new(&t.cwd) == folder, here.contains(&t.id), "{}", t.cwd);
    }
}

// ---- FR-AG-11: the conversation with an agent goes on ----

const TALK: &str = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55";
const OTHER: &str = "0b54d7aa-1111-4222-8333-123456789abc";

/// What the agent's hook says: `id` is the conversation of `session`; "" for none.
fn talk(c: &mut Conn, session: u32, id: &str) {
    c.send(&Msg::Conversation { session, agent: "claude", id, pid: 0, started: 0 }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
}

impl Home {
    /// With zsh as the user's shell, and an agent in its PATH that says how it was started.
    fn with_agent() -> Home {
        use std::os::unix::fs::PermissionsExt;
        let mut h = Home::new("");
        h.shut_down();
        std::fs::write(h.dir.join(".zshrc"), format!("{NO_HISTORY}PS1='$ '; PATH=$HOME/bin:$PATH\n")).unwrap();
        std::fs::create_dir(h.dir.join("bin")).unwrap();
        let agent = "#!/bin/sh\necho \"agent: $*.\"\n[ -e \"$HOME/gone\" ] && { echo No conversation found; exit 1; }\nexec cat\n";
        std::fs::write(h.agent(), agent).unwrap();
        std::fs::set_permissions(h.agent(), std::fs::Permissions::from_mode(0o700)).unwrap();
        h.env.push(("SHELL".into(), "/bin/zsh".into()));
        h.start();
        h
    }

    fn agent(&self) -> PathBuf {
        self.dir.join("bin/claude")
    }
}

#[test]
fn a_conversation_cut_short_waits_on_the_line_of_the_new_shell() {
    // FR-AG-11, AT-12, D-1 and D-3: typed and not run; looked at and left, it is there again.
    let mut h = Home::with_agent();
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("claude\r");
    w.shows("agent: .");
    let mut c = h.conn(ClientKind::Ctl);
    talk(&mut c, id, TALK);
    assert!(!list(&mut c)[0].resumable, "the agent runs");
    w.quit();
    drop((w, c));
    h.shut_down();
    let line = format!("\n$ claude --resume {TALK}");
    let before = stamps(&h.folders()[0]);
    for _ in 0..2 {
        h.start();
        let mut w = Window::open(&h);
        let text = w.shows(&line);
        assert!(text.contains("agent: .") && text.contains("new shell"), "{text}");
        std::thread::sleep(Duration::from_millis(300));
        assert!(!w.text().contains("agent: --resume"), "nothing starts by itself");
        w.quit();
        drop(w);
        h.shut_down();
        assert_eq!(stamps(&h.folders()[0]), before, "looked at and left");
    }
    // Enter goes on with it.
    h.start();
    let mut w = Window::open(&h);
    w.shows(&line);
    w.type_in("\r");
    w.shows(&format!("agent: --resume {TALK}."));
    w.quit();
    drop(w);
    h.shut_down();
    // Cut short again before the agent said a word: offered again.
    h.start();
    let mut w = Window::open(&h);
    w.until("offered again", |w| w.text().trim_end().ends_with(line.trim_start()));
    // Something else first: then it is not typed any more, and is still there when asked for.
    w.type_in("\x15echo so$((1+1))mething\r");
    w.shows("\nso2mething");
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("a prompt", |w| w.text().contains("so2mething") && w.text().trim_end().ends_with("\n$"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(w.text().trim_end().ends_with("\n$"), "{}", w.text());
    let id = w.active;
    w.until("told of it", |w| w.tabs[0].resumable && w.tabs[0].conversation == TALK);
    // A word typed already goes: the line is this command.
    w.type_in("half");
    w.shows("$ half");
    w.send(&Msg::TabContinue { session: id, cols: 60, rows: 10 });
    w.until("on the line", |w| w.text().trim_end().ends_with(line.trim_start()));
}

#[test]
fn keys_typed_before_the_shell_is_ready_are_the_users_own() {
    let mut h = Home::with_agent();
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    let mut c = h.conn(ClientKind::Ctl);
    talk(&mut c, w.active, TALK);
    w.quit();
    drop((w, c));
    h.shut_down();
    std::fs::write(h.dir.join(".zshrc"), format!("{NO_HISTORY}PS1='$ '; sleep 1\n")).unwrap();
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    w.type_in("echo mi$((1+1))");
    w.shows("$ echo mi$((1+1))");
    std::thread::sleep(Duration::from_millis(400));
    assert!(!w.text().contains("--resume"), "{}", w.text());
    w.type_in("ne\r");
    w.shows("\nmi2ne");
    std::thread::sleep(Duration::from_millis(400));
    assert!(!w.text().contains("--resume"), "{}", w.text());
}

#[test]
fn a_shell_that_does_not_say_when_it_is_ready_is_given_nothing() {
    // The bash of macOS, sh: the command is a line of text above the prompt.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    let mut c = h.conn(ClientKind::Ctl);
    talk(&mut c, w.active, TALK);
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    std::thread::sleep(Duration::from_millis(300));
    let text = w.text();
    assert!(text.replace('\n', "").contains(&format!("──To continue: claude --resume {TALK}")), "{text}");
    assert_eq!(text.matches("--resume").count(), 1, "not on the line: {text}");
}

#[test]
fn a_tab_opened_with_the_agent_goes_on_with_enter() {
    // FR-AG-11, D-4: with its flags and without its first prompt.
    let mut h = Home::with_agent();
    let agent = h.agent().display().to_string();
    let mut c = h.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[&agent, "the first prompt", "--verbose"]);
    pin(&mut c, id, true).unwrap();
    let mut w = Window::open(&h);
    w.show(id);
    w.shows("agent: the first prompt --verbose.");
    talk(&mut c, id, TALK);
    let title = w.tabs.iter().find(|t| t.id == id).unwrap().title.clone();
    assert!(title.contains("the first prompt"), "{title}");
    w.quit();
    // The agent's last word: Ferma has ended it, and the tab is saved by then.
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let id = w.tabs.iter().find(|t| t.pinned).unwrap().id;
    w.show(id);
    let text = w.shows("to continue:");
    let one = text.replace('\n', "");
    assert!(one.contains("Press Enter to continue: ~/bin/claude --resume 3f2a9c1e… --verbose in "), "{text}");
    assert!(!text.contains(&format!("--resume {TALK}")), "nothing starts by itself");
    w.type_in("\r");
    let want = format!("agent: --resume {TALK} --verbose.");
    w.until("went on", |w| w.text().replace('\n', "").contains(&want));
    let mut c = h.conn(ClientKind::Ctl);
    let of = |c: &mut Conn| list(c).into_iter().find(|t| t.id == id).unwrap();
    assert_eq!(of(&mut c).title, title, "the tab is still that of its own command");
    // Restart Tab Command is a new conversation.
    c.send(&Msg::Kill { session: id }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
    // What the agent says as it is ended changes nothing.
    talk(&mut c, id, "");
    assert_eq!(of(&mut c).conversation, TALK);
    w.until("waits again", |w| w.text().replace('\n', "").trim_end().ends_with("--verbose in /private/tmp"));
    w.send(&Msg::TabRestart { session: id, cols: 60, rows: 10 });
    w.until("anew", |w| w.text().matches("agent: the first prompt --verbose.").count() >= 2);
    talk(&mut c, id, OTHER);
    wait_for("the new one", || list(&mut c).iter().any(|t| t.id == id && t.conversation == OTHER));
}

#[test]
fn a_conversation_that_is_not_there_any_more_is_forgotten() {
    // The agent keeps them for 30 days. Its answer stays; the next Enter runs the tab's command.
    let mut h = Home::with_agent();
    let agent = h.agent().display().to_string();
    let mut w = Window::open(&h);
    w.prompt();
    let shell = w.active;
    w.pin(shell, true).unwrap();
    let mut c = h.conn(ClientKind::Ctl);
    let own = new_session(&mut c, &[&agent, "go"]);
    pin(&mut c, own, true).unwrap();
    talk(&mut c, own, TALK);
    talk(&mut c, shell, OTHER);
    std::fs::write(h.dir.join("gone"), "").unwrap();
    w.quit();
    drop((w, c));
    h.shut_down();
    // The shell tells how its commands end (OSC 133). Written before it starts: a busy zsh read the
    // file while it was being written, and found it empty.
    let marks = "precmd() { print -n \"\\e]133;D;$?\\a\\e]133;A\\a\" }; preexec() { print -n '\\e]133;C\\a' }\n";
    std::fs::write(h.dir.join(".zshrc"), format!("{NO_HISTORY}PS1='$ '; PATH=$HOME/bin:$PATH\n{marks}")).unwrap();
    h.start();
    let mut w = Window::open(&h);
    let of = |w: &Window, talk: &str| w.tabs.iter().find(|t| t.conversation == talk).unwrap().id;
    let (own, shell) = (of(&w, TALK), of(&w, OTHER));
    w.show(own);
    w.shows("to continue:");
    w.type_in("\r");
    let text = w.shows("to run");
    assert!(text.contains("No conversation found") && !text.contains("to continue:"), "{text}");
    std::fs::remove_file(h.dir.join("gone")).unwrap();
    w.type_in("\r");
    w.shows("agent: go.");
    std::fs::write(h.dir.join("gone"), "").unwrap();
    w.show(shell);
    w.shows(&format!("$ claude --resume {OTHER}"));
    w.type_in("\r");
    w.shows("No conversation found");
    w.until("forgot it", |w| w.tabs.iter().any(|t| t.id == shell && t.conversation.is_empty()));
}

#[test]
fn only_a_number_the_agent_names_is_a_conversation_and_the_user_ends_it() {
    let mut h = Home::with_agent();
    let mut w = Window::open(&h);
    w.prompt();
    let id = w.active;
    w.pin(id, true).unwrap();
    let mut c = h.conn(ClientKind::Ctl);
    for bad in ["x", "$(touch /tmp/ferma-x)", "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b;ls;"] {
        talk(&mut c, id, bad);
        assert_eq!(list(&mut c)[0].conversation, "", "{bad}");
    }
    c.send(&Msg::Conversation { session: id, agent: "nobody", id: TALK, pid: 0, started: 0 }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
    assert_eq!(list(&mut c)[0].conversation, "");
    c.send(&Msg::Conversation { session: 999, agent: "claude", id: TALK, pid: 0, started: 0 }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Error { .. }));
    // Output cannot name one: there is no sequence for it. `/exit` and `/clear` end it.
    talk(&mut c, id, TALK);
    assert_eq!(list(&mut c)[0].conversation, TALK);
    talk(&mut c, id, "");
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!w.text().contains("--resume"), "{}", w.text());
    w.send(&Msg::TabContinue { session: w.active, cols: 60, rows: 10 });
    loop {
        if let Got::Error(e) = w.next() {
            assert!(e.contains("no conversation"), "{e}");
            break;
        }
    }
}

#[test]
fn a_conversation_is_of_the_tab_where_it_went_on_last() {
    // Two programs in one conversation lose messages. Also with the first tab asleep.
    let mut h = Home::with_agent();
    let mut w = Window::open(&h);
    w.prompt();
    let a = w.active;
    let b = w.tab();
    for t in [a, b] {
        w.pin(t, true).unwrap();
    }
    let mut c = h.conn(ClientKind::Ctl);
    let of = |c: &mut Conn| -> Vec<String> { list(c).into_iter().map(|t| t.conversation).collect() };
    talk(&mut c, a, TALK);
    talk(&mut c, b, TALK);
    assert_eq!(of(&mut c), ["", TALK]);
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.until("both", |w| w.tabs.len() == 2);
    let mut c = h.conn(ClientKind::Ctl);
    assert_eq!(of(&mut c), ["", TALK]);
    let n = w.tab();
    talk(&mut c, n, TALK);
    assert_eq!(of(&mut c), ["", "", TALK]);
}

#[test]
fn an_update_keeps_the_conversation() {
    // FR-SES-10: of a tab whose agent works, of one that waits for Enter and of one asleep.
    let mut h = Home::with_agent();
    let agent = h.agent().display().to_string();
    let mut c = h.conn(ClientKind::Ctl);
    let ids: Vec<u32> = (0..2).map(|_| new_session(&mut c, &[&agent])).collect();
    ids.iter().for_each(|&i| pin(&mut c, i, true).unwrap());
    talk(&mut c, ids[0], TALK);
    talk(&mut c, ids[1], OTHER);
    let mut w = Window::open(&h);
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let first = w.tabs.iter().find(|t| t.conversation == TALK).unwrap().id;
    w.show(first);
    w.shows("to continue:");
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut c = h.conn(ClientKind::Ctl);
    let mut now: Vec<(String, bool)> = list(&mut c).into_iter().map(|t| (t.conversation, t.resumable)).collect();
    now.retain(|t| !t.0.is_empty());
    now.sort();
    assert_eq!(now, [(OTHER.to_string(), true), (TALK.to_string(), true)]);
    let mut w = Window::open(&h);
    w.show(first);
    w.type_in("\r");
    w.shows(&format!("agent: --resume {TALK}."));
}

#[test]
fn a_tab_that_is_not_pinned_goes_on_when_the_agent_crashed() {
    let h = Home::with_agent();
    let mut c = h.conn(ClientKind::Ctl);
    let agent = h.agent().display().to_string();
    let id = new_session(&mut c, &[&agent, "go"]);
    let mut w = Window::open(&h);
    w.show(id);
    w.shows("agent: go.");
    talk(&mut c, id, TALK);
    let pid = w.tabs.iter().find(|t| t.id == id).unwrap().pid;
    Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap();
    w.until("ended", |w| w.tabs.iter().any(|t| t.id == id && t.status == Status::Exited && t.resumable));
    w.send(&Msg::TabContinue { session: id, cols: 60, rows: 10 });
    w.shows(&format!("agent: --resume {TALK}."));
    let new = w.active;
    assert!(new != id && !w.ids().contains(&id));
    assert_eq!(list(&mut c).iter().find(|t| t.id == new).unwrap().conversation, TALK);
    // Restarted later it is the command of the tab again.
    let pid = w.tabs.iter().find(|t| t.id == new).unwrap().pid;
    Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap();
    w.until("ended", |w| w.tabs.iter().any(|t| t.id == new && t.status == Status::Exited));
    w.send(&Msg::TabRestart { session: new, cols: 60, rows: 10 });
    w.shows("agent: go.");
}

#[test]
fn the_command_is_typed_into_sh_when_the_user_asks() {
    // It does not say when it takes a line, and the user sees that it does. /bin/sh runs as bash.
    let h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let mut c = h.conn(ClientKind::Ctl);
    talk(&mut c, w.active, TALK);
    w.until("told of it", |w| w.tabs[0].resumable);
    w.send(&Msg::TabContinue { session: w.active, cols: 60, rows: 10 });
    w.until("on the line", |w| w.text().replace('\n', "").contains(&format!("$ claude --resume {TALK}")));
    // Not into a program.
    for program in ["cat", "sh -c 'stty -icanon; exec cat'"] {
        w.type_in(&format!("\x15{program}\r"));
        w.until("told again", |w| !w.tabs[0].resumable);
        w.catch_up();
        w.go_on();
        w.refused("a program runs");
        w.type_in("\x03");
        wait_for("its prompt", || list(&mut c)[0].resumable);
    }
}

// ---- found by the review of FR-AG-11 ----

impl Home {
    /// Its shell is pinned, has the conversation `TALK`, and Ferma has quit.
    fn cut_short(config: &str) -> Home {
        let mut h = Home::with_agent();
        std::fs::write(h.dir.join("config.toml"), config).unwrap();
        let mut w = Window::open(&h);
        w.prompt();
        w.pin(w.active, true).unwrap();
        w.type_in("echo hi\r");
        w.shows("\nhi");
        talk(&mut h.conn(ClientKind::Ctl), w.active, TALK);
        w.quit();
        drop(w);
        h.shut_down();
        h
    }

    fn zshrc(&self, more: &str) {
        std::fs::write(self.dir.join(".zshrc"), format!("{NO_HISTORY}PS1='$ '; PATH=$HOME/bin:$PATH\n{more}\n"))
            .unwrap();
    }
}

impl Home {
    /// A bash that is not the one of macOS is given the command by itself. The same program here:
    /// a copy of it would not run.
    fn another_bash(&mut self) {
        let path = self.dir.join("bin/bash");
        std::os::unix::fs::symlink("/bin/bash", &path).unwrap();
        self.env.push(("SHELL".into(), path.display().to_string()));
    }

    /// Continue Conversation in the menu of the only tab, still asleep.
    fn go_on_asleep(&self) {
        let mut c = self.conn(ClientKind::Ctl);
        let session = list(&mut c)[0].id;
        c.send(&Msg::TabContinue { session, cols: 60, rows: 10 }).unwrap();
        assert!(!list(&mut c)[0].asleep);
    }
}

impl Window {
    fn go_on(&mut self) {
        let session = self.active;
        self.send(&Msg::TabContinue { session, cols: 60, rows: 10 });
    }

    /// The last line of the screen is `line`, and stays it.
    fn ends_with(&mut self, line: &str) {
        self.until(&format!("ended with {line:?}"), |w| w.text().trim_end().ends_with(line));
        self.catch_up();
        assert!(self.text().trim_end().ends_with(line), "no more {line:?}:\n{}", self.text());
    }

    /// Every frame of the next moment is read.
    fn catch_up(&mut self) {
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(60));
            self.rows(0, 0);
        }
    }

    fn refused(&mut self, why: &str) {
        loop {
            if let Got::Error(e) = self.next() {
                assert!(e.contains(why), "{e}");
                return;
            }
        }
    }
}

#[test]
fn an_agent_that_outlives_ferma_keeps_its_conversation() {
    // In tmux or screen it goes on: a second one in the same conversation would lose messages.
    let mut h = Home::cut_short("");
    let mut agent = Command::new("sleep").arg("60").spawn().unwrap();
    let (pid, started) = (agent.id() as i32, ferma_pty::process_started(agent.id() as i32).unwrap());
    h.start();
    let mut w = Window::open(&h);
    let id = w.active;
    let mut c = h.conn(ClientKind::Ctl);
    c.send(&Msg::Conversation { session: id, agent: "claude", id: TALK, pid, started }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
    assert!(!list(&mut c)[0].resumable);
    w.go_on();
    w.refused("still runs");
    w.type_in("\x15\r");
    w.quit();
    drop((w, c));
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.shows("The agent of this tab still runs outside Ferma.");
    w.prompt();
    assert!(!w.tabs[0].resumable && w.tabs[0].conversation == TALK, "{:?}", w.tabs);
    w.quit();
    drop(w);
    h.shut_down();
    agent.kill().unwrap();
    agent.wait().unwrap();
    h.start();
    Window::open(&h).ends_with(&format!("$ claude --resume {TALK}"));
}

#[test]
fn a_program_of_the_start_up_files_is_given_nothing() {
    // It may turn the paste mode on and read keys, as the editor of a shell does. Bash runs it in
    // its own group; what the shell itself asks for there is no line either.
    use std::os::unix::fs::PermissionsExt;
    let pick = "#!/bin/sh\nstty -icanon\nprintf '\\033[?2004hpick one: '\nread x\nstty icanon\necho \"got [$x]\"\n";
    for (shell, file, line) in [
        ("/bin/zsh", ".zshrc", "pick"),
        ("/bin/zsh", ".zshrc", "vared -p 'pick one: ' -c x; echo \"got [$x]\""),
        ("/bin/bash", ".bash_profile", "pick"),
        ("another bash", ".bash_profile", "pick"),
    ] {
        let mut h = Home::cut_short("");
        std::fs::write(h.dir.join("bin/pick"), pick).unwrap();
        std::fs::set_permissions(h.dir.join("bin/pick"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(h.dir.join(file), format!("{NO_HISTORY}PS1='$ '; PATH=$HOME/bin:$PATH\n{line}\n")).unwrap();
        match shell {
            "another bash" => h.another_bash(),
            _ => h.env.push(("SHELL".into(), shell.into())),
        }
        h.start();
        if shell == "/bin/bash" {
            // Only asked for is it typed there: from the menu of the tab, still asleep.
            h.go_on_asleep();
        }
        let mut w = Window::open(&h);
        w.ends_with("pick one:");
        if shell == "/bin/bash" {
            // Asked once more.
            w.go_on();
            w.ends_with("pick one:");
        }
        // Enter is not another command: the shell has not come to its prompt.
        w.type_in("\r");
        let text = w.shows("got [");
        assert!(text.contains("got []"), "{shell} {line}: {text}");
        w.ends_with(&format!("$ claude --resume {TALK}"));
    }
}

#[test]
fn the_command_is_not_the_answer_to_a_question() {
    // `read` of the shell itself: the same process, and no line of its own; with one key it reads
    // as an editor does.
    let mut h = Home::cut_short("");
    h.zshrc("");
    h.start();
    let mut w = Window::open(&h);
    w.shows(&format!("$ claude --resume {TALK}"));
    w.catch_up();
    for read in ["read -r 'x?Really? '", "read -k 1 'x?Really? '"] {
        w.type_in(&format!("\x15{read}; echo \"[$x]\"\r"));
        w.ends_with("Really?");
        w.until("told so", |w| !w.tabs[0].resumable);
        w.go_on();
        w.refused("a program runs");
        w.ends_with("Really?");
        w.type_in("\r");
        w.ends_with("\n$");
    }
}

#[test]
fn what_is_on_the_line_is_not_the_start_of_the_command() {
    // Keys that print nothing leave something there as well: history, a moved cursor, the command
    // mode of vi, a string that is not closed.
    let mut h = Home::cut_short("");
    h.zshrc("bindkey -v");
    h.start();
    let mut w = Window::open(&h);
    let line = format!("\n$ claude --resume {TALK}");
    w.ends_with(&line);
    for keys in ["\x1b[D", "\x1b[A", "git push\x1b", "\x15echo 'half\r"] {
        w.type_in(keys);
        std::thread::sleep(Duration::from_millis(700));
        w.go_on();
        w.ends_with(&line);
        w.type_in("\x03");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn only_the_agents_own_answer_forgets_the_conversation() {
    // `kill`, a crash: cut short once more. After Restart Tab Command as well.
    let h = Home::with_agent();
    let agent = h.agent().display().to_string();
    let mut c = h.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[&agent, "go"]);
    pin(&mut c, id, true).unwrap();
    let mut w = Window::open(&h);
    w.show(id);
    talk(&mut c, id, TALK);
    for (k, keys) in ["\r", "\r", ""].into_iter().enumerate() {
        w.until("running", |w| w.tabs.iter().any(|t| t.id == id && t.pid > 0));
        let pid = w.tabs.iter().find(|t| t.id == id).unwrap().pid;
        Command::new("kill").args([["-TERM", "-9"][k % 2], &pid.to_string()]).status().unwrap();
        w.until("ended", |w| w.tabs.iter().any(|t| t.id == id && t.pid == 0));
        w.shows("to continue:");
        assert_eq!(list(&mut c).iter().find(|t| t.id == id).unwrap().conversation, TALK);
        if keys.is_empty() {
            break;
        }
        match k {
            0 => w.type_in(keys),
            _ => w.send(&Msg::TabRestart { session: id, cols: 60, rows: 10 }),
        }
    }
    // It was not asked to go on: its error says nothing of the conversation.
    std::fs::write(h.dir.join("gone"), "").unwrap();
    w.type_in("\r");
    w.until("forgot it", |w| w.tabs.iter().any(|t| t.id == id && t.pid == 0 && t.conversation.is_empty()));
    std::fs::remove_file(h.dir.join("gone")).unwrap();
    talk_again(&mut w, &mut c, id);
    std::fs::write(h.dir.join("gone"), "").unwrap();
    w.send(&Msg::TabRestart { session: id, cols: 60, rows: 10 });
    w.until("ended with an error", |w| w.text().matches("No conversation found").count() >= 2);
    w.catch_up();
    assert_eq!(list(&mut c).iter().find(|t| t.id == id).unwrap().conversation, TALK);
}

/// The tab of the agent runs, has the conversation, went on with it once and was cut short.
fn talk_again(w: &mut Window, c: &mut Conn, id: u32) {
    for k in 0..2 {
        w.type_in("\r");
        w.until("running", |w| w.tabs.iter().any(|t| t.id == id && t.pid > 0));
        if k == 0 {
            talk(c, id, TALK);
        }
        w.catch_up();
        let pid = w.tabs.iter().find(|t| t.id == id).unwrap().pid;
        Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap();
        w.until("ended", |w| w.tabs.iter().any(|t| t.id == id && t.pid == 0));
    }
}

#[test]
fn an_update_keeps_what_the_shell_was_given_and_the_run() {
    // Declined after the update it is declined; the programs of the tabs are told of this run.
    let mut h = Home::cut_short("");
    h.start();
    let run = |h: &Home| Conn::connect(&h.socket()).unwrap().hello_run(ClientKind::Ctl).unwrap();
    let before = run(&h);
    Window::open(&h).ends_with(&format!("$ claude --resume {TALK}"));
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    assert_eq!(run(&h), before);
    let mut w = Window::open(&h);
    w.type_in("\x15echo so$((1+1))mething $FERMA_RUN\r");
    w.shows(&format!("\nso2mething {before}"));
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    assert_ne!(run(&h), before);
    let mut w = Window::open(&h);
    w.until("a prompt", |w| w.text().contains("so2mething") && w.text().trim_end().ends_with("\n$"));
    w.ends_with("\n$");
}

#[test]
fn a_tab_asleep_goes_on_from_its_menu_in_any_shell() {
    // sh says nothing of when it takes a line: asked for, the command is typed all the same.
    let mut h = Home::new("");
    let mut w = Window::open(&h);
    w.prompt();
    let sh = w.active;
    w.pin(sh, true).unwrap();
    talk(&mut h.conn(ClientKind::Ctl), sh, TALK);
    let other = w.tab();
    w.pin(other, true).unwrap();
    w.quit();
    drop(w);
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    let sh = w.tabs.iter().find(|t| t.conversation == TALK).unwrap().id;
    assert!(w.active != sh && w.tabs.iter().any(|t| t.id == sh && t.asleep && t.resumable), "{:?}", w.tabs);
    w.send(&Msg::TabContinue { session: sh, cols: 60, rows: 10 });
    w.until("awake", |w| w.tabs.iter().any(|t| t.id == sh && t.pid > 0));
    w.show(sh);
    w.until("on the line", |w| w.text().replace('\n', "").trim_end().ends_with(&format!("$ claude --resume {TALK}")));
}

/// What the hook of a real agent says: its process too.
fn talk_of(c: &mut Conn, session: u32, id: &str, pid: i32) {
    let started = ferma_pty::process_started(pid).unwrap();
    c.send(&Msg::Conversation { session, agent: "claude", id, pid, started }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
}

#[test]
fn an_agent_that_takes_its_time_to_end_is_no_living_one() {
    // Second round of the review: while it still ended, the tab was told to begin anew, and Enter
    // sent the first prompt a second time.
    let mut h = Home::with_agent();
    // Two hang-ups come, from fermad and from the terminal that closes: the second one is not to
    // end its `sleep`.
    let slow = "#!/bin/sh\ntrap \"trap '' HUP TERM; sleep 1.5; exit 0\" HUP TERM\necho \"agent: $*.\"\nwhile :; do sleep 0.1; done\n";
    std::fs::write(h.agent(), slow).unwrap();
    h.args = vec!["--idle-after".into(), "0.1".into(), "--kill-grace".into(), "3".into()];
    h.shut_down();
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    let shell = w.active;
    w.pin(shell, true).unwrap();
    let mut c = h.conn(ClientKind::Ctl);
    let agent = h.agent().display().to_string();
    let own = new_session(&mut c, &[&agent, "go"]);
    pin(&mut c, own, true).unwrap();
    let pid_of = |c: &mut Conn, id: u32| list(c).into_iter().find(|t| t.id == id).unwrap().pid;
    w.show(own);
    w.shows("agent: go.");
    let pid = pid_of(&mut c, own);
    talk_of(&mut c, own, TALK, pid);
    c.send(&Msg::Kill { session: own }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
    w.shows("to continue:");
    assert!(alive(pid) && list(&mut c).iter().any(|t| t.id == own && t.resumable));
    w.type_in("\r");
    w.until("went on", |w| w.text().replace('\n', "").contains(&format!("agent: --resume {TALK}.")));
    // Cmd+Q and Ferma again at once, with the agent of the shell as slow.
    w.show(shell);
    w.type_in("claude\r");
    w.shows("agent: .");
    let in_front = |h: &Home| {
        let shell = list(&mut h.conn(ClientKind::Ctl)).into_iter().find(|t| t.id == shell).unwrap().pid;
        ferma_pty::session_members(shell).into_iter().find(|m| m.1 == m.0 && m.0 != shell).unwrap().0
    };
    let inner = in_front(&h);
    talk_of(&mut c, shell, OTHER, inner);
    let outer = pid_of(&mut c, own);
    talk_of(&mut c, own, TALK, outer);
    w.quit();
    drop((w, c));
    let mut w = Window::open(&h);
    assert!(alive(inner) && alive(outer), "both still end");
    w.show(own);
    w.shows("to continue:");
    w.show(shell);
    w.ends_with(&format!("$ claude --resume {OTHER}"));
    assert!(!w.text().contains("still runs"));
    // fermad is killed: its tabs hang up, and the next one is there before they have ended.
    w.type_in("\r");
    w.shows(&format!("agent: --resume {OTHER}."));
    let inner = in_front(&h);
    talk_of(&mut h.conn(ClientKind::Ctl), shell, OTHER, inner);
    // The list of tabs is on disk by then, with whatever it says of the agent.
    std::thread::sleep(Duration::from_millis(1500));
    drop(w);
    h.kill9();
    h.start();
    let mut w = Window::open(&h);
    let shell = w.tabs.iter().find(|t| t.conversation == OTHER).unwrap().id;
    w.show(shell);
    w.shows("new shell");
    assert!(alive(inner), "it still ends");
    w.ends_with(&format!("$ claude --resume {OTHER}"));
}

#[test]
fn asked_for_at_a_silent_prompt_the_command_comes_at_once() {
    // Second round: the shell waits already and prints nothing more. A background job of the
    // start-up files is in the group of bash for good; `exec zsh` takes the marks away.
    let mut h = Home::cut_short("");
    h.zshrc("precmd_functions=()");
    h.start();
    let mut w = Window::open(&h);
    w.shows("new shell");
    w.prompt();
    w.catch_up();
    assert!(w.text().trim_end().ends_with("\n$"), "by itself only at a sure prompt: {}", w.text());
    w.go_on();
    w.ends_with(&format!("$ claude --resume {TALK}"));
    w.quit();
    drop(w);
    h.shut_down();
    std::fs::write(h.dir.join(".bash_profile"), "PS1='$ '; sleep 300 &\n").unwrap();
    h.env.push(("SHELL".into(), "/bin/bash".into()));
    h.start();
    let mut w = Window::open(&h);
    w.shows("To continue:");
    w.prompt();
    w.catch_up();
    w.go_on();
    w.ends_with(&format!("$ claude --resume {TALK}"));
    w.type_in("\x15exec /bin/zsh -f\r");
    w.until("another shell", |w| w.text().trim_end().ends_with('%'));
    w.go_on();
    w.until("on its line", |w| w.text().replace('\n', "").ends_with(&format!("% claude --resume {TALK}")));
}

#[test]
fn a_shell_replaced_in_a_live_tab_still_takes_the_command() {
    // `exec zsh` after a change of .zshrc: the command that took the place of the shell never ends
    // by its marks.
    let h = Home::with_agent();
    let mut w = Window::open(&h);
    w.prompt();
    talk(&mut h.conn(ClientKind::Ctl), w.active, TALK);
    w.type_in("exec zsh\r");
    w.until("a new prompt", |w| w.text().matches('$').count() >= 2);
    w.catch_up();
    w.go_on();
    w.ends_with(&format!("$ claude --resume {TALK}"));
    w.type_in("x\x1b[D");
    w.catch_up();
    w.go_on();
    w.ends_with(&format!("\n$ claude --resume {TALK}"));
}

#[test]
fn the_state_of_a_tab_tells_its_conversation_when_the_list_is_older() {
    // NFR-REL-8: fermad is killed after a tab was saved and before the list of tabs was.
    let mut h = Home::with_agent();
    let mut w = Window::open(&h);
    w.prompt();
    w.pin(w.active, true).unwrap();
    wait_for("the list", || h.list_exists());
    std::thread::sleep(Duration::from_millis(1500));
    let list = std::fs::read(h.list_file()).unwrap();
    talk(&mut h.conn(ClientKind::Ctl), w.active, TALK);
    w.type_in("echo hi\r");
    w.shows("\nhi");
    w.quit();
    drop(w);
    h.kill9();
    std::fs::write(h.list_file(), list).unwrap();
    h.start();
    Window::open(&h).ends_with(&format!("$ claude --resume {TALK}"));
}

#[test]
fn a_background_job_of_the_start_up_files_holds_nothing_up() {
    // Second round: it stays in the group of bash for good, and the command never came, asked for
    // or not. It is given no input (/dev/null), as a program that waits for the user is.
    for another in [false, true] {
        let mut h = Home::cut_short("");
        std::fs::write(h.dir.join(".bash_profile"), "PS1='$ '; sleep 300 &\n(sleep 300 &)\n").unwrap();
        h.env.push(("SHELL".into(), "/bin/bash".into()));
        if another {
            h.another_bash();
        }
        h.start();
        if !another {
            h.go_on_asleep();
        }
        Window::open(&h).ends_with(&format!("$ claude --resume {TALK}"));
    }
}

#[test]
fn a_shell_slow_to_answer_ctrl_c_still_gets_the_command() {
    // Found while the second round was run again: fish was busy for longer than the wait, and the
    // command the user had asked for was dropped without a word.
    let mut h = Home::cut_short("");
    let slow = "TRAPINT() { stty icanon; sleep 1; stty -icanon; return 1 }";
    h.zshrc(slow);
    h.start();
    let mut w = Window::open(&h);
    w.shows(&format!("$ claude --resume {TALK}"));
    w.type_in("x");
    w.catch_up();
    w.go_on();
    w.until("on a new line", |w| w.text().matches("$ claude --resume").count() == 2);
    w.ends_with(&format!("\n$ claude --resume {TALK}"));
}

#[test]
fn a_shell_that_told_of_its_prompt_once_is_believed_after_ctrl_c() {
    // As fish does: it says where its prompt is, and not again when Ctrl+C clears the line. On its
    // first start a program of its own works beside it for a while.
    let mut h = Home::cut_short("");
    let once = "PROMPT_COMMAND='[ -n \"$M\" ] || { M=1; printf \"\\033]133;A\\007\"; }'";
    let rc = format!("exec 3<&0; PS1='$ '; {once}; sleep 300 <&3 &\n");
    std::fs::write(h.dir.join(".bash_profile"), rc).unwrap();
    h.env.push(("SHELL".into(), "/bin/bash".into()));
    h.start();
    let mut w = Window::open(&h);
    w.shows("To continue:");
    w.prompt();
    w.type_in("echo abc");
    w.ends_with("$ echo abc");
    w.go_on();
    w.ends_with(&format!("$ claude --resume {TALK}"));
}

#[test]
fn a_program_gone_without_a_word_holds_nothing_up() {
    // A job that was just put in the background still has the terminal for a moment. The prompt came
    // within it and nothing after: the command never did.
    let mut h = Home::cut_short("");
    std::fs::write(h.dir.join(".bash_profile"), "exec 3<&0; PS1='$ '; sleep 0.5 <&3 &\n").unwrap();
    h.another_bash();
    h.env.push(("FERMA_TEST_ANSWER_MS".into(), "1500".into()));
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    w.ends_with(&format!("$ claude --resume {TALK}"));
}

#[test]
fn a_shell_without_marks_has_the_time_to_drop_its_line() {
    // Second round: what it still printed of the last keys was taken for its answer to Ctrl+C, and
    // fish read the command before the signal: `echo abcclaude --resume …`.
    let mut h = Home::cut_short("");
    h.env.push(("SHELL".into(), "/bin/bash".into()));
    std::fs::write(h.dir.join(".bash_profile"), "PS1='$ '\n").unwrap();
    h.start();
    let mut w = Window::open(&h);
    w.shows("To continue:");
    w.prompt();
    w.type_in("echo abc");
    let asked = Instant::now();
    w.go_on();
    w.until("on the line", |w| w.text().trim_end().ends_with(&format!("$ claude --resume {TALK}")));
    assert!(asked.elapsed() >= Duration::from_millis(150), "{:?}", asked.elapsed());
    assert!(!w.text().contains("abcclaude"), "{}", w.text());
}

// ---- found by the third review of FR-AG-11 ----

/// The program in front of the shell of the only tab.
fn in_front_of(h: &Home) -> i32 {
    let shell = list(&mut h.conn(ClientKind::Ctl))[0].pid;
    let mut found = 0;
    wait_for("a program in front", || {
        found = ferma_pty::session_members(shell).into_iter().find(|m| m.0 != shell).map_or(0, |m| m.0);
        found != 0
    });
    found
}

#[test]
fn another_command_that_fails_does_not_forget_the_conversation() {
    // Only the answer of the agent itself does; here it was killed, and the next command ended
    // with the same code. Without marks the code of the shell is not its answer either.
    for config in ["", "shell_integration = false\n"] {
        let mut h = Home::cut_short(config);
        h.start();
        let mut w = Window::open(&h);
        w.shows(&format!("$ claude --resume {TALK}"));
        w.type_in("\r");
        w.shows(&format!("agent: --resume {TALK}."));
        Command::new("kill").arg(in_front_of(&h).to_string()).status().unwrap();
        w.until("a prompt", |w| w.text().trim_end().ends_with("\n$"));
        w.type_in("false\r");
        w.until("another", |w| w.text().trim_end().ends_with("$ false\n$"));
        w.catch_up();
        assert_eq!(w.tabs[0].conversation, TALK, "{config}");
        w.type_in("exit 1\r");
        w.shows("Enter");
        w.catch_up();
        assert_eq!(w.tabs[0].conversation, TALK, "{config}");
    }
}

#[test]
fn the_hint_says_what_enter_does_when_the_conversation_went_elsewhere() {
    // It promised to go on, and Enter sent the first prompt a second time.
    let h = Home::with_agent();
    let agent = h.agent().display().to_string();
    let mut w = Window::open(&h);
    w.prompt();
    let mut c = h.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &[&agent, "go"]);
    pin(&mut c, id, true).unwrap();
    w.show(id);
    w.shows("agent: go.");
    talk(&mut c, id, TALK);
    let pid = list(&mut c).iter().find(|t| t.id == id).unwrap().pid;
    Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap();
    w.shows("to continue:");
    let other = new_session(&mut c, &["/bin/sh"]);
    talk(&mut c, other, TALK);
    let text = w.shows("to run");
    assert!(!text.contains("to continue:") && text.matches("Press Enter").count() == 1, "{text}");
}

#[test]
fn enter_pressed_twice_runs_nothing() {
    // The command came between two presses, and the second one ran it unseen.
    let mut h = Home::cut_short("");
    h.zshrc("sleep 0.6");
    // A slow machine presses late: the real pause would be over.
    h.env.push(("FERMA_TEST_HAND_MS".into(), "3000".into()));
    h.start();
    let mut w = Window::open(&h);
    for _ in 0..9 {
        w.type_in("\r");
        std::thread::sleep(Duration::from_millis(130));
    }
    w.ends_with(&format!("$ claude --resume {TALK}"));
    assert!(!w.text().contains("agent:"), "{}", w.text());
    // Seen, it runs at once.
    w.type_in("\r");
    w.shows(&format!("agent: --resume {TALK}."));
}

#[test]
fn what_was_typed_ahead_is_not_the_start_of_the_command() {
    // While a command runs; behind another line typed ahead, which is on the prompt before
    // (review, round 4); while the start-up files run.
    for (rc, first, ahead) in [
        ("", "\x15sleep 2\r", &["git push "][..]),
        ("", "\x15sleep 2\r", &["true\r", "git push "]),
        ("sleep 1", "", &["git push "]),
    ] {
        let mut h = Home::cut_short("");
        h.zshrc(rc);
        h.start();
        let mut w = Window::open(&h);
        if !first.is_empty() {
            w.shows(&format!("$ claude --resume {TALK}"));
            w.type_in(first);
            // Typed ahead is what comes while the command runs: the shell of a busy machine takes
            // its time to start it.
            let mut c = h.conn(ClientKind::Ctl);
            wait_for("the command to run", || list(&mut c)[0].title.ends_with("sleep"));
            w.catch_up();
        }
        ahead.iter().for_each(|a| w.type_in(a));
        w.until("the prompt with it", |w| w.text().trim_end().ends_with("$ git push"));
        w.catch_up();
        w.go_on();
        w.ends_with(&format!("\n$ claude --resume {TALK}"));
    }
}

#[test]
fn what_was_typed_before_a_command_began_is_not_the_start_of_the_next() {
    // Between Enter and the start of the command: a shell with hooks of its own, or a busy Mac,
    // takes a moment. The text was taken for that of the line that had just gone, forgotten at the
    // next prompt, and there the command came behind it: `git push claude --resume …`.
    for (first, shown, then) in [
        ("\x15true\r", "", "git push "),
        // In one piece with the Enter.
        ("\x15true\rgit push ", "", ""),
        // Behind a line that was typed ahead and has its prompt now.
        ("\x15sleep 1\rtrue\r", "\n$ true", "git push "),
    ] {
        let mut h = Home::cut_short("");
        h.zshrc("preexec() { sleep 0.7 }");
        h.start();
        let mut w = Window::open(&h);
        w.shows(&format!("$ claude --resume {TALK}"));
        w.type_in(first);
        if !shown.is_empty() {
            w.until("the line before it", |w| w.text().trim_end().ends_with(shown));
        }
        if !then.is_empty() {
            std::thread::sleep(Duration::from_millis(150));
            w.type_in(then);
        }
        w.until("the prompt with it", |w| w.text().trim_end().ends_with("\n$ git push"));
        w.catch_up();
        w.go_on();
        w.ends_with(&format!("\n$ claude --resume {TALK}"));
    }
}

#[test]
fn what_was_typed_ahead_is_remembered_across_an_update() {
    // FR-SES-10: the fermad that took the tab over knew nothing of it.
    let mut h = Home::cut_short("");
    h.start();
    let mut w = Window::open(&h);
    w.shows(&format!("$ claude --resume {TALK}"));
    w.type_in("\x15sleep 3\r");
    let mut c = h.conn(ClientKind::Ctl);
    wait_for("the command to run", || list(&mut c)[0].title.ends_with("sleep"));
    w.type_in("git push ");
    w.catch_up();
    let window = w.id;
    drop((w, c));
    ferma_client::upgrade(&h.socket(), Path::new(env!("CARGO_BIN_EXE_fermad"))).expect("the hand-over");
    let mut w = Window::blank(&h);
    w.attach(window);
    w.until("the prompt with it", |w| w.text().trim_end().ends_with("\n$ git push"));
    w.catch_up();
    w.go_on();
    w.ends_with(&format!("\n$ claude --resume {TALK}"));
}

#[test]
fn a_line_known_to_be_empty_gets_the_command_at_once() {
    // Not behind an empty prompt more, which Ctrl+C would leave: the keys went to a program that
    // reads them, or the user dropped the line.
    for (keys, end) in [("\x15read -sk1\r", "x"), ("\x15git push", "\x03")] {
        let mut h = Home::cut_short("");
        h.start();
        let mut w = Window::open(&h);
        w.shows(&format!("$ claude --resume {TALK}"));
        w.type_in(keys);
        let mut c = h.conn(ClientKind::Ctl);
        wait_for("it on the screen", || list(&mut c)[0].pid > 0);
        w.catch_up();
        w.type_in(end);
        w.until("an empty prompt", |w| w.text().trim_end().ends_with("\n$"));
        w.catch_up();
        let before = w.text().matches("\n$").count();
        w.go_on();
        w.ends_with(&format!("\n$ claude --resume {TALK}"));
        assert_eq!(w.text().matches("\n$").count(), before, "{}", w.text());
    }
}

#[test]
fn a_prompt_drawn_before_the_shell_is_ready_is_no_program() {
    // Review, round 4: powerlevel10k draws its prompt at once and reads keys one by one while the
    // rest of .zshrc runs. Continue Conversation refused, and the command came all the same.
    let mut h = Home::cut_short("");
    h.zshrc("stty -icanon; print -n 'instant> '; sleep 1; stty icanon; print");
    h.start();
    let mut w = Window::open(&h);
    w.shows("instant>");
    w.catch_up();
    w.go_on();
    while !w.text().trim_end().ends_with(&format!("$ claude --resume {TALK}")) {
        if let Got::Error(e) = w.next() {
            panic!("refused: {e}");
        }
    }
}

#[test]
fn asked_for_in_vain_it_says_so() {
    // The second one of a pipe in the background looks like a program that waits for the user.
    let mut h = Home::cut_short("");
    std::fs::write(h.dir.join(".bash_profile"), "PS1='$ '; tail -f /dev/null | cat >/dev/null &\n").unwrap();
    h.another_bash();
    h.start();
    let mut w = Window::open(&h);
    w.prompt();
    w.catch_up();
    w.go_on();
    w.refused("a program runs in this tab");
}

#[test]
fn a_new_shell_after_the_old_one_is_given_the_conversation_too() {
    // `fermactl kill` of the tab on the screen, then Enter: the same as to leave it and come back.
    let mut h = Home::cut_short("");
    h.env.push(("FERMA_TEST_HAND_MS".into(), "3000".into()));
    h.start();
    let mut w = Window::open(&h);
    w.shows(&format!("$ claude --resume {TALK}"));
    let mut c = h.conn(ClientKind::Ctl);
    c.send(&Msg::Kill { session: w.active }).unwrap();
    while !matches!(c.recv().unwrap(), Msg::Done) {}
    w.shows("for a new shell");
    w.type_in("\r");
    // Time enough for a quick shell, not for a hand that presses twice.
    std::thread::sleep(Duration::from_millis(350));
    w.type_in("\r");
    // The first one is of the old shell.
    w.until("the second one", |w| w.text().matches("$ claude --resume").count() == 2);
    w.ends_with(&format!("$ claude --resume {TALK}"));
    assert!(!w.text().contains("agent:") && !w.text().contains("for a new shell"), "{}", w.text());
}

#[test]
fn text_sent_to_a_tab_without_a_program_is_refused() {
    // Review: `fermactl send` to one succeeded and the text was lost; with Enter in it a shell
    // started and the command still did not run.
    let h = Home::new("");
    let mut w = Window::open(&h);
    let id = w.active;
    w.pin(id, true).unwrap();
    w.type_in("true; exit\r");
    w.until("slept", |w| w.tabs.len() == 1 && w.tabs[0].asleep);
    let mut c = h.conn(ClientKind::Ctl);
    for bytes in [&b"make"[..], b"make\r"] {
        c.send(&Msg::Input { session: id, bytes }).unwrap();
        let Msg::Error { text } = c.recv().unwrap() else { panic!("taken in silence") };
        assert!(text.contains("no program running"), "{text}");
    }
    assert!(list(&mut c).iter().any(|r| r.id == id && r.asleep), "nothing started");
}
