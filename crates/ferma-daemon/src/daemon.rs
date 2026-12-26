//! The event loop of fermad (docs/architecture.md, section 4).

use std::io::{self, Write};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use mio::net::{UnixListener, UnixStream};
use mio::unix::SourceFd;
use mio::{Events, Interest, Poll, Token};
use signal_hook::consts::{SIGCHLD, SIGHUP, SIGINT, SIGTERM};
use signal_hook_mio::v1_0::Signals;

use ferma_core::{CursorView, Event as CoreEvent, Modes, NoScrollback, Terminal};
use ferma_history::{Budgets, Worker};
use ferma_proto::{
    Agent, ClientKind, DoingStep, Event, FrameReader, Limits, ListBuf, Msg, Progress, Refused, STOPPING, Span, Status,
    TableMark, VERSION, ViewInfo, encode_screen,
};

use crate::prompt;
use crate::session::{NewSession, Session, Source};
use crate::talk::{Offer, Talk};
use ferma_config::NewDir;

const LISTENER: Token = Token(0);
const SIGNALS: Token = Token(1);
/// The history thread finished a write, or the system is short of memory.
const WAKER: Token = Token(2);
/// FR-WIN-6: the HEAD of a repository changed: a tab there is on another branch.
const HEADS: Token = Token(3);

static MEMORY_PRESSURE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const SESSION_BASE: usize = 1 << 20;
const CLIENT_BASE: usize = 2 << 20;

/// Read at most this much from one PTY per loop iteration (section 4.2, NFR-PERF-6).
const READ_BUDGET: usize = 64 * 1024;
/// A client that does not read its socket is dropped past this much queued output.
const MAX_CLIENT_BACKLOG: usize = 64 * 1024 * 1024;
/// Input queued for a PTY that does not read (a stuck program); more is refused.
const MAX_WRITE_QUEUE: usize = 128 * 1024 * 1024;
/// Terminal replies (DA, DSR, OSC 10/11) are dropped while this much input waits:
/// a program that floods queries and never reads its input cannot grow memory.
const MAX_REPLY_QUEUE: usize = 1024 * 1024;
/// Events that only matter as their latest value (bell, title, clipboard,
/// notification) are not sent to a window this far behind; it would only fall
/// further behind and be dropped.
const LOSSY_BACKLOG: usize = 1024 * 1024;
/// FR-TAB-17: the windows are told the progress of a tab at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// FR-AG-12: the same for what an agent is doing: a call a millisecond does not wake the window
/// as often.
const DOING_EVERY: Duration = Duration::from_millis(100);
/// FR-AG-13: what a working agent tells of itself is read at most this often while its tab
/// prints; a hook that starts or ends a turn reads it a moment after: its status line runs 300 ms
/// after its message.
const AGENT_INFO_EVERY: Duration = Duration::from_secs(10);
const AGENT_INFO_AFTER: Duration = Duration::from_secs(1);
/// Hooks a moment apart put that read off, but not past this after the first of them.
const AGENT_INFO_LATEST: Duration = Duration::from_secs(3);
/// FR-AG-13: limits no agent has told again for so long are said with their time: the account may have
/// been used elsewhere since, or its limits reset early.
const LIMITS_OLD: Duration = Duration::from_secs(15 * 60);
/// Synchronized output (mode 2026) holds frames at most this long.
const SYNC_LIMIT: Duration = Duration::from_millis(150);
/// Output right after input is treated as echo, not as work (status heuristic).
const ECHO_WINDOW: Duration = Duration::from_millis(150);
/// FR-WIN-6: a command's mark comes before its process (the shell prints it, then forks):
/// its name is looked for this long after, and once more later.
const NAME_AFTER: Duration = Duration::from_millis(50);
const NAME_RETRY: Duration = Duration::from_millis(500);

#[derive(Clone, Debug)]
pub struct Settings {
    pub socket: PathBuf,
    /// Grace periods of FR-SES-4.
    pub kill_grace: Duration,
    /// Silence after which a session counts as idle (FR-AG-2).
    pub idle_after: Duration,
    pub history_rows: usize,
    /// FR-HIS-3 budgets of one session and the warm budget of all sessions.
    pub budgets: Budgets,
    pub warm_total: usize,
    pub cold_total: u64,
    /// Where cold history goes (docs/architecture.md, section 8); None keeps it in memory.
    pub history_root: Option<PathBuf>,
    /// Where pinned tabs are kept between runs (FR-HIS-9); None: no tab can be pinned.
    pub pinned_root: Option<PathBuf>,
    /// Exit when nothing is connected and no session runs (FR-SES-7).
    pub exit_when_unused: bool,
    pub default_command: Vec<String>,
    /// FR-HIS-8: the default shell of new sessions marks its prompts (ADR-0016).
    pub shell_integration: bool,
    /// Text, background and cursor colours of the theme, reported for OSC 10/11/12 (FR-VT-6).
    pub colors: [[u8; 3]; 3],
    /// Set on the command line: a settings reload leaves them as they are.
    pub pinned_idle_after: bool,
    pub pinned_kill_grace: bool,
    /// The settings file as last applied: a wrong value on reload keeps its value from here.
    pub config: ferma_config::Config,
    /// The system appearance the window reported, for theme = "system" (FR-CFG-4).
    pub system_dark: bool,
    /// The descriptor holding the daemon lock: kept across a hand-over (FR-SES-10).
    pub lock_fd: Option<std::os::fd::RawFd>,
    /// The command line, given again to the fermad a hand-over starts.
    pub args: Vec<String>,
}

impl Settings {
    /// Takes everything the settings file sets (FR-CFG-1, FR-CFG-3). History budgets of
    /// one session and the default command apply to sessions started afterwards.
    pub fn apply_config(&mut self, c: &ferma_config::Config) {
        if !self.pinned_kill_grace {
            self.kill_grace = Duration::from_secs_f64(c.kill_grace);
        }
        if !self.pinned_idle_after {
            self.idle_after = Duration::from_secs_f64(c.idle_after);
        }
        self.history_rows = c.history_rows;
        self.budgets = Budgets { warm: c.warm_bytes, cold: c.cold_bytes, disk: c.history_disk };
        self.warm_total = c.warm_total_bytes;
        self.cold_total = c.cold_total_bytes;
        self.default_command = c.command.clone();
        self.shell_integration = c.shell_integration;
        self.colors = c.resolved(self.system_dark).terminal_colors();
        self.config = c.clone();
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            socket: PathBuf::new(),
            kill_grace: Duration::from_secs(3),
            idle_after: Duration::from_secs(5),
            history_rows: 2000,
            budgets: Budgets::default(),
            warm_total: 64 << 20,
            cold_total: 10 << 30,
            history_root: ferma_history::default_root(),
            pinned_root: None,
            exit_when_unused: true,
            default_command: Vec::new(),
            shell_integration: true,
            colors: {
                let c = ferma_core::Config::default();
                [c.foreground, c.background, c.cursor]
            },
            pinned_idle_after: false,
            pinned_kill_grace: false,
            config: ferma_config::Config::default(),
            system_dark: true,
            lock_fd: None,
            args: Vec::new(),
        }
    }
}

struct Client {
    stream: UnixStream,
    reader: FrameReader,
    out: Vec<u8>,
    sent: usize,
    write_registered: bool,
    kind: Option<ClientKind>,
    /// Session shown in this client.
    view: Option<u32>,
    credit: bool,
    need_full: bool,
    changed: bool,
    dirty: Vec<bool>,
    /// The cursor and the view as the last update told them: an update that would say the same
    /// and has no rows is not sent, the window would draw a frame for it (NFR-IDLE-3).
    told: Option<(CursorView, ViewInfo)>,
    mark: TableMark,
    offset: usize,
    /// Screen size of the last update sent; another size needs a full update.
    size: (usize, usize),
    /// The last update came from the scratch screen of deep history.
    deep: bool,
    /// Absolute number of the row under the screen when the last update was sent:
    /// a scrolled-back view moves with new output to stay on the same rows (FR-HIS-1).
    bottom: u64,
    closing: bool,
    /// The tab list changed since the last `WindowState` this window got.
    state_pending: bool,
    /// The last `TabsAsked` of this window (FR-TAB-4), and whether the message before it was answered
    /// with an error or a question.
    asked: u32,
    refused: bool,
    /// The tab group this window client shows (FR-WIN-4).
    window: Option<u32>,
    /// The window attached: after its tab list it hears what the histories of its tabs still
    /// have to say (NFR-REL-5).
    notices_pending: bool,
    /// The window is hidden (Detach, WindowBind): a tab activated in its group is not
    /// shown to it nor marked seen (FR-TAB-13, NFR-IDLE-3).
    hidden: bool,
    /// It was told that its tabs ended: it closes (FR-WIN-3).
    leaving: bool,
    /// The window's search through the history of the session it shows (FR-HIS-6).
    search: Option<crate::search::Search>,
    /// FR-HIS-7: the window's save of a history into a file, while it runs.
    save: Option<crate::save::Save>,
}

/// The tabs of one window, in order, and the one in front.
struct TabWindow {
    id: u32,
    tabs: Vec<u32>,
    active: u32,
    /// The window client showing it; None until the app opens a window for it.
    client: Option<usize>,
    /// Where it is on the screen, as the window last said.
    frame: ferma_proto::Frame,
    /// The group of the quick terminal (FR-TAB-19); one at most.
    quick: bool,
    /// When it was used last: the greater, the later.
    used: u64,
}

impl Client {
    fn new(stream: UnixStream) -> Client {
        Client {
            stream,
            reader: FrameReader::default(),
            out: Vec::new(),
            sent: 0,
            write_registered: false,
            kind: None,
            view: None,
            credit: false,
            need_full: false,
            changed: false,
            dirty: Vec::new(),
            told: None,
            mark: TableMark::default(),
            offset: 0,
            size: (0, 0),
            bottom: 0,
            deep: false,
            closing: false,
            state_pending: false,
            asked: 0,
            refused: false,
            window: None,
            notices_pending: false,
            hidden: false,
            leaving: false,
            search: None,
            save: None,
        }
    }

    fn is_window(&self) -> bool {
        self.kind == Some(ClientKind::Window)
    }

    fn send(&mut self, m: &Msg<'_>) {
        m.encode(&mut self.out);
    }

    fn show(&mut self, session: Option<u32>) {
        // A search goes with the session it searched.
        if self.search.as_ref().is_some_and(|s| Some(s.session) != session) {
            self.search = None;
        }
        self.view = session;
        self.need_full = true;
        self.credit = true;
        self.offset = 0;
        self.mark.reset();
    }
}

#[derive(Default)]
struct Counters {
    wakeups: u64,
    bytes_read: u64,
    frames: u64,
    frame_bytes: u64,
    sessions_started: u64,
    panics: u64,
    /// FR-AG-13: the files of agents read.
    agent_files: u64,
}

/// FR-TAB-3: a tab the user closed, as Reopen Closed Tab brings it back.
struct Closed {
    window: u32,
    index: usize,
    cwd: PathBuf,
    argv: Vec<String>,
    name: String,
    muted: bool,
}

impl Closed {
    /// What it holds, with the room each argument takes besides its text.
    fn bytes(&self) -> usize {
        let header = std::mem::size_of::<String>();
        self.cwd.as_os_str().len() + self.name.len() + self.argv.iter().map(|a| a.len() + header).sum::<usize>()
    }
}

/// FR-HIS-8: the agent's last answer kept a session, at most (its start).
const TURN_BYTES: usize = 256 * 1024;

/// Closed tabs kept for Reopen Closed Tab: so many, and so many bytes of what they ran.
const CLOSED_KEPT: usize = 10;
const CLOSED_BYTES: usize = 64 * 1024;

pub struct Daemon {
    poll: Poll,
    listener: UnixListener,
    signals: Signals,
    worker: Worker,
    waker: std::sync::Arc<mio::Waker>,
    /// FR-WIN-6: the HEAD files of the repositories the sessions are in.
    heads: crate::place::Heads,
    /// FR-AG-13: the thread that reads what agents tell of themselves, once one is asked for; and
    /// the limits of the account, as the latest of them told.
    agent_reader: Option<crate::agent_info::Reader>,
    limits: Limits,
    /// When the file was written that told them, in Unix milliseconds.
    limits_at: u64,
    /// What the windows know of their age (`limits_known_since`).
    limits_as_of: u64,
    /// FR-AG-19: what the command of the user's is to be told of all agents.
    mac: Mac,
    /// The tab the user came to last, in any window.
    came_to: u32,
    sessions: Vec<Option<Session>>,
    clients: Vec<Option<Client>>,
    /// Tabs of the window in order (FR-TAB-9).
    /// Tab groups, one per window of the app (FR-WIN-4); they outlive the window
    /// clients, so a restarted app shows every window again (FR-TAB-9).
    windows: Vec<TabWindow>,
    next_window: u32,
    /// Where a session started by `fermactl new` goes, and the window a new window takes its
    /// folder from (FR-TAB-14): the shown window that came to the front last, or opened a tab.
    /// An ordinary one always: that the quick terminal was used last is `quick_last`.
    last_window: u32,
    /// FR-WIN-11: the quick terminal is on the screen and was used last; whether it is turned on,
    /// once a window of Ferma said so.
    quick_last: bool,
    /// Counts the uses of windows (`TabWindow::used`).
    uses: u64,
    quick_on: Option<bool>,
    next_id: u32,
    buf: Box<[u8]>,
    more: Vec<usize>,
    /// Reused lists of the loop (CLAUDE.md, invariant 1).
    more_spare: Vec<usize>,
    dirty_rows: Vec<usize>,
    spill_order: Vec<(Instant, usize)>,
    list: ListBuf,
    counters: Counters,
    settings: Settings,
    started: Instant,
    ever_connected: bool,
    /// The last `accept` failed: connections may wait that no event will tell of.
    accept_again: bool,
    window_state_dirty: bool,
    quit: bool,
    /// Shutting down: sessions are being killed (FR-SES-4) until this deadline.
    stopping: Option<Instant>,
    /// Memory pressure: warm history still has to go to disk.
    pressure: bool,
    /// This run: its sessions have it in their environment, a hand-over keeps it.
    run_id: String,
    /// What this fermad runs (see `ferma_client::build_of`), sent in `Welcome`.
    build: String,
    /// A client asked for a hand-over to this program; done once replies are out.
    upgrade_to: Option<(usize, PathBuf)>,
    /// FR-TAB-14: looks at folders that are not local, without hanging the loop.
    folders: crate::folder::Folders,
    /// The folders of one's own of new tabs and of new windows (as the settings write them)
    /// already told as not opening: each told once, again only after it has opened since
    /// (FR-TAB-14).
    folder_told: [Option<String>; 2],
    /// FR-TAB-3, Reopen Closed Tab: tabs the user closed, newest last, within their budget.
    closed: std::collections::VecDeque<Closed>,
    /// FR-TAB-15: the pinned tabs.
    pins: pins::Pins,
}

/// A fermad nobody connected to, with nothing to keep, leaves after this (FR-SES-7).
const UNUSED: Duration = Duration::from_secs(10);

fn session_token(slot: usize) -> Token {
    Token(SESSION_BASE + slot)
}

fn client_token(slot: usize) -> Token {
    Token(CLIENT_BASE + slot)
}

fn log(msg: std::fmt::Arguments<'_>) {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Not `eprintln!`: it panics when the line cannot be written, and the log is a file on a disk
    // that may be full (NFR-REL-5). fermad fell with every session.
    let _ = writeln!(io::stderr().lock(), "{t} {msg}");
}

macro_rules! log {
    ($($a:tt)*) => { log(format_args!($($a)*)) };
}

/// How the agent ends when it has no such conversation (`claude --resume`, 2.1.346). A signal, a
/// stop (Ctrl+Z) or a command that is not found leave the conversation as it is.
const NO_SUCH_TALK: i32 = 1;

/// A name no other run of fermad has.
fn new_run() -> String {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros());
    format!("{at:x}-{:x}", std::process::id())
}

mod away;
#[cfg(test)]
mod away_model;
mod bytes;
mod handover;
#[cfg(test)]
mod limits_model;
mod pins;
mod quick;
mod talks;
pub use away::{Away, Mac};
pub use handover::state_formats;
pub use pins::Pin;

fn insert<T>(v: &mut Vec<Option<T>>, item: T) -> usize {
    match v.iter().position(Option::is_none) {
        Some(i) => {
            v[i] = Some(item);
            i
        }
        None => {
            v.push(Some(item));
            v.len() - 1
        }
    }
}

impl Daemon {
    pub fn new(listener: std::os::unix::net::UnixListener, settings: Settings) -> io::Result<Daemon> {
        listener.set_nonblocking(true)?;
        let mut listener = UnixListener::from_std(listener);
        let poll = Poll::new()?;
        poll.registry().register(&mut listener, LISTENER, Interest::READABLE)?;
        let mut signals = Signals::new([SIGCHLD, SIGTERM, SIGINT, SIGHUP])?;
        poll.registry().register(&mut signals, SIGNALS, Interest::READABLE)?;
        let waker = std::sync::Arc::new(mio::Waker::new(poll.registry(), WAKER)?);
        let heads = crate::place::Heads::new()?;
        poll.registry().register(&mut SourceFd(&heads.fd()), HEADS, Interest::READABLE)?;
        let w = std::sync::Arc::clone(&waker);
        let worker = Worker::start(Box::new(move || {
            let _ = w.wake();
        }));
        let w = std::sync::Arc::clone(&waker);
        let watched = ferma_pty::watch_memory_pressure(Box::new(move || {
            MEMORY_PRESSURE.store(true, std::sync::atomic::Ordering::Release);
            let _ = w.wake();
        }));
        if !watched {
            log!("memory pressure is not watched");
        }
        let pinned_root = settings.pinned_root.clone();
        let mut d = Daemon {
            poll,
            listener,
            signals,
            worker,
            waker,
            heads,
            agent_reader: None,
            limits: Limits::default(),
            limits_at: 0,
            limits_as_of: 0,
            mac: Mac::default(),
            came_to: 0,
            sessions: Vec::new(),
            clients: Vec::new(),
            windows: Vec::new(),
            next_window: 1,
            last_window: 0,
            quick_last: false,
            uses: 0,
            quick_on: None,
            next_id: 1,
            buf: vec![0u8; READ_BUDGET].into_boxed_slice(),
            more: Vec::new(),
            more_spare: Vec::new(),
            dirty_rows: Vec::new(),
            spill_order: Vec::new(),
            list: ListBuf::default(),
            counters: Counters::default(),
            settings,
            started: Instant::now(),
            ever_connected: false,
            accept_again: false,
            window_state_dirty: false,
            quit: false,
            stopping: None,
            pressure: false,
            run_id: new_run(),
            build: std::env::current_exe().map(|p| ferma_client::build_of(&p)).unwrap_or_default(),
            upgrade_to: None,
            folders: crate::folder::Folders::default(),
            folder_told: [None, None],
            closed: std::collections::VecDeque::new(),
            pins: Default::default(),
        };
        d.pins_at(pinned_root);
        Ok(d)
    }

