//! One session: a process in a pseudo-terminal, its screen and metadata.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ferma_core::{Config, Terminal};
use ferma_history::{Budgets, History, Worker};
use ferma_proto::{Agent, SessionInfo, Status};
use ferma_pty::{Pty, Signal, SpawnSpec};

use crate::behind::Behind;
use crate::prompt::Front;
use crate::talk::{Offer, Talk};

/// Steps of FR-SES-4: hang up, then SIGTERM, then SIGKILL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillStage {
    HungUp,
    Terminated,
    Killed,
}

pub struct Kill {
    pub stage: KillStage,
    pub deadline: Instant,
}

/// Where the current status came from (FR-AG-2), strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Explicit,
    Terminal,
    Heuristic,
}

/// A command typed after a prompt (FR-HIS-8): when it started, how it ended.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommandRec {
    pub started: Option<Instant>,
    pub exit: Option<i32>,
    pub millis: Option<u32>,
}

/// FR-WIN-6: what the session line of the window shows, kept up by the shell's marks.
#[derive(Debug, Default)]
pub struct LineState {
    pub place: crate::place::Place,
    /// The command running: when it started and the name of its process ("" until known).
    pub running: Option<(Instant, String)>,
    /// The last command that ended: name, exit code, ms.
    pub last: Option<(String, i32, u32)>,
    /// When to look again for the name of a command that started before its process did.
    pub name_due: Option<Instant>,
    pub name_tries: u8,
}

pub struct Session {
    /// FR-WIN-6: folder, branch and commands for the session line.
    pub line: LineState,
    /// One record a prompt row in the terminal (hot history and screen), oldest first: the
    /// last one is the command typed after the lowest prompt.
    pub commands: VecDeque<CommandRec>,
    pub id: u32,
    pub pty: Pty,
    pub term: Terminal,
    /// Warm and cold tiers below the hot rows of `term`.
    pub history: History,
    pub name: String,
    pub title: String,
    /// From OSC 7 when the shell reports it.
    pub cwd: String,
    /// `cwd` is a folder of another computer (OSC 7 named another host: ssh), no place for a
    /// new tab here (FR-TAB-14). Not handed over (FR-SES-10): the next prompt says it again.
    pub cwd_foreign: bool,
    pub start_cwd: PathBuf,
    pub command: String,
    /// FR-SES-5, Restart Tab Command: the arguments it started with (empty: the default
    /// command); None when not known (handed over by a fermad that did not keep them).
    pub argv: Option<Vec<String>>,
    /// FR-HIS-8: the agent's last answer (its Stop hook) and the count of commands started
    /// when it came: newer than the last command's output while no command started since.
    pub last_turn: Option<(String, u64)>,
    /// Started as the default login shell (FR-SES-5 closes the tab on exit 0).
    pub default_shell: bool,
    pub status: Status,
    pub source: Source,
    pub status_message: String,
    pub exit_code: Option<i32>,
    pub kill: Option<Kill>,
    pub started: SystemTime,
    pub last_output: Instant,
    pub last_input: Instant,
    /// Idle heuristic armed: silence since `last_output`.
    pub idle_armed: bool,
    /// The history holds spare buffers (or writes that will return some): they go
    /// after the same silence as the idle heuristic, whatever the status source.
    pub trim_armed: bool,
    pub activity: bool,
    pub attention: bool,
    /// FR-AG-10: no notifications from the tab, not counted on the Dock (the windows act on
    /// it). Not handed over (FR-SES-10): an update unmutes.
    pub muted: bool,
    pub sync_since: Option<Instant>,
    /// The master returned EOF or an error; no more reads.
    pub eof: bool,
    pub writeq: VecDeque<u8>,
    pub write_registered: bool,
    /// Output processed since the last frame: cursor or modes may have changed.
    pub changed: bool,
    pub bytes_read: u64,
    pub panics: u32,
    /// Settings of the screen, kept to rebuild it after a panic (ADR-0007).
    pub config: Config,
    /// Clients waiting for `PasteTaken` (FR-IN-6).
    pub paste_waiters: Vec<usize>,
    /// When the session was last shown; the warm budget of all sessions takes from
    /// those shown longest ago (ADR-0006).
    pub last_shown: Instant,
    /// When the window was last told that the oldest history was dropped (NFR-REL-5): a
    /// slow disk would say it on every pass.
    pub dropped_noticed: Option<Instant>,
    /// The history did not go to disk and the user has not asked to try again (NFR-REL-5):
    /// told again to every window that attaches, since none may have been there to hear it.
    pub disk_notice: Option<(ferma_proto::Notice, String)>,
    /// FR-TAB-15: the tab is pinned.
    pub pin: Option<crate::daemon::Pin>,
    /// FR-SES-12: no program, and none that ended badly: it has not started since the tab woke,
    /// or the shell was left with `exit`.
    pub asleep: bool,
    /// Keys were typed since the last prompt: it is not an empty one.
    pub typed: bool,
    /// Only the program of a pinned tab that ends (`Daemon::rest`): it never had a tab.
    pub husk: bool,
    /// FR-AG-11: the conversation with an agent that can go on here.
    pub talk: Option<Talk>,
    /// FR-AG-13: the number of the conversation of the tab's agent, as its hooks tell it, in
    /// any tab; empty when none told it.
    pub conversation: String,
    /// FR-AG-13: the conversation that ended last here: its file says what is no more.
    pub ended_conversation: String,
    /// FR-AG-13: what the agent tells of itself.
    pub agent_info: AgentInfo,
    /// What the shell was given of it.
    pub offer: Offer,
    /// This shell prints marks (FR-HIS-8): until the first one it has not come to its prompt.
    pub marks: bool,
    /// It has come to a prompt since it started, by its mark.
    pub prompted: bool,
    /// Any key since the last line went to the program: its line may not be empty.
    pub touched: bool,
    /// The same, and no program in front read it: a prompt to come may have it.
    pub ahead: bool,
    /// An Enter that was no command while the conversation is due (FR-AG-11).
    pub entered: Option<Instant>,
    /// The shell is looked at once more then, for the conversation it is due (FR-AG-11).
    pub look_again: Option<Instant>,
    /// FR-TAB-17: how far its program says it is.
    pub progress: Progress,
    /// FR-AG-12: what the agent is doing, by its hooks.
    pub doing: Doing,
    /// FR-AG-15: the agents that go on once the agent of the tab has ended its turn.
    pub behind: Behind,
    /// FR-TAB-18: the agent in the foreground. Not handed over: the next list looks again.
    pub seen: crate::agent::Seen,
    pub title_sign: TitleSign,
    /// FR-AG-14: the number of what the agent waits for, 0 for nothing (`wait`), and the last one
    /// given. Not handed over: numbers start from the clock, so the next fermad gives none of
    /// these again, and an older notification only opens the tab.
    pub waits_for: u64,
    pub last_wait: u64,
    /// FR-AG-1, FR-AG-14: what the agent asks, and what may lie in its prompt.
    pub prompt: crate::prompt::Prompt,
    /// FR-AG-17: how long the tab has waited, for the command of the user's.
    pub away: crate::daemon::Away,
    /// Waits for a message told so far; the reminder of one is not another.
    pub turns: u32,
    /// FR-AG-17: what the agent left running in the background when its turn ended, beside its agents
    /// (FR-AG-15): commands, mostly. 0 when that was not told.
    pub background: usize,
    /// FR-AG-19: a limit of the account broke off the turn, and the agent has done nothing since: which one
    /// (`away::LIMITS`), and when it resets, in Unix seconds; 0: not known yet.
    pub limited: Option<(usize, u64)>,
}

