//! Messages of the protocol (docs/architecture.md, section 5). Decoded messages
//! borrow from the frame buffer; encoding appends to a reused buffer.

use crate::screen::ScreenUpdate;
use crate::wire::*;

/// Protocol version. Any change of a message layout raises it (CLAUDE.md, invariant 8).
pub const VERSION: u16 = 38;

/// The text of `Error` from a fermad that stops: it starts nothing more, and whoever wants a new
/// window goes to the next one.
pub const STOPPING: &str = "fermad is stopping";

/// FR-AG-14: the `parts` of a status that tells nothing of the agent's prompt: with Waiting,
/// something else than the next message is waited for (a form of a server); with Working, the turn
/// began with no message of the user (the report of a subagent).
pub const ASIDE: u8 = 0;

/// FR-AG-14: the `parts` of a request to allow one thing: Esc refuses it.
pub const ALLOW: u8 = u8::MAX - 1;

/// The `parts` of what no count of keys tells the end of: with Asking, choices to tick; with
/// Waiting, a form of a server.
pub const FORM: u8 = u8::MAX;

/// FR-AG-14: the form of a server, for `DoingStep::Batch`: its hook does not name the agent.
pub const A_FORM: &str = "?";

/// FR-AG-14: why an answer from a notification did not go to the agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It waits for something else, or for nothing: it went on, was answered, or somebody typed.
    Old = 1,
    /// Its prompt may hold a text that was not sent.
    Draft = 2,
    /// No agent is in front in the tab.
    Gone = 3,
    /// It takes no text now.
    Busy = 4,
}

impl Refused {
    fn from_u8(v: u8) -> Result<Option<Refused>> {
        Ok(match v {
            0 => None,
            1 => Some(Refused::Old),
            2 => Some(Refused::Draft),
            3 => Some(Refused::Gone),
            4 => Some(Refused::Busy),
            _ => return Err(ProtoError::BadValue),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientKind {
    Window = 1,
    Ctl = 2,
    Attach = 3,
}

/// What `End` does with sessions that have work (docs/architecture.md, 5.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndHow {
    /// Ends them unless one has work; then answers `ConfirmEnd` and ends nothing.
    Ask = 0,
    /// Ends every session in scope.
    Force = 1,
    /// Ends the sessions without work; those with work go on in the background.
    KeepBusy = 2,
    /// As `Force`, also when pinned tabs could not be saved (the answer to `ConfirmUnsaved`).
    Unsaved = 3,
}

impl EndHow {
    pub fn from_u8(v: u8) -> Result<EndHow> {
        Ok(match v {
            0 => EndHow::Ask,
            1 => EndHow::Force,
            2 => EndHow::KeepBusy,
            3 => EndHow::Unsaved,
            _ => return Err(ProtoError::BadValue),
        })
    }
}

/// Agent status of a session (FR-AG-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Unknown = 0,
    Working = 1,
    Waiting = 2,
    TurnDone = 3,
    Idle = 4,
    Exited = 5,
    /// The agent stands still until the user answers in the tab: a permission, a question with
    /// its choices, a plan; the message says which.
    Asking = 6,
}

impl Status {
    pub fn from_u8(v: u8) -> Result<Status> {
        Ok(match v {
            0 => Status::Unknown,
            1 => Status::Working,
            2 => Status::Waiting,
            3 => Status::TurnDone,
            4 => Status::Idle,
            5 => Status::Exited,
            6 => Status::Asking,
            _ => return Err(ProtoError::BadValue),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Status::Unknown => "unknown",
            Status::Working => "working",
            Status::Waiting => "waiting",
            Status::TurnDone => "turn-done",
            Status::Idle => "idle",
            Status::Exited => "exited",
            Status::Asking => "asking",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        Some(match s {
            "unknown" => Status::Unknown,
            "working" => Status::Working,
            "waiting" => Status::Waiting,
            "turn-done" | "done" => Status::TurnDone,
            "idle" => Status::Idle,
            "asking" => Status::Asking,
            _ => return None,
        })
    }

    /// Nothing goes on without the user: an answer, or the next prompt.
    pub fn waits(self) -> bool {
        matches!(self, Status::Waiting | Status::Asking)
    }

    /// What is said of a status that waits for the user when the agent said nothing itself.
    pub fn words(self) -> Option<&'static str> {
        match self {
            Status::Asking => Some("needs your answer"),
            Status::Waiting => Some("waiting for input"),
            Status::TurnDone => Some("finished its turn"),
            _ => None,
        }
    }
}

/// FR-AG-1, the owner: what is said outside Ferma of a request (`message`, as fermactl writes it):
/// the tool alone. What it would run, or ask, stays in Ferma: a secret in it would be kept by the
/// Notification Center, or by the server of others a command sends it to (FR-AG-17).
pub fn request_outside(message: &str) -> String {
    // "Allow" and the tool, one or two words (an MCP server and its tool), then ": " or nothing; a
    // question that begins with the word is no tool.
    let tool = message.strip_prefix("Allow ").map(|d| d.split(": ").next().unwrap_or(d));
    let named = |t: &&str| {
        let words = t.split(' ').count();
        words <= 2 && t.split(' ').all(|w| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c)))
    };
    tool.filter(named).map_or_else(|| "needs your answer".to_string(), |t| format!("Allow {t}"))
}

/// Session row of `List` and tab of `WindowState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionInfo<'a> {
    pub id: u32,
    pub pid: i32,
    pub status: Status,
    /// Exit code when `status` is `Exited`.
    pub exit_code: i32,
    /// Name given by the user; empty when none.
    pub name: &'a str,
    /// Title set by the program (OSC 0/2).
    pub title: &'a str,
    pub cwd: &'a str,
    pub command: &'a str,
    /// Process in the foreground of the terminal, when it is not the shell.
    pub foreground: &'a str,
    pub cols: u16,
    pub rows: u16,
    pub started_unix: u64,
    pub heap_bytes: u64,
    /// New output since the tab was last shown.
    pub activity: bool,
    /// BEL or a notification since the tab was last shown.
    pub attention: bool,
    /// FR-AG-10: the tab posts no notifications and is not counted on the Dock.
    pub muted: bool,
    /// FR-TAB-15: the tab is pinned: it comes back with its history after a quit.
    pub pinned: bool,
    /// FR-SES-12: a pinned tab without a program; shown, it wakes.
    pub asleep: bool,
    pub status_message: &'a str,
    /// FR-WIN-6: the git branch of `cwd` (a short commit when detached); empty outside a
    /// repository.
    pub branch: &'a str,
    /// The command running after the last prompt (OSC 133 C): the name of its process (empty
    /// until known) and how long it has run, in ms; `running_ms` is None when none runs.
    pub running: &'a str,
    pub running_ms: Option<u32>,
    /// The last command that ended (OSC 133 D): its name, exit code and ms; `last_ms` is
    /// None when none has.
    pub last: &'a str,
    pub last_exit: i32,
    pub last_ms: Option<u32>,
    /// FR-AG-11: the agent's conversation cut short here, its number; empty when none.
    pub conversation: &'a str,
    /// It can go on now: no agent runs in the tab, and its program takes the command.
    pub resumable: bool,
    /// FR-TAB-17: how far its program says it is.
    pub progress: Progress,
    /// FR-TAB-18: the agent in the foreground.
    pub agent: Option<Agent>,
    /// FR-AG-12: what the agent is doing (its latest call), empty when nothing; how long that
    /// call has run, in ms, None once it has ended.
    pub doing: &'a str,
    pub doing_ms: Option<u32>,
    /// FR-AG-13: what the agent tells of itself: its model ("Opus 5.5") and effort ("xhigh"),
    /// empty when not told, and how full its context is, in percent.
    pub model: &'a str,
    pub effort: &'a str,
    pub context: Option<u8>,
}

/// FR-AG-13: the limits of the account the agents run on, in percent, each with when it resets
/// (Unix seconds); None when not told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Limits {
    pub five_hours: Option<(u8, u64)>,
    pub seven_days: Option<(u8, u64)>,
}

impl Limits {
    fn encode(&self, out: &mut Vec<u8>) {
        for l in [self.five_hours, self.seven_days] {
            put_u8(out, l.map_or(u8::MAX, |l| l.0.min(100)));
            put_u64(out, l.map_or(0, |l| l.1));
        }
    }

    fn decode(d: &mut Dec<'_>) -> Result<Limits> {
        let mut one = || -> Result<Option<(u8, u64)>> {
            let (share, resets) = (d.u8()?, d.u64()?);
            Ok((share != u8::MAX).then_some((share, resets)))
        };
        Ok(Limits { five_hours: one()?, seven_days: one()? })
    }
}