    pub fn run(&mut self) -> io::Result<()> {
        let mut events = Events::with_capacity(256);
        log!("fermad {} listening on {}", env!("CARGO_PKG_VERSION"), self.settings.socket.display());
        loop {
            if self.quit && self.stopping.is_none() {
                self.begin_stop();
            }
            if let Some(deadline) = self.stopping
                && (self.sessions.iter().flatten().all(Session::rests) || Instant::now() >= deadline)
            {
                break;
            }
            let timeout = self.timeout(Instant::now());
            match self.poll.poll(&mut events, timeout) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
            self.counters.wakeups += 1;
            for ev in events.iter() {
                match ev.token() {
                    LISTENER => self.accept(),
                    SIGNALS => self.signals(),
                    WAKER => {
                        if MEMORY_PRESSURE.swap(false, std::sync::atomic::Ordering::AcqRel) {
                            log!("memory pressure: moving warm history to disk");
                            self.pressure = true;
                        }
                        for s in self.sessions.iter_mut().flatten() {
                            s.history.collect();
                        }
                        self.saves_done(Instant::now());
                        self.search_news(Instant::now());
                        self.save_news();
                        self.agent_news();
                        self.relieve_pressure();
                        self.enforce_cold_total();
                        self.pins.check_limits = true;
                    }
                    HEADS => self.heads.changed(Instant::now()),
                    Token(t) if t >= CLIENT_BASE => {
                        let slot = t - CLIENT_BASE;
                        if ev.is_readable() || ev.is_read_closed() {
                            self.client_read(slot);
                        }
                        if ev.is_writable() {
                            self.client_flush(slot);
                        }
                    }
                    Token(t) if t >= SESSION_BASE => {
                        let slot = t - SESSION_BASE;
                        if ev.is_writable() {
                            self.pty_write(slot);
                        }
                        if (ev.is_readable() || ev.is_read_closed() || ev.is_error()) && !self.more.contains(&slot) {
                            self.more.push(slot);
                        }
                    }
                    _ => {}
                }
            }
            self.read_sessions();
            self.after_output(Instant::now());
            test_hold();
            self.maintenance(Instant::now());
            self.agent_due(Instant::now());
            // Once they are old, only an agent makes them new.
            if self.limits != Limits::default() && self.limits_as_of == 0 {
                self.limits_news(0, false, away::wall_clock_ms());
            }
            self.away_due(Instant::now());
            self.look_again(Instant::now());
            self.mac_due(Instant::now());
            self.save_due(Instant::now());
            self.unload();
            self.limits();
            self.send_frames(Instant::now());
            // FR-HIS-6: counts held back fall due by the loop's deadline, not only by a batch.
            self.search_news(Instant::now());
            self.history_notices(Instant::now());
            self.flush_clients();
            if !self.is_ending()
                && let Some((slot, path)) = self.upgrade_to.take()
            {
                // Returns only when the exec failed; this fermad goes on and says why.
                let e = self.upgrade(&path);
                self.reply_error(slot, &format!("the hand-over did not happen: {e}"));
                self.flush_clients();
            }
            // Last in the turn: what this one closed is free now, and nothing may come after it.
            if self.accept_again {
                self.accept();
            }
            if self.should_exit() {
                log!("no sessions and no clients; exiting");
                break;
            }
        }
        // FR-HIS-9: what is pinned is on disk before anything else ends.
        self.flush_pins();
        for s in self.sessions.iter_mut().flatten() {
            s.begin_kill(Instant::now(), self.settings.kill_grace);
            for g in ferma_pty::session_groups(s.pty.pid()) {
                ferma_pty::signal_group(g, ferma_pty::Signal::Kill);
            }
        }
        // FR-HIS-5: the history thread may not get to the files before exit.
        self.sessions.clear();
        if let Some(root) = &self.settings.history_root {
            ferma_history::remove_stale(root);
        }
        Ok(())
    }

    /// Asked to stop: what would start now would end with this fermad.
    fn stops(&self) -> bool {
        self.stopping.is_some() || self.quit
    }

    /// Shutdown: every session goes through the escalation of FR-SES-4 first.
    fn begin_stop(&mut self) {
        let grace = self.settings.kill_grace;
        let now = Instant::now();
        let ids: Vec<u32> = self.sessions.iter().flatten().filter(|s| s.kill.is_none()).map(|s| s.id).collect();
        self.stop_pins();
        self.end_all(&ids, true);
        self.stopping = Some(now + grace * 2 + Duration::from_secs(1));
        let _ = now;
    }

    fn should_exit(&self) -> bool {
        if !self.settings.exit_when_unused {
            return false;
        }
        // Pinned tabs without a program wait on disk as well (FR-SES-12).
        let idle = self.sessions.iter().flatten().all(Session::rests) && self.clients.iter().all(Option::is_none);
        idle && (self.ever_connected || self.started.elapsed() >= UNUSED)
    }

    /// Nearest deadline: kill escalation, idle threshold, synchronized output limit.
    fn timeout(&self, now: Instant) -> Option<Duration> {
        if !self.more.is_empty() {
            return Some(Duration::ZERO);
        }
        let mut next: Option<Instant> = None;
        let mut at = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        for s in self.sessions.iter().flatten() {
            if let Some(k) = &s.kill {
                at(k.deadline);
                continue;
            }
            // FR-WIN-6: a command's name, looked for once its process is there.
            if let Some(t) = s.line.name_due {
                at(t);
            }
            if let Some(t) = s.progress.due {
                at(t);
            }
            if let Some(t) = s.doing.due {
                at(t);
            }
            if let Some(t) = s.agent_info.due {
                at(t);
            }
            if let Some(t) = s.seen.due {
                at(t);
            }
            // FR-AG-17: a stopping fermad tells no command.
            if let Some(t) = s.away.due().filter(|_| !self.stops()) {
                at(t);
            }
            if s.idle_armed || s.trim_armed || s.progress.look {
                at(s.last_output + self.settings.idle_after);
            }
            // Only a limit still ahead; once it passed the held frame goes out and
            // nothing is left to wait for (a quiet program that left 2026 on).
            if let Some(t) = s.sync_since
                && t + SYNC_LIMIT > now
            {
                at(t + SYNC_LIMIT);
            }
        }
        if let Some(t) = self.mac.due(now).filter(|_| !self.stops()) {
            at(t);
        }
        if let Some(t) = self.limits_due(now) {
            at(t);
        }
        // FR-HIS-9: a pinned tab to save.
        if let Some(t) = self.next_save() {
            at(t);
        }
        // FR-AG-11: a shell that may have printed its prompt too early.
        for s in self.sessions.iter().flatten() {
            if let Some(t) = s.look_again {
                at(t);
            }
        }
        // FR-WIN-6: a branch changed by another program.
        if let Some(t) = self.heads.due() {
            at(t);
        }
        if let Some(d) = self.stopping {
            at(d);
        }
        // FR-HIS-6: a search's count held back by its 100 ms limit.
        for c in self.clients.iter().flatten() {
            if let Some(t) = c.search.as_ref().and_then(|s| s.news_due()) {
                at(t);
            }
        }
        // Ahead only: past, with sessions that keep fermad (a hand-over nobody came back after),
        // it would be a deadline that never goes, and the loop would spin.
        let unused = self.started + UNUSED;
        if self.settings.exit_when_unused && !self.ever_connected && unused > now {
            at(unused);
        }
        next.map(|t| t.saturating_duration_since(now))
    }

    // ---- clients ----