/// FR-AG-2: what the sign in front of the latest title says of the agent. Not handed over
/// (FR-SES-10): an agent at work turns its sign, and says it again.
#[derive(Default)]
pub struct TitleSign {
    pub works: bool,
    pub stands: bool,
}

impl TitleSign {
    /// The signs of work, of those `Agent::bare_title` takes off: Claude Code turns ◐ ◑,
    /// Gemini CLI has ✦, others turn the dots of Braille.
    fn of_work(title: &str) -> bool {
        let mut rest = title.chars();
        let sign = matches!(rest.next(), Some('\u{25d0}'..='\u{25d3}' | '\u{2726}' | '\u{2800}'..='\u{28ff}'));
        sign && rest.as_str().trim_start_matches('\u{fe0f}').starts_with(' ')
    }

    /// A title came, as the program told it. True when the agent stood and works now: a question
    /// it asked was answered, by whatever means (a click on "Yes", a phone). A sign that only goes
    /// on turning tells nothing: the hook of a question may come before the title stands.
    pub fn starts(&mut self, title: &str) -> bool {
        let works = Self::of_work(title);
        self.stands = title.starts_with("\u{2733} ");
        !std::mem::replace(&mut self.works, works) && works
    }
}

/// The progress of a program (FR-TAB-17) and what the windows know of it. Not handed over
/// (FR-SES-10): the program's next message says it again.
#[derive(Default)]
pub struct Progress {
    pub now: ferma_proto::Progress,
    pub told: ferma_proto::Progress,
    /// When the windows were told last, and when they are told next, if they wait for it.
    pub told_at: Option<Instant>,
    pub due: Option<Instant>,
    /// After the silence the tab is looked at: in a shell without marks no program may be left,
    /// the one that told it killed.
    pub look: bool,
}

impl Progress {
    /// What a program said. An error or a pause without a share stays where the program was,
    /// and is the whole strip when it was nowhere.
    pub fn said(&mut self, p: ferma_core::Progress) {
        use ferma_core::Progress as Said;
        use ferma_proto::Progress as Is;
        let share = |p: Option<u8>| {
            p.unwrap_or(match self.now {
                Is::Share(p) | Is::Error(p) | Is::Paused(p) => p,
                Is::None | Is::Busy => 100,
            })
        };
        self.now = match p {
            Said::None => Is::None,
            Said::Share(p) => Is::Share(p),
            Said::Error(p) => Is::Error(share(p)),
            Said::Busy => Is::Busy,
            Said::Paused(p) => Is::Paused(share(p)),
        };
    }

    pub fn over(&mut self) {
        self.now = ferma_proto::Progress::None;
    }
}

/// FR-AG-13: what the agent of a tab tells of itself (Claude Code: through its status line), and
/// when its file was last asked for. Not handed over (FR-SES-10): the agent's next message says it.
#[derive(Default)]
pub struct AgentInfo {
    pub model: String,
    pub effort: String,
    pub context: Option<u8>,
    /// The conversation it is of: before the first hook of one (after `/clear`) the tab knows
    /// none of its own.
    pub of: String,
    /// `Told::answers` when it last told the limits: with no answer since, it repeats them. It is the
    /// program's, not the conversation's.
    pub answers: u64,
    pub asked: Option<Instant>,
    /// A read asked for a little after a hook: the agent runs its status line 300 ms after its
    /// message, so a read at the hook itself saw what was before it (review).
    pub due: Option<Instant>,
    /// The first hook since the last read: hooks a moment apart put the read off, up to a limit.
    pub due_first: Option<Instant>,
}

/// FR-AG-12: what the agent is doing, from the hooks of its calls, and what the windows know of
/// it. The hooks run in the background, so they may come in any order: a call's start, its end,
/// a question, the end of the turn. Not handed over (FR-SES-10): the agent's next call says it.
#[derive(Default)]
pub struct Doing {
    /// The line of its latest call ("" when nothing), and the call's number.
    pub text: String,
    call: String,
    /// When that call started; None once it has ended.
    since: Option<Instant>,
    /// FR-AG-15: the line is of the agents that go on behind the agent of the tab, and since when.
    of_agents: bool,
    /// And that agent waits: a call that starts is one of theirs, or late, and changes no line.
    free: bool,
    /// Calls whose end came before their start: the start that comes late is of no call that
    /// runs. At most `ENDED`, newest last.
    ended: VecDeque<String>,
    /// What the windows were told (the line and whether it runs), when, and when they are told
    /// next, if they wait for it.
    told: (String, Option<Instant>),
    pub told_at: Option<Instant>,
    pub due: Option<Instant>,
}

impl Doing {
    /// Calls remembered as ended before they started: as many as a batch tells at most
    /// (`fermactl` sends 64), so that one batch does not push out the call whose start is late.
    const ENDED: usize = 64;
    /// The most of a call's number that is kept: Claude Code's are 30 characters.
    const CALL: usize = 64;
    /// The most of a line, in characters (FR-AG-12).
    pub const LINE: usize = 80;

    fn call(call: &str) -> &str {
        let mut end = call.len().min(Self::CALL);
        while !call.is_char_boundary(end) {
            end -= 1;
        }
        &call[..end]
    }

    /// The end of that call came already.
    pub fn is_over(&self, call: &str) -> bool {
        let call = Self::call(call);
        !call.is_empty() && self.ended.iter().any(|c| c == call)
    }

    /// A call starts with this line (made plain and short already). True when that changes what
    /// is shown.
    /// `theirs`: a call of a subagent, which does not take the line of those that work on (FR-AG-15).
    pub fn start(&mut self, call: &str, line: &str, theirs: bool, now: Instant) -> bool {
        let call = Self::call(call);
        if self.free || theirs && self.of_agents || self.is_over(call) {
            return false;
        }
        self.of_agents = false;
        let changed = self.text != line || self.since.is_none();
        self.text.clear();
        self.text.push_str(line);
        self.call.clear();
        self.call.push_str(call);
        self.since = Some(now);
        changed
    }