/// An agent Ferma knows by its program (FR-TAB-18). A new one is a variant here and in `ALL`; the
/// matches on it then ask for the rest: its name, how its program looks (`ferma-daemon::agent`),
/// its sign and colours (`ferma-app::tabbar::agent_sign`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    Claude = 1,
    Codex = 2,
    OpenCode = 3,
    Copilot = 4,
    Gemini = 5,
    Antigravity = 6,
    Cursor = 7,
    Qwen = 8,
    Kimi = 9,
    Grok = 10,
}

impl Agent {
    pub const ALL: &'static [Agent] = &[
        Agent::Claude,
        Agent::Codex,
        Agent::OpenCode,
        Agent::Copilot,
        Agent::Gemini,
        Agent::Antigravity,
        Agent::Cursor,
        Agent::Qwen,
        Agent::Kimi,
        Agent::Grok,
    ];

    /// Its word in `fermactl list --json`.
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::OpenCode => "opencode",
            Agent::Copilot => "copilot",
            Agent::Gemini => "gemini",
            Agent::Antigravity => "antigravity",
            Agent::Cursor => "cursor",
            Agent::Qwen => "qwen",
            Agent::Kimi => "kimi",
            Agent::Grok => "grok",
        }
    }

    /// A title the agent set, without its own sign in front: the tab has the sign of the agent
    /// and its status already. Claude Code: ✳ at rest, ◐ ◑ at work; Gemini CLI: ◇ ✦ ✋; others turn
    /// the dots of Braille. One symbol and a space: a word is never taken. Some fill their titles
    /// with spaces up to 80 characters.
    pub fn bare_title(self, title: &str) -> &str {
        let title = title.trim_end();
        if self == Agent::OpenCode
            && let Some(rest) = title.strip_prefix("OC | ")
        {
            return rest;
        }
        let mut rest = title.chars();
        // Arrows to dingbats and Braille. Not emoji: one there is of a name the user gave.
        let symbol = matches!(rest.next(), Some('\u{2190}'..='\u{2bff}'));
        let rest = rest.as_str().trim_start_matches('\u{fe0f}');
        if symbol && rest.starts_with(' ') { rest.trim_start() } else { title }
    }

    /// 0 is none.
    fn decode(v: u8) -> Result<Option<Agent>> {
        match v {
            0 => Ok(None),
            v => Agent::ALL.iter().copied().find(|a| *a as u8 == v).map(Some).ok_or(ProtoError::BadValue),
        }
    }
}

/// FR-AG-12: what a hook of the agent tells of one of its calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DoingStep {
    /// A call starts (PreToolUse): its line.
    Start = 1,
    /// A call ended (PostToolBatch, a call at a time; PermissionDenied; PostToolUse and
    /// PostToolUseFailure of 0.1.31).
    End = 2,
    /// The turn was interrupted (Interrupt: Esc, a "no" to a question) or an API error ended it
    /// (StopFailure, its text in `text`): nothing runs, and the turn is done.
    Stop = 3,
    /// FR-AG-14: every call of a batch ended (PostToolBatch), so nothing of the agent asks: `text`
    /// is the number of the subagent, empty for the agent itself.
    Batch = 4,
    /// FR-AG-15: as `Start`, for a call of a subagent.
    StartAside = 5,
}

impl DoingStep {
    fn from_u8(v: u8) -> Result<DoingStep> {
        Ok(match v {
            1 => DoingStep::Start,
            2 => DoingStep::End,
            3 => DoingStep::Stop,
            4 => DoingStep::Batch,
            5 => DoingStep::StartAside,
            _ => return Err(ProtoError::BadValue),
        })
    }
}

/// How far a program says it is (FR-TAB-17); shares are 0 to 100.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Progress {
    #[default]
    None,
    Share(u8),
    /// It failed there.
    Error(u8),
    /// Under way, no one knows how far.
    Busy,
    Paused(u8),
}

impl Progress {
    fn encode(self, out: &mut Vec<u8>) {
        let (kind, share) = match self {
            Progress::None => (0, 0),
            Progress::Share(p) => (1, p),
            Progress::Error(p) => (2, p),
            Progress::Busy => (3, 0),
            Progress::Paused(p) => (4, p),
        };
        put_u8(out, kind);
        put_u8(out, share);
    }

    fn decode(d: &mut Dec<'_>) -> Result<Progress> {
        let (kind, share) = (d.u8()?, d.u8()?);
        if share > 100 {
            return Err(ProtoError::BadValue);
        }
        Ok(match kind {
            0 => Progress::None,
            1 => Progress::Share(share),
            2 => Progress::Error(share),
            3 => Progress::Busy,
            4 => Progress::Paused(share),
            _ => return Err(ProtoError::BadValue),
        })
    }
}

impl<'a> SessionInfo<'a> {
    pub fn encode(&self, out: &mut Vec<u8>) {
        put_u32(out, self.id);
        put_i32(out, self.pid);
        put_u8(out, self.status as u8);
        put_i32(out, self.exit_code);
        put_str(out, self.name);
        put_str(out, self.title);
        put_str(out, self.cwd);
        put_str(out, self.command);
        put_str(out, self.foreground);
        put_u16(out, self.cols);
        put_u16(out, self.rows);
        put_u64(out, self.started_unix);
        put_u64(out, self.heap_bytes);
        let flags = [self.activity, self.attention, self.muted, self.pinned, self.asleep, self.resumable];
        put_u8(out, flags.iter().enumerate().fold(0, |v, (i, &on)| v | (on as u8) << i));
        put_str(out, self.status_message);
        put_str(out, self.branch);
        put_str(out, self.running);
        put_u32(out, self.running_ms.map_or(u32::MAX, |v| v.min(u32::MAX - 1)));
        put_str(out, self.last);
        put_i32(out, self.last_exit);
        put_u32(out, self.last_ms.map_or(u32::MAX, |v| v.min(u32::MAX - 1)));
        put_str(out, self.conversation);
        self.progress.encode(out);
        put_u8(out, self.agent.map_or(0, |a| a as u8));
        put_str(out, self.doing);
        put_u32(out, self.doing_ms.map_or(u32::MAX, |v| v.min(u32::MAX - 1)));
        put_str(out, self.model);
        put_str(out, self.effort);
        put_u8(out, self.context.map_or(u8::MAX, |c| c.min(100)));
    }

    fn decode(d: &mut Dec<'a>) -> Result<Self> {
        let id = d.u32()?;
        let pid = d.i32()?;
        let status = Status::from_u8(d.u8()?)?;
        let exit_code = d.i32()?;
        let (name, title, cwd, command, foreground) = (d.str()?, d.str()?, d.str()?, d.str()?, d.str()?);
        let (cols, rows) = (d.u16()?, d.u16()?);
        let (started_unix, heap_bytes) = (d.u64()?, d.u64()?);
        let flags = d.u8()?;
        let status_message = d.str()?;
        let some = |v: u32| (v != u32::MAX).then_some(v);
        let (branch, running, running_ms) = (d.str()?, d.str()?, some(d.u32()?));
        let (last, last_exit, last_ms) = (d.str()?, d.i32()?, some(d.u32()?));
        let conversation = d.str()?;
        let progress = Progress::decode(d)?;
        let agent = Agent::decode(d.u8()?)?;
        let (doing, doing_ms) = (d.str()?, some(d.u32()?));
        let (model, effort) = (d.str()?, d.str()?);
        let context = Some(d.u8()?).filter(|&c| c != u8::MAX);
        Ok(SessionInfo {
            id,
            pid,
            status,
            exit_code,
            name,
            title,
            cwd,
            command,
            foreground,
            cols,
            rows,
            started_unix,
            heap_bytes,
            activity: flags & 1 != 0,
            attention: flags & 2 != 0,
            muted: flags & 4 != 0,
            pinned: flags & 8 != 0,
            asleep: flags & 16 != 0,
            status_message,
            branch,
            running,
            running_ms,
            last,
            last_exit,
            last_ms,
            conversation,
            resumable: flags & 32 != 0,
            progress,
            agent,
            doing,
            doing_ms,
            model,
            effort,
            context,
        })
    }

    /// Title shown on a tab (FR-TAB-5): user name, program title, folder and command.
    pub fn display_title(&self) -> String {
        if !self.name.is_empty() {
            return self.name.to_string();
        }
        if !self.title.is_empty() {
            return self.title.to_string();
        }
        let dir = std::path::Path::new(self.cwd).file_name().and_then(|s| s.to_str()).unwrap_or(self.cwd);
        let cmd = if self.foreground.is_empty() {
            self.command.rsplit('/').next().unwrap_or(self.command).trim_start_matches('-')
        } else {
            self.foreground
        };
        if dir.is_empty() { cmd.to_string() } else { format!("{dir} — {cmd}") }
    }
}