    fn accept(&mut self) {
        loop {
            // macOS closes the connection it has no descriptor for: while there is none, those who
            // wait go on waiting.
            if self.accept_again && std::fs::File::open("/dev/null").is_err() {
                return;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    // Only the same user may talk to fermad (NFR-SEC-1), even if the
                    // directory permissions were changed.
                    use std::os::fd::AsRawFd;
                    if ferma_pty::peer_uid(stream.as_raw_fd()) != Some(ferma_pty::current_uid()) {
                        log!("connection from another user refused");
                        continue;
                    }
                    let slot = insert(&mut self.clients, Client::new(stream));
                    let c = self.clients[slot].as_mut().unwrap();
                    if let Err(e) = self.poll.registry().register(&mut c.stream, client_token(slot), Interest::READABLE)
                    {
                        log!("register client: {e}");
                        self.clients[slot] = None;
                    }
                    self.ever_connected = true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.accept_again = false;
                    return;
                }
                // Out of descriptors, and more may wait: kqueue tells of a new one only, so the loop
                // asks again at the end of each turn (what frees a descriptor is an event).
                Err(e) => {
                    if !std::mem::replace(&mut self.accept_again, true) {
                        log!("accept: {e}");
                    }
                    return;
                }
            }
        }
    }

    fn client_read(&mut self, slot: usize) {
        let Some(c) = self.clients.get_mut(slot).and_then(Option::as_mut) else { return };
        let mut reader = std::mem::take(&mut c.reader);
        let mut closed = false;
        // Read and handle in turns, so the buffer holds at most one frame.
        'outer: loop {
            let Some(c) = self.clients.get_mut(slot).and_then(Option::as_mut) else { return };
            let more = match reader.read_from(&mut c.stream) {
                Ok(0) => {
                    closed = true;
                    false
                }
                Ok(_) => true,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => false,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => true,
                Err(_) => {
                    closed = true;
                    false
                }
            };
            loop {
                match reader.next_frame() {
                    Ok(Some((t, payload))) => match Msg::decode(t, payload) {
                        Ok(m) => self.handle(slot, m),
                        Err(e) => self.reply_error(slot, &format!("bad message: {e}")),
                    },
                    Ok(None) => break,
                    Err(e) => {
                        log!("client {slot}: {e}");
                        closed = true;
                        break 'outer;
                    }
                }
                if self.clients.get(slot).and_then(Option::as_ref).is_none() {
                    return;
                }
            }
            if !more {
                break;
            }
        }
        reader.shrink();
        if let Some(c) = self.clients.get_mut(slot).and_then(Option::as_mut) {
            c.reader = reader;
            if closed {
                c.closing = true;
            }
        }
        if closed {
            self.drop_client(slot);
        }
    }

    fn drop_client(&mut self, slot: usize) {
        if let Some(mut c) = self.clients.get_mut(slot).and_then(Option::take) {
            let _ = self.poll.registry().deregister(&mut c.stream);
        }
        // The window keeps its tabs for the app's next start; an empty one goes.
        for w in &mut self.windows {
            if w.client == Some(slot) {
                w.client = None;
                self.quick_last &= !w.quick;
            }
        }
        self.windows.retain(|w| w.client.is_some() || !w.tabs.is_empty());
        if self.win(self.last_window).is_none() {
            self.last_window = 0;
        }
        // Other windows learn the new count of windows to open (`unclaimed`).
        self.window_state_dirty = true;
        // A client taking this slot later must not get answers meant for this one.
        for s in self.sessions.iter_mut().flatten() {
            s.paste_waiters.retain(|&w| w != slot);
        }
        self.ending_client_gone(slot);
    }

    fn client_flush(&mut self, slot: usize) {
        let Some(c) = self.clients.get_mut(slot).and_then(Option::as_mut) else { return };
        while c.sent < c.out.len() {
            match c.stream.write(&c.out[c.sent..]) {
                Ok(0) => break,
                Ok(n) => c.sent += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    self.drop_client(slot);
                    return;
                }
            }
        }
        if c.sent == c.out.len() {
            c.out.clear();
            c.sent = 0;
            if c.out.capacity() > 1024 * 1024 {
                c.out = Vec::new();
            }
        } else if c.out.len() - c.sent > MAX_CLIENT_BACKLOG {
            log!("client {slot} does not read; dropping it");
            self.drop_client(slot);
            return;
        }
        let want = c.sent < c.out.len();
        if want != c.write_registered {
            let interest = if want { Interest::READABLE | Interest::WRITABLE } else { Interest::READABLE };
            let _ = self.poll.registry().reregister(&mut c.stream, client_token(slot), interest);
            c.write_registered = want;
        }
    }

    fn flush_clients(&mut self) {
        for slot in 0..self.clients.len() {
            if self.clients[slot].as_ref().is_some_and(|c| !c.out.is_empty()) {
                self.client_flush(slot);
            }
        }
    }

    fn client(&mut self, slot: usize) -> Option<&mut Client> {
        self.clients.get_mut(slot).and_then(Option::as_mut)
    }

    /// FR-HIS-6: what the searches found since the last pass, told to their windows.
    fn search_news(&mut self, now: Instant) {
        for slot in 0..self.clients.len() {
            let Some(c) = self.clients[slot].as_mut() else { continue };
            let Some(s) = c.search.as_mut() else { continue };
            s.collect();
            if let Some((total, done)) = s.news(now) {
                let (session, id) = (s.session, s.id);
                c.send(&Msg::SearchFound { session, id, total, done });
            }
        }
    }

    /// FR-HIS-7: saves that ended, told to their windows.
    fn save_news(&mut self) {
        for c in self.clients.iter_mut().flatten() {
            let Some(done) = c.save.as_ref().and_then(|s| s.done()) else { continue };
            let Some(save) = c.save.take() else { continue };
            let (lines, lost, error) = match done {
                Ok(w) => (w.lines, w.lost, String::new()),
                Err(e) => (0, 0, e),
            };
            c.send(&Msg::HistorySaved { session: save.session, lines, lost, path: &save.path, error: &error });
        }
    }

    /// FR-HIS-6: the next match of the window's search, older (`up`) or newer; the view
    /// moves so that it shows it, as Cmd+↑ does for a prompt.
    fn search_step(&mut self, slot: usize, session: u32, id: u32, up: bool) {
        let none = Msg::SearchHit { session, id, row: 0, col: 0, len: 0, index: 0, total: 0 };
        let Some((offset, seen, rows, cols)) = self
            .client(slot)
            .filter(|c| c.view == Some(session))
            .map(|c| (c.offset, c.bottom, c.size.1.max(1), c.size.0))
        else {
            self.reply(slot, &none);
            return;
        };
        let numbering = self.client(slot).and_then(|c| c.search.as_ref()).map_or(0, |x| x.numbering);
        let Some(s) = self.session(session) else { return };
        let bottom = s.term.first_abs_row() + s.term.history_len() as u64;
        let above = s.rows_above();
        // Rows that came back have other numbers than when they were searched: a new search
        // finds them.
        let oldest = s.oldest_row().max(s.history.numbered_anew(numbering));
        // The offset counts from the bottom of the last frame sent (as in PromptJump).
        let offset = if offset > 0 { offset + bottom.saturating_sub(seen) as usize } else { 0 }.min(above);
        let top = bottom - offset as u64;
        let Some(c) = self.client(slot) else { return };
        // No search of this query (fermad restarted, the session changed): the window hears so.
        let Some(search) = c.search.as_mut().filter(|x| x.session == session && x.id == id) else {
            c.send(&none);
            return;
        };
        search.collect();
        let picked = search.step(up, top, top + rows as u64, oldest);
        let (total, current) = (search.total, search.current);
        let hit = current.map(|i| (i, search.hits[i]));
        let Some((i, hit)) = hit else {
            c.send(&Msg::SearchHit { session, id, row: 0, col: 0, len: 0, index: 0, total });
            return;
        };
        // Shown already: the view stays; else the match comes to a third of the way down. On the
        // top row only left of the window's find bar (its 48 cells at the right).
        // Under 24 columns the window has no bar (draw::find_layout): the whole row shows.
        let bar_x0 = if cols < 24 { cols as u32 } else { cols.saturating_sub(48) as u32 };
        let shown = (hit.row > top || (hit.row == top && hit.col + hit.len <= bar_x0)) && hit.row < top + rows as u64;
        if picked.is_some() && !shown {
            let want_top = hit.row.saturating_sub(rows as u64 / 3);
            let next = if want_top >= bottom { 0 } else { ((bottom - want_top) as usize).min(above) };
            c.offset = next;
            c.bottom = bottom;
            c.need_full = true;
        }
        let col = hit.col.min(u16::MAX as u32) as u16;
        let len = hit.len.min(u16::MAX as u32) as u16;
        c.send(&Msg::SearchHit { session, id, row: hit.row, col, len, index: i as u64 + 1, total });
    }

    fn reply(&mut self, slot: usize, m: &Msg<'_>) {
        if let Some(c) = self.client(slot) {
            c.refused |= matches!(m, Msg::Error { .. } | Msg::ConfirmClose { .. } | Msg::ConfirmOthers { .. });
            c.send(m);
        }
    }

    fn reply_error(&mut self, slot: usize, text: &str) {
        self.reply(slot, &Msg::Error { text });
    }

    /// What was asked of session `id` cannot be done: there is none, or it only sleeps.
    fn no_session(&mut self, slot: usize, id: u32) {
        let text = match self.asleep(id) {
            Some(_) => format!("tab {id} is asleep: it starts when it is shown (`fermactl focus {id}`)"),
            None => format!("no session {id}"),
        };
        self.reply_error(slot, &text);
    }

    fn slot_of(&self, id: u32) -> Option<usize> {
        self.sessions.iter().position(|s| s.as_ref().is_some_and(|s| s.id == id))
    }

    fn session(&mut self, id: u32) -> Option<&mut Session> {
        let slot = self.slot_of(id)?;
        self.sessions[slot].as_mut()
    }

    fn handle(&mut self, slot: usize, m: Msg<'_>) {
        let kind = self.clients[slot].as_ref().and_then(|c| c.kind);
        if kind.is_none() && !matches!(m, Msg::Hello { .. } | Msg::Upgrade { .. }) {
            self.reply_error(slot, "expected Hello");
            return;
        }
        if let Some(c) = self.clients[slot].as_mut().filter(|_| !matches!(m, Msg::TabsAsked { .. })) {
            c.refused = false;
        }
        match m {
            // FR-SES-7: the window would get a tab that ends with this fermad. Told at once: New
            // Window asks on the main thread of the app.
            Msg::Hello { kind: ClientKind::Window, .. } if self.stops() => self.reply_error(slot, STOPPING),
            Msg::Hello { version, kind } => {
                if version != VERSION {
                    let text = format!(
                        "protocol version {version} is not supported by fermad {} (version {VERSION}); restart Ferma",
                        env!("CARGO_PKG_VERSION")
                    );
                    self.reply_error(slot, &text);
                    return;
                }
                let build = std::mem::take(&mut self.build);
                let run = self.run_id.clone();
                let (limits, as_of) = (self.limits, self.limits_as_of);
                if let Some(c) = self.client(slot) {
                    c.kind = Some(kind);
                    let daemon = ferma_client::release();
                    c.send(&Msg::Welcome { version: VERSION, daemon: &daemon, build: &build, run: &run });
                    // FR-AG-13: a window that comes later knows the account's limits too (review).
                    if kind == ClientKind::Window && limits != Limits::default() {
                        c.send(&Msg::SessionEvent { session: 0, event: Event::Limits { limits, as_of } });
                    }
                }
                self.build = build;
            }
            Msg::List => {
                self.fill_list();
                let c = self.clients[slot].as_mut().unwrap();
                c.send(&Msg::Sessions(self.list.as_list()));
            }
            // FR-CLI-2: a fermad that stops would end the session with itself. It does not answer:
            // the connection closes as it leaves, and `fermactl new` goes to the next one.
            Msg::New { .. } if self.stops() => {}
            Msg::New { cwd, name, argv, cols, rows } => {
                if argv.count > 4096 {
                    self.reply_error(slot, "too many arguments");
                    return;
                }
                let argv: Result<Vec<String>, _> = argv.strs().map(|s| s.map(str::to_string)).collect();
                let Ok(argv) = argv else {
                    self.reply_error(slot, "bad argument list");
                    return;
                };
                let cwd = if cwd.is_empty() { None } else { Some(PathBuf::from(cwd)) };
                match self.new_session(argv, cwd, printable(name, 256), cols, rows, None) {
                    // A new session from a script becomes a tab but does not take the
                    // user's focus (FR-CLI-2); `fermactl focus` shows it.
                    Ok(id) => self.reply(slot, &Msg::Created { session: id }),
                    Err(e) => self.reply_error(slot, &format!("cannot start the session: {e}")),
                }
            }
            // FR-TAB-15: the program of a pinned tab ends, the tab stays.
            Msg::Kill { session } if self.pinned(session) == Some(true) => {
                if self.session(session).is_some_and(|s| !s.rests()) {
                    self.save_now(session);
                    self.end_all(&[session], true);
                    self.reply(slot, &Msg::Done);
                } else {
                    let why = format!("nothing runs in {session}: it is pinned; `fermactl unpin {session}` first");
                    self.reply_error(slot, &why);
                }
            }
            Msg::Kill { session } => {
                if self.close_session(session) {
                    self.reply(slot, &Msg::Done);
                } else {
                    self.no_session(slot, session);
                }
            }
            Msg::Rename { session, name } => match self.session(session) {
                Some(s) => {
                    s.name = printable(name, 256);
                    self.window_state_dirty = true;
                    self.list_soon();
                    self.reply(slot, &Msg::Done);
                }
                None => match self.asleep(session) {
                    Some(a) => {
                        a.meta.name = printable(name, 256);
                        self.window_state_dirty = true;
                        self.list_soon();
                        self.reply(slot, &Msg::Done);
                    }
                    None => self.no_session(slot, session),
                },
            },
            Msg::SetPinned { session, pinned } => match self.set_pinned(session, pinned) {
                Ok(()) => self.reply(slot, &Msg::Done),
                Err(e) => self.reply_error(slot, &e),
            },
            Msg::WindowFrame { frame } => {
                if let Some(w) = self.client_window(slot)
                    && self.windows[w].frame != frame
                {
                    self.windows[w].frame = frame;
                    self.list_soon();
                }
            }
            Msg::SetStatus { status: Status::Exited, .. } => {
                self.reply_error(slot, "the exited status is set by fermad");
            }
            Msg::SetStatus { session, status, message, parts, who, agents } => {
                let changed = match self.session(session) {
                    Some(s) => {
                        s.idle_armed = false;
                        // FR-AG-13: the agent's session ended (SessionEnd; `/clear` starts another):
                        // what it told of itself goes with it.
                        let forgot = status == Status::Idle && s.forget_agent();
                        let agents = agents_told(agents);
                        Some(s.agent_told(status, &plain(message, 512), parts, who, agents.as_deref()) || forgot)
                    }
                    None => None,
                };
                match changed {
                    Some(true) => {
                        self.status_changed(session);
                        self.reply(slot, &Msg::Done);
                    }
                    Some(false) => {
                        self.away_reminded(session);
                        self.window_state_dirty |= self.session(session).is_some_and(|s| s.doing.untold());
                        self.reply(slot, &Msg::Done);
                    }
                    None => self.no_session(slot, session),
                }
                // FR-AG-13: a turn starts or ends: what the agent tells of itself, at once.
                if let Some(at) = self.slot_of(session) {
                    self.ask_agent(at, Instant::now(), true);
                }
            }
            Msg::Conversation { session, agent, id, pid, started } => {
                // FR-AG-13: the conversation of the tab's agent, in any tab: what its status line
                // tells is of it, or of another agent.
                match self.session(session) {
                    Some(s) if agent == crate::talk::AGENT && crate::talk::is_id(id) => {
                        s.conversation = id.to_string();
                        // A prompt in it (its hook set "working" just before): `--resume`,
                        // `/resume` or `fg` go on with one that ended here. A hook of it late
                        // after its end (a reminder) does not bring it back.
                        if s.status == Status::Working {
                            s.ended_conversation.clear();
                        }
                    }
                    Some(_) => {}
                    None => return self.no_session(slot, session),
                }
                if agent == crate::talk::AGENT && (id.is_empty() || crate::talk::is_id(id)) {
                    let talk = Talk { id: id.to_string(), pid, started, ..Talk::default() };
                    self.set_talk(session, Some(talk).filter(|t| !t.id.is_empty()));
                }
                self.reply(slot, &Msg::Done);
            }
            // FR-AG-12: a hook of the agent of a tab tells of one of its calls.
            Msg::Doing { session, step, call, text } => match self.slot_of(session) {
                Some(at) => {
                    let now = Instant::now();
                    let s = self.sessions[at].as_mut().unwrap();
                    let (mut turn_ended, mut answered) = (false, false);
                    let changed = match step {
                        DoingStep::Start | DoingStep::StartAside => {
                            let line = plain(text, crate::session::Doing::LINE);
                            s.doing_starts(call, &line, step == DoingStep::StartAside, now)
                        }
                        DoingStep::End => s.doing.end(call),
                        // Interrupt: Esc, or a "no" to a question; StopFailure: an API error, with
                        // what the agent shows of it. The turn ends, and no Stop comes (journal of
                        // Claude Code 2.1.353): the tab said "working" until the reminder a minute
                        // later (review). FR-AG-3.
                        DoingStep::Stop => {
                            let cleared = s.doing.clear();
                            // A form of a server ends with the turn too, and shows as "waiting".
                            if matches!(s.status, Status::Working | Status::Asking) || s.prompt.front_n().is_some() {
                                s.idle_armed = false;
                                turn_ended = s.agent_told(Status::TurnDone, &plain(text, 512), 1, "?", None);
                                // Whether the request of a subagent is there still is not told: a
                                // notification of it opens the tab.
                                s.waits_for *= u64::from(s.status == Status::TurnDone || s.agent_free());
                            }
                            cleared
                        }
                        // FR-AG-14: a request of its was answered: what came of it is not known, and
                        // a notification of it has nothing to answer any more.
                        DoingStep::Batch => {
                            let shown = s.prompt.front_n();
                            let asks = s.status == Status::Asking || shown.is_some();
                            if s.prompt.calls_ended(text, now) && asks {
                                s.waits_for = 0;
                                // The end of a form is told for sure, whatever may be left behind it.
                                let form = text == ferma_proto::A_FORM;
                                answered = form && s.asks_behind_a_form()
                                    || s.next_request(shown, form || s.prompt.none_left(), now);
                            }
                            false
                        }
                    };
                    if turn_ended || answered {
                        self.status_changed(session);
                    } else if step == DoingStep::Batch {
                        // The tab may say the same of the request that comes on the screen now.
                        self.away_waits(at);
                    }
                    if changed {
                        self.tell_doing(at, now);
                    }
                    if step != DoingStep::Batch {
                        self.ask_agent(at, now, turn_ended);
                    }
                    self.reply(slot, &Msg::Done);
                }
                None => self.no_session(slot, session),
            },
            Msg::TabContinue { session, cols, rows } => {
                if let Err(e) = self.go_on(session, cols, rows) {
                    self.reply_error(slot, &e);
                }
            }
            // FR-HIS-8: the agent's last answer, at most TURN_BYTES (its start).
            Msg::TurnText { session, text } => match self.session(session) {
                Some(s) => {
                    let mut end = text.len().min(TURN_BYTES);
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    // Text for the clipboard: no control characters but line breaks and tabs.
                    let clean: String =
                        text[..end].chars().filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect();
                    s.last_turn = Some((clean, s.term.command_starts()));
                    self.reply(slot, &Msg::Done);
                }
                None => self.no_session(slot, session),
            },
            Msg::Focus { session } => {
                self.comes_to(session);
                if (self.slot_of(session).is_some() || self.asleep(session).is_some())
                    && let Some(mut w) = self.window_of(session)
                {
                    // A tab in a group no window shows moves into a shown window first. Not out of
                    // the quick terminal, nor into it (FR-TAB-19).
                    if self.windows[w].client.is_none()
                        && !self.windows[w].quick
                        && let Some(to) = self
                            .win(self.last_window)
                            .filter(|&t| self.windows[t].client.is_some())
                            .or_else(|| self.ordinary(|x| x.client.is_some()))
                    {
                        let id = self.windows[to].id;
                        self.take_tab(session);
                        let Some(to) = self.win(id) else { return };
                        self.windows[to].tabs.push(session);
                        self.settle_tabs(to);
                        self.windows.retain(|x| x.client.is_some() || !x.tabs.is_empty());
                        w = self.win(id).unwrap_or(0);
                    }
                    self.activate(session);
                    // Only the window that has the tab comes to the front.
                    if let Some(c) = self.windows[w].client.and_then(|c| self.clients[c].as_mut()) {
                        c.send(&Msg::SessionEvent { session, event: Event::Focus });
                    }
                    self.reply(slot, &Msg::Done);
                } else {
                    self.no_session(slot, session);
                }
            }
            Msg::Stats => {
                self.fill_stats();
                let c = self.clients[slot].as_mut().unwrap();
                c.send(&Msg::Counters(self.list.as_list()));
            }
            Msg::Attach { session, cols, rows } => {
                self.wake(session, Some((cols, rows)));
                if self.slot_of(session).is_none() {
                    self.no_session(slot, session);
                    return;
                }
                self.resize_session(session, cols, rows);
                if let Some(s) = self.session(session) {
                    s.last_shown = Instant::now();
                }
                if let Some(c) = self.client(slot) {
                    c.show(Some(session));
                }
            }
            Msg::Detach => {
                if let Some(c) = self.client(slot) {
                    c.view = None;
                    c.hidden = true;
                }
                self.window_hides(slot);
            }
            Msg::Input { session, bytes } | Msg::Paste { session, bytes } => {
                let paste = matches!(m, Msg::Paste { .. });
                if paste && self.slot_of(session).is_none() {
                    // Answered so the window never waits; it drops the rest of the paste
                    // when it hears the session closed.
                    self.reply(slot, &Msg::PasteTaken { session });
                }
                // The focus and the pointer move by themselves: what the user looks at in the
                // history stays, nothing counts as typed.
                let told = told_only(bytes);
                if !told
                    && let Some(c) = self.client(slot)
                    && c.view == Some(session)
                    && c.offset != 0
                {
                    c.offset = 0;
                    c.need_full = true;
                }
                let Some(sl) = self.slot_of(session) else {
                    self.no_session(slot, session);
                    return;
                };
                // A program that was killed left its modes on: the shell in front asked for none
                // of it, and it would stand in its line as text.
                if told && self.sessions[sl].as_ref().is_some_and(Session::shell_in_front) {
                    return;
                }
                // FR-SES-12: a pinned tab without a program: Enter starts it.
                if self.sessions[sl].as_ref().is_some_and(Session::rests) {
                    if paste {
                        self.reply(slot, &Msg::PasteTaken { session });
                    } else if !told {
                        self.input_at_rest(slot, session, bytes);
                    }
                    return;
                }
                if !self.type_in(sl, bytes, paste.then_some(slot), told) {
                    self.reply_error(slot, "the program does not read its input");
                    if paste {
                        self.reply(slot, &Msg::PasteTaken { session });
                    }
                }
            }
            Msg::AnswerAgent { session, wait, reply } => {
                let refused = self.answer_agent(session, wait, reply).err();
                self.reply(slot, &Msg::AgentAnswered { session, wait, refused });
            }
            Msg::Resize { session, cols, rows } => self.resize_session(session, cols, rows),
            Msg::FrameReady => {
                if let Some(c) = self.client(slot) {
                    c.credit = true;
                }
            }
            Msg::Viewport { session, offset } => {
                self.looks_through(session);
                let max = self.session(session).map_or(0, |s| s.rows_above());
                if let Some(c) = self.client(slot)
                    && c.view == Some(session)
                {
                    c.offset = offset.min(max as u64) as usize;
                    c.need_full = true;
                }
            }
            Msg::Copy { request, session, span } => {
                self.looks_through(session);
                let text = self
                    .session(session)
                    .and_then(|s| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| copy_text(s, span))).ok())
                    .unwrap_or_default();
                self.reply(slot, &Msg::Text { request, utf8: &text });
            }
            // FR-HIS-8: the output of the last command that ended, from every tier.
            Msg::CopyLastOutput { request, session } => {
                self.looks_through(session);
                let answer = self
                    .session(session)
                    .map(|s| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| last_output_text(s))))
                    .map(|r| r.unwrap_or(Err("the tab's screen could not be read")));
                match answer {
                    Some(Ok(text)) => self.reply(slot, &Msg::Text { request, utf8: &text }),
                    Some(Err(why)) => self.reply_error(slot, &format!("Nothing copied: {why}")),
                    None => self.reply_error(slot, "Nothing copied: no such tab"),
                }
            }
            Msg::ClearHistory { session } => {
                if let Some(sl) = self.slot_of(session) {
                    // FR-HIS-9: of a pinned tab on the disk too, and at once.
                    self.touched(session);
                    self.looks_through(session);
                    let s = self.sessions[sl].as_mut().unwrap();
                    guarded(s, |s| {
                        s.term.advance(b"\x1b[H\x1b[2J\x1b[3J", &mut NoScrollback);
                        // ED 3 keeps the history while a full-screen program runs; Cmd+K does not.
                        s.term.clear_history();
                        s.term.drain_events().for_each(drop);
                    });
                    // FR-IN-9: the agent's last answer goes with the rest (FR-HIS-8).
                    s.last_turn = None;
                    // FR-IN-9: warm and cold tiers too, files included.
                    s.history.clear();
                    if let Some(p) = s.pin.as_mut() {
                        p.warned = false;
                        p.hurry(Instant::now());
                    }
                    s.changed = true;
                    if s.rests() {
                        // FR-TAB-15: saved empty, and it still says what Enter does.
                        self.save_at_rest(sl);
                    } else {
                        // Ask the program to redraw its screen (Ctrl+L).
                        s.writeq.push_back(0x0c);
                        self.pty_write(sl);
                    }
                    for c in self.clients.iter_mut().flatten() {
                        if c.view == Some(session) {
                            c.need_full = true;
                            c.offset = 0;
                        }
                    }
                }
            }
            Msg::WindowAttach { window, adopt, cols, rows } => self.window_attach(slot, window, adopt, cols, rows, ""),
            Msg::WindowAttachIn { window, adopt, cols, rows, cwd } => {
                self.window_attach(slot, window, adopt, cols, rows, cwd)
            }
            // FR-HIS-8: Cmd+↑ / Cmd+↓.
            Msg::PromptJump { session, up } => {
                self.looks_through(session);
                let view = self.client(slot).filter(|c| c.view == Some(session)).map(|c| (c.offset, c.bottom));
                if let (Some((offset, seen)), Some(s)) = (view, self.session(session)) {
                    // The offset counts from the bottom of the last frame sent; rows that came
                    // since (frames held back by credit) move the view's top that far up.
                    let bottom = s.term.first_abs_row() + s.term.history_len() as u64;
                    let offset = if offset > 0 { offset + bottom.saturating_sub(seen) as usize } else { 0 };
                    let next = prompt_jump(s, offset.min(s.rows_above()), up).min(s.rows_above());
                    if let Some(c) = self.client(slot) {
                        c.offset = next;
                        c.bottom = bottom;
                        c.need_full = true;
                    }
                }
            }
            // FR-HIS-6: Cmd+F. A new query stops the last search of this window.
            Msg::Search { session, id, query } => {
                self.looks_through(session);
                let Some(c) = self.client(slot) else { return };
                c.search = None;
                let needle = ferma_core::find::Needle::new(query);
                let source = needle.as_ref().and_then(|_| self.session(session)).map(|s| s.search_source());
                if needle.is_some() && source.is_none() {
                    // No such session (its tab closed while typing): the window hears there is
                    // nothing, instead of searching for ever.
                    self.reply(slot, &Msg::SearchFound { session, id, total: 0, done: true });
                }
                if let (Some(needle), Some(source)) = (needle, source) {
                    let w = std::sync::Arc::clone(&self.waker);
                    let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(move || {
                        let _ = w.wake();
                    });
                    let search = crate::search::Search::start(session, id, source, needle, wake);
                    if let Some(c) = self.client(slot) {
                        c.search = Some(search);
                    }
                }
            }
            Msg::SearchStep { session, id, up } => {
                self.looks_through(session);
                self.search_step(slot, session, id, up)
            }
            // FR-SES-5: a pinned tab keeps its history, its number and its place.
            Msg::TabRestart { session, cols, rows } if self.pinned(session) == Some(true) => {
                let rests = self.session(session).is_none_or(|s| s.rests());
                // FR-SES-12: one nobody has looked at yet gets its line with the time first; a
                // shell starts with it.
                self.wake(session, Some((cols, rows)));
                if rests && self.session(session).is_some_and(|s| !s.rests()) {
                    return self.touched(session);
                }
                self.resize_session(session, cols, rows);
                match self.start_program(session, false) {
                    Ok(()) => self.touched(session),
                    Err(e) => self.reply_error(slot, &e),
                }
            }
            Msg::TabRestart { session, cols, rows } => {
                if let Err(e) = self.restart(session, cols, rows, false) {
                    self.reply_error(slot, &e);
                }
            }
            // FR-TAB-3, Close Other Tabs: the window's tabs but this one; work asks first.
            Msg::CloseOthers { session, force, asked } => {
                let Some(w) = self.window_of(session) else { return };
                // FR-TAB-15: pinned tabs are not among them.
                let tabs = self.windows[w].tabs.clone();
                let mut others: Vec<u32> =
                    tabs.into_iter().filter(|&t| t != session && self.pinned(t) != Some(true)).collect();
                if force {
                    // Only those the question named: one that came meanwhile was not seen.
                    let asked: Vec<u32> = asked.strs().filter_map(|s| s.ok()?.parse().ok()).collect();
                    others.retain(|id| asked.contains(id));
                }
                let mut what = ListBuf::default();
                for &id in &others {
                    if let Some(busy) = self.session(id).and_then(|s| s.busy_with()) {
                        what.push_str(&busy);
                    }
                }
                if !force && what.count > 0 {
                    let mut ids = ListBuf::default();
                    for id in &others {
                        ids.push_str(&id.to_string());
                    }
                    self.reply(slot, &Msg::ConfirmOthers { session, what: what.as_list(), asked: ids.as_list() });
                    return;
                }
                // FR-TAB-16: asked from the menu of a tab in the back, the one in front stays there
                // when it stays at all (a pinned one).
                let front = self.windows[w].active;
                let goes = others.contains(&front);
                self.pins.quiet = true;
                for id in others {
                    self.remember_closed(id);
                    self.close_session(id);
                }
                self.pins.quiet = false;
                if goes && self.window_of(session).is_some() {
                    self.activate(session);
                }
            }
            // FR-HIS-7: one save at a time per window; the history as it is now.
            Msg::SaveHistory { session, path } => {
                let busy = self.client(slot).is_some_and(|c| c.save.is_some());
                // One asleep is read from the disk for it, and sleeps on.
                let _ = self.load(session);
                let source = self.session(session).map(|s| s.search_source());
                let error = match (&source, busy) {
                    (_, true) => Some("another save of this window is still going"),
                    (None, _) => Some("no such tab"),
                    _ if !std::path::Path::new(path).is_absolute() => Some("the path is not absolute"),
                    _ => None,
                };
                if let Some(error) = error {
                    self.reply(slot, &Msg::HistorySaved { session, lines: 0, lost: 0, path, error });
                    return;
                }
                let w = std::sync::Arc::clone(&self.waker);
                let wake: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(move || {
                    let _ = w.wake();
                });
                if let Some(source) = source {
                    let save = crate::save::Save::start(session, path.to_string(), source, wake);
                    if let Some(c) = self.client(slot) {
                        c.save = Some(save);
                    }
                }
            }
            Msg::CommandInfo { request, session, row } => {
                let info = self.session(session).and_then(|s| command_info(s, row)).unwrap_or_default();
                let exit = info.exit.unwrap_or(i32::MIN);
                // A command still running: how long it has run so far.
                let so_far = info
                    .started
                    .filter(|_| info.exit.is_none())
                    .map(|t| u32::try_from(t.elapsed().as_millis()).unwrap_or(u32::MAX - 1));
                let millis = info.millis.or(so_far).unwrap_or(u32::MAX);
                self.reply(slot, &Msg::CommandIs { request, exit, millis });
            }
            // FR-TAB-13: a hidden window after a reconnect: bound again, nothing else. Its group may
            // be gone (this fermad started afresh, the sessions were lost; its number may now be
            // another window's): then it hears of a new empty one, and goes when another window is
            // there. The last one stays: a session of `fermactl new` needs a window that tells of
            // it (FR-TAB-19).
            Msg::WindowBind { window } => {
                self.attach_window(slot, window, 0);
                if let Some(c) = self.client(slot) {
                    c.hidden = true;
                }
                // The Detach of the connection before may not have been read: it broke first.
                self.window_hides(slot);
                self.window_state_dirty = true;
            }
            Msg::Quick { on } => self.quick_turned(slot, on),
            Msg::QuickAttach { adopt, cols, rows, hidden } => self.quick_attach(slot, adopt, cols, rows, hidden),
            Msg::TabNew { cols, rows } => {
                let window = self.client_window(slot).map(|w| self.windows[w].id);
                let (cwd, gone) = self.start_dir(false, window);
                if let Some(id) = window {
                    self.used(id);
                }
                match self.new_session(Vec::new(), cwd, String::new(), cols, rows, window) {
                    Ok(id) => {
                        self.comes_to(id);
                        self.activate(id);
                        self.tell_folder_gone(id, gone.as_deref());
                    }
                    Err(e) => {
                        // Not told: the next tab tells it.
                        if gone.is_some() {
                            self.folder_told[0] = None;
                        }
                        self.reply_error(slot, &format!("cannot start the shell: {e}"));
                    }
                }
            }
            // FR-WIN-7: New Claude Code Tab Here — its command in the folder of the tab in front,
            // whatever the setting for new tabs says ("Here").
            Msg::TabNewWith { cols, rows, cwd, argv } => {
                if argv.count > 4096 {
                    self.reply_error(slot, "bad argument list");
                    return;
                }
                let argv: Result<Vec<String>, _> = argv.strs().map(|s| s.map(str::to_string)).collect();
                let Some(argv) = argv.ok() else {
                    self.reply_error(slot, "bad argument list");
                    return;
                };
                let window = self.client_window(slot).map(|w| self.windows[w].id);
                // FR-WIN-7, New Tab in Folder…: the folder chosen, or nothing opens.
                let cwd = if cwd.is_empty() {
                    self.current_tab(window).and_then(|id| self.session(id)).map(|s| s.new_tab_dir())
                } else {
                    match self.chosen_folder(slot, cwd) {
                        Some(dir) => Some(dir),
                        None => return,
                    }
                };
                if let Some(id) = window {
                    self.used(id);
                }
                match self.new_session(argv, cwd, String::new(), cols, rows, window) {
                    Ok(id) => {
                        self.comes_to(id);
                        self.activate(id);
                    }
                    Err(e) => self.reply_error(slot, &format!("cannot start the command: {e}")),
                }
            }
            // FR-AG-10: a tab without notifications, or with them again; every window hears it
            // with the next tab list.
            Msg::SetMuted { session, muted } => {
                if let Some(s) = self.session(session)
                    && s.muted != muted
                {
                    s.muted = muted;
                    self.window_state_dirty = true;
                    self.list_soon();
                } else if let Some(a) = self.asleep(session) {
                    a.meta.muted = muted;
                    self.window_state_dirty = true;
                    self.list_soon();
                }
            }
            Msg::TabActivate { session } => {
                // A window switches only among its own tabs.
                if let Some(w) = self.client_window(slot)
                    && self.windows[w].tabs.contains(&session)
                {
                    self.used(self.windows[w].id);
                    self.comes_to(session);
                    self.activate(session);
                }
            }
            Msg::TabsAsked { n } => {
                if let Some(c) = self.clients[slot].as_mut() {
                    // Told also when the request changed nothing: the window waits for it.
                    (c.asked, c.state_pending) = (n, true);
                    if c.refused {
                        c.send(&Msg::TabsRefused { n });
                    }
                }
            }
            Msg::TabClose { session, force } => {
                let busy = self.session(session).and_then(|s| s.busy_with());
                // FR-TAB-15: its history goes with a pinned tab: asked about always.
                let pinned = self.pinned(session) == Some(true);
                if !force && (busy.is_some() || pinned) {
                    let lines = self.session(session).map(|s| s.lines());
                    let lines = lines.or_else(|| self.asleep(session).map(|a| a.meta.lines)).unwrap_or(0);
                    let what = busy.unwrap_or_default();
                    self.reply(slot, &Msg::ConfirmClose { session, what: &what, pinned, lines });
                } else {
                    self.remember_closed(session);
                    if !(pinned && self.forget_pin(session)) {
                        self.close_session(session);
                    }
                }
            }
            Msg::TabReopen { cols, rows } => self.reopen(slot, cols, rows),
            Msg::TabMove { session, index } => {
                if let Some(w) = self.client_window(slot)
                    && let Some(from) = self.windows[w].tabs.iter().position(|&t| t == session)
                {
                    let tabs = &mut self.windows[w].tabs;
                    tabs.remove(from);
                    let to = (index as usize).min(tabs.len());
                    tabs.insert(to, session);
                    self.settle_tabs(w);
                }
            }
            Msg::TabToWindow { session, window, index } => {
                if let (Some(_), Some(to)) = (self.window_of(session), self.win(window)) {
                    let id = self.windows[to].id;
                    self.take_tab(session);
                    let Some(to) = self.win(id) else { return };
                    let tabs = &mut self.windows[to].tabs;
                    let at = (index as usize).min(tabs.len());
                    tabs.insert(at, session);
                    self.settle_tabs(to);
                    // A hidden window takes a tab (Keep in Background of a tab) but is no place
                    // for new sessions (FR-TAB-13): those stay with the window used before.
                    let hidden = self.windows[to]
                        .client
                        .and_then(|c| self.clients.get(c))
                        .and_then(Option::as_ref)
                        .is_some_and(|c| c.hidden);
                    if !hidden {
                        self.used(id);
                    }
                    self.activate(session);
                    self.tell_window_again(id);
                }
            }
            Msg::WindowClose { into } => self.close_window(slot, into),
            // Its own `WindowClose` may have come first: then there is nothing left to do. The quick
            // terminal keeps its tabs and takes none (FR-TAB-19).
            Msg::TabsFrom { window } => {
                let ordinary = |w: &usize| !self.windows[*w].quick;
                let into = self.client_window(slot).filter(ordinary).map(|w| self.windows[w].id);
                let from = self.win(window).filter(ordinary).and_then(|w| self.windows[w].client);
                if let (Some(into), Some(from)) = (into.filter(|&id| id != window), from) {
                    self.close_window(from, into);
                }
            }
            Msg::End { all, how } => self.end(slot, all, how),
            Msg::ReloadSettings => self.reload_settings(),
            // FR-TAB-14: the window in front is the one a new window takes its folder from, and
            // where `fermactl new` puts its tab. A hidden window (FR-TAB-13) is no place for new
            // sessions, whatever it says late.
            Msg::WindowFront => {
                let hidden = self.clients.get(slot).and_then(Option::as_ref).is_none_or(|c| c.hidden);
                if let Some(w) = self.client_window(slot).filter(|_| !hidden) {
                    self.used(self.windows[w].id);
                    self.comes_to(self.windows[w].active);
                }
            }
            // NFR-REL-5: the user freed space or fixed the folder; disk history allowed by
            // the settings is tried again.
            // The failure is answered either way: told no more, even when the settings have
            // turned the disk off since.
            Msg::RetryDisk => {
                let allowed = self.settings.budgets.disk && self.settings.history_root.is_some();
                for s in self.sessions.iter_mut().flatten() {
                    if allowed {
                        s.history.retry_disk();
                    }
                }
                self.disk_notices_answered();
                self.retry_saves();
            }
            Msg::Appearance { dark } => {
                if dark != self.settings.system_dark {
                    self.settings.system_dark = dark;
                    let c = self.settings.config.clone();
                    self.settings.apply_config(&c);
                    self.push_colors();
                }
            }
            Msg::Upgrade { path } => {
                // FR-SES-10: the same user only (NFR-SEC-1), and a program file.
                let path = PathBuf::from(path);
                if !path.is_file() {
                    self.reply_error(slot, &format!("{} is not a program", path.display()));
                    return;
                }
                if self.stops() {
                    self.reply_error(slot, STOPPING);
                    return;
                }
                log!("hand-over to {} requested", path.display());
                self.reply(slot, &Msg::Done);
                self.upgrade_to = Some((slot, path));
            }
            Msg::Shutdown => {
                log!("shutdown requested");
                self.reply(slot, &Msg::Done);
                self.quit = true;
            }
            _ => self.reply_error(slot, "unexpected message"),
        }
    }

    /// Sessions for `List`: tabs of every window in order, then sessions without a tab.
    fn fill_list(&mut self) {
        let mut ids: Vec<u32> = self.windows.iter().flat_map(|w| w.tabs.iter().copied()).collect();
        let loose: Vec<u32> =
            self.sessions.iter().flatten().filter(|s| s.kill.is_none() && !ids.contains(&s.id)).map(|s| s.id).collect();
        ids.extend(loose);
        // `fermactl list` took the look: the windows hear of it too.
        self.window_state_dirty |= self.fill_ids(&ids);
    }

    /// True when an agent came or went (FR-TAB-18) or a folder changed since the last look.
    fn fill_ids(&mut self, ids: &[u32]) -> bool {
        let mut news = false;
        self.list.clear();
        for &id in ids {
            if let Some(a) = self.pins.asleep.iter().find(|a| a.id == id) {
                self.list.push_session(&Daemon::asleep_info(a));
                continue;
            }
            let Some(slot) = self.slot_of(id) else { continue };
            let s = self.sessions[slot].as_mut().unwrap();
            let (fg, changed) = s.look_in_front();
            news |= changed;
            let dir = s.current_dir();
            // FR-WIN-6: the branch is that of the folder told (a program may have moved).
            if dir != s.line.place.dir {
                // `fermactl list` took the look: the windows hear of the folder too.
                news |= s.line.place.look(&dir, &mut self.heads, Instant::now());
            }
            let cwd = dir.to_string_lossy().into_owned();
            self.list.push_session(&s.info(&fg, &cwd));
        }
        news
    }

    fn fill_stats(&mut self) {
        let (pinned, pinned_bytes) = self.pinned_bytes();
        let l = &mut self.list;
        l.clear();
        let live: Vec<&Session> = self.sessions.iter().flatten().collect();
        l.push_counter("daemon.uptime_s", self.started.elapsed().as_secs());
        l.push_counter("daemon.footprint_bytes", ferma_pty::self_footprint());
        l.push_counter("daemon.wakeups", self.counters.wakeups);
        l.push_counter("daemon.sessions", live.len() as u64);
        l.push_counter("daemon.sessions_started", self.counters.sessions_started);
        l.push_counter("daemon.clients", self.clients.iter().flatten().count() as u64);
        l.push_counter("daemon.panics", self.counters.panics);
        l.push_counter("output.bytes", self.counters.bytes_read);
        l.push_counter("frames.sent", self.counters.frames);
        l.push_counter("frames.bytes", self.counters.frame_bytes);
        l.push_counter("agents.files_read", self.counters.agent_files);
        // FR-AG-13: the limits of the account, in percent, as its agents told them.
        for (name, limit) in [("five_hour", self.limits.five_hours), ("seven_day", self.limits.seven_days)] {
            if let Some((share, resets)) = limit {
                l.push_counter(&format!("limits.{name}"), u64::from(share));
                l.push_counter(&format!("limits.{name}_resets"), resets);
            }
        }
        let mut hot = 0;
        for s in &live {
            hot += s.term.heap_bytes() as u64;
            l.push_counter(&format!("session.{}.hot_bytes", s.id), s.term.heap_bytes() as u64);
            l.push_counter(&format!("session.{}.output_bytes", s.id), s.bytes_read);
            l.push_counter(&format!("session.{}.history_rows", s.id), s.term.history_len() as u64);
            l.push_counter(&format!("session.{}.input_queued_bytes", s.id), s.writeq.len() as u64);
        }
        l.push_counter("memory.hot_bytes", hot);
        let warm: usize = live.iter().map(|s| s.history.warm_bytes()).sum();
        let cold: u64 = live.iter().map(|s| s.history.cold_bytes()).sum();
        l.push_counter("memory.warm_bytes", warm as u64);
        let spare: usize = live.iter().map(|s| s.history.spare_bytes()).sum();
        l.push_counter("memory.history_spare_bytes", spare as u64);
        l.push_counter("disk.cold_bytes", cold);
        // FR-HIS-9: what Settings → History shows.
        l.push_counter("pinned.tabs", pinned);
        l.push_counter("pinned.bytes", pinned_bytes);
        for s in &live {
            l.push_counter(&format!("session.{}.warm_bytes", s.id), s.history.warm_bytes() as u64);
            l.push_counter(&format!("session.{}.cold_bytes", s.id), s.history.cold_bytes());
            l.push_counter(&format!("session.{}.rows_above", s.id), s.rows_above() as u64);
        }
    }

    fn broadcast_event(&mut self, session: u32, event: Event<'_>) {
        for c in self.clients.iter_mut().flatten() {
            if c.is_window() {
                c.send(&Msg::SessionEvent { session, event });
            }
        }
    }

    /// NFR-REL-5: what the histories have to tell, sent to the windows once per event; "the
    /// oldest history was dropped" at most once a minute per session.
    fn history_notices(&mut self, now: Instant) {
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            let Some(w) = s.history.warning.take() else { continue };
            let (id, kind, detail) = match w {
                ferma_history::Warning::DiskFailed { error, full } => (
                    s.id,
                    if full { ferma_proto::Notice::HistoryDiskFull } else { ferma_proto::Notice::HistoryDiskFailed },
                    error,
                ),
                ferma_history::Warning::DiskBehind => {
                    if s.dropped_noticed.is_some_and(|t| now.duration_since(t) < Duration::from_secs(60)) {
                        continue;
                    }
                    s.dropped_noticed = Some(now);
                    (s.id, ferma_proto::Notice::HistoryDropped, String::new())
                }
            };
            let detail = printable(&detail, 512);
            log!("session {id}: {kind:?} {detail}");
            if kind != ferma_proto::Notice::HistoryDropped
                && let Some(s) = self.sessions[slot].as_mut()
            {
                s.disk_notice = Some((kind, detail.clone()));
            }
            self.broadcast_event(id, Event::Notice { kind, detail: &detail });
        }
    }

    /// An event that only matters as its latest value: a window far behind does
    /// not get it (its tab state comes with the next `WindowState`).
    fn broadcast_lossy(&mut self, session: u32, event: Event<'_>) {
        for c in self.clients.iter_mut().flatten() {
            if c.is_window() && c.out.len() - c.sent <= LOSSY_BACKLOG {
                c.send(&Msg::SessionEvent { session, event });
            }
        }
    }

    /// FR-TAB-17: the progress of a session to its window, now or once the last word is
    /// `PROGRESS_EVERY` old: a program that says it thousands of times does not wake it as often.
    fn tell_progress(&mut self, slot: usize, now: Instant) {
        let Some(s) = self.sessions[slot].as_mut() else { return };
        let p = &mut s.progress;
        p.due = None;
        if p.now == p.told {
            return;
        }
        if let Some(t) = p.told_at.map(|t| t + PROGRESS_EVERY).filter(|t| *t > now) {
            p.due = Some(t);
            return;
        }
        (p.told, p.told_at) = (p.now, Some(now));
        let (id, now) = (s.id, p.now);
        // Only the window of the tab: the others show nothing of it and need not wake.
        let client = self.window_of(id).and_then(|w| self.windows[w].client);
        let Some(c) = client.and_then(|c| self.clients[c].as_mut()) else { return };
        if c.out.len() - c.sent <= LOSSY_BACKLOG {
            c.send(&Msg::SessionEvent { session: id, event: Event::Progress(now) });
        } else {
            // Far behind: the tab list it gets once it has caught up says it.
            c.state_pending = true;
        }
    }

    /// FR-AG-12: what the agent of a session does, to its window, now or once the last word is
    /// `DOING_EVERY` old. Only the window of the tab: the others show nothing of it.
    fn tell_doing(&mut self, slot: usize, now: Instant) {
        let Some(s) = self.sessions[slot].as_mut() else { return };
        let d = &mut s.doing;
        d.due = None;
        if !d.untold() {
            return;
        }
        if let Some(t) = d.told_at.map(|t| t + DOING_EVERY).filter(|t| *t > now) {
            d.due = Some(t);
            return;
        }
        d.told_at = Some(now);
        d.told();
        let (id, text, running_ms) = (s.id, d.text.clone(), d.running_ms());
        let client = self.window_of(id).and_then(|w| self.windows[w].client);
        let Some(c) = client.and_then(|c| self.clients[c].as_mut()) else { return };
        if c.out.len() - c.sent <= LOSSY_BACKLOG {
            c.send(&Msg::SessionEvent { session: id, event: Event::Doing { text: &text, running_ms } });
        } else {
            // Far behind: the tab list it gets once it has caught up says it.
            c.state_pending = true;
        }
    }

    /// FR-AG-13: the file of the tab's agent read again, off the loop: only a tab with Claude Code
    /// (FR-TAB-18), at most once in `AGENT_INFO_EVERY` unless `now_too` (a turn starts or ends).
    fn ask_agent(&mut self, slot: usize, now: Instant, now_too: bool) {
        let Some(s) = self.sessions[slot].as_mut() else { return };
        if s.seen.agent != Some(Agent::Claude)
            || (!now_too && s.agent_info.asked.is_some_and(|t| now.saturating_duration_since(t) < AGENT_INFO_EVERY))
        {
            return;
        }
        // A turn starts or ends: the status line of its last message comes 300 ms after the hook.
        if now_too {
            let i = &mut s.agent_info;
            let first = *i.due_first.get_or_insert(now);
            i.due = Some((now + AGENT_INFO_AFTER).min(first + AGENT_INFO_LATEST));
            return;
        }
        s.agent_info.asked = Some(now);
        ask_agent_file(&mut self.agent_reader, &self.waker, &self.settings.socket, &self.run_id, s.id);
    }

    /// FR-AG-13: the reads asked for a little after a hook, once they are due.
    fn agent_due(&mut self, now: Instant) {
        for s in self.sessions.iter_mut().flatten() {
            if s.agent_info.due.is_some_and(|t| t <= now) {
                (s.agent_info.due, s.agent_info.due_first, s.agent_info.asked) = (None, None, Some(now));
                ask_agent_file(&mut self.agent_reader, &self.waker, &self.settings.socket, &self.run_id, s.id);
            }
        }
    }

    /// FR-AG-13: what the files told, to the windows when it changes: the agent's to the window of
    /// its tab, the account's limits to every window.
    fn agent_news(&mut self) {
        let Some(reader) = &self.agent_reader else { return };
        let found: Vec<crate::agent_info::Found> = reader.found.try_iter().collect();
        for f in found {
            self.counters.agent_files += 1;
            let Some(told) = f.told else { continue };
            let Some(slot) = self.slot_of(f.session) else { continue };
            let s = self.sessions[slot].as_mut().unwrap();
            // Of another agent (one the tab's agent started), or of a conversation that ended here.
            let other = !s.conversation.is_empty() && told.conversation != s.conversation;
            let ended = !s.ended_conversation.is_empty() && told.conversation == s.ended_conversation;
            if s.seen.agent != Some(Agent::Claude) || other || ended {
                continue;
            }
            let i = &mut s.agent_info;
            if i.of != told.conversation {
                i.of.clone_from(&told.conversation);
            }
            if (&i.model, &i.effort, i.context) != (&told.model, &told.effort, told.context) {
                (i.model, i.effort, i.context) = (told.model.clone(), told.effort.clone(), told.context);
                let id = s.id;
                let client = self.window_of(id).and_then(|w| self.windows[w].client);
                if let Some(c) = client.and_then(|c| self.clients[c].as_mut()) {
                    let event = Event::Agent { model: &told.model, effort: &told.effort, context: told.context };
                    c.send(&Msg::SessionEvent { session: id, event });
                }
            }
            // The file of a tab where nothing happens is read again too, and tells what was. The clock may
            // have been set back. An agent that has just begun knows no limits yet.
            let wall = away::wall_clock_ms();
            let old = f.written < self.limits_at && self.limits_at <= wall;
            // The agent runs its status line without an answer too (another mode): with the limits of its
            // last one, however long ago. A count that began again has no answer yet either.
            let i = &mut self.sessions[slot].as_mut().unwrap().agent_info;
            let again = i.answers != 0 && (told.answers == i.answers || told.answers == 0);
            if told.limits == Limits::default() || again {
                continue;
            }
            i.answers = told.answers;
            if old {
                continue;
            }
            self.limits_at = f.written;
            // One not told yet (before the first answer of the API) leaves what was known.
            let limits = Limits {
                five_hours: told.limits.five_hours.or(self.limits.five_hours),
                seven_days: told.limits.seven_days.or(self.limits.seven_days),
            };
            let changed = limits != self.limits;
            self.limits = limits;
            self.limits_news(f.session, changed, wall);
        }
    }

    /// FR-AG-13: since when the limits are known (Unix seconds), once no agent has told any for
    /// `LIMITS_OLD`; 0: they are as of now.
    fn limits_known_since(&self, wall: u64) -> u64 {
        let old = self.limits != Limits::default()
            && self.limits_at != 0
            && wall >= self.limits_at.saturating_add(LIMITS_OLD.as_millis() as u64);
        if old { (self.limits_at / 1000).max(1) } else { 0 }
    }

    /// Tells the windows of the limits when they changed or grew old. `wall`: Unix milliseconds.
    fn limits_news(&mut self, session: u32, changed: bool, wall: u64) {
        let as_of = self.limits_known_since(wall);
        if changed || as_of != self.limits_as_of {
            self.limits_as_of = as_of;
            self.broadcast_event(session, Event::Limits { limits: self.limits, as_of });
        }
    }

    /// When the limits grow old: once, and nothing after it (NFR-IDLE-1). The clock on the wall goes on
    /// while the Mac sleeps: then the next event finds it.
    fn limits_due(&self, now: Instant) -> Option<Instant> {
        if self.limits == Limits::default() || self.limits_at == 0 || self.limits_as_of != 0 {
            return None;
        }
        let at = self.limits_at.saturating_add(LIMITS_OLD.as_millis() as u64);
        now.checked_add(Duration::from_millis(at.saturating_sub(away::wall_clock_ms()).max(20)))
    }

    /// Keys go to the program of the session in slot `sl`, or a piece of a paste, with the client
    /// that waits for it to be taken. `told`: a report the user did not make (`told_only`). False:
    /// nothing went, the program does not read.
    fn type_in(&mut self, sl: usize, bytes: &[u8], paste: Option<usize>, told: bool) -> bool {
        let Some(session) = self.sessions[sl].as_ref().map(|s| s.id) else { return false };
        if !told {
            self.at_the_tab(session);
            self.touched(session);
            self.heard(sl, bytes, paste.is_some());
        }
        let s = self.sessions[sl].as_mut().unwrap();
        s.typed |= paste.is_some() || !bytes.starts_with(b"\x1b") && bytes.iter().any(|&b| b >= b' ' && b != 0x7f);
        if s.writeq.len() + bytes.len() > MAX_WRITE_QUEUE {
            return false;
        }
        // Answered once the piece has gone to the program (pty_write).
        s.paste_waiters.extend(paste);
        s.last_input = Instant::now();
        if s.source == Source::Terminal && !told {
            // The user answered: the terminal signal no longer holds.
            s.source = Source::Heuristic;
        }
        let (front, asks, shown) = (s.front(), s.status == Status::Asking, s.prompt.front_n());
        let answered = !told && s.prompt.keys(bytes, paste.is_some(), front, asks, s.last_input);
        if !told && !prompt::looks_only(bytes) {
            // FR-AG-14: somebody answered, or typed: no notification so far is about what comes now.
            (s.waits_for, s.behind.wait) = (0, 0);
        }
        // The next request, if there is one: with a number of its own.
        let answered = s.next_request(shown, answered, s.last_input);
        s.writeq.extend(bytes);
        self.pty_write(sl);
        if answered {
            self.status_changed(session);
        }
        true
    }

    /// FR-AG-14: an answer from a notification, to the agent that waits for `wait` and to nothing
    /// else: looked at now, as whoever answers does not see the tab.
    fn answer_agent(&mut self, session: u32, wait: u64, reply: Option<&str>) -> Result<(), Refused> {
        let sl = self.slot_of(session).ok_or(Refused::Gone)?;
        let s = self.sessions[sl].as_mut().unwrap();
        // The agent may have ended with no output since: the shell would run the text.
        let changed = s.look_in_front().1;
        self.window_state_dirty |= changed;
        let s = self.sessions[sl].as_mut().unwrap();
        if s.exit_code.is_some() || s.seen.agent.is_none() {
            return Err(Refused::Gone);
        }
        let current = wait != 0 && s.wait() == wait;
        let Some(text) = reply else {
            if !current || s.status != Status::Asking {
                return Err(Refused::Old);
            }
            // Esc as the window writes it (`ferma-app`, `keys::encode`).
            let esc: &[u8] = if s.term.kitty_keyboard_flags() & 1 == 0 { b"\x1b" } else { b"\x1b[27u" };
            return if self.type_in(sl, esc, None, false) { Ok(()) } else { Err(Refused::Busy) };
        };
        let ended = matches!(s.status, Status::TurnDone | Status::Waiting) || s.takes_a_reply();
        // Not "a draft" to whoever replies twice: the first reply is what lies there.
        if ended && s.prompt.held() && (current || !s.prompt.entered()) {
            return Err(Refused::Draft);
        }
        if !current || !ended {
            return Err(Refused::Old);
        }
        // Without it each new line of the text would be an Enter; an agent at its prompt has it.
        if !s.term.modes().contains(ferma_core::Modes::BRACKETED_PASTE) {
            return Err(Refused::Busy);
        }
        let mut bytes = Vec::with_capacity(text.len() + 24);
        // Nothing in the text ends the paste or is a key (FR-IN-5).
        let plain: String = text.chars().filter(|&c| !c.is_control() || c == '\n' || c == '\t').collect();
        bytes.extend_from_slice(b"\x1b[200~");
        // Claude Code 2.1.355 runs a text that begins with `!` as a command, and asks nobody; and
        // an Enter after a `\` begins a new line. A space makes a message of both.
        bytes.extend(plain.starts_with('!').then_some(b' '));
        bytes.extend_from_slice(plain.as_bytes());
        bytes.extend(plain.ends_with('\\').then_some(b' '));
        bytes.extend_from_slice(b"\x1b[201~\r");
        if !self.type_in(sl, &bytes, None, false) {
            return Err(Refused::Busy);
        }
        Ok(())
    }

    fn status_changed(&mut self, id: u32) {
        let Some(slot) = self.slot_of(id) else { return };
        let s = self.sessions[slot].as_mut().unwrap();
        let (status, message, wait, agents) = (s.status, s.status_message.clone(), s.wait(), s.tell_of_agents());
        self.broadcast_event(id, Event::Status { status, message: &message, wait, agents });
        self.away_waits(slot);
        self.window_state_dirty = true;
    }

    fn activate(&mut self, id: u32) {
        let Some(w) = self.window_of(id) else { return };
        self.windows[w].active = id;
        self.window_state_dirty = true;
        // A hidden window's group only changes its tab in front: nobody sees it (FR-TAB-13).
        let client = self.windows[w].client.and_then(|c| self.clients[c].as_mut());
        if client.as_ref().is_some_and(|c| c.hidden) {
            return;
        }
        let size = client.as_ref().map(|c| c.size).filter(|s| s.0 > 0);
        if let Some(c) = client {
            c.show(Some(id));
            self.wake(id, size.map(|(c, r)| (c as u16, r as u16)));
        }
        if let Some(s) = self.session(id) {
            s.activity = false;
            s.attention = false;
            s.last_shown = Instant::now();
            if let Some(p) = s.pin.as_mut() {
                p.shown = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            }
        }
    }

    // ---- windows (FR-WIN-4) ----

    /// A window that hides is no place for new sessions (`fermactl new`, Focus): they go to a window
    /// that shows something (FR-TAB-13).
    fn window_hides(&mut self, slot: usize) {
        let Some(w) = self.client_window(slot) else { return };
        let shown = |x: &&TabWindow| {
            x.client.is_some_and(|c| {
                c != slot && self.clients.get(c).and_then(Option::as_ref).is_some_and(|c| c.view.is_some())
            })
        };
        // Of those left on the screen the one used last, not the first: a tab kept in the
        // background makes a window that hides at once. Of two alike the first.
        let last = |quick: bool| {
            let left = self.windows.iter().rev().filter(shown).filter(|x| quick || !x.quick);
            left.max_by_key(|x| x.used).map(|x| (x.id, x.quick))
        };
        let (any, ordinary) = (last(true), last(false));
        self.quick_last = any.is_some_and(|(_, quick)| quick);
        if self.windows[w].id == self.last_window
            && let Some((id, _)) = ordinary
        {
            self.last_window = id;
        }
    }

    fn win(&self, id: u32) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    fn window_of(&self, session: u32) -> Option<usize> {
        self.windows.iter().position(|w| w.tabs.contains(&session))
    }

    fn client_window(&self, slot: usize) -> Option<usize> {
        self.windows.iter().position(|w| w.client == Some(slot))
    }

    fn add_window(&mut self) -> usize {
        let frame = Default::default();
        let id = self.next_window;
        self.windows.push(TabWindow { id, tabs: Vec::new(), active: 0, client: None, frame, quick: false, used: 0 });
        self.next_window += 1;
        self.windows.len() - 1
    }

    /// The window a client shows: a new one around `adopt`, the asked one, the first
    /// that no client shows, or a new empty one.
    fn attach_window(&mut self, slot: usize, window: u32, adopt: u32) -> usize {
        if let Some(w) = self.client_window(slot) {
            self.windows[w].client = None;
        }
        let w = if adopt != 0 && self.window_of(adopt).is_some() {
            self.take_tab(adopt);
            let w = self.add_window();
            self.windows[w].tabs.push(adopt);
            self.windows[w].active = adopt;
            w
        } else if adopt != 0 {
            // Made for a tab that ended meanwhile (Keep in Background, a tab carried out of its
            // window): an empty window of its own, not another's, and no shell (`WindowAttach`):
            // the window hears it has no tabs and goes.
            self.add_window()
        } else if let Some(w) = self.ordinary(|w| w.client.is_none() && (window == 0 || w.id == window)) {
            w
        } else {
            self.add_window()
        };
        self.windows[w].client = Some(slot);
        let id = self.windows[w].id;
        if let Some(c) = self.client(slot) {
            c.window = Some(id);
        }
        // Windows emptied by `take_tab` and shown by nobody go.
        self.windows.retain(|x| x.client.is_some() || !x.tabs.is_empty());
        self.win(id).unwrap_or(0)
    }

    /// Takes a tab out of its window without ending the session; the window shows
    /// its next tab.
    fn take_tab(&mut self, id: u32) {
        let Some(w) = self.window_of(id) else { return };
        let win = &mut self.windows[w];
        let i = win.tabs.iter().position(|&t| t == id).unwrap_or(0);
        win.tabs.remove(i);
        if win.active == id {
            let next = win.tabs.get(i).or_else(|| win.tabs.get(i.wrapping_sub(1))).copied();
            match next {
                Some(n) => self.activate(n),
                None => {
                    let win = &mut self.windows[w];
                    win.active = 0;
                    if let Some(c) = win.client.and_then(|c| self.clients[c].as_mut()) {
                        c.view = None;
                    }
                }
            }
        }
        self.window_state_dirty = true;
    }

    /// The window of this client closes; its tabs move to window `into` so that no
    /// session ends with it (sessions outlive windows, FR-WIN-3).
    fn close_window(&mut self, slot: usize, into: u32) {
        let Some(me) = self.client_window(slot) else { return };
        let my_id = self.windows[me].id;
        // The asked window, else one a client shows, else any other; not the quick terminal.
        let target = self
            .win(into)
            .filter(|&t| t != me && !self.windows[t].quick)
            .or_else(|| self.ordinary(|w| w.id != my_id && w.client.is_some()))
            .or_else(|| self.ordinary(|w| w.id != my_id));
        let Some(target) = target else {
            // The only window: it keeps its tabs for the next start.
            self.windows[me].client = None;
            return;
        };
        let tabs = std::mem::take(&mut self.windows[me].tabs);
        let target_id = self.windows[target].id;
        self.windows[target].tabs.extend(tabs);
        self.settle_tabs(target);
        self.tell_window_again(target_id);
        self.windows.retain(|w| w.id != my_id);
        if self.last_window == my_id {
            self.last_window = target_id;
        }
        if let Some(c) = self.client(slot) {
            c.window = None;
            c.view = None;
        }
        self.window_state_dirty = true;
    }

    /// The disk failures are answered: told no more, and every window takes down what it
    /// shows about them (the retry may have come from another window).
    fn disk_notices_answered(&mut self) {
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            if s.disk_notice.take().is_some() {
                let id = s.id;
                self.broadcast_event(id, Event::Notice { kind: ferma_proto::Notice::HistoryDiskRetried, detail: "" });
            }
        }
    }

    /// A window got tabs from another: after its next tab list it hears what their histories
    /// still have to say (NFR-REL-5), as the window they came from did.
    fn tell_window_again(&mut self, window: u32) {
        let client = self.win(window).and_then(|w| self.windows[w].client);
        if let Some(c) = client.and_then(|c| self.clients[c].as_mut()) {
            c.notices_pending = true;
        }
    }

    /// The tab list goes to windows that are not far behind; a window that is
    /// gets the latest list once it has caught up (section 4.3).
    fn send_window_state(&mut self) {
        if std::mem::take(&mut self.window_state_dirty) {
            for c in self.clients.iter_mut().flatten().filter(|c| c.is_window()) {
                c.state_pending = true;
            }
        }
        let ready = |c: &Client| c.state_pending && c.out.len() - c.sent <= LOSSY_BACKLOG;
        if !self.clients.iter().flatten().any(ready) {
            return;
        }
        let unclaimed = self.windows.iter().filter(|w| w.client.is_none() && !w.quick && !w.tabs.is_empty()).count();
        let unclaimed = u16::try_from(unclaimed).unwrap_or(u16::MAX);
        for slot in 0..self.clients.len() {
            if !self.clients[slot].as_ref().is_some_and(ready) {
                continue;
            }
            let Some(w) = self.client_window(slot) else { continue };
            let (id, active, tabs) = (self.windows[w].id, self.windows[w].active, self.windows[w].tabs.clone());
            self.fill_ids(&tabs);
            // FR-TAB-17: the list says the progress too: the window knows it now.
            for s in self.sessions.iter_mut().flatten().filter(|s| tabs.contains(&s.id)) {
                (s.progress.told, s.progress.due) = (s.progress.now, None);
                // FR-AG-12: and what the agent is doing.
                s.doing.told();
            }
            let c = self.clients[slot].as_mut().unwrap();
            c.state_pending = false;
            let asked = c.asked;
            c.send(&Msg::WindowState { window: id, active, unclaimed, asked, tabs: self.list.as_list() });
            // NFR-REL-5: a disk failure no window heard (Ferma was closed) is told now.
            if std::mem::take(&mut c.notices_pending) {
                for s in self.sessions.iter().flatten().filter(|s| tabs.contains(&s.id)) {
                    if let Some((kind, detail)) = &s.disk_notice {
                        c.send(&Msg::SessionEvent { session: s.id, event: Event::Notice { kind: *kind, detail } });
                    }
                }
            }
        }
    }

    // ---- sessions ----

    /// The core settings of a session: hot history rows and theme colours.
    fn term_config(&self) -> ferma_core::Config {
        ferma_core::Config {
            max_history: self.settings.history_rows,
            foreground: self.settings.colors[0],
            background: self.settings.colors[1],
            cursor: self.settings.colors[2],
        }
    }

    /// History budgets of one session; no disk without a history folder.
    fn session_budgets(&self) -> Budgets {
        Budgets { disk: self.settings.budgets.disk && self.settings.history_root.is_some(), ..self.settings.budgets }
    }

    /// FR-TAB-14: the session a new tab or window takes its folder from: the tab in front of
    /// `window`, else in front of the window used last (the quick terminal too, while it is
    /// shown), else the tab shown last.
    fn current_tab(&self, window: Option<u32>) -> Option<u32> {
        let live = |id: u32| self.sessions.iter().flatten().any(|s| s.id == id && s.kill.is_none());
        let front = |w: u32| self.win(w).map(|w| self.windows[w].active).filter(|&a| live(a));
        let quick = self.quick_used().map(|w| self.windows[w].id);
        window.and_then(front).or_else(|| quick.and_then(front)).or_else(|| front(self.last_window)).or_else(|| {
            self.sessions.iter().flatten().filter(|s| s.kill.is_none()).max_by_key(|s| s.last_shown).map(|s| s.id)
        })
    }

    /// FR-WIN-7, New Tab in Folder…: the folder the user chose, when it is a folder a session
    /// can start in (looked at as the folder of new tabs is, FR-TAB-14: a disk that does not
    /// answer holds nothing up); else the window is told and None. Empty: none chosen.
    fn chosen_folder(&mut self, slot: usize, cwd: &str) -> Option<PathBuf> {
        if cwd.is_empty() {
            return None;
        }
        let dir = PathBuf::from(cwd);
        if dir.is_absolute() && self.folders.usable(&dir) {
            // `new_session` takes the answer: one look at a disk that is not local.
            self.folders.vouch(&dir);
            return Some(dir);
        }
        self.reply_error(slot, &format!("Can't open {cwd}: no such folder, or its disk does not answer"));
        None
    }

    /// A window shows its tabs (FR-WIN-4); a new one without tabs gets one, in `cwd` when
    /// given and usable (New Tab in Folder… with Option, FR-WIN-7), else where the settings say
    /// new windows open (FR-TAB-14).
    fn window_attach(&mut self, slot: usize, window: u32, adopt: u32, cols: u16, rows: u16, cwd: &str) {
        let w = self.attach_window(slot, window, adopt);
        self.show_group(slot, self.windows[w].id, adopt == 0, cols, rows, cwd);
    }

    /// The window of `slot` shows its group `id`, the quick terminal too; `fill`: with a shell
    /// when it has no tabs.
    fn show_group(&mut self, slot: usize, id: u32, fill: bool, cols: u16, rows: u16, cwd: &str) {
        if fill && self.win(id).is_some_and(|w| self.windows[w].tabs.is_empty()) {
            // A new window (FR-TAB-14): the tab it takes its folder from is in another.
            let (cwd_dir, gone) = match self.chosen_folder(slot, cwd) {
                Some(dir) => (Some(dir), None),
                None => self.start_dir(true, None),
            };
            match self.new_session(Vec::new(), cwd_dir, String::new(), cols, rows, Some(id)) {
                Ok(session) => self.tell_folder_gone(session, gone.as_deref()),
                Err(e) => {
                    if gone.is_some() {
                        self.folder_told[1] = None;
                    }
                    self.reply_error(slot, &format!("cannot start the shell: {e}"));
                }
            }
        }
        let Some(w) = self.win(id) else { return };
        let win = &mut self.windows[w];
        if !win.tabs.contains(&win.active) {
            win.active = win.tabs.first().copied().unwrap_or(0);
        }
        let active = win.active;
        self.used(id);
        // FR-TAB-15: where the windows of the last run were, before the tabs of this one; and
        // whether the quick terminal has tabs (FR-TAB-19).
        if !self.quick_last {
            let own = self.windows[w].frame;
            let mut others = ListBuf::default();
            for x in self.windows.iter().filter(|x| x.client.is_none() && !x.quick && !x.tabs.is_empty()) {
                others.push_frame(x.id, &x.frame);
            }
            let quick = self.quick_group().is_some_and(|g| !self.windows[g].tabs.is_empty());
            if own.is_known() || others.count > 0 || quick {
                self.reply(slot, &Msg::WindowPlaces { own, others: others.as_list(), quick });
            }
        }
        self.wake(active, Some((cols, rows)));
        self.pins.check_limits = true;
        self.resize_session(active, cols, rows);
        if let Some(s) = self.session(active) {
            s.activity = false;
            s.attention = false;
        }
        if let Some(c) = self.client(slot) {
            c.show((active != 0).then_some(active));
            c.notices_pending = true;
            c.hidden = false;
            c.leaving = false;
        }
        self.window_state_dirty = true;
    }

    /// FR-TAB-14: where a new tab (or, with `for_window`, a new window) opens by the settings;
    /// None is the home folder. Also the folder of one's own the settings name when it does not
    /// open, once, for the window to tell.
    fn start_dir(&mut self, for_window: bool, window: Option<u32>) -> (Option<PathBuf>, Option<String>) {
        let config = &self.settings.config;
        let setting = if for_window { config.new_window_dir.clone() } else { config.new_tab_dir.clone() };
        match setting {
            NewDir::Home => (None, None),
            NewDir::Current => {
                let id = self.current_tab(window);
                (id.and_then(|id| self.session(id)).map(|s| s.new_tab_dir()), None)
            }
            NewDir::Path(written) => {
                let dir = NewDir::Path(written.clone()).folder(&ferma_pty::home_dir()).unwrap_or_default();
                let told = &mut self.folder_told[usize::from(for_window)];
                if self.folders.usable(&dir) {
                    *told = None;
                    // `new_session` takes the answer: one look at a disk that is not local.
                    self.folders.vouch(&dir);
                    return (Some(dir), None);
                }
                if told.as_deref() == Some(written.as_str()) {
                    return (None, None);
                }
                *told = Some(written.clone());
                (None, Some(written))
            }
        }
    }

    /// The window of a new `session` says its folder of one's own did not open (FR-TAB-14).
    fn tell_folder_gone(&mut self, session: u32, written: Option<&str>) {
        let Some(written) = written else { return };
        let client = self.window_of(session).and_then(|w| self.windows[w].client);
        if let Some(c) = client.and_then(|c| self.clients[c].as_mut()) {
            let event = Event::Notice { kind: ferma_proto::Notice::FolderGone, detail: written };
            c.send(&Msg::SessionEvent { session, event });
        }
    }

    fn new_session(
        &mut self,
        argv: Vec<String>,
        cwd: Option<PathBuf>,
        name: String,
        cols: u16,
        rows: u16,
        window: Option<u32>,
    ) -> io::Result<u32> {
        if self.stops() {
            return Err(io::Error::other(STOPPING));
        }
        let id = self.next_id;
        let use_default = argv.is_empty();
        let argv = if use_default { self.settings.default_command.clone() } else { argv };
        let home = ferma_pty::home_dir();
        let cwd = cwd.filter(|p| self.folders.usable(p)).unwrap_or_else(|| home.clone());
        let new = NewSession {
            id,
            argv,
            cwd,
            name,
            cols: cols.clamp(1, 1000),
            rows: rows.clamp(1, 500),
            socket: self.settings.socket.clone(),
            history_dir: self
                .settings
                .history_root
                .as_ref()
                .map(|r| r.join(format!("{}-{id}", std::process::id())))
                .unwrap_or_default(),
            budgets: self.session_budgets(),
            worker: Some(self.worker.clone()),
            config: self.term_config(),
            integration: if self.settings.shell_integration { crate::shell::dir() } else { None },
            run: self.run_id.clone(),
        };
        // A folder that went, or that it may not enter, between the look and the start: the
        // home folder (FR-TAB-14).
        let mut s = match Session::spawn(new.clone()) {
            Err(e) if new.cwd != home => {
                log!("session {id} cannot start in {}: {e}; starting in the home folder", new.cwd.display());
                Session::spawn(NewSession { cwd: home, ..new })?
            }
            r => r?,
        };
        // The default command, even when configured, closes its tab on exit 0 (FR-SES-5).
        s.default_shell = use_default;
        // A restart starts the default command as it is then (the settings may have changed).
        if use_default {
            s.argv = Some(Vec::new());
        }
        self.next_id += 1;
        let slot = insert(&mut self.sessions, s);
        let fd = self.sessions[slot].as_ref().unwrap().pty.fd();
        self.poll.registry().register(&mut SourceFd(&fd), session_token(slot), Interest::READABLE)?;
        // The asked window, else the one used last, else the first, else a new one. The quick
        // terminal only while it is on the screen (FR-TAB-19).
        let asked = window.and_then(|w| self.win(w)).or_else(|| self.quick_used());
        let w = match asked.or_else(|| self.win(self.last_window)).or_else(|| self.ordinary(|_| true)) {
            Some(w) => w,
            None => self.add_window(),
        };
        self.windows[w].tabs.push(id);
        self.counters.sessions_started += 1;
        self.window_state_dirty = true;
        log!("session {id} started");
        Ok(id)
    }

    /// FR-TAB-3: a tab the user closes, for Reopen Closed Tab: where it was and what it ran.
    fn remember_closed(&mut self, id: u32) {
        let Some(w) = self.window_of(id) else { return };
        let (window, index) = (self.windows[w].id, self.windows[w].tabs.iter().position(|&t| t == id).unwrap_or(0));
        let closed = if let Some(a) = self.asleep(id) {
            let m = &a.meta;
            let Some(argv) = m.argv.clone() else { return };
            Closed { window, index, cwd: PathBuf::from(&m.cwd), argv, name: m.name.clone(), muted: m.muted }
        } else {
            let Some(s) = self.session(id) else { return };
            let Some(argv) = s.argv.clone() else { return };
            Closed { window, index, cwd: s.new_tab_dir(), argv, name: s.name.clone(), muted: s.muted }
        };
        // One bigger than the whole budget is not kept: it would push the others out for nothing.
        if closed.bytes() > CLOSED_BYTES {
            return;
        }
        self.closed.push_back(closed);
        while self.closed.len() > CLOSED_KEPT || self.closed.iter().map(Closed::bytes).sum::<usize>() > CLOSED_BYTES {
            self.closed.pop_front();
        }
    }

    /// FR-TAB-3, Reopen Closed Tab: the newest tab closed in the client's window comes back in
    /// its place: its command in its folder, with its name and Mute Tab.
    fn reopen(&mut self, slot: usize, cols: u16, rows: u16) {
        let Some(window) = self.client_window(slot).map(|w| self.windows[w].id) else { return };
        // This window's newest; else the newest of a window that is gone (its last tab was
        // closed), which comes into this one, at the end.
        let mine = self.closed.iter().rposition(|c| c.window == window);
        let gone = || self.closed.iter().rposition(|c| self.win(c.window).is_none());
        let Some(at) = mine.or_else(gone) else {
            self.reply_error(slot, "No closed tab to reopen in this window");
            return;
        };
        let Some(mut c) = self.closed.remove(at) else { return };
        if c.window != window {
            c.index = usize::MAX;
        }
        if !self.folders.usable(&c.cwd) {
            let shown = c.cwd.display().to_string();
            self.reply_error(
                slot,
                &format!("Can't reopen the tab: its folder {shown} is gone or its disk does not answer"),
            );
            return;
        }
        self.folders.vouch(&c.cwd);
        let new = match self.new_session(c.argv, Some(c.cwd), c.name, cols, rows, Some(window)) {
            Ok(new) => new,
            Err(e) => {
                self.reply_error(slot, &format!("Can't reopen the tab: {e}"));
                return;
            }
        };
        if let Some(s) = self.session(new) {
            s.muted = c.muted;
        }
        if let Some(w) = self.win(window) {
            let tabs = &mut self.windows[w].tabs;
            tabs.retain(|&t| t != new);
            let at = c.index.min(tabs.len());
            tabs.insert(at, new);
            self.settle_tabs(w);
        }
        self.comes_to(new);
        self.activate(new);
    }

    /// FR-SES-5, Restart Tab Command: an ended tab's command again, with its arguments, in its
    /// folder, in its place and with its name; the ended session goes. With `go_on` its
    /// conversation does as well (FR-AG-11). The error is for the user.
    fn restart(&mut self, id: u32, cols: u16, rows: u16, go_on: bool) -> Result<(), String> {
        let Some(s) = self.session(id) else { return Err("Can't restart: no such tab".into()) };
        if s.exit_code.is_none() {
            return Err("Can't restart: its command is still running".into());
        }
        let Some(argv) = s.argv.clone() else {
            return Err(
                "Can't restart: this tab started before Ferma kept its command (an update came in between)".into()
            );
        };
        let run = s.continues().filter(|_| go_on).unwrap_or_else(|| argv.clone());
        let talk = s.talk.clone().filter(|_| go_on);
        let (cwd, name, muted, command) = (s.new_tab_dir(), s.name.clone(), s.muted, s.command.clone());
        let Some(window) = self.window_of(id).map(|w| self.windows[w].id) else { return Ok(()) };
        // FR-TAB-16: restarted from its menu, a tab in the back stays there.
        let front = self.win(window).map_or(0, |w| self.windows[w].active);
        // In its folder or not at all: not quietly in the home folder (FR-TAB-14 looks at it).
        if !self.folders.usable(&cwd) {
            let shown = cwd.display();
            return Err(format!("Can't restart: its folder {shown} is gone or its disk does not answer"));
        }
        self.folders.vouch(&cwd);
        let new = self
            .new_session(run, Some(cwd), name, cols, rows, Some(window))
            .map_err(|e| format!("Can't restart: {e}"))?;
        if let Some(s) = self.session(new) {
            s.muted = muted;
            if let Some(talk) = talk {
                // The tab is still that of its own command.
                (s.argv, s.command) = (Some(argv), command);
                s.offer = if s.default_shell { Offer::Asked } else { Offer::None };
                s.talk = Some(Talk { trying: !s.default_shell, declined: false, ..talk });
            }
        }
        if let Some(w) = self.win(window) {
            let tabs = &mut self.windows[w].tabs;
            tabs.retain(|&t| t != new);
            let at = tabs.iter().position(|&t| t == id).map_or(tabs.len(), |i| i + 1);
            tabs.insert(at, new);
        }
        self.close_session(id);
        self.activate(if front == id { new } else { front });
        Ok(())
    }

    /// Removes the tab and starts killing the session (FR-SES-4). False when unknown.
    fn close_session(&mut self, id: u32) -> bool {
        let Some(slot) = self.slot_of(id) else { return false };
        self.remove_tab(id);
        let grace = self.settings.kill_grace;
        let s = self.sessions[slot].as_mut().unwrap();
        let fd = s.pty.fd();
        if fd >= 0 {
            let _ = self.poll.registry().deregister(&mut SourceFd(&fd));
        }
        s.begin_kill(Instant::now(), grace);
        // Nothing more goes to this program: a paste waiting for it moves on.
        for w in std::mem::take(&mut s.paste_waiters) {
            if let Some(c) = self.clients.get_mut(w).and_then(Option::as_mut) {
                c.send(&Msg::PasteTaken { session: id });
            }
        }
        self.more.retain(|&m| m != slot);
        // The user closed the last session (a tab, a window, exit, Cmd+Q): the window app
        // quits, and fermad follows once the sessions are gone and no client is left
        // (FR-WIN-3, FR-SES-7). Not when fermad itself stops (a shutdown sets `quit` first), nor
        // while a pinned tab is left to look at (FR-TAB-15) or the quick terminal is on (FR-WIN-11).
        self.nothing_left();
        true
    }

    fn nothing_left(&mut self) {
        let tabs = self.windows.iter().any(|w| !w.tabs.is_empty());
        if !self.quit && !self.stays() && !tabs && self.sessions.iter().flatten().all(|s| s.kill.is_some()) {
            for c in self.clients.iter_mut().flatten().filter(|c| c.is_window()) {
                c.send(&Msg::NoSessions);
            }
        }
    }

    fn remove_tab(&mut self, id: u32) {
        if self.window_of(id).is_some() {
            self.take_tab(id);
            self.windows.retain(|w| w.client.is_some() || !w.tabs.is_empty());
            self.session_gone(id);
            self.window_state_dirty = true;
        }
    }

    fn pty_fd(&self, slot: usize) -> RawFd {
        self.sessions[slot].as_ref().map_or(-1, |s| s.pty.fd())
    }

    fn pty_write(&mut self, slot: usize) {
        let fd = self.pty_fd(slot);
        let Some(s) = self.sessions.get_mut(slot).and_then(Option::as_mut) else { return };
        if fd < 0 {
            s.writeq.clear();
        }
        while fd >= 0 && !s.writeq.is_empty() {
            let (a, _) = s.writeq.as_slices();
            let chunk = &a[..a.len().min(16 * 1024)];
            match s.pty.write(chunk) {
                Ok(n) => {
                    s.writeq.drain(..n);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    s.writeq.clear();
                    break;
                }
            }
        }
        if s.writeq.capacity() > 1024 * 1024 && s.writeq.is_empty() {
            s.writeq = Default::default();
        }
        if s.writeq.is_empty() && !s.paste_waiters.is_empty() {
            // FR-IN-6: the paste piece went to the program; the window sends the next one.
            let session = s.id;
            for w in s.paste_waiters.drain(..) {
                if let Some(c) = self.clients.get_mut(w).and_then(Option::as_mut) {
                    c.send(&Msg::PasteTaken { session });
                }
            }
        }
        if fd < 0 {
            return;
        }
        let want = !s.writeq.is_empty();
        if want != s.write_registered {
            let interest = if want { Interest::READABLE | Interest::WRITABLE } else { Interest::READABLE };
            let _ = self.poll.registry().reregister(&mut SourceFd(&fd), session_token(slot), interest);
            s.write_registered = want;
        }
    }

    /// Reads up to the budget from each session with data; sessions that hit the
    /// budget stay in `more` for the next iteration.
    fn read_sessions(&mut self) {
        let mut pending = std::mem::replace(&mut self.more, std::mem::take(&mut self.more_spare));
        let mut panicked = Vec::new();
        for &slot in &pending {
            let Some(s) = self.sessions.get_mut(slot).and_then(Option::as_mut) else { continue };
            if s.pty.is_closed() || s.eof {
                continue;
            }
            if let Some(p) = s.pin.as_ref() {
                s.history.set_redraws(p.redraws(Instant::now()));
            }
            let mut budget = READ_BUDGET;
            let mut again = false;
            s.seen.reading();
            while budget > 0 {
                let want = budget.min(self.buf.len());
                match s.pty.read(&mut self.buf[..want]) {
                    Ok(0) => {
                        s.eof = true;
                        break;
                    }
                    Ok(n) => {
                        budget -= n;
                        s.bytes_read += n as u64;
                        self.counters.bytes_read += n as u64;
                        let data = &self.buf[..n];
                        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            if test_panic(data) {
                                panic!("FERMA_TEST_PANIC: a panic asked for by a test");
                            }
                            s.term.advance(data, &mut s.history);
                        }));
                        if ok.is_err() {
                            recover_from_panic(s);
                            self.counters.panics += 1;
                            panicked.push(s.id);
                        }
                        s.changed = true;
                        if budget == 0 {
                            again = true;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        s.seen.read_all();
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        // EIO: every slave descriptor is closed.
                        s.eof = true;
                        break;
                    }
                }
            }
            if s.eof {
                let fd = s.pty.fd();
                if fd >= 0 {
                    let _ = self.poll.registry().deregister(&mut SourceFd(&fd));
                }
            }
            if again {
                self.more.push(slot);
            }
        }
        pending.clear();
        self.more_spare = pending;
        for id in panicked {
            self.screen_reset(id);
        }
        self.enforce_warm_total();
    }

    /// Section 4.6: under memory pressure the warm tier goes to disk, block by block
    /// as the history thread takes them (it wakes the loop after each write).
    /// Sessions without disk keep theirs.
    fn relieve_pressure(&mut self) {
        if !self.pressure {
            return;
        }
        let mut left = false;
        for s in self.sessions.iter_mut().flatten() {
            s.history.trim();
        }
        for s in self.sessions.iter_mut().flatten().filter(|s| s.history.disk_enabled()) {
            while s.history.spill_oldest() {}
            left |= s.history.disk_enabled() && s.history.warm_only_bytes() > 0;
        }
        self.pressure = left;
    }

    /// The cold budget of all sessions (FR-HIS-3, 10 GB by default): the session
    /// with the most cold history drops its oldest segment until the total fits.
    fn enforce_cold_total(&mut self) {
        loop {
            let total: u64 = self.sessions.iter().flatten().map(|s| s.history.cold_bytes()).sum();
            let total = total + self.pins.asleep.iter().map(|a| a.meta.bytes).sum::<u64>();
            if total <= self.settings.cold_total {
                return;
            }
            // FR-HIS-9: the ordinary tabs first; the pinned ones promised to keep theirs.
            let plain = self.sessions.iter_mut().flatten().filter(|s| s.pin.is_none());
            let dropped = plain.max_by_key(|s| s.history.cold_bytes()).map_or(0, |s| s.history.drop_oldest_segment());
            if dropped == 0 && !self.trim_largest_pin() {
                return;
            }
        }
    }

    /// The window saved the settings or saw the file change (FR-CFG-3).
    fn reload_settings(&mut self) {
        let (config, warnings) = ferma_config::load_over(&self.settings.config);
        for w in &warnings {
            log!("settings: {w}");
        }
        self.settings.apply_config(&config);
        // History no longer goes to disk: a disk failure is no longer anything to do about.
        if !self.settings.budgets.disk {
            self.disk_notices_answered();
        }
        self.push_colors();
        self.pin_budgets();
        self.enforce_warm_total();
        self.enforce_cold_total();
        log!("settings reloaded");
    }

    /// Colours of the settings into running sessions: what OSC 10/11/12 report.
    fn push_colors(&mut self) {
        let [fg, bg, cursor] = self.settings.colors;
        for s in self.sessions.iter_mut().flatten() {
            s.config.foreground = fg;
            s.config.background = bg;
            s.config.cursor = cursor;
            s.term.set_colors(fg, bg, cursor);
        }
    }

    /// The warm budget of all sessions (FR-HIS-3, ADR-0006): sessions shown longest
    /// ago move their oldest blocks to disk (or drop them without disk, FR-HIS-4)
    /// until the total fits. Blocks on their way to disk count as freed.
    fn enforce_warm_total(&mut self) {
        let mut total: usize = self.sessions.iter().flatten().map(|s| s.history.warm_bytes()).sum();
        if total <= self.settings.warm_total {
            return;
        }
        let now = Instant::now();
        let mut order = std::mem::take(&mut self.spill_order);
        order.clear();
        for (i, s) in self.sessions.iter().enumerate() {
            let Some(s) = s.as_ref().filter(|s| s.history.warm_only_bytes() > 0) else { continue };
            let shown = self.clients.iter().flatten().any(|c| c.view == Some(s.id));
            order.push((if shown { now } else { s.last_shown }, i));
        }
        order.sort_unstable();
        for &(_, slot) in &order {
            let s = self.sessions[slot].as_mut().unwrap();
            while total > self.settings.warm_total {
                let before = s.history.warm_only_bytes();
                if !s.history.spill_oldest() {
                    break;
                }
                total = total.saturating_sub(before - s.history.warm_only_bytes());
            }
            if total <= self.settings.warm_total {
                break;
            }
        }
        self.spill_order = order;
    }

    /// Every viewer of the session needs a full update with fresh tables.
    fn screen_reset(&mut self, id: u32) {
        for c in self.clients.iter_mut().flatten() {
            if c.view == Some(id) {
                c.need_full = true;
                c.mark.reset();
            }
        }
    }

    /// Resizes a session; its viewers get a full update at the new size.
    fn resize_session(&mut self, id: u32, cols: u16, rows: u16) {
        let Some(s) = self.session(id) else { return };
        let mut changed = false;
        if !guarded(s, |s| changed = s.resize(cols, rows)) {
            self.counters.panics += 1;
            self.screen_reset(id);
        }
        if !changed {
            // Same size: nothing to resend (a client asking again must not cause a
            // stream of full frames).
            return;
        }
        for c in self.clients.iter_mut().flatten() {
            if c.view == Some(id) {
                c.need_full = true;
            }
        }
    }

    /// Tells everyone who shows or lists the session that it is gone.
    fn session_gone(&mut self, id: u32) {
        for c in self.clients.iter_mut().flatten() {
            if c.view == Some(id) || c.is_window() {
                c.send(&Msg::SessionEvent { session: id, event: Event::Closed });
            }
            if c.view == Some(id) {
                c.view = None;
            }
        }
        // A disk failure goes with its tab (NFR-REL-5): the windows take the message down, and
        // hear again, after their next tab list, the failures of the tabs that remain.
        let had = self.slot_of(id).and_then(|s| self.sessions[s].as_mut()).and_then(|s| s.disk_notice.take());
        if had.is_some() {
            self.broadcast_event(id, Event::Notice { kind: ferma_proto::Notice::HistoryDiskRetried, detail: "" });
            if self.sessions.iter().flatten().any(|s| s.disk_notice.is_some()) {
                for c in self.clients.iter_mut().flatten().filter(|c| c.is_window()) {
                    c.notices_pending = true;
                }
                self.window_state_dirty = true;
            }
        }
    }

    /// Terminal responses, events, status heuristics and dirty rows after reading.
    fn after_output(&mut self, now: Instant) {
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            if !s.changed {
                continue;
            }
            // FR-AG-13: an agent that prints is at work: what it tells of itself, now and then.
            if s.seen.agent == Some(Agent::Claude)
                && s.agent_info.asked.is_none_or(|t| now.saturating_duration_since(t) >= AGENT_INFO_EVERY)
            {
                s.agent_info.asked = Some(now);
                ask_agent_file(&mut self.agent_reader, &self.waker, &self.settings.socket, &self.run_id, s.id);
            }
            if !s.term.responses().is_empty() {
                // NFR-SEC-4 keeps replies free of output data; this keeps their
                // amount bounded when the program never reads them.
                if s.writeq.len() < MAX_REPLY_QUEUE {
                    s.writeq.extend(s.term.responses());
                }
                s.term.clear_responses();
                self.pty_write(slot);
            }
            let s = self.sessions[slot].as_mut().unwrap();
            let id = s.id;
            // FR-TAB-18: before the events, so that a title is known for the agent's or the shell's.
            self.window_state_dirty |= s.front_changed() && s.look_in_front().1;
            // Events of one pass are merged: a flood of BEL or titles costs one
            // event per read, not one per byte.
            let (mut title, mut cwd, mut bell, mut note, mut clip) = (None, None, false, None, None);
            let (mut prompted, mut line_changed, mut cleared, mut marked) = (false, false, false, false);
            let (mut went_on, mut ended) = (false, None);
            for e in s.term.drain_events() {
                match e {
                    CoreEvent::Title(t) => {
                        // Each of them: the one that stood may be followed by one at work.
                        went_on |= s.title_sign.starts(&t);
                        if s.title_sign.works || s.title_sign.stands {
                            ended = s.behind.title(s.title_sign.works, now).or(ended);
                        }
                        title = Some(t);
                    }
                    CoreEvent::WorkingDirectory { path, host } => cwd = Some((path, host)),
                    CoreEvent::Bell => bell = true,
                    CoreEvent::Notification { title, body } => note = Some((title, body)),
                    CoreEvent::Progress(p) => s.progress.said(p),
                    CoreEvent::ClipboardWrite(data) => clip = Some(data),
                    // ED 3 already cleared the history while it was parsed
                    // (Scrollback::clear_history), before the rows that followed it.
                    CoreEvent::ScrollbackCleared => cleared = true,
                    // FR-HIS-8: prompts erased with the screen take their records with them.
                    CoreEvent::PromptsErased { count, newest } => {
                        marked = true;
                        let len = s.commands.len();
                        if newest {
                            s.commands.truncate(len.saturating_sub(count));
                        } else if len > 0 {
                            // Older ones: those before the newest, which stays.
                            s.commands.drain(len.saturating_sub(1 + count)..len - 1);
                        }
                    }
                    // FR-HIS-8: what the command after each prompt did, for its mark.
                    CoreEvent::Prompt => {
                        s.commands.push_back(crate::session::CommandRec::default());
                        s.progress.over();
                        // What was typed ahead is on its line, or on the next one: a line before it
                        // may have been typed ahead too.
                        (s.typed, s.touched, s.prompted) = (false, s.ahead, true);
                        (prompted, marked) = (true, true);
                        // FR-WIN-6: a prompt with no end before it (exec zsh, a lost D): what ran
                        // is over, its end unknown; the line shows none running.
                        if s.line.running.take().is_some() {
                            s.line.name_due = None;
                            line_changed = true;
                        }
                    }
                    CoreEvent::CommandStart => {
                        marked = true;
                        if let Some(c) = s.commands.back_mut() {
                            c.started = Some(now);
                        }
                        // FR-WIN-6: the session line shows it; its name is looked for below.
                        s.line.running = Some((now, String::new()));
                        s.line.name_tries = 0;
                        line_changed = true;
                    }
                    CoreEvent::CommandEnd(code) => {
                        marked = true;
                        // FR-TAB-17: killed, it took nothing down itself.
                        s.progress.over();
                        if let Some(c) = s.commands.back_mut()
                            && c.exit.is_none()
                        {
                            c.exit = Some(code.unwrap_or(0));
                            c.millis = c
                                .started
                                .map(|t| u32::try_from(now.duration_since(t).as_millis()).unwrap_or(u32::MAX - 1));
                        }
                        if let Some((t, name)) = s.line.running.take() {
                            let ms = u32::try_from(now.duration_since(t).as_millis()).unwrap_or(u32::MAX - 1);
                            s.line.last = Some((name, code.unwrap_or(0), ms));
                            s.line.name_due = None;
                            line_changed = true;
                        }
                        // FR-AG-11: no such conversation any more. Whatever it ended with, the next
                        // command is another one.
                        let tried = s.talk.as_mut().is_some_and(|t| std::mem::take(&mut t.trying));
                        if tried && code == Some(NO_SUCH_TALK) {
                            s.talk = None;
                            line_changed = true;
                        }
                    }
                }
            }
            s.make_offer(now, false);
            if !s.writeq.is_empty() {
                self.pty_write(slot);
            }
            let s = self.sessions[slot].as_mut().unwrap();
            // FR-HIS-9: a pinned tab is saved after the silence that follows, erased at once.
            if let Some(p) = s.pin.as_mut() {
                if cleared {
                    p.erase(now);
                } else {
                    p.touch(now);
                }
            }
            if prompted {
                // One record a prompt row the terminal still has: older ones went to history.
                let n = prompt_rows(&s.term) + usize::from(s.term.prompt_pending());
                while s.commands.len() > n {
                    s.commands.pop_front();
                }
            }
            // FR-WIN-6: the name of a command that started: its process may not be there yet.
            if s.line.running.as_ref().is_some_and(|r| r.1.is_empty())
                && s.line.name_tries == 0
                && s.line.name_due.is_none()
            {
                let name = s.foreground_name().unwrap_or_default();
                match s.line.running.as_mut() {
                    Some(r) if !name.is_empty() => r.1 = name,
                    _ => s.line.name_due = Some(now + NAME_AFTER),
                }
            }
            // FR-WIN-6: at a prompt or a reported folder, the place again: a cd, a checkout.
            if prompted || cwd.is_some() {
                // A folder reported in this pass is taken below; it is the folder now.
                let dir = match &cwd {
                    Some((p, _)) => std::path::PathBuf::from(printable(p, 4096)),
                    None => s.current_dir(),
                };
                line_changed |= s.line.place.look(&dir, &mut self.heads, now);
            }
            self.window_state_dirty |= line_changed;
            let s = self.sessions[slot].as_mut().unwrap();
            let echo = now.duration_since(s.last_input) < ECHO_WINDOW;
            s.last_output = now;
            s.idle_armed = s.source == Source::Heuristic;
            // Only when there is something to give back: an echo or a prompt sets no deadline.
            s.trim_armed = s.history.spare_bytes() > 0 || s.history.pending_writes() > 0;
            s.progress.look = s.progress.now != Progress::None && s.default_shell && !s.marks;
            let tell = s.progress.now != s.progress.told;
            if went_on {
                let shown = s.prompt.front_n();
                s.prompt.goes_on();
                went_on = s.next_request(shown, s.status == Status::Asking || shown.is_some(), now);
            }
            let ended = ended.is_some_and(|message| s.held_turn_ends(&message));
            let mut status_changed = went_on || ended || !echo && s.set_status(Status::Working, Source::Heuristic, "");
            let shown = self.clients.iter().flatten().any(|c| c.view == Some(id));
            let s = self.sessions[slot].as_mut().unwrap();
            if !shown && !s.activity && !echo {
                s.activity = true;
                self.window_state_dirty = true;
            }
            if title.is_some() {
                // The same title too: after an update of Ferma it was not known whose it is. Nor is it
                // right after a program came in front: the shell wrote the line that was typed.
                s.seen.titled = s.seen.group.filter(|_| s.seen.wrote);
            }
            if let Some(t) = title.map(|t| s.title_of(printable(&t, 256))).filter(|t| *t != s.title) {
                s.title.clone_from(&t);
                self.broadcast_lossy(id, Event::Title(&t));
                self.window_state_dirty = true;
            }
            let s = self.sessions[slot].as_mut().unwrap();
            if let Some((p, host)) = cwd {
                let p = printable(&p, 4096);
                // Asked each time: the name changes with the network (DHCP), and OSC 7 comes
                // once a prompt at most.
                s.cwd_foreign = !host.is_empty() && !crate::folder::this_host(&host, &ferma_pty::host_name());
                s.cwd.clone_from(&p);
                self.broadcast_lossy(id, Event::Cwd(&p));
            }
            let s = self.sessions[slot].as_mut().unwrap();
            if bell {
                if !shown && !s.attention {
                    s.attention = true;
                    self.window_state_dirty = true;
                }
                status_changed |= s.signals("");
                s.idle_armed = false;
                self.broadcast_lossy(id, Event::Bell);
            }
            let s = self.sessions[slot].as_mut().unwrap();
            if let Some((title, body)) = note {
                let (title, body) = (printable(&title, 256), printable(&body, 512));
                if !shown && !s.attention {
                    s.attention = true;
                    self.window_state_dirty = true;
                }
                status_changed |= s.signals(&body);
                s.idle_armed = false;
                self.broadcast_lossy(id, Event::Notification { title: &title, body: &body });
            }
            if let Some(data) = clip {
                self.broadcast_lossy(id, Event::Clipboard(&data));
            }
            if tell {
                self.tell_progress(slot, now);
            }
            if status_changed {
                self.status_changed(id);
            }
            // Dirty rows go to every client that shows the session.
            let s = self.sessions[slot].as_mut().unwrap();
            let rows = s.term.rows();
            let mut dirty = std::mem::take(&mut self.dirty_rows);
            dirty.clear();
            dirty.extend(s.term.dirty_rows());
            s.term.clear_dirty();
            s.changed = false;
            if s.term.modes().contains(Modes::SYNC_OUTPUT) {
                s.sync_since.get_or_insert(now);
            } else {
                s.sync_since = None;
            }
            for c in self.clients.iter_mut().flatten() {
                if c.view != Some(id) {
                    continue;
                }
                if c.dirty.len() != rows {
                    c.dirty = vec![false; rows];
                    c.need_full = true;
                }
                for &y in &dirty {
                    c.dirty[y] = true;
                }
                c.changed = true;
                if c.offset > 0 && (marked || dirty.iter().any(|&y| y + c.offset < rows)) {
                    // Scrolled back: the rows of the live screen it shows move under it, and a
                    // command that ended changes its mark there.
                    c.need_full = true;
                }
            }
            self.dirty_rows = dirty;
        }
    }

    fn signals(&mut self) {
        let mut child = false;
        for sig in self.signals.pending() {
            match sig {
                SIGCHLD => child = true,
                SIGHUP => {}
                _ => {
                    log!("signal {sig}; exiting");
                    self.quit = true;
                }
            }
        }
        if child {
            self.reap();
        }
    }

    fn reap(&mut self) {
        let mut exited = Vec::new();
        for s in self.sessions.iter_mut().flatten() {
            if s.exit_code.is_some() {
                continue;
            }
            // Not reaped yet: the zombie keeps the session id from being reused.
            if let Some(code) = s.pty.exit_code() {
                s.exit_code = Some(code);
                exited.push(s.id);
            }
        }
        for id in exited {
            let Some(slot) = self.slot_of(id) else { continue };
            // Drain what the process wrote before it exited.
            if !self.more.contains(&slot) {
                self.more.push(slot);
            }
            self.read_sessions();
            self.after_output(Instant::now());
            let s = self.sessions[slot].as_mut().unwrap();
            let code = s.exit_code.unwrap_or(0);
            log!("session {id} exited with {code}");
            if s.kill.is_some() {
                continue;
            }
            s.status = Status::Exited;
            s.source = Source::Explicit;
            s.idle_armed = false;
            s.progress.look = false;
            s.progress.over();
            self.tell_progress(slot, Instant::now());
            self.broadcast_event(id, Event::Exited(code));
            let s = self.sessions[slot].as_mut().unwrap();
            // FR-AG-11: it was asked to go on with a conversation that is not there any more. The
            // code of a shell is not the answer of the agent.
            if code == NO_SUCH_TALK && !s.default_shell && s.talk.as_ref().is_some_and(|t| t.trying) {
                s.talk = None;
            }
            if s.pin.is_some() {
                // FR-TAB-15: the tab stays, with what it printed saved before its last lines.
                s.keep_folder();
                self.save_now(id);
                self.rest(slot);
            } else if s.default_shell && code == 0 {
                // FR-SES-5: the user typed exit in the default shell.
                self.close_session(id);
            } else {
                let note = format!("\r\n\x1b[0;2m[process exited with code {code}]\x1b[0m");
                guarded(s, |s| s.term.advance(note.as_bytes(), &mut NoScrollback));
                s.changed = true;
                let fd = s.pty.fd();
                if fd >= 0 {
                    let _ = self.poll.registry().deregister(&mut SourceFd(&fd));
                }
                s.pty.close();
                self.window_state_dirty = true;
            }
        }
        self.after_output(Instant::now());
    }

    /// Deadlines: kill escalation, idle heuristic, finished kills.
    fn maintenance(&mut self, now: Instant) {
        let grace = self.settings.kill_grace;
        let idle_after = self.settings.idle_after;
        let mut idle = Vec::new();
        let mut named = false;
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            if s.kill.is_some() {
                if s.exit_code.is_none() {
                    s.exit_code = s.pty.exit_code();
                }
                if s.kill_finished(now) {
                    log!("session {} removed", s.id);
                    let (id, husk) = (s.id, s.husk);
                    s.pty.reap();
                    self.sessions[slot] = None;
                    self.heads.forget();
                    self.more.retain(|&m| m != slot);
                    // FR-AG-13: what its agent told of itself is of no tab now.
                    let _ = std::fs::remove_file(crate::agent_info::file(&self.settings.socket, &self.run_id, id));
                    if !husk {
                        self.session_gone(id);
                    }
                    continue;
                }
                s.escalate(now, grace);
                continue;
            }
            if s.line.name_due.is_some_and(|t| now >= t) {
                // FR-WIN-6: the process of a command started a moment after its mark.
                let name = s.foreground_name().unwrap_or_default();
                s.line.name_tries += 1;
                match s.line.running.as_mut() {
                    Some(r) if !name.is_empty() => {
                        r.1 = name;
                        s.line.name_due = None;
                        named = true;
                    }
                    Some(_) if s.line.name_tries < 2 => s.line.name_due = Some(now + NAME_RETRY),
                    _ => s.line.name_due = None,
                }
            }
            if s.seen.due.is_some_and(|t| now >= t) {
                // FR-TAB-18: what started may have become an agent.
                s.seen.ask_again();
                named |= s.look_in_front().1;
            }
            if s.trim_armed && now >= s.last_output + idle_after {
                s.trim_armed = false;
                // The stream stopped: its spare block buffers go back to the allocator,
                // for other sessions (the footprint keeps them until memory is short).
                s.history.trim();
            }
            if s.idle_armed && now >= s.last_output + idle_after {
                s.idle_armed = false;
                if s.set_status(Status::Idle, Source::Heuristic, "") {
                    idle.push(s.id);
                }
            }
        }
        // FR-WIN-6: another program changed the branch: each tab of that repository hears it.
        while let Some(head) = self.heads.read(now) {
            for s in self.sessions.iter_mut().flatten().filter(|s| s.kill.is_none()) {
                named |= s.line.place.hears(&head, &mut self.heads, now);
            }
            self.heads.forget();
        }
        for id in idle {
            self.status_changed(id);
        }
        // FR-TAB-17: what waited for its turn, and the strip of a program killed in a shell
        // without marks.
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            let silent = s.progress.look && now >= s.last_output + idle_after;
            if silent {
                s.progress.look = false;
                if s.busy_with().is_none() {
                    s.progress.over();
                }
            }
            if silent || s.progress.due.is_some_and(|t| now >= t) {
                self.tell_progress(slot, now);
            }
            if self.sessions[slot].as_ref().is_some_and(|s| s.doing.due.is_some_and(|t| now >= t)) {
                self.tell_doing(slot, now);
            }
        }
        self.window_state_dirty |= named;
        self.send_window_state();
    }

    /// One screen update per client with credit (section 5.3).
    fn send_frames(&mut self, now: Instant) {
        let mut panicked = Vec::new();
        let (clients, sessions) = (&mut self.clients, &mut self.sessions);
        for c in clients.iter_mut().flatten() {
            let Some(id) = c.view else { continue };
            if !c.credit || !(c.need_full || c.changed) {
                continue;
            }
            // Far behind, it gets the list later (`send_window_state`), and the screen of a tab that it
            // does not know to be in front it would throw away.
            if c.state_pending && c.out.len() - c.sent > LOSSY_BACKLOG {
                continue;
            }
            let Some(s) = sessions.iter_mut().flatten().find(|s| s.id == id) else {
                c.view = None;
                continue;
            };
            if let Some(t) = s.sync_since
                && now < t + SYNC_LIMIT
                && !c.need_full
            {
                continue;
            }
            let (cols, rows) = (s.term.cols(), s.term.rows());
            let hot = s.term.history_len();
            let bottom = s.term.first_abs_row() + hot as u64;
            let above = s.rows_above();
            if c.offset > 0 && bottom > c.bottom {
                c.offset = (c.offset + (bottom - c.bottom) as usize).min(above);
                c.need_full = true;
            }
            c.offset = c.offset.min(above);
            if c.dirty.len() != rows || c.size != (cols, rows) {
                c.dirty = vec![false; rows];
                c.need_full = true;
            }
            let view = ViewInfo {
                history: above,
                offset: c.offset,
                first_abs: s.oldest_row(),
                modes: s.term.modes(),
                kitty: s.term.kitty_keyboard_flags(),
            };
            // Deeper than the hot rows: the view is replayed from warm and cold blocks
            // into a scratch screen with its own tables.
            let deep = c.offset > hot;
            // Scrolled back, the rows of the live screen below the view and the cursor on one of
            // them are not shown (the update hides it): a spinner down there is nothing to it.
            let cursor = s.term.cursor();
            let gone = cursor.y + c.offset >= rows;
            let told = (if gone { CursorView::default() } else { cursor }, view);
            let shown = c.dirty.iter().enumerate().any(|(y, &d)| d && y + c.offset < rows);
            if !c.need_full && deep == c.deep && c.told == Some(told) && !shown {
                // Output that shows nothing: a title, a progress, a colour for what comes next.
                c.dirty.iter_mut().for_each(|d| *d = false);
                c.changed = false;
                continue;
            }
            if deep || c.deep {
                c.need_full = true;
                c.mark.reset();
            }
            c.deep = deep;
            if !c.need_full && c.told != Some(told) && (c.offset > 0 || c.told.is_some_and(|t| t.1.offset > 0)) {
                // Scrolled back, the rows follow the view: the history was cleared or moved on.
                c.need_full = true;
            }
            let before = c.out.len();
            let dirty = &c.dirty;
            let (out, mark, full, offset) = (&mut c.out, &mut c.mark, c.need_full, c.offset);
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if deep {
                    let scratch = history_view(s, offset);
                    encode_screen(out, id, &scratch, 0, view, 0..0, true, mark);
                } else {
                    encode_screen(out, id, &s.term, offset, view, (0..rows).filter(|&y| dirty[y]), full, mark);
                }
            }));
            if ok.is_err() {
                c.out.truncate(before);
                panicked.push(id);
                continue;
            }
            self.counters.frames += 1;
            self.counters.frame_bytes += (c.out.len() - before) as u64;
            c.dirty.iter_mut().for_each(|d| *d = false);
            c.need_full = false;
            c.changed = false;
            c.credit = false;
            c.size = (cols, rows);
            c.bottom = bottom;
            c.told = Some(told);
        }
        for id in panicked {
            if let Some(slot) = self.slot_of(id) {
                recover_from_panic(self.sessions[slot].as_mut().unwrap());
                self.counters.panics += 1;
            }
            self.screen_reset(id);
        }
    }
}