    /// A call ended: the one shown runs no more; another one's start, if it comes late, is no
    /// call that runs.
    pub fn end(&mut self, call: &str) -> bool {
        let call = Self::call(call);
        if self.since.is_some() && !self.of_agents && self.call == call {
            self.since = None;
            return true;
        }
        // A batch names again the calls whose own end came: once is enough.
        if self.ended.iter().any(|c| c == call) {
            return false;
        }
        if self.ended.len() == Self::ENDED {
            self.ended.pop_front();
        }
        self.ended.push_back(call.to_string());
        false
    }

    /// Nothing runs and nothing is shown. True when something was. The calls that ended before
    /// their start stay remembered: the start of one may come after the end of the turn too.
    pub fn clear(&mut self) -> bool {
        let was = !self.text.is_empty();
        self.text.clear();
        self.call.clear();
        self.since = None;
        (self.of_agents, self.free) = (false, false);
        was
    }

    /// FR-AG-15: the line of the agents that go on; `free`: the agent of the tab waits meanwhile,
    /// otherwise its next call takes the line. True when that changes what is shown.
    pub fn agents(&mut self, line: &str, since: Instant, free: bool) -> bool {
        let changed = self.text != line || self.since != Some(since);
        self.clear();
        self.text.push_str(line);
        (self.since, self.of_agents, self.free) = (Some(since), true, free);
        changed
    }

    /// The call shown waited for the user's answer (PreToolUse comes before the question): it
    /// runs from now. True when one runs.
    pub fn restart(&mut self, now: Instant) -> bool {
        let runs = self.since.is_some() && !self.of_agents;
        if runs {
            self.since = Some(now);
        }
        runs
    }

    /// How long the call shown has run, None once it has ended.
    pub fn running_ms(&self) -> Option<u32> {
        self.since.map(|t| u32::try_from(t.elapsed().as_millis()).unwrap_or(u32::MAX - 1))
    }

    /// The windows do not know this yet.
    pub fn untold(&self) -> bool {
        self.told.0 != self.text || self.told.1 != self.since
    }

    /// The windows know it now.
    pub fn told(&mut self) {
        self.told.0.clear();
        self.told.0.push_str(&self.text);
        self.told.1 = self.since;
        self.due = None;
    }
}

#[derive(Clone)]
pub struct NewSession {
    pub id: u32,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub name: String,
    pub cols: u16,
    pub rows: u16,
    pub socket: PathBuf,
    pub history_dir: PathBuf,
    pub budgets: Budgets,
    pub worker: Option<Worker>,
    pub config: Config,
    /// The scripts of shell integration, when it is on (FR-HIS-8).
    pub integration: Option<std::path::PathBuf>,
    /// The run of fermad (`Daemon::run_id`), for the environment.
    pub run: String,
}

/// Environment variables passed through from the daemon; the login shell builds the rest (FR-SES-3).
const PASS_ENV: &[&str] =
    &["HOME", "USER", "LOGNAME", "SHELL", "PATH", "TMPDIR", "SSH_AUTH_SOCK", "__CF_USER_TEXT_ENCODING"];

fn environment(id: u32, socket: &std::path::Path, run: &str) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| {
            let k = k.to_string_lossy();
            PASS_ENV.contains(&k.as_ref()) || k == "LANG" || k.starts_with("LC_")
        })
        .collect();
    let mut set = |k: &str, v: OsString| {
        env.retain(|(key, _)| key != k);
        env.push((k.into(), v));
    };
    // FR-SES-3: the folder of fermad (in Ferma.app, the one of fermactl too) ends PATH, so
    // fermactl is found by name in every tab; login shells keep entries they do not set.
    let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    set("PATH", path_with(&path, own_dir()));
    if std::env::var_os("LANG").is_none() {
        set("LANG", "en_US.UTF-8".into());
    }
    set("TERM", "xterm-256color".into());
    set("COLORTERM", "truecolor".into());
    set("TERM_PROGRAM", "Ferma".into());
    set("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION").into());
    set("FERMA_SESSION", id.to_string().into());
    set("FERMA_SOCKET", socket.as_os_str().to_owned());
    // The numbers begin anew when Ferma has quit, and a program in tmux or screen lives on.
    set("FERMA_RUN", run.into());
    env
}

/// The folder of this fermad, found once.
fn own_dir() -> Option<&'static Path> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))).as_deref()
}

/// `path` with `dir` at its end, unless it is in it already or cannot be an entry of it.
fn path_with(path: &OsStr, dir: Option<&Path>) -> OsString {
    let mut out = path.to_owned();
    let Some(dir) = dir.filter(|d| !d.as_os_str().is_empty() && !d.as_os_str().as_encoded_bytes().contains(&b':'))
    else {
        return out;
    };
    if std::env::split_paths(path).any(|p| p == dir) {
        return out;
    }
    if !out.is_empty() {
        out.push(":");
    }
    out.push(dir);
    out
}

/// Processes a shell prompt keeps beside the shell while it waits for input, by the start of
/// their name (powerlevel10k runs `gitstatusd-darwin-arm64`).
const PROMPT_HELPERS: &[&str] = &["gitstatusd"];

pub fn prompt_helper(name: &str) -> bool {
    PROMPT_HELPERS.iter().any(|h| name.starts_with(h))
}