/// A list of items encoded back to back; decoded lazily.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct List<'a> {
    pub count: u32,
    pub data: &'a [u8],
}

impl<'a> List<'a> {
    fn decode(d: &mut Dec<'a>) -> Result<Self> {
        let (count, data) = (d.u32()?, d.bytes()?);
        // No item is shorter than a length or a number: a count that says more is not walked.
        if count as usize > data.len() / 4 {
            return Err(ProtoError::BadValue);
        }
        Ok(List { count, data })
    }

    fn encode(&self, out: &mut Vec<u8>) {
        put_u32(out, self.count);
        put_bytes(out, self.data);
    }

    pub fn sessions(&self) -> impl Iterator<Item = Result<SessionInfo<'a>>> + 'a {
        let mut d = Dec::new(self.data);
        (0..self.count).map(move |_| SessionInfo::decode(&mut d))
    }

    pub fn strs(&self) -> impl Iterator<Item = Result<&'a str>> + 'a {
        let mut d = Dec::new(self.data);
        (0..self.count).map(move |_| d.str())
    }

    /// Windows with their places (`WindowPlaces`).
    pub fn frames(&self) -> impl Iterator<Item = Result<(u32, Frame)>> + 'a {
        let mut d = Dec::new(self.data);
        (0..self.count).map(move |_| Ok((d.u32()?, Frame::decode(&mut d)?)))
    }

    /// Pairs of a name and a number (`Stats`).
    pub fn counters(&self) -> impl Iterator<Item = Result<(&'a str, u64)>> + 'a {
        let mut d = Dec::new(self.data);
        (0..self.count).map(move |_| Ok((d.str()?, d.u64()?)))
    }
}

/// Builds a [`List`] in a scratch buffer.
#[derive(Default)]
pub struct ListBuf {
    pub count: u32,
    pub data: Vec<u8>,
}

impl ListBuf {
    pub fn clear(&mut self) {
        self.count = 0;
        self.data.clear();
    }

    pub fn push_session(&mut self, s: &SessionInfo<'_>) {
        s.encode(&mut self.data);
        self.count += 1;
    }

    pub fn push_str(&mut self, s: &str) {
        put_str(&mut self.data, s);
        self.count += 1;
    }

    pub fn push_frame(&mut self, window: u32, f: &Frame) {
        put_u32(&mut self.data, window);
        f.encode(&mut self.data);
        self.count += 1;
    }

    pub fn push_counter(&mut self, name: &str, v: u64) {
        put_str(&mut self.data, name);
        put_u64(&mut self.data, v);
        self.count += 1;
    }

    pub fn as_list(&self) -> List<'_> {
        List { count: self.count, data: &self.data }
    }
}

/// Where a window is on the screen, in points as AppKit counts them (from the bottom left of
/// the main screen). Nothing known: all zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Frame {
    pub fn is_known(&self) -> bool {
        self.w > 0 && self.h > 0
    }

    fn encode(&self, out: &mut Vec<u8>) {
        for v in [self.x, self.y, self.w, self.h] {
            put_i32(out, v);
        }
    }

    fn decode(d: &mut Dec<'_>) -> Result<Frame> {
        Ok(Frame { x: d.i32()?, y: d.i32()?, w: d.i32()?, h: d.i32()? })
    }
}

/// Something that happened in a session (`SessionEvent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    Title(&'a str),
    Cwd(&'a str),
    Bell,
    /// `wait`: what the agent waits for now, by a number no other waiting of the session has
    /// (`AnswerAgent`); 0 when no notification can answer it.
    Status {
        status: Status,
        message: &'a str,
        wait: u64,
        /// FR-AG-15: with Working: the agent answered, and so many of its agents work on; with
        /// TurnDone, 0: the last of them is done. Both are to be told; None otherwise.
        agents: Option<u16>,
    },
    Notification {
        title: &'a str,
        body: &'a str,
    },
    Clipboard(&'a [u8]),
    Exited(i32),
    /// The session is gone (tab removed).
    Closed,
    /// Output arrived while the session is not shown.
    Activity,
    /// `fermactl focus`: show this session.
    Focus,
    /// Something the user should know and may act on (NFR-REL-5), with the system's words.
    Notice {
        kind: Notice,
        detail: &'a str,
    },
    /// FR-TAB-17: how far the program says it is. An event of its own, not a whole tab list
    /// (which asks the system about the processes of every tab), at most ten a second a tab.
    Progress(Progress),
    /// FR-AG-12: what the agent is doing, as `SessionInfo::doing` and `doing_ms` say it; to the
    /// window of the tab only, at most ten a second a tab.
    Doing {
        text: &'a str,
        running_ms: Option<u32>,
    },
    /// FR-AG-13: what the agent tells of itself, as `SessionInfo::model`, `effort` and `context`
    /// say it; to the window of the tab only, when it changes.
    Agent {
        model: &'a str,
        effort: &'a str,
        context: Option<u8>,
    },
    /// FR-AG-13: the limits of the account, to every window, when they change; the session is
    /// the one whose agent told them.
    Limits {
        limits: Limits,
        /// When they were told (Unix seconds), once no agent has told any for a while: the account may
        /// have been used, or its limits reset, elsewhere since. 0: they are as of now.
        as_of: u64,
    },
}

/// What a `Notice` is about; the window words it and offers what to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Notice {
    /// Writing the history to disk failed; it stays in memory within its budget.
    HistoryDiskFailed = 1,
    /// The same because the disk is full.
    HistoryDiskFull = 2,
    /// The disk could not keep up: a part of the history was dropped.
    HistoryDropped = 3,
    /// A disk failure was answered (a retry, or the disk turned off): what windows show
    /// about it goes.
    HistoryDiskRetried = 4,
    /// A new tab or window could not open in the folder of one's own the settings name (the
    /// detail, as written there): it opened in the home folder (FR-TAB-14).
    FolderGone = 5,
    /// The history of a pinned tab is near its limit (FR-HIS-9); the detail is "full" when its
    /// oldest lines go already.
    HistoryNearLimit = 6,
    /// The histories of all pinned tabs are near the limit of all tabs; the detail is the
    /// bytes they take and the limit: "9663676416 10737418240".
    PinnedNearLimit = 7,
}

impl Notice {
    fn from_u8(v: u8) -> Result<Notice> {
        Ok(match v {
            1 => Notice::HistoryDiskFailed,
            2 => Notice::HistoryDiskFull,
            3 => Notice::HistoryDropped,
            4 => Notice::HistoryDiskRetried,
            5 => Notice::FolderGone,
            6 => Notice::HistoryNearLimit,
            7 => Notice::PinnedNearLimit,
            _ => return Err(ProtoError::BadValue),
        })
    }
}

impl<'a> Event<'a> {
    fn encode(&self, out: &mut Vec<u8>) {
        match *self {
            Event::Title(s) => {
                put_u8(out, 1);
                put_str(out, s);
            }
            Event::Cwd(s) => {
                put_u8(out, 2);
                put_str(out, s);
            }
            Event::Bell => put_u8(out, 3),
            Event::Status { status, message, wait, agents } => {
                put_u8(out, 4);
                put_u8(out, status as u8);
                put_str(out, message);
                put_u64(out, wait);
                put_u16(out, agents.map_or(u16::MAX, |n| n.min(u16::MAX - 1)));
            }
            Event::Notification { title, body } => {
                put_u8(out, 5);
                put_str(out, title);
                put_str(out, body);
            }
            Event::Clipboard(b) => {
                put_u8(out, 6);
                put_bytes(out, b);
            }
            Event::Exited(code) => {
                put_u8(out, 7);
                put_i32(out, code);
            }
            Event::Closed => put_u8(out, 8),
            Event::Activity => put_u8(out, 9),
            Event::Focus => put_u8(out, 10),
            Event::Notice { kind, detail } => {
                put_u8(out, 11);
                put_u8(out, kind as u8);
                put_str(out, detail);
            }
            Event::Progress(p) => {
                put_u8(out, 12);
                p.encode(out);
            }
            Event::Doing { text, running_ms } => {
                put_u8(out, 13);
                put_str(out, text);
                put_u32(out, running_ms.map_or(u32::MAX, |v| v.min(u32::MAX - 1)));
            }
            Event::Agent { model, effort, context } => {
                put_u8(out, 14);
                put_str(out, model);
                put_str(out, effort);
                put_u8(out, context.map_or(u8::MAX, |c| c.min(100)));
            }
            Event::Limits { limits, as_of } => {
                put_u8(out, 15);
                limits.encode(out);
                put_u64(out, as_of);
            }
        }
    }