/// A screen of the session's rows `offset` rows back, built from any tier.
fn history_view(s: &mut Session, offset: usize) -> Terminal {
    use std::io::Write as _;
    let (cols, rows) = (s.term.cols(), s.term.rows());
    let above = s.rows_above();
    let top = s.oldest_row() + (above - offset.min(above)) as u64;
    let mut t = Terminal::new(cols, rows, ferma_core::Config { max_history: 0, ..ferma_core::Config::default() });
    // No autowrap: a row from before a narrower resize must not spill into the next.
    t.advance(b"\x1b[?7l\x1b[?25l", &mut NoScrollback);
    let (mut scratch, mut buf) = (Vec::new(), Vec::new());
    for y in 0..rows {
        let (marks, bytes) = s.encoded_row_marked(top + y as u64, &mut scratch);
        buf.clear();
        let _ = write!(buf, "\x1b[{};1H\x1b[0m", y + 1);
        buf.extend_from_slice(&bytes);
        buf.extend_from_slice(b"\x1b[0m\x1b]8;;\x1b\\");
        t.advance(&buf, &mut NoScrollback);
        // The marks of commands (FR-HIS-8) and the wraps, on rows from the warm and cold tiers.
        t.set_view_flags(y, marks);
    }
    t.drain_events().for_each(drop);
    t.clear_responses();
    t
}