impl Session {
    /// Starts the program of a session: its terminal and the command as it is shown.
    pub fn launch(n: &NewSession) -> std::io::Result<(Pty, String)> {
        let shell = ferma_pty::user_shell();
        let shell_name = shell.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "sh".into());
        let mut spec = SpawnSpec {
            program: shell.clone(),
            env: environment(n.id, &n.socket, &n.run),
            cwd: Some(n.cwd.clone()),
            cols: n.cols,
            rows: n.rows,
            ..SpawnSpec::default()
        };
        let command = if n.argv.is_empty() {
            spec.arg0 = Some(format!("-{shell_name}").into());
            // FR-HIS-8: zsh loads the marks by itself, then the user's files.
            if let Some(dir) = &n.integration {
                let zdotdir = spec.env.iter().find(|(k, _)| k == "ZDOTDIR").map(|(_, v)| v.clone());
                for (k, v) in crate::shell::environment(&shell_name, dir, zdotdir.as_deref()) {
                    spec.env.retain(|(key, _)| *key != k);
                    spec.env.push((k, v));
                }
            }
            shell.to_string_lossy().into_owned()
        } else {
            // Through the login shell, so that PATH and the rest of the user's
            // environment are the same as in an ordinary terminal.
            spec.args = ["-l", "-c", "exec \"$@\"", "ferma"].iter().map(OsString::from).collect();
            spec.args.extend(n.argv.iter().map(OsString::from));
            crate::daemon::printable(&n.argv.join(" "), 4096)
        };
        Ok((Pty::spawn(&spec)?, command))
    }

    pub fn spawn(n: NewSession) -> std::io::Result<Session> {
        let (pty, command) = Session::launch(&n)?;
        let term = Terminal::new(n.cols as usize, n.rows as usize, n.config.clone());
        let marks = Session::prints_marks(&n);
        let history = History::new(n.id as u64, n.history_dir, n.budgets, n.worker);
        Ok(Session {
            marks,
            name: n.name,
            start_cwd: n.cwd,
            command,
            default_shell: n.argv.is_empty(),
            argv: Some(n.argv),
            ..Session::bare(n.id, pty, term, history, n.config)
        })
    }

    /// A session around a terminal and a history, with nothing else known of it.
    pub fn bare(id: u32, pty: Pty, term: Terminal, history: History, config: Config) -> Session {
        let now = Instant::now();
        Session {
            id,
            pty,
            term,
            history,
            name: String::new(),
            title: String::new(),
            cwd: String::new(),
            cwd_foreign: false,
            start_cwd: ferma_pty::home_dir(),
            command: String::new(),
            argv: None,
            last_turn: None,
            default_shell: false,
            status: Status::Unknown,
            source: Source::Heuristic,
            status_message: String::new(),
            exit_code: None,
            kill: None,
            started: SystemTime::now(),
            last_output: now,
            last_input: now - Duration::from_secs(60),
            idle_armed: false,
            trim_armed: false,
            activity: false,
            attention: false,
            muted: false,
            sync_since: None,
            eof: false,
            writeq: VecDeque::new(),
            write_registered: false,
            changed: false,
            bytes_read: 0,
            panics: 0,
            config,
            paste_waiters: Vec::new(),
            last_shown: now,
            dropped_noticed: None,
            disk_notice: None,
            commands: VecDeque::new(),
            line: LineState::default(),
            pin: None,
            asleep: false,
            typed: false,
            husk: false,
            talk: None,
            conversation: String::new(),
            ended_conversation: String::new(),
            agent_info: AgentInfo::default(),
            offer: Offer::None,
            marks: false,
            prompted: false,
            touched: false,
            ahead: false,
            entered: None,
            look_again: None,
            progress: Progress::default(),
            doing: Doing::default(),
            behind: Behind::default(),
            seen: crate::agent::Seen::default(),
            title_sign: TitleSign::default(),
            waits_for: 0,
            away: Default::default(),
            turns: 0,
            background: 0,
            limited: None,
            last_wait: SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64),
            prompt: Default::default(),
        }
    }

    /// Whether the program a session starts with prints the marks by itself (`launch`).
    pub fn prints_marks(n: &NewSession) -> bool {
        n.argv.is_empty() && n.integration.is_some() && ferma_pty::user_shell().ends_with("zsh")
    }

    /// FR-AG-11: the arguments that go on with the conversation in a tab with a command of its
    /// own; None when there is none or the command is not the agent.
    pub fn continues(&self) -> Option<Vec<String>> {
        let argv = self.argv.as_ref().filter(|_| !self.default_shell)?;
        crate::talk::arguments(argv, &self.talk.as_ref().filter(|t| !t.lives())?.id)
    }

    /// No command runs, as far as the marks of the shell tell. One that took the place of the shell
    /// with a shell (`exec zsh`) never ends: its editor of a line says it then.
    pub fn between_commands(&self) -> bool {
        self.line.running.is_none() || self.term.modes().contains(ferma_core::Modes::BRACKETED_PASTE)
    }

    /// It can go on now: the agent does not run, and the tab can take the command. `fg`: the
    /// program in the foreground.
    fn resumable(&self, fg: &str) -> bool {
        let ended = self.exit_code.is_some();
        match &self.talk {
            Some(t) if self.default_shell => (ended || fg.is_empty() && self.between_commands()) && !t.lives(),
            Some(_) => ended && self.continues().is_some(),
            None => false,
        }
    }

    /// FR-SES-12: a pinned tab whose program is gone; Enter starts it again.
    pub fn rests(&self) -> bool {
        self.pin.is_some() && self.exit_code.is_some() && self.kill.is_none()
    }

    /// Current directory: OSC 7 of this computer, else the foreground process, else where it was
    /// at the last look, else where it started. A process that ended tells nothing, and fermad may
    /// look once more before it hears of the end: the last look is not to be lost then, the next
    /// shell of a pinned tab starts there (`keep_folder`).
    pub fn current_dir(&self) -> PathBuf {
        if !self.cwd.is_empty() && !self.cwd_foreign {
            return PathBuf::from(&self.cwd);
        }
        self.process_dir().unwrap_or_else(|| {
            // Not one that another computer named.
            let last = Some(&self.line.place.dir).filter(|d| !self.cwd_foreign && d.is_absolute());
            last.unwrap_or(&self.start_cwd).clone()
        })
    }

    /// The folder of the foreground process, else of the shell.
    fn process_dir(&self) -> Option<PathBuf> {
        let pid = self.pty.foreground_group().unwrap_or(self.pty.pid());
        // The group's leader may be gone while the group runs on (`true | less`): then the
        // shell's folder, which is where the command was started.
        ferma_pty::process_cwd(pid).or_else(|| ferma_pty::process_cwd(self.pty.pid()))
    }

    /// The folder a new tab takes from this one (FR-TAB-14). The folder a program named (OSC 7)
    /// only when it is on a local disk, or when the process is in it too: output is text any
    /// program may print, and a folder elsewhere (a network disk, an automount, /net/<host>)
    /// that a new tab looked at or started in would reach a server only that text named.
    /// Otherwise the folder of the process, which is there already.
    pub fn new_tab_dir(&self) -> PathBuf {
        let process = self.process_dir();
        if !self.cwd.is_empty() && !self.cwd_foreign {
            let told = PathBuf::from(&self.cwd);
            if ferma_pty::local_path(&told).is_some() || process.as_deref() == Some(told.as_path()) {
                return told;
            }
        }
        process.unwrap_or_else(|| self.start_cwd.clone())
    }

    /// What runs in the session and would be stopped by closing it (FR-TAB-3):
    /// the command of a custom session, or the foreground job of the shell.
    pub fn busy_with(&self) -> Option<String> {
        if self.exit_code.is_some() {
            return None;
        }
        if !self.default_shell {
            let first = self.command.split_whitespace().next().unwrap_or(&self.command);
            return Some(first.rsplit('/').next().unwrap_or(first).to_string());
        }
        self.foreground_name().or_else(|| self.background_job())
    }

    /// Name of a process of the session besides the shell: a job in the background or
    /// stopped (`npm run dev &`, Ctrl+Z), which ends with the session (FR-TAB-3).
    pub fn background_job(&self) -> Option<String> {
        let shell = self.pty.pid();
        ferma_pty::session_members(shell)
            .into_iter()
            .filter(|&(pid, _)| pid != shell)
            .filter_map(|(pid, _)| ferma_pty::process_name(pid))
            // A prompt's own helper (powerlevel10k) lives as long as the shell: it is not work.
            .find(|name| !prompt_helper(name))
            .map(|name| format!("{name} (in the background)"))
    }

    /// The tab's own shell has the keys: no program is in front of it.
    pub fn shell_in_front(&self) -> bool {
        let pid = self.pty.pid();
        // By its name too: a program started with `exec` stands in the shell's place. And alone in
        // its group: a script, a shell that reads its startup files run programs in their own.
        self.default_shell
            && self.pty.foreground_group() == Some(pid)
            && ferma_pty::process_name(pid).is_none_or(|name| crate::talk::is_shell(&name))
            && !ferma_pty::group_members(pid)
                .into_iter()
                .any(|p| p != pid && ferma_pty::process_name(p).is_some_and(|name| !prompt_helper(&name)))
    }

    /// Name of the foreground process when it is not the session's own process.
    pub fn foreground_name(&self) -> Option<String> {
        self.foreground().map(|(_, name)| name)
    }

    /// The same, with its process.
    fn foreground(&self) -> Option<(i32, String)> {
        let g = self.pty.foreground_group()?;
        if g == self.pty.pid() {
            return None;
        }
        // The group's leader may be gone while the rest of it runs (`echo x | fzf`): a process
        // still in it. The one seen before, else the oldest, by its number: what it starts itself
        // comes after it, and macOS lists the newest first.
        let named = |pid: i32| ferma_pty::process_name(pid).map(|name| (pid, name));
        named(g).or_else(|| {
            let mut rest: Vec<i32> = ferma_pty::session_members(self.pty.pid())
                .into_iter()
                .filter(|&(_, group)| group == g)
                .map(|(pid, _)| pid)
                .collect();
            rest.sort_unstable_by_key(|&pid| (pid != self.seen.pid(), pid));
            rest.into_iter().find_map(named)
        })
    }

    /// A title as it is kept: of an agent without its own sign (FR-TAB-18), which would come back
    /// when it ended, and send a list each time it turned.
    pub fn title_of(&self, told: String) -> String {
        match self.seen.agent {
            Some(a) => a.bare_title(&told).to_string(),
            None => told,
        }
    }

    /// Whether another program came in front since the last look: whatever the shell
    /// tells, a program prints when it starts and the shell its prompt after it. One call to the
    /// system for each pass of output.
    pub fn front_changed(&mut self) -> bool {
        let group = if self.exit_code.is_none() { self.pty.foreground_group() } else { None };
        group.is_some_and(|g| self.seen.in_front(g, || !self.pty.has_output()))
    }

    /// `foreground_name` for a list of tabs, and the agent looked at with it (FR-TAB-18): the
    /// system is asked about a program once, when it comes in front. True when the agent changed.
    pub fn look_in_front(&mut self) -> (String, bool) {
        self.front_changed();
        let before = self.seen.agent;
        let had = before.is_some();
        let pid = self.seen.pid();
        let (name, mut changed) = self.look();
        // FR-AG-12: the agent has left the foreground, and what it did with it.
        if had && self.seen.agent.is_none() {
            self.doing.clear();
        }
        // FR-AG-15: back in front (`fg`), and its agents go on with it.
        if !had && self.seen.agent.is_some() && self.agent_free() {
            let line = self.behind.line();
            changed |= line.is_some_and(|(line, since)| self.doing.agents(&line, since, true));
        }
        // FR-AG-13: another agent, or none: what the one before told of itself is not of it.
        if self.seen.agent != before {
            self.forget_agent();
        }
        // FR-AG-2: the agent ended: what it told of its work holds the tab no longer. One that was
        // killed left "waits for an answer" for good, and after `/exit` no command of the shell
        // showed as working. One that is only stopped (Ctrl+Z) will go on with it.
        if had && self.seen.agent.is_none() && ferma_pty::process_started(pid).is_none() {
            self.prompt.ended();
            self.behind = Behind::default();
            (self.background, self.limited) = (0, None);
            changed |= self.agent_ended();
        }
        if changed && (self.seen.titled.is_none() || self.seen.titled == self.seen.group) {
            // It set this one before it was known; not the shell, before it started.
            let told = std::mem::take(&mut self.title);
            self.title = self.title_of(told);
        }
        if self.seen.agent != before {
            self.seen.another(!self.pty.has_output());
        }
        (name, changed)
    }

    fn look(&mut self) -> (String, bool) {
        if self.exit_code.is_some() {
            return (String::new(), self.seen.nobody());
        }
        if let Some((pid, name)) = self.foreground() {
            let changed = self.seen.front(pid, &name);
            return (name, changed);
        }
        // The session's own process: the command of the tab, or what took the shell's place
        // (`exec claude`).
        let pid = self.pty.pid();
        let own = ferma_pty::process_name(pid).filter(|n| !(self.default_shell && crate::talk::is_shell(n)));
        let changed = match own {
            Some(name) => self.seen.front(pid, &name),
            None => self.seen.nobody(),
        };
        (String::new(), changed)
    }

    pub fn info<'a>(&'a self, fg: &'a str, cwd: &'a str) -> SessionInfo<'a> {
        SessionInfo {
            id: self.id,
            pid: self.pty.pid(),
            // Asleep is not ended: nothing to look at, nothing failed.
            status: if self.asleep { Status::Idle } else { self.status },
            exit_code: if self.asleep { 0 } else { self.exit_code.unwrap_or(0) },
            name: &self.name,
            title: &self.title,
            cwd,
            command: &self.command,
            foreground: fg,
            cols: self.term.cols() as u16,
            rows: self.term.rows() as u16,
            started_unix: self.started.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            heap_bytes: self.term.heap_bytes() as u64,
            activity: self.activity,
            attention: self.attention,
            muted: self.muted,
            pinned: self.pin.is_some(),
            asleep: self.asleep,
            status_message: &self.status_message,
            branch: &self.line.place.branch,
            running: self.line.running.as_ref().map_or("", |r| r.1.as_str()),
            running_ms: self
                .line
                .running
                .as_ref()
                .map(|r| u32::try_from(r.0.elapsed().as_millis()).unwrap_or(u32::MAX - 1)),
            last: self.line.last.as_ref().map_or("", |l| l.0.as_str()),
            last_exit: self.line.last.as_ref().map_or(0, |l| l.1),
            last_ms: self.line.last.as_ref().map(|l| l.2),
            conversation: self.talk.as_ref().map_or("", |t| t.id.as_str()),
            resumable: self.resumable(fg),
            progress: self.progress.now,
            agent: self.seen.agent,
            doing: &self.doing.text,
            doing_ms: self.doing.running_ms(),
            model: &self.agent_info.model,
            effort: &self.agent_info.effort,
            context: self.agent_info.context,
        }
    }

    /// Sets a status from a source; weaker sources do not override stronger ones.
    /// Returns true when the status changed.
    pub fn set_status(&mut self, status: Status, source: Source, message: &str) -> bool {
        if self.status == Status::Exited {
            return false;
        }
        let rank = |s: Source| match s {
            Source::Explicit => 2,
            Source::Terminal => 1,
            Source::Heuristic => 0,
        };
        if rank(source) < rank(self.source) {
            return false;
        }
        // FR-AG-12: the turn ended, nothing more is to come of it, or the session ended.
        let cleared =
            matches!(status, Status::TurnDone | Status::Waiting | Status::Idle | Status::Exited) && self.doing.clear();
        let changed = self.status != status || self.status_message != message || cleared;
        self.status = status;
        self.source = source;
        self.status_message.clear();
        self.status_message.push_str(message);
        changed
    }

    /// FR-AG-16: the title stands: the turn whose end was held for a message sent in the middle of it was
    /// the last. What it left in the background its hook has told (FR-AG-17).
    pub fn held_turn_ends(&mut self, message: &str) -> bool {
        let background = self.background;
        let news = self.agent_told(Status::TurnDone, message, 1, "?", None);
        self.background = background;
        news
    }

    /// The agent told its status (`Msg::SetStatus`). FR-AG-1: a request that nobody answered stands
    /// in front of all else, and is what the tab says: a subagent that asks does not go on, whether
    /// the agent itself ended its turn or began another. True when there is something to tell the
    /// windows beside the line of what it does (`Doing::untold`). FR-AG-14: what it waits for has a
    /// number when an answer can only go to it. FR-AG-15: `agents`: who works on when the turn ends;
    /// the tab works then too.
    pub fn agent_told(&mut self, status: Status, message: &str, parts: u8, who: &str, agents: Option<&str>) -> bool {
        if self.status == Status::Exited {
            return false;
        }
        match status {
            Status::TurnDone => self.background = in_background(who, agents),
            Status::Working | Status::Idle => self.background = 0,
            _ => {}
        }
        // An error of the API tells no numbers (`?`), and names what it is in words. The agent's
        // reminder that it waits comes a minute after it.
        let error = status == Status::TurnDone && who == "?" && message.to_lowercase().contains("limit");
        self.limited = if error { Some((0, 0)) } else { self.limited.filter(|_| status == Status::Waiting) };
        // A script that asks the same again reminds: not a notification each time. What was typed
        // before belongs to the question before, as with any new one.
        let again = status == Status::Asking
            && self.status == status
            && self.seen.agent.is_none()
            && self.prompt.asks_this(who, message);
        let ended = |s: Status| matches!(s, Status::TurnDone | Status::Waiting);
        let (reminds, now) = (status == Status::Asking && message.is_empty(), Instant::now());
        let (before, was, shown) = (self.status, self.waits_for, self.prompt.front_n());
        match status {
            Status::Asking => self.prompt.asked(who, message, parts, now),
            Status::Waiting if parts == ferma_proto::FORM => {
                self.prompt.asked(ferma_proto::A_FORM, message, parts, now);
            }
            Status::TurnDone => self.prompt.turn_ended((who != "?").then_some(who)),
            Status::Idle => self.prompt = Default::default(),
            // Another agent than Claude Code goes on only when what it asked is answered, as far
            // as is known.
            Status::Waiting | Status::Working if who == "?" || self.seen.agent.is_some_and(|a| a != Agent::Claude) => {
                self.prompt.own_over();
            }
            _ => {}
        }
        let report = status == Status::Working && parts == ferma_proto::ASIDE;
        if status == Status::Working && !report {
            self.prompt.taken(now);
        }
        // FR-AG-16: a message may have waited for this end, and begin another turn. Of a teammate it is
        // not known what its title does: the end is told as it comes.
        let teammate = who == "?" && agents.is_some();
        if status == Status::TurnDone
            && (self.seen.agent == Some(Agent::Claude) && self.title_sign.works && !teammate)
            && self.prompt.front_n().is_none()
            && self.behind.holds(agents, message, now)
        {
            self.doing.clear();
            self.waits_for = 0;
            return self.set_status(Status::Working, Source::Explicit, "");
        }
        match status {
            Status::TurnDone => self.behind.turn_ends(agents, !message.is_empty(), now),
            Status::Working => self.behind.turn_begins(report.then_some(who)),
            Status::Idle if agents.is_none() => self.behind.talk_cleared(),
            Status::Idle => self.behind = Behind::default(),
            // The reminder comes only when no agent works (the documents of Claude Code).
            Status::Waiting if parts == 1 => self.behind = Behind::default(),
            Status::Asking => self.behind.goes_on(),
            _ => {}
        }
        // FR-AG-12: the turn ended or another began: what the agent did before is no more. FR-AG-15:
        // the line of its agents stays while a report is taken, but for the one that ended.
        let cleared = match self.behind.line() {
            _ if status == Status::Asking => false,
            Some((line, since)) if self.behind.free() || report && self.behind.reported() => {
                self.doing.agents(&line, since, self.behind.free())
            }
            _ => self.doing.clear(),
        };
        let changed = if !self.show_front() {
            let said = if reminds { self.prompt.first_says().to_string() } else { message.to_string() };
            let goes_on = matches!(status, Status::TurnDone | Status::Idle) && self.behind.free();
            self.set_status(if goes_on { Status::Working } else { status }, Source::Explicit, &said)
        } else {
            self.status != before || self.prompt.front_n() != shown
        };
        let asks = self.status == Status::Asking;
        let answerable = match self.status {
            // A question is answered in the tab, and a reminder does not say what it is of.
            Status::Asking => self.prompt.refusable(),
            Status::TurnDone => self.prompt.takes_a_message(),
            Status::Waiting => self.prompt.takes_a_message() && parts != ferma_proto::ASIDE,
            _ => self.takes_a_reply() && self.prompt.takes_a_message(),
        };
        let same = if asks {
            // Once a key was pressed there, no notification so far is about it.
            before == self.status && self.prompt.front_n() == shown
        } else if self.takes_a_reply() {
            // It waits for the same message as before the report, and takes it now too.
            self.waits_for = self.behind.wait;
            !self.agent_free() || self.behind.wait != 0 && !self.behind.tells()
        } else {
            // A turn that ended stays the same one when the agent reminds that it waits.
            was != 0 && ended(before) && (self.status == Status::Waiting || !changed)
        };
        if !answerable || (asks && reminds && !same) {
            self.waits_for = 0;
        } else if !same {
            self.new_wait();
        }
        if self.agent_free() {
            self.behind.wait = self.waits_for;
        }
        // Neither a new line nor an answer behind it is a word of a request that waits: it would be
        // a second notification.
        let more = (cleared || self.behind.tells()) && self.prompt.front_n().is_none();
        let news = changed && !again || more || (self.waits_for != was && self.waits_for != 0);
        // FR-AG-17: a hook reminds of the turn as `Waiting` of one part, also from tmux, where no
        // agent is seen. An agent behind (`ASIDE`) and a script (`?`) wait for something else.
        let reminder = status == Status::Waiting && parts == 1 && who != "?";
        if news && ended(status) && !reminder {
            self.turns = self.turns.wrapping_add(1);
        }
        news
    }

    /// FR-AG-15: what to tell the windows of the agents, once; a request in front goes first.
    pub fn tell_of_agents(&mut self) -> Option<u16> {
        let waits = self.status == Status::Asking || self.prompt.front_n().is_some();
        if waits { None } else { self.behind.take_tell() }
    }

    /// FR-AG-14, FR-AG-15: the tab works, and the agent takes a message: it waits at its prompt, or
    /// takes the report of another, which makes no notification old.
    pub fn takes_a_reply(&self) -> bool {
        self.agent_free() || self.behind.takes_report() && self.status == Status::Working
    }

    /// FR-AG-15: the agent waits at its prompt, and the tab works, as others do.
    pub fn agent_free(&self) -> bool {
        self.behind.free() && self.status == Status::Working
    }

    /// FR-AG-15: nothing stands in front of the agents that go on any more: the tab says so again.
    pub fn agents_go_on(&mut self) {
        let Some((line, since)) = self.behind.line() else { return };
        self.doing.agents(&line, since, true);
        (self.status, self.source, self.idle_armed) = (Status::Working, Source::Explicit, false);
        self.status_message.clear();
        if self.behind.tells() && self.prompt.takes_a_message() {
            // Its answer stood behind the request, and is told now.
            self.new_wait();
            self.behind.wait = self.waits_for;
        }
        self.waits_for = if self.prompt.takes_a_message() { self.behind.wait } else { 0 };
    }

    /// What takes the keys, for `Prompt::keys`.
    pub fn front(&self) -> Front {
        match self.seen.agent {
            None => Front::None,
            Some(Agent::Claude) => Front::Claude { stands: self.title_sign.stands },
            Some(_) => Front::Other,
        }
    }

    fn new_wait(&mut self) {
        self.last_wait += 1;
        self.waits_for = self.last_wait;
    }

    /// FR-AG-1: the tab says what the request on the screen asks. False when there is none.
    fn show_front(&mut self) -> bool {
        let Some((form, what)) = self.prompt.front_says() else { return false };
        // A form of a server waits for a text.
        let (status, what) = (if form { Status::Waiting } else { Status::Asking }, what.to_string());
        self.set_status(status, Source::Explicit, &what);
        self.idle_armed = false;
        true
    }

    /// FR-AG-1: the form of a server is over, and a request may have stood in front of it all the
    /// while: the tab asks again. True when it does.
    pub fn asks_behind_a_form(&mut self) -> bool {
        let Some(what) = self.prompt.behind_a_form().map(str::to_string) else { return false };
        self.idle_armed = false;
        self.set_status(Status::Asking, Source::Explicit, &what);
        true
    }

    /// A bell, or a notification of the terminal with a text (FR-AG-2). True when it is news.
    pub fn signals(&mut self, text: &str) -> bool {
        let before = self.status;
        if text.is_empty() && before == Status::Waiting && self.source == Source::Terminal {
            // It says no more than is known.
            return false;
        }
        let news = self.set_status(Status::Waiting, Source::Terminal, text);
        // FR-AG-17: nothing else tells of the turns of such an agent, and it may have begun one with no
        // key: a message was queued in it.
        self.turns = self.turns.wrapping_add(u32::from(news));
        news
    }

    /// FR-AG-1: something came that may have answered the request `shown`: the tab goes on to the
    /// next one. `done`: with none left it says that the agent works. True when there is something
    /// to tell the windows.
    pub fn next_request(&mut self, shown: Option<u32>, done: bool, now: Instant) -> bool {
        if self.status == Status::Exited {
            return false;
        }
        if self.prompt.front_n().is_some() {
            if self.prompt.front_n() == shown {
                return false;
            }
            self.show_front();
            // FR-AG-12: the call that was allowed runs from now.
            self.doing.restart(now);
            if self.status == Status::Asking && self.prompt.refusable() {
                self.new_wait();
            } else {
                self.waits_for = 0;
            }
            return true;
        }
        if done {
            self.answered(now);
        }
        done
    }

    /// FR-AG-14: the number of what the agent in front waits for, for the notification of it; 0
    /// when none can answer: it is not known to be an agent, or the status is not of its telling.
    pub fn wait(&self) -> u64 {
        if self.source == Source::Explicit && self.seen.agent.is_some() { self.waits_for } else { 0 }
    }

    /// The status an agent told is let go; one that says it is at work or waits is over.
    fn agent_ended(&mut self) -> bool {
        if self.source != Source::Explicit || self.status == Status::Exited {
            return false;
        }
        self.source = Source::Heuristic;
        if self.status == Status::TurnDone || self.status == Status::Idle {
            return false;
        }
        self.status = Status::Idle;
        self.status_message.clear();
        true
    }

    /// FR-AG-2: an agent that asks was answered, by keys (`answer`) or as its title tells
    /// (`TitleSign`). No hook says so before the command it allowed has ended: from here on the
    /// output tells, until the next hook.
    fn answered(&mut self, now: Instant) {
        if self.behind.free() {
            return self.agents_go_on();
        }
        self.status = Status::Working;
        self.source = Source::Heuristic;
        self.status_message.clear();
        // The silence is counted from the answer: the question may have stood for an hour.
        self.last_output = now;
        self.idle_armed = true;
        // FR-AG-12: and the time of the call it allowed.
        self.doing.restart(now);
    }

    /// FR-AG-13: what the agent told of itself, and the number of its conversation, forgotten: it
    /// ended (SessionEnd: `/clear` starts another), or another took its place. Whether a window
    /// showed any of it.
    pub fn forget_agent(&mut self) -> bool {
        let i = &self.agent_info;
        let (answers, asked, due, due_first) = (i.answers, i.asked, i.due, i.due_first);
        let shown = !i.model.is_empty() || !i.effort.is_empty() || i.context.is_some();
        let left = AgentInfo { answers, asked, due, due_first, ..AgentInfo::default() };
        let of = std::mem::replace(&mut self.agent_info, left).of;
        let ended = if self.conversation.is_empty() { of } else { std::mem::take(&mut self.conversation) };
        if !ended.is_empty() {
            self.ended_conversation = ended;
        }
        shown
    }

    /// FR-AG-12: a call of the agent starts. After the agent's own end (SessionEnd) or the end of
    /// the session none is to come: one that comes is late, its hook ran in the background.
    pub fn doing_starts(&mut self, call: &str, line: &str, theirs: bool, now: Instant) -> bool {
        let gone = self.status == Status::Exited || (self.status == Status::Idle && self.source == Source::Explicit);
        if !theirs && !self.doing.is_over(call) {
            self.behind.goes_on();
        }
        !gone && self.doing.start(call, line, theirs, now)
    }

    /// Rows above the screen in all tiers.
    pub fn rows_above(&self) -> usize {
        let (first, end) = self.history.range();
        self.term.history_len() + (end - first) as usize
    }

    /// Absolute number of the oldest row still available.
    pub fn oldest_row(&self) -> u64 {
        let (first, end) = self.history.range();
        if end > first { first } else { self.term.first_abs_row() }
    }

    /// What a search of this session reads (FR-HIS-6): the history's blocks, shared, and the
    /// hot tier and the screen encoded as a block of the history is.
    pub fn search_source(&self) -> ferma_history::search::Source {
        let mut src = self.history.search_source();
        let t = &self.term;
        let (hot, rows) = (t.history_len(), t.rows());
        let mut raw = Vec::new();
        let mut scratch = Vec::new();
        for i in 0..hot + rows {
            let (cells, flags) = if i < hot {
                (t.history_row(i), t.history_row_flags(i))
            } else {
                (t.row(i - hot), t.row_flags(i - hot))
            };
            let row = ferma_core::EvictedRow {
                abs: t.first_abs_row() + i as u64,
                cells,
                used: cells.len(),
                flags,
                styles: t.styles(),
                graphemes: t.graphemes(),
                links: t.links(),
            };
            ferma_history::row::encode_row(&row, &mut raw, &mut scratch);
        }
        src.push_raw(t.first_abs_row(), (hot + rows) as u32, raw);
        src
    }

    /// Encoded row `abs` from any tier, as terminal output.
    /// The row's bytes with the marks of a command on it (FR-HIS-8), read together.
    pub fn encoded_row_marked(&mut self, abs: u64, scratch: &mut Vec<u8>) -> (ferma_core::RowFlags, Vec<u8>) {
        let marks = |f: ferma_core::RowFlags| f.intersection(ferma_core::RowFlags::VIEW);
        let first_hot = self.term.first_abs_row();
        if abs < first_hot {
            return self
                .history
                .row(abs)
                .map(|(f, b)| (marks(ferma_core::RowFlags::from_raw(f)), b))
                .unwrap_or_default();
        }
        let i = (abs - first_hot) as usize;
        let hot = self.term.history_len();
        let row_marks = if i < hot {
            marks(self.term.history_row_flags(i))
        } else if i - hot < self.term.rows() {
            marks(self.term.row_flags(i - hot))
        } else {
            ferma_core::RowFlags::default()
        };
        (row_marks, self.encoded_row_plain(abs, scratch))
    }

    pub fn encoded_row_plain(&mut self, abs: u64, scratch: &mut Vec<u8>) -> Vec<u8> {
        let first_hot = self.term.first_abs_row();
        if abs < first_hot {
            return self.history.row(abs).map(|(_, b)| b).unwrap_or_default();
        }
        let i = (abs - first_hot) as usize;
        let hot = self.term.history_len();
        let (cells, flags) = if i < hot {
            (self.term.history_row(i), ferma_core::RowFlags::default())
        } else if i - hot < self.term.rows() {
            (self.term.row(i - hot), self.term.row_flags(i - hot))
        } else {
            return Vec::new();
        };
        let row = ferma_core::EvictedRow {
            abs,
            cells,
            used: cells.len(),
            flags,
            styles: self.term.styles(),
            graphemes: self.term.graphemes(),
            links: self.term.links(),
        };
        let mut out = Vec::new();
        ferma_history::row::encode_row(&row, &mut out, scratch);
        // Drop the length and flags prefix: only the row's own bytes.
        ferma_history::row::rows(&out).next().map(|(_, b)| b.to_vec()).unwrap_or_default()
    }

    /// Returns false when the size did not change.
    pub fn resize(&mut self, cols: u16, rows: u16) -> bool {
        let (cols, rows) = (cols.clamp(1, 1000), rows.clamp(1, 500));
        if (cols as usize, rows as usize) == (self.term.cols(), self.term.rows()) {
            return false;
        }
        self.term.resize(cols as usize, rows as usize, &mut self.history);
        let _ = self.pty.resize(cols, rows);
        self.changed = true;
        true
    }

    /// Killing is over: the process is reaped and no other process group of the
    /// session is left, or SIGKILL was sent a grace period ago.
    pub fn kill_finished(&self, now: Instant) -> bool {
        let Some(k) = &self.kill else { return false };
        if k.stage == KillStage::Killed && now >= k.deadline {
            return true;
        }
        // Count processes, not groups: a background job in the leader's own group
        // must be gone too. The leader itself is a zombie by now (kept unreaped).
        let pid = self.pty.pid();
        self.exit_code.is_some() && !ferma_pty::session_members(pid).iter().any(|&(p, _)| p != pid)
    }

    /// Starts FR-SES-4: closing the master hangs up the foreground group.
    pub fn begin_kill(&mut self, now: Instant, grace: Duration) {
        if self.kill.is_some() {
            return;
        }
        // Only groups with live members of this session: the leader stays a zombie
        // until the session is forgotten, so its pid cannot belong to someone else.
        let groups = ferma_pty::session_groups(self.pty.pid());
        self.pty.close();
        for g in groups {
            ferma_pty::signal_group(g, Signal::Hangup);
        }
        self.idle_armed = false;
        self.sync_since = None;
        self.kill = Some(Kill { stage: KillStage::HungUp, deadline: now + grace });
    }

    /// Next escalation step when its deadline has passed.
    pub fn escalate(&mut self, now: Instant, grace: Duration) {
        let Some(k) = &mut self.kill else { return };
        if now < k.deadline || k.stage == KillStage::Killed {
            return;
        }
        let (sig, next) = match k.stage {
            KillStage::HungUp => (Signal::Terminate, KillStage::Terminated),
            _ => (Signal::Kill, KillStage::Killed),
        };
        for g in ferma_pty::session_groups(self.pty.pid()) {
            ferma_pty::signal_group(g, sig);
        }
        k.stage = next;
        k.deadline = now + grace;
    }
}