    fn decode(d: &mut Dec<'a>) -> Result<Self> {
        Ok(match d.u8()? {
            1 => Event::Title(d.str()?),
            2 => Event::Cwd(d.str()?),
            3 => Event::Bell,
            4 => Event::Status {
                status: Status::from_u8(d.u8()?)?,
                message: d.str()?,
                wait: d.u64()?,
                agents: Some(d.u16()?).filter(|&n| n != u16::MAX),
            },
            5 => Event::Notification { title: d.str()?, body: d.str()? },
            6 => Event::Clipboard(d.bytes()?),
            7 => Event::Exited(d.i32()?),
            8 => Event::Closed,
            9 => Event::Activity,
            10 => Event::Focus,
            11 => Event::Notice { kind: Notice::from_u8(d.u8()?)?, detail: d.str()? },
            12 => Event::Progress(Progress::decode(d)?),
            13 => {
                let text = d.str()?;
                let ms = d.u32()?;
                Event::Doing { text, running_ms: (ms != u32::MAX).then_some(ms) }
            }
            14 => {
                let (model, effort) = (d.str()?, d.str()?);
                Event::Agent { model, effort, context: Some(d.u8()?).filter(|&c| c != u8::MAX) }
            }
            15 => Event::Limits { limits: Limits::decode(d)?, as_of: d.u64()? },
            _ => return Err(ProtoError::BadValue),
        })
    }
}