/// Debug builds only: the loop is held up here at every turn, as by a busy disk or processor.
fn test_hold() {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("FERMA_TEST_HOLD_MS").ok().and_then(|v| v.parse().ok()) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// Runs per-session work inside the panic boundary (ADR-0007). On a panic the
/// screen starts over; false tells the caller to resend it to viewers.
/// Debug builds only: output with the bytes of FERMA_TEST_PANIC makes parsing panic, so
/// tests reach the recovery of ADR-0007, which nothing else can trigger on purpose.
#[cfg(debug_assertions)]
fn test_panic(data: &[u8]) -> bool {
    static MARKER: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    let marker = MARKER.get_or_init(|| std::env::var_os("FERMA_TEST_PANIC").map(|m| m.into_encoded_bytes()));
    marker.as_deref().is_some_and(|m| !m.is_empty() && data.windows(m.len()).any(|w| w == m))
}

#[cfg(not(debug_assertions))]
fn test_panic(_: &[u8]) -> bool {
    false
}

/// The window tells the program that it got or lost the focus (mode 1004), or that the pointer
/// moved with no button held (mode 1003; with Option or Control too): nobody typed.
fn told_only(bytes: &[u8]) -> bool {
    let moved = |b: u8| b & !0b11000 == 35;
    match bytes {
        b"\x1b[I" | b"\x1b[O" => true,
        [0x1b, b'[', b'M', b, _, _] => b.checked_sub(32).is_some_and(moved),
        [0x1b, b'[', b'<', rest @ ..] => {
            let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            rest.last() == Some(&b'M')
                && std::str::from_utf8(&rest[..digits]).ok().and_then(|n| n.parse().ok()).is_some_and(moved)
        }
        _ => false,
    }
}

fn guarded(s: &mut Session, f: impl FnOnce(&mut Session)) -> bool {
    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut *s))).is_ok();
    if !ok {
        recover_from_panic(s);
    }
    ok
}