/// FR-AG-17: how many of the numbers in `who` (all that runs when a turn ends, as `Msg::SetStatus` has
/// it) are not of `agents`, those the tab works for.
fn in_background(who: &str, agents: Option<&str>) -> usize {
    let Some(agents) = agents.filter(|_| who != "?") else { return 0 };
    let known = |id: &str| agents.lines().any(|l| l.split(' ').next() == Some(id));
    who.split(' ').filter(|id| !id.is_empty() && !known(id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_fermad_ends_the_path_once() {
        // FR-SES-3: fermactl by name in every tab.
        let app = Path::new("/Applications/Ferma.app/Contents/MacOS");
        let with = |p: &str, d: Option<&Path>| path_with(OsStr::new(p), d).into_string().unwrap();
        assert_eq!(with("/usr/bin:/bin", Some(app)), "/usr/bin:/bin:/Applications/Ferma.app/Contents/MacOS");
        assert_eq!(
            with("/bin:/Applications/Ferma.app/Contents/MacOS:/usr/bin", Some(app)),
            "/bin:/Applications/Ferma.app/Contents/MacOS:/usr/bin",
            "there already"
        );
        assert_eq!(
            with("", Some(app)),
            "/Applications/Ferma.app/Contents/MacOS",
            "no empty entry: it would mean the current folder"
        );
        assert_eq!(with("/bin", Some(Path::new("/a:b"))), "/bin", "a colon would split it");
        assert_eq!(with("/bin", None), "/bin");
    }
}