/// Text selection request (`Copy`): absolute rows, columns, rectangular or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub from_row: u64,
    pub from_col: u16,
    pub to_row: u64,
    pub to_col: u16,
    pub rect: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Msg<'a> {
    // ---- client -> fermad ----
    Hello {
        version: u16,
        kind: ClientKind,
    },
    List,
    New {
        cwd: &'a str,
        name: &'a str,
        argv: List<'a>,
        cols: u16,
        rows: u16,
    },
    Kill {
        session: u32,
    },
    Rename {
        session: u32,
        name: &'a str,
    },
    SetStatus {
        session: u32,
        status: Status,
        message: &'a str,
        /// FR-AG-1: with Asking, the parts of the question (each takes an answer), or `ALLOW`,
        /// `FORM`; 1 otherwise, or `ASIDE`, `FORM`.
        parts: u8,
        /// FR-AG-14: with Asking, the number of the subagent that asks, empty for the agent itself;
        /// with TurnDone, all that still runs behind it (subagents, commands), a space between them,
        /// or `?` when that is not known; with Working and `ASIDE`, those whose reports began the
        /// turn; with Working and Waiting, `?` when no hook of an agent tells it (a script): what it
        /// asked before is over; empty otherwise.
        who: &'a str,
        /// FR-AG-15: with TurnDone, the agents that still work, one a line: its number, a space and
        /// what it does; `?` when that is not known. Not in it: commands, servers, teammates. With
        /// Idle, `?` when only the conversation ended (`/clear`, `/resume`): they go on.
        agents: &'a str,
    },
    Focus {
        session: u32,
    },
    Stats,
    /// Show a session in this client; screen updates follow.
    Attach {
        session: u32,
        cols: u16,
        rows: u16,
    },
    Detach,
    Input {
        session: u32,
        bytes: &'a [u8],
    },
    /// A piece of a paste (FR-IN-6). The next piece waits for `PasteTaken`, so
    /// at most one piece is queued and Ctrl+C can drop the rest.
    Paste {
        session: u32,
        bytes: &'a [u8],
    },
    Resize {
        session: u32,
        cols: u16,
        rows: u16,
    },
    /// Credit for one more screen update (section 5.3).
    FrameReady,
    /// Rows scrolled back from the bottom (0 = follow output).
    Viewport {
        session: u32,
        offset: u64,
    },
    Copy {
        request: u32,
        session: u32,
        span: Span,
    },
    ClearHistory {
        session: u32,
    },
    /// FR-HIS-8, Copy Last Command Output: the output of the last command that ended, as
    /// text; answered by `Text` with `request`, or by `Error` saying why there is none.
    CopyLastOutput {
        request: u32,
        session: u32,
    },
    /// A window shows its tabs (FR-WIN-4): `adopt` non-zero takes that tab into a new
    /// window; otherwise `window` (0: any) is a window no client shows yet, or a new one.
    WindowAttach {
        window: u32,
        adopt: u32,
        cols: u16,
        rows: u16,
    },
    /// FR-WIN-7, New Tab in Folder… with Option: as `WindowAttach` of a new window, whose first
    /// tab starts in `cwd` instead of the folder the settings give new windows.
    WindowAttachIn {
        window: u32,
        adopt: u32,
        cols: u16,
        rows: u16,
        cwd: &'a str,
    },
    /// A hidden window binds its tab group again (after a reconnect), without a screen:
    /// fermad tells it the states of its tabs; nothing is shown, activated, resized or
    /// marked seen, and new sessions do not go there (FR-TAB-13).
    /// With a number fermad does not have, or that another window took, it gets a new empty
    /// group: a session that lands there has a window to tell of it (FR-TAB-19).
    WindowBind {
        window: u32,
    },
    /// FR-WIN-11: whether the quick terminal is on, as an ordinary window of Ferma says it. On:
    /// fermad does not tell the app to quit when the last session ends (FR-WIN-3). Off: the tabs
    /// of its group go to the group of this window; with none yet (the start) the group opens as
    /// an ordinary window.
    Quick {
        on: bool,
    },
    /// FR-TAB-19: the window of the quick terminal shows its group, the only marked one, made
    /// when there is none; who asks last has it. `adopt` non-zero takes that tab into it;
    /// `hidden` only binds the group: no screen and no new shell.
    QuickAttach {
        adopt: u32,
        cols: u16,
        rows: u16,
        hidden: bool,
    },
    /// Cmd+↑ / Cmd+↓ (FR-HIS-8): the view of `session` moves to the prompt above (`up`) or
    /// below its top row; below the last one it goes back to the live screen.
    PromptJump {
        session: u32,
        up: bool,
    },
    /// What is known of the command typed after the prompt on absolute row `row`.
    CommandInfo {
        request: u32,
        session: u32,
        row: u64,
    },
    /// Cmd+F (FR-HIS-6): search the whole history of `session` for `query`, a new search in
    /// place of this window's last; an empty query ends it. Answered by `SearchFound`.
    Search {
        session: u32,
        /// The window's number for this query: the answers carry it, older ones are dropped.
        id: u32,
        query: &'a str,
    },
    /// The next match of this window's search, older (`up`) or newer than the current one
    /// (the view, before any): the view moves to it; answered by `SearchHit`.
    SearchStep {
        session: u32,
        id: u32,
        up: bool,
    },
    TabNew {
        cols: u16,
        rows: u16,
    },
    /// A new tab running `argv` (empty: the shell) in `cwd` (empty: the folder of the tab in
    /// front), through the login shell as `fermactl new -- …` runs it (FR-WIN-7: New Claude Code
    /// Tab Here, New Tab in Folder…).
    TabNewWith {
        cols: u16,
        rows: u16,
        cwd: &'a str,
        argv: List<'a>,
    },
    /// FR-HIS-7: the whole history of `session` as text into the file at `path` (absolute),
    /// written by fermad on a thread; answered by `HistorySaved`.
    SaveHistory {
        session: u32,
        path: &'a str,
    },
    /// FR-TAB-3, Close Other Tabs: every tab of this window but `session` closes; without
    /// `force`, work in any of them is answered by `ConfirmOthers` and nothing closes. With
    /// it, only the tabs `asked` names (the ids `ConfirmOthers` gave, as text) and still there:
    /// a tab that came while the question was open stays.
    CloseOthers {
        session: u32,
        force: bool,
        asked: List<'a>,
    },
    /// FR-HIS-8: the agent's last answer (its Stop hook's `last_assistant_message`), for Copy
    /// Last Command Output; answered by `Done`.
    TurnText {
        session: u32,
        text: &'a str,
    },
    /// FR-AG-11: the conversation the agent named in a hook is the one of this tab; an empty
    /// `id` forgets it, whichever it is. `pid` and `started` are the agent's process
    /// (`ferma_pty::process_started`): while it lives nobody else goes on with it. Answered by
    /// `Done`; what is no conversation of an agent we know is dropped.
    Conversation {
        session: u32,
        agent: &'a str,
        id: &'a str,
        pid: i32,
        started: u64,
    },
    /// FR-AG-12: a hook of the agent tells of one of its calls (`call` is its `tool_use_id`,
    /// `text` the line of a start); answered by `Done`.
    Doing {
        session: u32,
        step: DoingStep,
        call: &'a str,
        text: &'a str,
    },
    /// FR-AG-11, Continue Conversation: a shell gets the command on its line, a command of the
    /// tab's own runs.
    TabContinue {
        session: u32,
        cols: u16,
        rows: u16,
    },
    /// FR-TAB-3, Reopen Closed Tab: the last tab closed in this window, again in its place.
    TabReopen {
        cols: u16,
        rows: u16,
    },
    /// FR-SES-5, Restart Tab Command: the ended tab's command again, in its folder and place.
    TabRestart {
        session: u32,
        cols: u16,
        rows: u16,
    },
    /// FR-AG-10: the tab posts notifications again (false) or not (true).
    SetMuted {
        session: u32,
        muted: bool,
    },
    /// FR-AG-14: from a notification, to what it told of (`Event::Status::wait`): a text for the
    /// agent, or None to decline its request. Answered by `AgentAnswered`.
    AnswerAgent {
        session: u32,
        wait: u64,
        reply: Option<&'a str>,
    },
    /// FR-TAB-15: the tab is pinned (true) or an ordinary one again; answered by `Done`, or by
    /// `Error` saying why not.
    SetPinned {
        session: u32,
        pinned: bool,
    },
    /// Where this window is now: one with pinned tabs opens there again.
    WindowFrame {
        frame: Frame,
    },
    TabActivate {
        session: u32,
    },
    /// FR-TAB-4: said right after a request that may change the tabs of the window or the one in
    /// front (`TabActivate`, `TabNew`, `TabClose`, `TabMove`, `CloseOthers` and the like), the `n`-th
    /// of this connection: a `WindowState` that has it done says so in `asked`, and always comes.
    TabsAsked {
        n: u32,
    },
    TabClose {
        session: u32,
        force: bool,
    },
    TabMove {
        session: u32,
        index: u32,
    },
    /// Moves a tab into another window at `index` (FR-WIN-4).
    TabToWindow {
        session: u32,
        window: u32,
        index: u32,
    },
    /// This window closes; its tabs go to window `into` (FR-WIN-4).
    WindowClose {
        into: u32,
    },
    /// The tabs of window `window`, which closes, come into this one (FR-WIN-4, FR-TAB-4): asked
    /// here too, for `TabsAsked` after it answers once they have.
    TabsFrom {
        window: u32,
    },
    /// The user ends sessions (FR-WIN-3): `all` every session (Cmd+Q), otherwise the tabs
    /// of this window (its close button).
    End {
        all: bool,
        how: EndHow,
    },
    Shutdown,
    /// Hand every session over to the fermad at `path` (FR-SES-10). Accepted before
    /// `Hello` and kept as it is in every version: a client of any protocol version can
    /// ask an older fermad to make way for its own.
    Upgrade {
        path: &'a str,
    },
    /// The settings file changed: fermad reads it again (FR-CFG-3).
    ReloadSettings,
    /// The user asks to write history to disk again after a failure (NFR-REL-5).
    RetryDisk,
    /// The window of this client came to the front: a new window takes its folder from the
    /// tab in front there (FR-TAB-14).
    WindowFront,
    /// The system appearance, for theme = "system" (FR-CFG-4).
    Appearance {
        dark: bool,
    },
    // ---- fermad -> client ----
    Welcome {
        version: u16,
        daemon: &'a str,
        /// What fermad runs: the inode, modification time and size of its program file.
        /// A client whose own fermad differs asks for an `Upgrade`.
        build: &'a str,
        /// The run of fermad its sessions belong to (`FERMA_RUN` in their environment): the same
        /// after a hand-over, another after a quit, when their numbers begin anew.
        run: &'a str,
    },
    Error {
        text: &'a str,
    },
    Done,
    Created {
        session: u32,
    },
    Sessions(List<'a>),
    Counters(List<'a>),
    Screen(ScreenUpdate<'a>),
    SessionEvent {
        session: u32,
        event: Event<'a>,
    },
    Text {
        request: u32,
        utf8: &'a str,
    },
    /// The answer to `CommandInfo`: the exit code and how long it ran, in milliseconds;
    /// `i32::MIN` and `u32::MAX` when not known (still running, no shell integration).
    CommandIs {
        request: u32,
        exit: i32,
        millis: u32,
    },
    /// Matches of the window's search found so far, and whether the search reached the
    /// oldest row (FR-HIS-6).
    SearchFound {
        session: u32,
        id: u32,
        total: u64,
        done: bool,
    },
    /// The current match after `SearchStep`: its row and cells, its number counting from the
    /// newest (1 the newest; 0 when there is none that way) and the matches found so far.
    SearchHit {
        session: u32,
        id: u32,
        row: u64,
        col: u16,
        len: u16,
        index: u64,
        total: u64,
    },
    /// Tabs of this window in order and the active one; `unclaimed` windows with
    /// tabs that no client shows (to open on start, FR-WIN-4). `asked`: the last `TabsAsked` of
    /// this window, done by now; 0 before the first.
    WindowState {
        window: u32,
        active: u32,
        unclaimed: u16,
        asked: u32,
        tabs: List<'a>,
    },
    /// After `WindowAttach`, when a place is known: where this window was, and the windows no
    /// client shows with theirs (`List::frames`), for the app to open them there.
    /// `quick`: the group of the quick terminal has tabs (FR-TAB-19); it is not among `others`.
    WindowPlaces {
        own: Frame,
        others: List<'a>,
        quick: bool,
    },
    /// The group of the quick terminal is not this window's any more, and it closes: another
    /// connection asked for it, or the quick terminal is off. Its tabs go on.
    QuickGone,
    /// `TabClose` needs a confirmation: something runs in the session (`what`, else empty), or
    /// the tab is pinned and its history of `lines` lines would be deleted (FR-TAB-15).
    ConfirmClose {
        session: u32,
        what: &'a str,
        pinned: bool,
        lines: u64,
    },
    /// The last `Paste` piece of this client went to the program (or the session is gone).
    PasteTaken {
        session: u32,
    },
    /// FR-AG-14: whether the answer went to the agent; None: it did.
    AgentAnswered {
        session: u32,
        wait: u64,
        refused: Option<Refused>,
    },
    /// `End` with `EndHow::Ask` found work and ended nothing: what runs, one string a session;
    /// `pinned` of them are pinned tabs, whose history stays.
    ConfirmEnd {
        all: bool,
        what: List<'a>,
        pinned: u32,
    },
    /// `End` ended nothing: `tabs` pinned tabs could not be saved, and `error` says why. The
    /// answer is another `End`, with `EndHow::Unsaved` to lose their newest output.
    ConfirmUnsaved {
        all: bool,
        tabs: u32,
        error: &'a str,
    },
    /// `End` is done; `kept`: sessions with work went on in the background.
    Ended {
        all: bool,
        kept: bool,
    },
    /// No session is left (the user closed the last one): the window app quits (FR-WIN-3).
    NoSessions,
    /// FR-TAB-4: the request before `TabsAsked { n }` was not done: an error or a question has said
    /// why. What was typed for the tab that it would have brought is for no other.
    TabsRefused {
        n: u32,
    },
    /// FR-TAB-3: `CloseOthers` found work in the other tabs: what runs, one string a session.
    ConfirmOthers {
        session: u32,
        what: List<'a>,
        /// The tabs asked about, their ids as text, for the answer.
        asked: List<'a>,
    },
    /// FR-HIS-7: a `SaveHistory` is done: so many lines into `path`, so many blocks lost; or
    /// `error` (not empty) says why there is no file.
    HistorySaved {
        session: u32,
        lines: u64,
        lost: u32,
        path: &'a str,
        error: &'a str,
    },
}

mod ty {
    pub const HELLO: u16 = 1;
    pub const LIST: u16 = 2;
    pub const NEW: u16 = 3;
    pub const KILL: u16 = 4;
    pub const RENAME: u16 = 5;
    pub const SET_STATUS: u16 = 6;
    pub const FOCUS: u16 = 7;
    pub const STATS: u16 = 8;
    pub const ATTACH: u16 = 9;
    pub const DETACH: u16 = 10;
    pub const INPUT: u16 = 11;
    pub const RESIZE: u16 = 12;
    pub const FRAME_READY: u16 = 13;
    pub const VIEWPORT: u16 = 14;
    pub const COPY: u16 = 15;
    pub const CLEAR_HISTORY: u16 = 16;
    pub const WINDOW_ATTACH: u16 = 17;
    pub const TAB_NEW: u16 = 18;
    pub const TAB_ACTIVATE: u16 = 19;
    pub const TAB_CLOSE: u16 = 20;
    pub const TAB_MOVE: u16 = 21;
    pub const SHUTDOWN: u16 = 22;
    pub const PASTE: u16 = 23;
    pub const RELOAD_SETTINGS: u16 = 24;
    pub const APPEARANCE: u16 = 25;
    pub const TAB_TO_WINDOW: u16 = 26;
    pub const WINDOW_CLOSE: u16 = 27;
    /// Never renumbered (see `Msg::Upgrade`).
    pub const UPGRADE: u16 = 28;
    pub const RETRY_DISK: u16 = 29;
    pub const END: u16 = 30;
    pub const WINDOW_BIND: u16 = 31;
    pub const PROMPT_JUMP: u16 = 32;
    pub const COMMAND_INFO: u16 = 33;
    pub const SEARCH: u16 = 34;
    pub const SEARCH_STEP: u16 = 35;
    pub const WINDOW_FRONT: u16 = 36;
    pub const TAB_NEW_WITH: u16 = 37;
    pub const SET_MUTED: u16 = 38;
    pub const WINDOW_ATTACH_IN: u16 = 39;
    pub const SAVE_HISTORY: u16 = 40;
    pub const HISTORY_SAVED: u16 = 41;
    pub const TAB_RESTART: u16 = 42;
    pub const CLOSE_OTHERS: u16 = 43;
    pub const CONFIRM_OTHERS: u16 = 44;
    pub const TAB_REOPEN: u16 = 45;
    pub const COPY_LAST_OUTPUT: u16 = 46;
    pub const TURN_TEXT: u16 = 47;
    pub const SET_PINNED: u16 = 48;
    pub const WINDOW_FRAME: u16 = 49;
    pub const CONVERSATION: u16 = 50;
    pub const TAB_CONTINUE: u16 = 51;
    pub const DOING: u16 = 52;
    pub const ANSWER_AGENT: u16 = 53;
    pub const QUICK: u16 = 54;
    pub const QUICK_ATTACH: u16 = 55;
    pub const TABS_ASKED: u16 = 56;
    pub const TABS_FROM: u16 = 57;
    pub const WELCOME: u16 = 100;
    pub const ERROR: u16 = 101;
    pub const DONE: u16 = 102;
    pub const CREATED: u16 = 103;
    pub const SESSIONS: u16 = 104;
    pub const COUNTERS: u16 = 105;
    pub const SCREEN: u16 = 106;
    pub const SESSION_EVENT: u16 = 107;
    pub const TEXT: u16 = 108;
    pub const WINDOW_STATE: u16 = 109;
    pub const CONFIRM_CLOSE: u16 = 110;
    pub const PASTE_TAKEN: u16 = 111;
    pub const CONFIRM_END: u16 = 112;
    pub const ENDED: u16 = 113;
    pub const NO_SESSIONS: u16 = 114;
    pub const COMMAND_IS: u16 = 115;
    pub const SEARCH_FOUND: u16 = 116;
    pub const SEARCH_HIT: u16 = 117;
    pub const WINDOW_PLACES: u16 = 118;
    pub const CONFIRM_UNSAVED: u16 = 119;
    pub const AGENT_ANSWERED: u16 = 120;
    pub const QUICK_GONE: u16 = 121;
    pub const TABS_REFUSED: u16 = 122;
}

pub(crate) const SCREEN_TYPE: u16 = ty::SCREEN;

impl<'a> Msg<'a> {
    /// Appends one frame with this message to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        use ty::*;
        let t = match self {
            Msg::Hello { .. } => HELLO,
            Msg::List => LIST,
            Msg::New { .. } => NEW,
            Msg::Kill { .. } => KILL,
            Msg::Rename { .. } => RENAME,
            Msg::SetStatus { .. } => SET_STATUS,
            Msg::Focus { .. } => FOCUS,
            Msg::Stats => STATS,
            Msg::Attach { .. } => ATTACH,
            Msg::Detach => DETACH,
            Msg::Input { .. } => INPUT,
            Msg::Paste { .. } => PASTE,
            Msg::Resize { .. } => RESIZE,
            Msg::FrameReady => FRAME_READY,
            Msg::Viewport { .. } => VIEWPORT,
            Msg::Copy { .. } => COPY,
            Msg::ClearHistory { .. } => CLEAR_HISTORY,
            Msg::WindowAttach { .. } => WINDOW_ATTACH,
            Msg::WindowBind { .. } => WINDOW_BIND,
            Msg::Quick { .. } => QUICK,
            Msg::QuickAttach { .. } => QUICK_ATTACH,
            Msg::QuickGone => QUICK_GONE,
            Msg::PromptJump { .. } => PROMPT_JUMP,
            Msg::CommandInfo { .. } => COMMAND_INFO,
            Msg::Search { .. } => SEARCH,
            Msg::SearchStep { .. } => SEARCH_STEP,
            Msg::TabNew { .. } => TAB_NEW,
            Msg::TabNewWith { .. } => TAB_NEW_WITH,
            Msg::SetMuted { .. } => SET_MUTED,
            Msg::AnswerAgent { .. } => ANSWER_AGENT,
            Msg::SetPinned { .. } => SET_PINNED,
            Msg::WindowFrame { .. } => WINDOW_FRAME,
            Msg::WindowPlaces { .. } => WINDOW_PLACES,
            Msg::ConfirmUnsaved { .. } => CONFIRM_UNSAVED,
            Msg::WindowAttachIn { .. } => WINDOW_ATTACH_IN,
            Msg::SaveHistory { .. } => SAVE_HISTORY,
            Msg::HistorySaved { .. } => HISTORY_SAVED,
            Msg::TabRestart { .. } => TAB_RESTART,
            Msg::CloseOthers { .. } => CLOSE_OTHERS,
            Msg::ConfirmOthers { .. } => CONFIRM_OTHERS,
            Msg::TabReopen { .. } => TAB_REOPEN,
            Msg::CopyLastOutput { .. } => COPY_LAST_OUTPUT,
            Msg::TurnText { .. } => TURN_TEXT,
            Msg::Conversation { .. } => CONVERSATION,
            Msg::TabContinue { .. } => TAB_CONTINUE,
            Msg::Doing { .. } => DOING,
            Msg::TabActivate { .. } => TAB_ACTIVATE,
            Msg::TabsAsked { .. } => TABS_ASKED,
            Msg::TabClose { .. } => TAB_CLOSE,
            Msg::TabMove { .. } => TAB_MOVE,
            Msg::Shutdown => SHUTDOWN,
            Msg::Upgrade { .. } => UPGRADE,
            Msg::ReloadSettings => RELOAD_SETTINGS,
            Msg::RetryDisk => RETRY_DISK,
            Msg::WindowFront => WINDOW_FRONT,
            Msg::Appearance { .. } => APPEARANCE,
            Msg::TabToWindow { .. } => TAB_TO_WINDOW,
            Msg::WindowClose { .. } => WINDOW_CLOSE,
            Msg::TabsFrom { .. } => TABS_FROM,
            Msg::End { .. } => END,
            Msg::Welcome { .. } => WELCOME,
            Msg::Error { .. } => ERROR,
            Msg::Done => DONE,
            Msg::Created { .. } => CREATED,
            Msg::Sessions(_) => SESSIONS,
            Msg::Counters(_) => COUNTERS,
            Msg::Screen(_) => SCREEN,
            Msg::SessionEvent { .. } => SESSION_EVENT,
            Msg::Text { .. } => TEXT,
            Msg::CommandIs { .. } => COMMAND_IS,
            Msg::SearchFound { .. } => SEARCH_FOUND,
            Msg::SearchHit { .. } => SEARCH_HIT,
            Msg::WindowState { .. } => WINDOW_STATE,
            Msg::ConfirmClose { .. } => CONFIRM_CLOSE,
            Msg::PasteTaken { .. } => PASTE_TAKEN,
            Msg::AgentAnswered { .. } => AGENT_ANSWERED,
            Msg::ConfirmEnd { .. } => CONFIRM_END,
            Msg::Ended { .. } => ENDED,
            Msg::NoSessions => NO_SESSIONS,
            Msg::TabsRefused { .. } => TABS_REFUSED,
        };
        let start = begin_frame(out, t);
        match *self {
            Msg::Hello { version, kind } => {
                put_u16(out, version);
                put_u8(out, kind as u8);
            }
            Msg::List
            | Msg::Stats
            | Msg::Detach
            | Msg::FrameReady
            | Msg::Done
            | Msg::Shutdown
            | Msg::ReloadSettings
            | Msg::RetryDisk
            | Msg::WindowFront
            | Msg::QuickGone
            | Msg::NoSessions => {}
            Msg::New { cwd, name, argv, cols, rows } => {
                put_str(out, cwd);
                put_str(out, name);
                argv.encode(out);
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::Kill { session }
            | Msg::Focus { session }
            | Msg::ClearHistory { session }
            | Msg::TabActivate { session }
            | Msg::WindowBind { window: session }
            | Msg::Created { session }
            | Msg::PasteTaken { session } => put_u32(out, session),
            Msg::Appearance { dark } => put_u8(out, dark as u8),
            Msg::Quick { on } => put_u8(out, u8::from(on)),
            Msg::QuickAttach { adopt, cols, rows, hidden } => {
                put_u32(out, adopt);
                put_u16(out, cols);
                put_u16(out, rows);
                put_u8(out, u8::from(hidden));
            }
            Msg::Rename { session, name } => {
                put_u32(out, session);
                put_str(out, name);
            }
            Msg::SetStatus { session, status, message, parts, who, agents } => {
                put_u32(out, session);
                put_u8(out, status as u8);
                put_str(out, message);
                put_u8(out, parts);
                put_str(out, who);
                put_str(out, agents);
            }
            Msg::Attach { session, cols, rows } | Msg::Resize { session, cols, rows } => {
                put_u32(out, session);
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::Input { session, bytes } | Msg::Paste { session, bytes } => {
                put_u32(out, session);
                put_bytes(out, bytes);
            }
            Msg::Viewport { session, offset } => {
                put_u32(out, session);
                put_u64(out, offset);
            }
            Msg::Copy { request, session, span } => {
                put_u32(out, request);
                put_u32(out, session);
                put_u64(out, span.from_row);
                put_u16(out, span.from_col);
                put_u64(out, span.to_row);
                put_u16(out, span.to_col);
                put_u8(out, span.rect as u8);
            }
            Msg::WindowAttach { window, adopt, cols, rows } => {
                put_u32(out, window);
                put_u32(out, adopt);
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::PromptJump { session, up } => {
                put_u32(out, session);
                put_u8(out, up as u8);
            }
            Msg::CommandInfo { request, session, row } => {
                put_u32(out, request);
                put_u32(out, session);
                put_u64(out, row);
            }
            Msg::TabNew { cols, rows } => {
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::TabNewWith { cols, rows, cwd, argv } => {
                put_u16(out, cols);
                put_u16(out, rows);
                put_str(out, cwd);
                argv.encode(out);
            }
            Msg::SaveHistory { session, path } => {
                put_u32(out, session);
                put_str(out, path);
            }
            Msg::CloseOthers { session, force, asked } => {
                put_u32(out, session);
                put_u8(out, force as u8);
                asked.encode(out);
            }
            Msg::ConfirmOthers { session, what, asked } => {
                put_u32(out, session);
                what.encode(out);
                asked.encode(out);
            }
            Msg::TurnText { session, text } => {
                put_u32(out, session);
                put_str(out, text);
            }
            Msg::Conversation { session, agent, id, pid, started } => {
                put_u32(out, session);
                put_str(out, agent);
                put_str(out, id);
                put_i32(out, pid);
                put_u64(out, started);
            }
            Msg::Doing { session, step, call, text } => {
                put_u32(out, session);
                put_u8(out, step as u8);
                put_str(out, call);
                put_str(out, text);
            }
            Msg::TabContinue { session, cols, rows } => {
                put_u32(out, session);
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::CopyLastOutput { request, session } => {
                put_u32(out, request);
                put_u32(out, session);
            }
            Msg::TabReopen { cols, rows } => {
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::TabRestart { session, cols, rows } => {
                put_u32(out, session);
                put_u16(out, cols);
                put_u16(out, rows);
            }
            Msg::HistorySaved { session, lines, lost, path, error } => {
                put_u32(out, session);
                put_u64(out, lines);
                put_u32(out, lost);
                put_str(out, path);
                put_str(out, error);
            }
            Msg::WindowAttachIn { window, adopt, cols, rows, cwd } => {
                put_u32(out, window);
                put_u32(out, adopt);
                put_u16(out, cols);
                put_u16(out, rows);
                put_str(out, cwd);
            }
            Msg::AnswerAgent { session, wait, reply } => {
                put_u32(out, session);
                put_u64(out, wait);
                put_u8(out, u8::from(reply.is_some()));
                put_str(out, reply.unwrap_or_default());
            }
            Msg::AgentAnswered { session, wait, refused } => {
                put_u32(out, session);
                put_u64(out, wait);
                put_u8(out, refused.map_or(0, |r| r as u8));
            }
            Msg::SetMuted { session, muted } => {
                put_u32(out, session);
                put_u8(out, u8::from(muted));
            }
            Msg::SetPinned { session, pinned } => {
                put_u32(out, session);
                put_u8(out, u8::from(pinned));
            }
            Msg::WindowFrame { frame } => frame.encode(out),
            Msg::WindowPlaces { own, others, quick } => {
                own.encode(out);
                others.encode(out);
                put_u8(out, u8::from(quick));
            }
            Msg::ConfirmUnsaved { all, tabs, error } => {
                put_u8(out, all as u8);
                put_u32(out, tabs);
                put_str(out, error);
            }
            Msg::TabToWindow { session, window, index } => {
                put_u32(out, session);
                put_u32(out, window);
                put_u32(out, index);
            }
            Msg::WindowClose { into } => put_u32(out, into),
            Msg::TabsFrom { window } => put_u32(out, window),
            Msg::TabsRefused { n } => put_u32(out, n),
            Msg::End { all, how } => {
                put_u8(out, all as u8);
                put_u8(out, how as u8);
            }
            Msg::ConfirmEnd { all, what, pinned } => {
                put_u8(out, all as u8);
                what.encode(out);
                put_u32(out, pinned);
            }
            Msg::Ended { all, kept } => {
                put_u8(out, all as u8);
                put_u8(out, kept as u8);
            }
            Msg::TabClose { session, force } => {
                put_u32(out, session);
                put_u8(out, force as u8);
            }
            Msg::TabMove { session, index } => {
                put_u32(out, session);
                put_u32(out, index);
            }
            Msg::Welcome { version, daemon, build, run } => {
                put_u16(out, version);
                put_str(out, daemon);
                put_str(out, build);
                put_str(out, run);
            }
            Msg::Upgrade { path } => put_str(out, path),
            Msg::Error { text } => put_str(out, text),
            Msg::Sessions(l) | Msg::Counters(l) => l.encode(out),
            Msg::Screen(u) => u.encode_raw(out),
            Msg::SessionEvent { session, event } => {
                put_u32(out, session);
                event.encode(out);
            }
            Msg::Text { request, utf8 } => {
                put_u32(out, request);
                put_str(out, utf8);
            }
            Msg::CommandIs { request, exit, millis } => {
                put_u32(out, request);
                put_u32(out, exit as u32);
                put_u32(out, millis);
            }
            Msg::Search { session, id, query } => {
                put_u32(out, session);
                put_u32(out, id);
                put_str(out, query);
            }
            Msg::SearchStep { session, id, up } => {
                put_u32(out, session);
                put_u32(out, id);
                put_u8(out, up as u8);
            }
            Msg::SearchFound { session, id, total, done } => {
                put_u32(out, session);
                put_u32(out, id);
                put_u64(out, total);
                put_u8(out, done as u8);
            }
            Msg::SearchHit { session, id, row, col, len, index, total } => {
                put_u32(out, session);
                put_u32(out, id);
                put_u64(out, row);
                put_u16(out, col);
                put_u16(out, len);
                put_u64(out, index);
                put_u64(out, total);
            }
            Msg::TabsAsked { n } => put_u32(out, n),
            Msg::WindowState { window, active, unclaimed, asked, tabs } => {
                put_u32(out, window);
                put_u32(out, active);
                put_u16(out, unclaimed);
                put_u32(out, asked);
                tabs.encode(out);
            }
            Msg::ConfirmClose { session, what, pinned, lines } => {
                put_u32(out, session);
                put_str(out, what);
                put_u8(out, pinned as u8);
                put_u64(out, lines);
            }
        }
        end_frame(out, start);
        if out.len() - start - 4 > MAX_FRAME {
            // The receiver would refuse the frame and drop the connection; an
            // error keeps the connection usable.
            out.truncate(start);
            Msg::Error { text: "message too large" }.encode(out);
        }
    }

    pub fn decode(t: u16, payload: &'a [u8]) -> Result<Msg<'a>> {
        use ty::*;
        let mut d = Dec::new(payload);
        let d = &mut d;
        Ok(match t {
            HELLO => {
                let version = d.u16()?;
                let kind = match d.u8()? {
                    1 => ClientKind::Window,
                    2 => ClientKind::Ctl,
                    3 => ClientKind::Attach,
                    _ => return Err(ProtoError::BadValue),
                };
                Msg::Hello { version, kind }
            }
            LIST => Msg::List,
            STATS => Msg::Stats,
            DETACH => Msg::Detach,
            FRAME_READY => Msg::FrameReady,
            DONE => Msg::Done,
            SHUTDOWN => Msg::Shutdown,
            RELOAD_SETTINGS => Msg::ReloadSettings,
            RETRY_DISK => Msg::RetryDisk,
            WINDOW_FRONT => Msg::WindowFront,
            NO_SESSIONS => Msg::NoSessions,
            TABS_REFUSED => Msg::TabsRefused { n: d.u32()? },
            END => Msg::End { all: d.bool()?, how: EndHow::from_u8(d.u8()?)? },
            CONFIRM_END => Msg::ConfirmEnd { all: d.bool()?, what: List::decode(d)?, pinned: d.u32()? },
            CONFIRM_UNSAVED => Msg::ConfirmUnsaved { all: d.bool()?, tabs: d.u32()?, error: d.str()? },
            ENDED => Msg::Ended { all: d.bool()?, kept: d.bool()? },
            APPEARANCE => Msg::Appearance { dark: d.u8()? != 0 },
            NEW => Msg::New { cwd: d.str()?, name: d.str()?, argv: List::decode(d)?, cols: d.u16()?, rows: d.u16()? },
            KILL => Msg::Kill { session: d.u32()? },
            FOCUS => Msg::Focus { session: d.u32()? },
            CLEAR_HISTORY => Msg::ClearHistory { session: d.u32()? },
            TAB_ACTIVATE => Msg::TabActivate { session: d.u32()? },
            TABS_ASKED => Msg::TabsAsked { n: d.u32()? },
            WINDOW_BIND => Msg::WindowBind { window: d.u32()? },
            QUICK => Msg::Quick { on: d.bool()? },
            QUICK_ATTACH => Msg::QuickAttach { adopt: d.u32()?, cols: d.u16()?, rows: d.u16()?, hidden: d.bool()? },
            QUICK_GONE => Msg::QuickGone,
            PROMPT_JUMP => Msg::PromptJump { session: d.u32()?, up: d.u8()? != 0 },
            COMMAND_INFO => Msg::CommandInfo { request: d.u32()?, session: d.u32()?, row: d.u64()? },
            CREATED => Msg::Created { session: d.u32()? },
            RENAME => Msg::Rename { session: d.u32()?, name: d.str()? },
            SET_STATUS => Msg::SetStatus {
                session: d.u32()?,
                status: Status::from_u8(d.u8()?)?,
                message: d.str()?,
                parts: d.u8()?,
                who: d.str()?,
                agents: d.str()?,
            },
            ATTACH => Msg::Attach { session: d.u32()?, cols: d.u16()?, rows: d.u16()? },
            RESIZE => Msg::Resize { session: d.u32()?, cols: d.u16()?, rows: d.u16()? },
            INPUT => Msg::Input { session: d.u32()?, bytes: d.bytes()? },
            PASTE => Msg::Paste { session: d.u32()?, bytes: d.bytes()? },
            VIEWPORT => Msg::Viewport { session: d.u32()?, offset: d.u64()? },
            COPY => Msg::Copy {
                request: d.u32()?,
                session: d.u32()?,
                span: Span {
                    from_row: d.u64()?,
                    from_col: d.u16()?,
                    to_row: d.u64()?,
                    to_col: d.u16()?,
                    rect: d.bool()?,
                },
            },
            WINDOW_ATTACH => Msg::WindowAttach { window: d.u32()?, adopt: d.u32()?, cols: d.u16()?, rows: d.u16()? },
            TAB_TO_WINDOW => Msg::TabToWindow { session: d.u32()?, window: d.u32()?, index: d.u32()? },
            WINDOW_CLOSE => Msg::WindowClose { into: d.u32()? },
            TABS_FROM => Msg::TabsFrom { window: d.u32()? },
            TAB_NEW => Msg::TabNew { cols: d.u16()?, rows: d.u16()? },
            TAB_NEW_WITH => Msg::TabNewWith { cols: d.u16()?, rows: d.u16()?, cwd: d.str()?, argv: List::decode(d)? },
            SAVE_HISTORY => Msg::SaveHistory { session: d.u32()?, path: d.str()? },
            TAB_RESTART => Msg::TabRestart { session: d.u32()?, cols: d.u16()?, rows: d.u16()? },
            TAB_REOPEN => Msg::TabReopen { cols: d.u16()?, rows: d.u16()? },
            COPY_LAST_OUTPUT => Msg::CopyLastOutput { request: d.u32()?, session: d.u32()? },
            TURN_TEXT => Msg::TurnText { session: d.u32()?, text: d.str()? },
            CONVERSATION => {
                Msg::Conversation { session: d.u32()?, agent: d.str()?, id: d.str()?, pid: d.i32()?, started: d.u64()? }
            }
            TAB_CONTINUE => Msg::TabContinue { session: d.u32()?, cols: d.u16()?, rows: d.u16()? },
            DOING => {
                Msg::Doing { session: d.u32()?, step: DoingStep::from_u8(d.u8()?)?, call: d.str()?, text: d.str()? }
            }
            CLOSE_OTHERS => Msg::CloseOthers { session: d.u32()?, force: d.bool()?, asked: List::decode(d)? },
            CONFIRM_OTHERS => Msg::ConfirmOthers { session: d.u32()?, what: List::decode(d)?, asked: List::decode(d)? },
            HISTORY_SAVED => Msg::HistorySaved {
                session: d.u32()?,
                lines: d.u64()?,
                lost: d.u32()?,
                path: d.str()?,
                error: d.str()?,
            },
            WINDOW_ATTACH_IN => {
                Msg::WindowAttachIn { window: d.u32()?, adopt: d.u32()?, cols: d.u16()?, rows: d.u16()?, cwd: d.str()? }
            }
            ANSWER_AGENT => {
                let (session, wait, told) = (d.u32()?, d.u64()?, d.bool()?);
                let text = d.str()?;
                Msg::AnswerAgent { session, wait, reply: told.then_some(text) }
            }
            AGENT_ANSWERED => {
                Msg::AgentAnswered { session: d.u32()?, wait: d.u64()?, refused: Refused::from_u8(d.u8()?)? }
            }
            SET_MUTED => Msg::SetMuted { session: d.u32()?, muted: d.u8()? != 0 },
            SET_PINNED => Msg::SetPinned { session: d.u32()?, pinned: d.bool()? },
            WINDOW_FRAME => Msg::WindowFrame { frame: Frame::decode(d)? },
            TAB_CLOSE => Msg::TabClose { session: d.u32()?, force: d.bool()? },
            TAB_MOVE => Msg::TabMove { session: d.u32()?, index: d.u32()? },
            WELCOME => Msg::Welcome { version: d.u16()?, daemon: d.str()?, build: d.str()?, run: d.str()? },
            UPGRADE => Msg::Upgrade { path: d.str()? },
            ERROR => Msg::Error { text: d.str()? },
            SESSIONS => Msg::Sessions(List::decode(d)?),
            COUNTERS => Msg::Counters(List::decode(d)?),
            SCREEN => Msg::Screen(ScreenUpdate::decode(d)?),
            SESSION_EVENT => Msg::SessionEvent { session: d.u32()?, event: Event::decode(d)? },
            TEXT => Msg::Text { request: d.u32()?, utf8: d.str()? },
            COMMAND_IS => Msg::CommandIs { request: d.u32()?, exit: d.u32()? as i32, millis: d.u32()? },
            SEARCH => Msg::Search { session: d.u32()?, id: d.u32()?, query: d.str()? },
            SEARCH_STEP => Msg::SearchStep { session: d.u32()?, id: d.u32()?, up: d.u8()? != 0 },
            SEARCH_FOUND => Msg::SearchFound { session: d.u32()?, id: d.u32()?, total: d.u64()?, done: d.u8()? != 0 },
            SEARCH_HIT => Msg::SearchHit {
                session: d.u32()?,
                id: d.u32()?,
                row: d.u64()?,
                col: d.u16()?,
                len: d.u16()?,
                index: d.u64()?,
                total: d.u64()?,
            },
            WINDOW_STATE => Msg::WindowState {
                window: d.u32()?,
                active: d.u32()?,
                unclaimed: d.u16()?,
                asked: d.u32()?,
                tabs: List::decode(d)?,
            },
            WINDOW_PLACES => Msg::WindowPlaces { own: Frame::decode(d)?, others: List::decode(d)?, quick: d.bool()? },
            CONFIRM_CLOSE => {
                Msg::ConfirmClose { session: d.u32()?, what: d.str()?, pinned: d.bool()?, lines: d.u64()? }
            }
            PASTE_TAKEN => Msg::PasteTaken { session: d.u32()? },
            other => return Err(ProtoError::UnknownType(other)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_counts_more_than_it_holds_is_refused() {
        // Review: 19 bytes said a million items, and who went through them made a million steps.
        let mut out = Vec::new();
        Msg::Sessions(List { count: 1_000_000, data: b"" }).encode(&mut out);
        let mut reader = crate::FrameReader::default();
        reader.read_from(&mut &out[..]).unwrap();
        let (kind, payload) = reader.next_frame().unwrap().unwrap();
        assert!(Msg::decode(kind, payload).is_err());
    }
}