/// Text from programs and clients without control characters: titles, folders
/// and names end up in other terminals (`fermactl list`) and in notifications.
pub(crate) fn printable(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// FR-AG-15: who works on, as `Msg::SetStatus` has it, each line made plain; None when not known.
fn agents_told(s: &str) -> Option<String> {
    (s != "?").then(|| s.lines().take(64).map(|l| plain(l, 160)).collect::<Vec<_>>().join("\n"))
}

/// Text the user decides by (what an agent asks): as [`printable`], and what would turn it round
/// or hide in it shows as "�". The joiner of emoji stays.
fn plain(s: &str, max: usize) -> String {
    let hidden = |c: char| {
        matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{115F}'..='\u{1160}'
                | '\u{180E}'
                | '\u{200B}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{3164}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{E0000}'..='\u{E007F}'
        )
    };
    printable(s, max).chars().map(|c| if hidden(c) { char::REPLACEMENT_CHARACTER } else { c }).collect()
}

/// After a panic the screen state is suspect: start over with an empty screen (ADR-0007).
fn recover_from_panic(s: &mut Session) {
    let (cols, rows) = (s.term.cols(), s.term.rows());
    s.term = Terminal::new(cols, rows, s.config.clone());
    // FR-HIS-8: the new screen counts commands from 0: an answer kept with the old count goes.
    s.last_turn = None;
    if s.history.is_kept() {
        // FR-HIS-9: what is on disk was promised to stay; the rows go on after it.
        let next = s.history.keep_whole();
        s.term.start_rows_at(next);
    } else {
        s.history.restart_at(0);
    }
    s.term.advance(b"\x1b[2m[ferma: the screen was reset after an internal error]\x1b[0m\r\n", &mut NoScrollback);
    s.panics += 1;
    log!("session {}: panic while parsing output; screen reset", s.id);
}

/// FR-HIS-8, Copy Last Command Output: the rows of the last command's output (OSC 133;C to
/// D) as text: lines without the spaces at their ends, no empty lines at the end; the limits
/// of a copy (`copy_text`). Why there is none, when there is none.
pub fn last_output_text(s: &mut Session) -> Result<String, &'static str> {
    // The agent's last answer, while no command started after it (its own `claude` ending
    // with /exit starts none).
    if let Some((text, starts)) = &s.last_turn
        && *starts == s.term.command_starts()
    {
        let out: String = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
        let out = out.trim_end().to_string();
        if !out.is_empty() {
            return Ok(out);
        }
    }
    let (from, end) = s.term.last_output().ok_or(
        "no command here has its output marked — the shell's integration marks them (fermactl shell-integration), from the first command after Ferma is updated",
    )?;
    if end <= from {
        return Err("the last command printed nothing, or its output was erased (Ctrl+L, clear)");
    }
    let span = Span { from_row: from, from_col: 0, to_row: end - 1, to_col: u16::MAX - 1, rect: false };
    let text = copy_text(s, span);
    let mut out: String = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    out.truncate(out.trim_end().len());
    if out.is_empty() {
        return Err("the last command printed nothing, or its output was erased (Ctrl+L, clear)");
    }
    Ok(out)
}

/// Text between two absolute positions (FR-IN-8) in any tier: soft wraps join
/// rows, trailing spaces are trimmed, a rectangle takes the same columns from
/// every row.
pub fn copy_text(s: &mut Session, span: Span) -> String {
    let first_hot = s.term.first_abs_row();
    let last = first_hot + (s.term.history_len() + s.term.rows()) as u64;
    let (from, to) = if (span.from_row, span.from_col) <= (span.to_row, span.to_col) {
        ((span.from_row, span.from_col as usize), (span.to_row, span.to_col as usize))
    } else {
        ((span.to_row, span.to_col as usize), (span.from_row, span.from_col as usize))
    };
    // A copy is limited to what a person would select and to what fits in one
    // message: a million rows and 12 MiB at most.
    let to = (to.0.min(from.0 + 1_000_000), to.1);
    const MAX_BYTES: usize = 12 << 20;
    let (lo, hi) = (from.1.min(to.1), from.1.max(to.1));
    let mut out = String::new();
    let mut chars = Vec::new();
    let mut row = from.0.max(s.oldest_row());
    while row <= to.0 && row < last {
        let (line, wrapped) = if row < first_hot {
            // Warm or cold: text of the encoded row, columns as characters.
            let (flags, bytes) = s.history.row(row).unwrap_or_default();
            let (a, b) = if span.rect {
                (lo, hi + 1)
            } else {
                (if row == from.0 { from.1 } else { 0 }, if row == to.0 { to.1 + 1 } else { usize::MAX })
            };
            // Columns as the terminal gave them: a wide character takes two, one in a skin tone
            // or a family too, combining marks none.
            let mut col = 0;
            // A mark, a tone, the second letter of a flag goes with the cell it is in.
            let mut taken = false;
            let mut line = String::new();
            chars.clear();
            ferma_core::find::row_chars(&bytes, &mut chars);
            for &(ch, w) in &chars {
                let w = usize::from(w);
                if w > 0 || col == 0 {
                    taken = col >= a && col < b;
                }
                if taken {
                    line.push(ch);
                }
                col += w;
            }
            (line, flags & ferma_history::row::WRAPPED != 0 && !span.rect)
        } else {
            let term = &s.term;
            let i = (row - first_hot) as usize;
            let h = term.history_len();
            let (cells, flags) = if i < h {
                (term.history_row(i), term.history_row_flags(i))
            } else {
                (term.row(i - h), term.row_flags(i - h))
            };
            let (a, b) = if span.rect {
                (lo, hi + 1)
            } else {
                (if row == from.0 { from.1 } else { 0 }, if row == to.0 { to.1 + 1 } else { cells.len() })
            };
            let (a, b) = (a.min(cells.len()), b.min(cells.len()));
            let wrapped = flags.contains(ferma_core::RowFlags::WRAPPED) && !span.rect && b == cells.len();
            // The blank a wide character left at the end of the row is no text (FR-VT-13).
            let b = if wrapped && flags.contains(ferma_core::RowFlags::SPILL) { b.saturating_sub(1).max(a) } else { b };
            let mut line = String::new();
            ferma_core::cells_to_text(&cells[a..b], term.graphemes(), &mut line);
            (line, wrapped)
        };
        if wrapped {
            out.push_str(&line);
        } else {
            out.push_str(line.trim_end());
            if row != to.0 {
                out.push('\n');
            }
        }
        if out.len() > MAX_BYTES {
            let mut cut = MAX_BYTES;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
            break;
        }
        row += 1;
    }
    out
}

/// Prompt rows of the terminal: hot history and screen (FR-HIS-8).
fn prompt_rows(t: &ferma_core::Terminal) -> usize {
    let hot = (0..t.history_len()).filter(|&i| t.history_row_flags(i).contains(ferma_core::RowFlags::PROMPT)).count();
    hot + (0..t.rows()).filter(|&y| t.row_flags(y).contains(ferma_core::RowFlags::PROMPT)).count()
}

/// Whether absolute row `abs` of the terminal (hot history or screen) starts a prompt.
fn prompt_at(t: &ferma_core::Terminal, abs: u64) -> bool {
    let first = t.first_abs_row();
    let Some(i) = abs.checked_sub(first).map(|i| i as usize) else { return false };
    let hot = t.history_len();
    let f = if i < hot {
        t.history_row_flags(i)
    } else if i - hot < t.rows() {
        t.row_flags(i - hot)
    } else {
        return false;
    };
    f.contains(ferma_core::RowFlags::PROMPT)
}

/// The view offset (rows above the live screen) that puts the prompt above (`up`) or below
/// the top row of a view at `offset` at its top (FR-HIS-8): the terminal's rows first, the
/// history's index for older ones. Below the last prompt the view goes live (0); above the
/// first it stays.
fn prompt_jump(s: &crate::session::Session, offset: usize, up: bool) -> usize {
    let t = &s.term;
    let first_hot = t.first_abs_row();
    let live_top = first_hot + t.history_len() as u64;
    let top = live_top.saturating_sub(offset as u64);
    let target = if up {
        (first_hot..top).rev().find(|&a| prompt_at(t, a)).or_else(|| s.history.prompt_before(top.min(first_hot)))
    } else {
        let end = live_top + t.rows() as u64;
        let older = if top + 1 < first_hot { s.history.prompt_after(top) } else { None };
        older.or_else(|| ((top + 1).max(first_hot)..end).find(|&a| prompt_at(t, a)))
    };
    match target {
        Some(p) if p < live_top => (live_top - p) as usize,
        Some(_) => 0,
        None if up => offset,
        None => 0,
    }
}

/// The record of the command typed after the prompt on absolute row `row`: prompts of
/// the terminal and records are counted from the newest (FR-HIS-8).
fn command_info(s: &crate::session::Session, row: u64) -> Option<crate::session::CommandRec> {
    let t = &s.term;
    if !prompt_at(t, row) {
        return None;
    }
    let end = t.first_abs_row() + (t.history_len() + t.rows()) as u64;
    let newer = (row + 1..end).filter(|&a| prompt_at(t, a)).count();
    s.commands.len().checked_sub(1 + newer).and_then(|i| s.commands.get(i).copied())
}

/// FR-AG-13: tab `session`'s file asked of the reader, started at the first ask.
fn ask_agent_file(
    reader: &mut Option<crate::agent_info::Reader>,
    waker: &std::sync::Arc<mio::Waker>,
    socket: &std::path::Path,
    run: &str,
    session: u32,
) {
    if reader.is_none() {
        match crate::agent_info::Reader::new(std::sync::Arc::clone(waker)) {
            Ok(r) => *reader = Some(r),
            Err(e) => {
                log!("agent info: {e}");
                return;
            }
        }
    }
    if let Some(r) = reader {
        r.ask(session, crate::agent_info::file(socket, run, session));
    }
}
