//! What the network thread of a window keeps for the main thread, and the
//! decisions of the window that need no AppKit (docs/architecture.md, section 6):
//! messages of fermad applied to shared state, tab switching, notifications, the
//! window that takes the tabs of a closing one.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use ferma_config::Config;
use ferma_proto::{Event, Frame, Mirror, Msg, Status};

use crate::draw::Tab;

/// What the main thread has to act on besides the screen.
#[derive(Debug)]
pub enum Note {
    Bell(u32),
    /// FR-HIS-7: a history saved into a file, or why not (`error` not empty).
    HistorySaved {
        lines: u64,
        lost: u32,
        path: String,
        error: String,
    },
    Notification {
        session: u32,
        title: String,
        body: String,
    },
    StatusChanged {
        session: u32,
        status: Status,
        message: String,
        /// What the agent waits for, for an answer from the notification (FR-AG-14).
        wait: u64,
        /// FR-AG-15: how many of its agents work on, as `Event::Status` has it.
        agents: Option<u16>,
    },
    Exited {
        session: u32,
        code: i32,
    },
    Clipboard {
        session: u32,
        data: Vec<u8>,
    },
    Text {
        request: u32,
        text: String,
    },
    Confirm {
        session: u32,
        what: String,
        /// FR-TAB-15: its history of so many lines goes with it.
        pinned: bool,
        lines: u64,
    },
    /// The window's close button or Cmd+Q found work (FR-WIN-3): ask what to do.
    ConfirmEnd {
        all: bool,
        what: Vec<String>,
        /// How many of them are pinned: their history stays.
        pinned: u32,
    },
    /// FR-HIS-9: pinned tabs could not be saved, so nothing ended yet.
    ConfirmUnsaved {
        all: bool,
        tabs: u32,
        error: String,
    },
    /// FR-HIS-9: how many tabs are pinned and the bytes they take (Settings → History).
    PinnedRoom {
        tabs: u64,
        bytes: u64,
    },
    /// FR-TAB-3, Close Other Tabs found work in the other tabs of the window.
    ConfirmOthers {
        session: u32,
        what: Vec<String>,
        /// The tabs asked about, for the answer.
        asked: Vec<String>,
    },
    /// fermad ended what the window asked; `kept`: work went on in the background.
    Ended {
        all: bool,
        kept: bool,
    },
    /// No session is left: the app quits.
    NoSessions,
    /// FR-TAB-19: the group of the quick terminal is not this window's any more: it closes.
    QuickGone,
    Focus(u32),
    /// fermad passed the last paste piece to the program (FR-IN-6).
    PasteTaken(u32),
    /// FR-AG-14: whether the answer from a notification went to the agent.
    AgentAnswered {
        session: u32,
        wait: u64,
        refused: Option<ferma_proto::Refused>,
    },
    /// The session is gone (its tab was closed).
    Closed(u32),
    /// What fermad knows of a command (FR-HIS-8): for the tooltip of its mark.
    CommandIs {
        request: u32,
        exit: i32,
        millis: u32,
    },
    /// FR-HIS-6: matches of this window's search so far.
    SearchFound {
        session: u32,
        id: u32,
        total: u64,
        done: bool,
    },
    /// FR-HIS-6: the match a step went to (index 0: none that way).
    SearchHit {
        session: u32,
        id: u32,
        row: u64,
        col: u16,
        len: u16,
        index: u64,
        total: u64,
    },
    /// fermad has something to tell about a session's history (NFR-REL-5).
    Notice {
        session: u32,
        kind: ferma_proto::Notice,
        detail: String,
    },
    Error(String),
    Disconnected,
}

#[derive(Default)]
pub struct Shared {
    pub mirror: Mirror,
    /// A screen update arrived and is not drawn yet; a frame credit is owed.
    pub screen_pending: bool,
    /// A screen update arrived that `App::on_network` has not acted on yet. Not the same: a frame
    /// drawn for another reason (the window came in sight, the cursor blinks) draws it before that.
    pub screen_news: bool,
    pub tabs: Vec<Tab>,
    pub active: u32,
    pub tabs_changed: bool,
    /// FR-TAB-17: only the progress of a tab changed: its strip, nothing else.
    pub progress_changed: bool,
    /// FR-AG-12: only what the agent of a tab is doing changed: its picture in the bar.
    pub doing_changed: bool,
    /// FR-AG-13: what an agent tells of itself, or the limits of the account, changed: the bar,
    /// the session line, the list of tabs.
    pub agent_changed: bool,
    /// FR-AG-13: the limits of the account the agents run on, as the latest of them told.
    pub limits: ferma_proto::Limits,
    pub notes: Vec<Note>,
    /// The tab group of this window in fermad and windows no one shows (FR-WIN-4).
    pub window: u32,
    pub unclaimed: u16,
    /// FR-TAB-15: where this window was and where the ones no one shows were, as fermad told
    /// when it attached; taken by the main thread.
    pub places: Option<Places>,
    /// FR-TAB-19: fermad has tabs of the quick terminal, told with the places.
    pub quick_tabs: bool,
}

/// The place of a window and, by number, those of the windows to open.
pub type Places = (Frame, Vec<(u32, Frame)>);

pub type SharedRef = Arc<Mutex<Shared>>;

/// When something that has run `ms` started.
fn since(ms: u32) -> Option<std::time::Instant> {
    let now = std::time::Instant::now();
    Some(now.checked_sub(std::time::Duration::from_millis(ms.into())).unwrap_or(now))
}

/// Bells and notifications of programs waiting for the main thread, at most.
const NOTES_MOST: usize = 1000;

/// A message from fermad applied to the state of its window; the main thread is
/// woken afterwards to draw and to act on the notes.
pub fn apply(s: &mut Shared, msg: Msg<'_>) {
    match msg {
        Msg::Screen(u) => {
            if u.session == s.active || s.active == 0 {
                // A diff for another size fails: the next full update fixes it.
                let _ = s.mirror.apply(&u);
            }
            // An update for a tab that is no longer shown still owes a credit.
            (s.screen_pending, s.screen_news) = (true, true);
        }
        Msg::WindowState { window, active, unclaimed, tabs } => {
            s.window = window;
            s.unclaimed = unclaimed;
            s.active = active;
            s.tabs = tabs
                .sessions()
                .filter_map(Result::ok)
                .map(|t| Tab {
                    id: t.id,
                    title: t.display_title(),
                    status: t.status,
                    exit_code: t.exit_code,
                    activity: t.activity,
                    attention: t.attention,
                    muted: t.muted,
                    pinned: t.pinned,
                    asleep: t.asleep,
                    resumable: t.resumable,
                    agent: t.agent,
                    pid: t.pid,
                    cwd: t.cwd.to_string(),
                    branch: t.branch.to_string(),
                    running: t.running_ms.map(|ms| {
                        let now = std::time::Instant::now();
                        let started = now.checked_sub(std::time::Duration::from_millis(ms.into())).unwrap_or(now);
                        (t.running.to_string(), started)
                    }),
                    last: t.last_ms.map(|ms| (t.last.to_string(), t.last_exit, ms)),
                    progress: t.progress,
                    asks: if t.status == Status::Asking { t.status_message.to_string() } else { String::new() },
                    doing: t.doing.to_string(),
                    topic: topic(&t).to_string(),
                    doing_since: t.doing_ms.and_then(since),
                    model: t.model.to_string(),
                    effort: t.effort.to_string(),
                    context: t.context,
                })
                .collect();
            s.tabs_changed = true;
        }
        Msg::SessionEvent { session, event: Event::Doing { text, running_ms } } => {
            if let Some(t) = s.tabs.iter_mut().find(|t| t.id == session) {
                let since = running_ms.and_then(since);
                // A call that runs on: its start as told before stays (no new tick); one that
                // waited for an answer runs from then (more than the drift of a second apart).
                let near = |a: std::time::Instant, b: std::time::Instant| {
                    a.max(b).duration_since(a.min(b)) < std::time::Duration::from_secs(1)
                };
                let same = t.doing == text
                    && match (t.doing_since, since) {
                        (Some(a), Some(b)) => near(a, b),
                        (a, b) => a.is_none() && b.is_none(),
                    };
                if !same {
                    t.doing.clear();
                    t.doing.push_str(text);
                    t.doing_since = since;
                    s.doing_changed = true;
                }
            }
        }
        Msg::SessionEvent { session, event: Event::Agent { model, effort, context } } => {
            if let Some(t) = s.tabs.iter_mut().find(|t| t.id == session)
                && (t.model.as_str(), t.effort.as_str(), t.context) != (model, effort, context)
            {
                (t.model, t.effort, t.context) = (model.to_string(), effort.to_string(), context);
                s.agent_changed = true;
            }
        }
        Msg::SessionEvent { event: Event::Limits(l), .. } => {
            if s.limits != l {
                s.limits = l;
                s.agent_changed = true;
            }
        }
        Msg::SessionEvent { session, event: Event::Progress(p) } => {
            if let Some(t) = s.tabs.iter_mut().find(|t| t.id == session && t.progress != p) {
                t.progress = p;
                s.progress_changed = true;
            }
        }
        Msg::SessionEvent { session, event } => {
            let note = match event {
                Event::Bell => Some(Note::Bell(session)),
                Event::Notification { title, body } => {
                    Some(Note::Notification { session, title: title.into(), body: body.into() })
                }
                Event::Status { status, message, wait, agents } => {
                    Some(Note::StatusChanged { session, status, message: message.into(), wait, agents })
                }
                Event::Exited(code) => Some(Note::Exited { session, code }),
                Event::Clipboard(data) => Some(Note::Clipboard { session, data: data.to_vec() }),
                Event::Focus => Some(Note::Focus(session)),
                Event::Closed => Some(Note::Closed(session)),
                Event::Notice { kind, detail } => Some(Note::Notice { session, kind, detail: detail.into() }),
                _ => None,
            };
            // What a program can send without end waits for a busy main thread only so far; the
            // window tells the newest state of a tab by itself.
            let endless = matches!(note, Some(Note::Bell(_) | Note::Notification { .. }));
            if let Some(n) = note.filter(|_| !endless || s.notes.len() < NOTES_MOST) {
                s.notes.push(n);
            }
        }
        Msg::Text { request, utf8 } => s.notes.push(Note::Text { request, text: utf8.into() }),
        Msg::CommandIs { request, exit, millis } => s.notes.push(Note::CommandIs { request, exit, millis }),
        Msg::SearchFound { session, id, total, done } => s.notes.push(Note::SearchFound { session, id, total, done }),
        Msg::SearchHit { session, id, row, col, len, index, total } => {
            s.notes.push(Note::SearchHit { session, id, row, col, len, index, total })
        }
        Msg::WindowPlaces { own, others, quick } => {
            s.places = Some((own, others.frames().filter_map(Result::ok).collect()));
            s.quick_tabs = quick;
        }
        Msg::ConfirmClose { session, what, pinned, lines } => {
            s.notes.push(Note::Confirm { session, what: what.into(), pinned, lines })
        }
        Msg::ConfirmEnd { all, what, pinned } => {
            let what = what.strs().filter_map(Result::ok).map(str::to_string).collect();
            s.notes.push(Note::ConfirmEnd { all, what, pinned });
        }
        Msg::ConfirmUnsaved { all, tabs, error } => {
            s.notes.push(Note::ConfirmUnsaved { all, tabs, error: error.into() })
        }
        Msg::Counters(l) => {
            let of = |name: &str| l.counters().filter_map(Result::ok).find(|c| c.0 == name).map_or(0, |c| c.1);
            s.notes.push(Note::PinnedRoom { tabs: of("pinned.tabs"), bytes: of("pinned.bytes") });
        }
        Msg::ConfirmOthers { session, what, asked } => {
            let what = what.strs().filter_map(Result::ok).map(str::to_string).collect();
            let asked = asked.strs().filter_map(Result::ok).map(str::to_string).collect();
            s.notes.push(Note::ConfirmOthers { session, what, asked });
        }
        Msg::Ended { all, kept } => s.notes.push(Note::Ended { all, kept }),
        Msg::NoSessions => s.notes.push(Note::NoSessions),
        Msg::QuickGone => s.notes.push(Note::QuickGone),
        Msg::Error { text } => s.notes.push(Note::Error(text.into())),
        Msg::HistorySaved { lines, lost, path, error, .. } => {
            s.notes.push(Note::HistorySaved { lines, lost, path: path.into(), error: error.into() })
        }
        Msg::PasteTaken { session } => s.notes.push(Note::PasteTaken(session)),
        Msg::AgentAnswered { session, wait, refused } => s.notes.push(Note::AgentAnswered { session, wait, refused }),
        _ => {}
    }
}

// ---- the menu of a tab (FR-TAB-16) ----

/// What an item of a tab's menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAct {
    Pin,
    Rename,
    Mute,
    Continue,
    Restart,
    SaveHistory,
    ShowFolder,
    CopyFolder,
    MoveToNewWindow,
    MoveToQuick,
    KeepInBackground,
    CloseOthers,
    Close,
}

/// FR-TAB-19: where a tab is, for what its menu and the palette say of the quick terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Home {
    #[default]
    Ordinary,
    /// In an ordinary window while the quick terminal is on.
    BesideQuick,
    Quick,
}

impl TabAct {
    pub const ALL: [TabAct; 13] = [
        TabAct::Pin,
        TabAct::Rename,
        TabAct::Mute,
        TabAct::Continue,
        TabAct::Restart,
        TabAct::SaveHistory,
        TabAct::ShowFolder,
        TabAct::CopyFolder,
        TabAct::MoveToNewWindow,
        TabAct::MoveToQuick,
        TabAct::KeepInBackground,
        TabAct::CloseOthers,
        TabAct::Close,
    ];
}

/// An item of a tab's menu: what it does and its title; None is a line between groups.
pub type TabItem = Option<(TabAct, &'static str)>;

/// The items of the menu of tab `id` among the `tabs` of its window. An item that does not
/// apply is not there.
pub fn tab_menu(tabs: &[Tab], id: u32, home: Home) -> Vec<TabItem> {
    let Some(t) = tabs.iter().find(|t| t.id == id) else { return Vec::new() };
    let rests = t.asleep || t.status == Status::Exited;
    let others = tabs.iter().any(|o| o.id != id && !o.pinned);
    let groups: [&[(bool, TabAct, &'static str)]; 4] = [
        &[
            (true, TabAct::Pin, if t.pinned { "Unpin Tab" } else { "Pin Tab" }),
            (true, TabAct::Rename, "Rename…"),
            (true, TabAct::Mute, if t.muted { "Unmute Tab" } else { "Mute Tab" }),
        ],
        &[
            (t.resumable, TabAct::Continue, "Continue Conversation"),
            (rests, TabAct::Restart, "Restart Tab Command"),
            (true, TabAct::SaveHistory, "Save History to File…"),
            (!t.cwd.is_empty(), TabAct::ShowFolder, "Show Folder in Finder"),
            (!t.cwd.is_empty(), TabAct::CopyFolder, "Copy Folder Path"),
        ],
        &[
            (tabs.len() > 1 || home == Home::Quick, TabAct::MoveToNewWindow, "Move Tab to New Window"),
            (home == Home::BesideQuick, TabAct::MoveToQuick, "Move Tab to Quick Terminal"),
            (!rests, TabAct::KeepInBackground, "Keep Tab in Background"),
        ],
        &[(others, TabAct::CloseOthers, "Close Other Tabs"), (true, TabAct::Close, "Close Tab")],
    ];
    let mut out: Vec<TabItem> = Vec::new();
    for g in groups {
        let items: Vec<_> = g.iter().filter(|i| i.0).map(|i| Some((i.1, i.2))).collect();
        if !items.is_empty() && !out.is_empty() {
            out.push(None);
        }
        out.extend(items);
    }
    out
}

// ---- the menu of the text (FR-IN-13) ----

/// What an item of the menu of the terminal's text does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAct {
    Copy,
    Paste,
    OpenLink,
    CopyLink,
    Find,
    CopyLastOutput,
    SelectAll,
    Commands,
}

impl TextAct {
    pub const ALL: [TextAct; 8] = [
        TextAct::Copy,
        TextAct::Paste,
        TextAct::OpenLink,
        TextAct::CopyLink,
        TextAct::Find,
        TextAct::CopyLastOutput,
        TextAct::SelectAll,
        TextAct::Commands,
    ];
}

/// An item of that menu: what it does and its title; None is a line between groups.
pub type TextItem = Option<(TextAct, String)>;

/// What the link under the pointer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Url,
    File,
    Folder,
}

/// The items of the menu: `selected`, there is text to copy; `find`, that text when it is
/// within a line (empty otherwise). An item that does not apply is not there.
pub fn text_menu(selected: bool, link: Option<LinkKind>, find: &str) -> Vec<TextItem> {
    let mut found: String = find.chars().take(30).collect();
    if found.len() < find.len() {
        found.push('…');
    }
    let item = |on: bool, act: TextAct, title: &str| on.then(|| (act, title.to_string()));
    let (open, copy) = match link {
        Some(LinkKind::File) => ("Open File", "Copy Path"),
        Some(LinkKind::Folder) => ("Show in Finder", "Copy Path"),
        _ => ("Open Link", "Copy Link"),
    };
    let groups = [
        vec![item(selected, TextAct::Copy, "Copy"), item(true, TextAct::Paste, "Paste")],
        vec![item(link.is_some(), TextAct::OpenLink, open), item(link.is_some(), TextAct::CopyLink, copy)],
        vec![
            item(!find.is_empty(), TextAct::Find, &format!("Find “{found}”")),
            item(true, TextAct::CopyLastOutput, "Copy Last Command Output"),
            item(true, TextAct::SelectAll, "Select All"),
        ],
        vec![item(true, TextAct::Commands, "Commands…")],
    ];
    let mut out = Vec::new();
    for g in groups {
        let items: Vec<_> = g.into_iter().flatten().map(Some).collect();
        if !items.is_empty() && !out.is_empty() {
            out.push(None);
        }
        out.extend(items);
    }
    out
}

// ---- tabs (FR-TAB-4, FR-AG-7) ----

/// Cmd+Shift+] and Cmd+Shift+[: the tab `dir` steps from the active one, in a circle.
pub fn cycle(ids: &[u32], active: u32, dir: i64) -> Option<u32> {
    if ids.is_empty() {
        return None;
    }
    let i = ids.iter().position(|&t| t == active).unwrap_or(0) as i64;
    Some(ids[(i + dir).rem_euclid(ids.len() as i64) as usize])
}

/// Cmd+1…8 by number, Cmd+9 the last one.
pub fn by_number(ids: &[u32], n: usize) -> Option<u32> {
    if n == 9 { ids.last().copied() } else { ids.get(n.checked_sub(1)?).copied() }
}

/// Cmd+J: the next tab after the active one that waits for the user, in a circle: first those
/// whose agent stands still until it is answered (FR-AG-7), the active one last of all.
pub fn next_waiting(tabs: &[Tab], active: u32) -> Option<u32> {
    let pos = tabs.iter().position(|t| t.id == active).unwrap_or(0);
    let after = || (1..=tabs.len()).map(|k| &tabs[(pos + k) % tabs.len()]);
    let mut others = after().filter(|t| t.id != active);
    others
        .clone()
        .find(|t| t.status == Status::Asking)
        .or_else(|| others.find(|t| t.status == Status::Waiting))
        .or_else(|| after().find(|t| t.status.waits()))
        .map(|t| t.id)
}

// ---- notifications (FR-AG-5) ----

/// The text of a notification for `tab`, or None: notifications off, the tab is
/// in front of the user, one came less than `notifications.min_interval` ago, or
/// the status is not one that asks for attention. `status` is the one an event told: the list of
/// tabs comes after the event, and a window that takes the event first has the former one there.
/// `agents` (FR-AG-15): the agent answered while so many of its agents work on, or 0: the last of
/// them is done, which is told however soon it comes: nothing else will tell it.
pub fn notification(
    config: &Config,
    tab: &Tab,
    seen: bool,
    since_last: Option<Duration>,
    detail: Option<String>,
    status: Option<Status>,
    agents: Option<u16>,
) -> Option<String> {
    let question = status == Some(Status::Asking);
    // FR-AG-10: a muted tab tells nothing.
    if !config.notifications || seen || tab.muted {
        return None;
    }
    // The limit is for a flood of bells. A question stands until it is answered, and a hook tells
    // it once: left out, it would leave the agent waiting for good.
    let too_soon = since_last.is_some_and(|d| d < Duration::from_secs_f64(config.notify_interval));
    if too_soon && !question && agents != Some(0) {
        return None;
    }
    if question {
        // FR-AG-1, the owner: the tool alone. What it would run, or ask, stays in Ferma: a
        // secret in it would be kept by the Notification Center.
        // As fermactl writes it: "Allow" and the tool, one or two words (an MCP server and its
        // tool), then ": " or nothing; a question that begins with the word is no tool.
        let tool = detail.as_deref().and_then(|d| d.strip_prefix("Allow ")).map(|d| d.split(": ").next().unwrap_or(d));
        let named = |t: &&str| {
            let words = t.split(' ').count();
            words <= 2
                && t.split(' ').all(|w| !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c)))
        };
        return Some(tool.filter(named).map_or_else(|| "needs your answer".to_string(), |t| format!("Allow {t}")));
    }
    match agents {
        Some(0) => return Some(detail.unwrap_or_else(|| "all its agents have finished".into())),
        Some(n) => {
            let turn = detail.unwrap_or_else(|| "finished its turn".into());
            return Some(format!("{turn}, {n} agent{} still working", if n == 1 { "" } else { "s" }));
        }
        None => {}
    }
    match (detail, status.unwrap_or(tab.status)) {
        (Some(d), _) => Some(d),
        (None, Status::Asking) => Some("needs your answer".into()),
        (None, Status::Waiting) => Some("waiting for input".into()),
        (None, Status::TurnDone) => Some("finished its turn".into()),
        (None, Status::Exited) => Some("exited".into()),
        (None, _) => None,
    }
}

/// FR-AG-14: what a notification offers to do beside opening the tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Nothing: what to answer is only in the tab.
    Open,
    /// A text for the agent, which has ended its turn.
    Reply,
    /// To refuse what the agent asks to be allowed. Allowing it is not offered: `body` names the
    /// tool alone (FR-AG-1).
    Decline,
}

/// The offer of a notification with the text `body` that tells of `status`; `wait`: what the
/// agent waits for, 0 when it cannot be answered.
pub fn offer(status: Status, wait: u64, body: &str) -> Offer {
    match status {
        _ if wait == 0 => Offer::Open,
        // Working: it answered, and its agents go on (FR-AG-15).
        Status::TurnDone | Status::Waiting | Status::Working => Offer::Reply,
        Status::Asking if body.starts_with("Allow ") => Offer::Decline,
        _ => Offer::Open,
    }
}

// ---- renaming a tab (FR-TAB-6) ----

/// The name of a tab while it is renamed. It starts as the current title, selected as
/// in Finder: the first character typed replaces it, Backspace clears it, Enter keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct NameEdit {
    pub id: u32,
    pub text: String,
    pub selected: bool,
}

impl NameEdit {
    pub fn new(id: u32, title: String) -> NameEdit {
        let selected = !title.is_empty();
        NameEdit { id, text: title, selected }
    }

    /// Typed or pasted: a name has one line, and no control characters.
    pub fn insert(&mut self, s: &str) {
        if std::mem::take(&mut self.selected) {
            self.text.clear();
        }
        let line = s.split(['\n', '\r']).next().unwrap_or("");
        self.text.extend(line.chars().filter(|c| !c.is_control()));
    }

    /// The name with what the input method composes (`marked`), as it will be.
    pub fn shown(&self, marked: &str) -> String {
        if self.selected && !marked.is_empty() { marked.into() } else { format!("{}{marked}", self.text) }
    }

    pub fn backspace(&mut self) {
        if std::mem::take(&mut self.selected) {
            self.text.clear();
        } else {
            self.text.pop();
        }
    }

    /// The selection goes, the text stays (an arrow key).
    pub fn deselect(&mut self) {
        self.selected = false;
    }
}

// ---- windows (FR-WIN-4) ----

/// What the registry knows of a window for the choices below.
#[derive(Clone, Copy, Debug)]
pub struct WindowInfo {
    pub wid: usize,
    pub shown: bool,
    /// The tab group in fermad; 0 until the first WindowState.
    pub window_id: u32,
}

/// The window that takes the tabs when window `wid` closes: another shown one that
/// fermad has named. None: `wid` is the last window shown and hides (FR-WIN-3).
pub fn close_target(windows: &[WindowInfo], wid: usize) -> Option<(usize, u32)> {
    windows.iter().find(|w| w.wid != wid && w.shown && w.window_id != 0).map(|w| (w.wid, w.window_id))
}

/// Smaller limits for all tabs delete history of open tabs at once (FR-HIS-3): ask first.
/// So does a smaller limit of one tab for the pinned ones (`pinned`: there are some, FR-HIS-9).
pub fn smaller_history(old: &Config, new: &Config, pinned: bool) -> bool {
    new.warm_total_bytes < old.warm_total_bytes
        || new.cold_total_bytes < old.cold_total_bytes
        || pinned && new.cold_bytes < old.cold_bytes
}

/// "1 line", "14,032 lines".
pub fn lines_text(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n == 1 { "1 line".into() } else { format!("{out} lines") }
}

/// "412 MB", "9 GB", "1.5 GB": room on disk, as the settings count it.
pub fn room_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1048576.0;
    if mb >= 1023.5 {
        let gb = format!("{:.1}", mb / 1024.0);
        format!("{} GB", gb.strip_suffix(".0").unwrap_or(&gb))
    } else if mb >= 1.0 {
        format!("{mb:.0} MB")
    } else if bytes == 0 {
        "0 MB".into()
    } else {
        "under 1 MB".into()
    }
}

/// FR-TAB-15, the question before a pinned tab closes: its title and its text.
pub fn close_pinned_text(title: &str, what: &str, lines: u64) -> (String, String) {
    let short: String = title.chars().take(60).collect();
    let name = if short.len() < title.len() { format!("{short}…") } else { short };
    let runs =
        if what.is_empty() { String::new() } else { format!("“{what}” is still running in it and stops.\n\n") };
    (format!("Close pinned tab “{name}”?"), format!("{runs}Its saved history ({}) will be deleted.", lines_text(lines)))
}

/// The tooltip of a command's mark (FR-HIS-8): how it ended and how long it ran. `done`
/// and `failed` are the marks of its prompt row; `exit` and `millis` what fermad knows
/// (`i32::MIN`, `u32::MAX`: not known).
pub fn command_tip(done: bool, failed: bool, exit: i32, millis: u32) -> String {
    let how = match (done, exit) {
        (false, _) => "Running".to_string(),
        (true, i32::MIN) if failed => "Failed".to_string(),
        (true, i32::MIN) | (true, 0) => "Done".to_string(),
        (true, code) => format!("Exit code {code}"),
    };
    if millis == u32::MAX {
        return how;
    }
    let s = f64::from(millis) / 1000.0;
    let took = if s < 60.0 {
        format!("{s:.1} s")
    } else if s < 3600.0 {
        format!("{} min {:02} s", millis / 60_000, millis / 1000 % 60)
    } else {
        format!("{} h {:02} min", millis / 3_600_000, millis / 60_000 % 60)
    };
    format!("{how} · {took}")
}

/// FR-TAB-5: what the agent calls its tab, when the name the user gave stands in its place. A title
/// that only names the agent says nothing: its sign is there.
fn topic<'a>(t: &ferma_proto::SessionInfo<'a>) -> &'a str {
    let told = t.agent.is_some() && !t.name.is_empty() && t.title != t.name;
    if told && t.title != "Claude Code" { t.title } else { "" }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_tip_of_a_mark_says_how_the_command_ended_and_how_long_it_ran() {
        // FR-HIS-8.
        use super::command_tip;
        assert_eq!(command_tip(false, false, i32::MIN, u32::MAX), "Running");
        assert_eq!(command_tip(false, false, i32::MIN, 61_000), "Running · 1 min 01 s", "the time so far");
        assert_eq!(command_tip(true, false, 0, 420), "Done · 0.4 s");
        assert_eq!(command_tip(true, true, 2, 12_345), "Exit code 2 · 12.3 s");
        assert_eq!(command_tip(true, true, i32::MIN, u32::MAX), "Failed", "a mark from before a hand-over");
        assert_eq!(command_tip(true, false, i32::MIN, u32::MAX), "Done");
        assert_eq!(command_tip(true, false, 0, 125_000), "Done · 2 min 05 s");
        assert_eq!(command_tip(true, false, 0, 3_780_000), "Done · 1 h 03 min");
    }

    use super::*;
    use ferma_proto::{ListBuf, Progress, SessionInfo};

    fn tab(id: u32, status: Status) -> Tab {
        Tab { id, title: format!("t{id}"), status, ..Default::default() }
    }

    #[test]
    fn window_state_replaces_the_tabs_and_names_the_window() {
        // FR-WIN-4: the tab group, the active tab and the windows no one shows.
        let mut list = ListBuf::default();
        list.push_session(&SessionInfo {
            id: 3,
            name: "agent",
            status: Status::Waiting,
            attention: true,
            ..Default::default()
        });
        list.push_session(&SessionInfo {
            id: 5,
            title: "vim",
            status: Status::Working,
            activity: true,
            ..Default::default()
        });
        let mut s = Shared { tabs: vec![tab(9, Status::Working)], ..Default::default() };
        apply(&mut s, Msg::WindowState { window: 2, active: 5, unclaimed: 1, tabs: list.as_list() });
        assert_eq!((s.window, s.active, s.unclaimed, s.tabs_changed), (2, 5, 1, true));
        let got: Vec<_> = s.tabs.iter().map(|t| (t.id, t.title.as_str(), t.status, t.activity, t.attention)).collect();
        assert_eq!(got, [(3, "agent", Status::Waiting, false, true), (5, "vim", Status::Working, true, false)]);
    }

    #[test]
    fn a_name_of_the_user_leaves_the_title_of_the_agent_to_the_second_line() {
        // FR-TAB-5: the name hid it for good, and with the turn over nothing told of the talk.
        let claude = Some(ferma_proto::Agent::Claude);
        let of = |name: &str, title: &str, agent| {
            let mut list = ListBuf::default();
            list.push_session(&SessionInfo { id: 3, name, title, agent, ..Default::default() });
            let mut s = Shared::default();
            apply(&mut s, Msg::WindowState { window: 2, active: 3, unclaimed: 0, tabs: list.as_list() });
            (s.tabs[0].title.clone(), s.tabs[0].topic.clone())
        };
        let both = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(of("api", "Fix the build", claude), both("api", "Fix the build"));
        assert_eq!(of("", "Fix the build", claude), both("Fix the build", ""), "it is the title already");
        assert_eq!(of("Fix the build", "Fix the build", claude), both("Fix the build", ""), "not twice");
        assert_eq!(of("api", "Claude Code", claude), both("api", ""), "nothing to tell yet");
        assert_eq!(of("api", "", claude), both("api", ""));
        assert_eq!(of("api", "~/src", None), both("api", ""), "a shell");
    }

    #[test]
    fn what_an_agent_does_changes_only_its_tab() {
        // FR-AG-12: from a tab list and from an event of its own, which asks for nothing but the
        // picture of the tab; the same again, or the time of a call that runs on, asks for nothing.
        let mut list = ListBuf::default();
        list.push_session(&SessionInfo { id: 3, doing: "cargo test", doing_ms: Some(65_000), ..Default::default() });
        let mut s = Shared::default();
        apply(&mut s, Msg::WindowState { window: 2, active: 3, unclaimed: 0, tabs: list.as_list() });
        let t = &s.tabs[0];
        assert_eq!(t.doing, "cargo test");
        let ran = t.doing_since.unwrap().elapsed().as_secs();
        assert!((64..70).contains(&ran), "{ran}");
        (s.tabs_changed, s.doing_changed) = (false, false);
        let event = |text, running_ms| Msg::SessionEvent { session: 3, event: Event::Doing { text, running_ms } };
        // The same call told again a moment later: its start is the one known.
        apply(&mut s, event("cargo test", Some(65_200)));
        assert!(!s.doing_changed, "it runs on");
        apply(&mut s, event("cargo test", None));
        assert!(s.doing_changed && !s.tabs_changed && s.notes.is_empty() && !s.screen_pending);
        assert_eq!((s.tabs[0].doing.as_str(), s.tabs[0].doing_since), ("cargo test", None));
        s.doing_changed = false;
        apply(&mut s, event("Editing term.rs", Some(0)));
        assert!(s.doing_changed && s.tabs[0].doing_since.is_some());
        s.doing_changed = false;
        apply(&mut s, Msg::SessionEvent { session: 9, event: Event::Doing { text: "x", running_ms: None } });
        assert!(!s.doing_changed, "a tab of another window");
    }

    #[test]
    fn what_an_agent_tells_of_itself_comes_with_the_tabs_and_by_events() {
        // FR-AG-13: from the tab list, then events of the tab's and of the account's when they change.
        let mut list = ListBuf::default();
        list.push_session(&SessionInfo {
            id: 3,
            model: "Opus 5.5",
            effort: "xhigh",
            context: Some(43),
            ..Default::default()
        });
        let mut s = Shared::default();
        apply(&mut s, Msg::WindowState { window: 2, active: 3, unclaimed: 0, tabs: list.as_list() });
        let t = &s.tabs[0];
        assert_eq!((t.model.as_str(), t.effort.as_str(), t.context), ("Opus 5.5", "xhigh", Some(43)));
        let agent = |context| Msg::SessionEvent {
            session: 3,
            event: Event::Agent { model: "Opus 5.5", effort: "xhigh", context },
        };
        apply(&mut s, agent(Some(43)));
        assert!(!s.agent_changed, "the same");
        apply(&mut s, agent(Some(81)));
        assert!(s.agent_changed && s.tabs[0].context == Some(81) && s.notes.is_empty());
        s.agent_changed = false;
        let limits = ferma_proto::Limits { five_hours: Some((74, 1_798_376_400)), seven_days: None };
        apply(&mut s, Msg::SessionEvent { session: 9, event: Event::Limits(limits) });
        assert!(s.agent_changed && s.limits == limits, "of the account, whichever tab told it");
        s.agent_changed = false;
        apply(&mut s, Msg::SessionEvent { session: 3, event: Event::Limits(limits) });
        assert!(!s.agent_changed);
    }

    #[test]
    fn a_call_that_runs_from_its_answer_is_taken_anew() {
        // FR-AG-12, review: the call waited for the user; fermad counts it from the answer.
        let mut list = ListBuf::default();
        list.push_session(&SessionInfo { id: 3, doing: "cargo test", doing_ms: Some(600_000), ..Default::default() });
        let mut s = Shared::default();
        apply(&mut s, Msg::WindowState { window: 2, active: 3, unclaimed: 0, tabs: list.as_list() });
        s.doing_changed = false;
        apply(
            &mut s,
            Msg::SessionEvent { session: 3, event: Event::Doing { text: "cargo test", running_ms: Some(20) } },
        );
        assert!(s.doing_changed);
        assert!(s.tabs[0].doing_since.unwrap().elapsed().as_secs() < 2, "from the answer");
    }

    #[test]
    fn the_progress_of_a_tab_changes_only_itself() {
        // FR-TAB-17: from a tab list and, ten times a second, from an event of its own, which
        // asks for nothing but the strip.
        let mut list = ListBuf::default();
        list.push_session(&SessionInfo { id: 3, progress: Progress::Share(10), ..Default::default() });
        list.push_session(&SessionInfo { id: 5, ..Default::default() });
        let mut s = Shared::default();
        apply(&mut s, Msg::WindowState { window: 2, active: 5, unclaimed: 0, tabs: list.as_list() });
        let of = |s: &Shared| s.tabs.iter().map(|t| t.progress).collect::<Vec<_>>();
        assert_eq!(of(&s), [Progress::Share(10), Progress::None]);
        (s.tabs_changed, s.progress_changed) = (false, false);
        apply(&mut s, Msg::SessionEvent { session: 5, event: Event::Progress(Progress::Busy) });
        assert_eq!(of(&s), [Progress::Share(10), Progress::Busy]);
        assert!(s.progress_changed && !s.tabs_changed && s.notes.is_empty() && !s.screen_pending);
        // The same again, or of a tab that is in another window: nothing to do.
        s.progress_changed = false;
        apply(&mut s, Msg::SessionEvent { session: 5, event: Event::Progress(Progress::Busy) });
        apply(&mut s, Msg::SessionEvent { session: 9, event: Event::Progress(Progress::Busy) });
        assert!(!s.progress_changed);
    }

    #[test]
    fn session_events_and_replies_become_notes_in_order() {
        let mut s = Shared::default();
        for m in [
            Msg::SessionEvent { session: 1, event: Event::Bell },
            Msg::SessionEvent { session: 1, event: Event::Notification { title: "t", body: "b" } },
            Msg::SessionEvent {
                session: 2,
                event: Event::Status { status: Status::TurnDone, message: "ok", wait: 7, agents: Some(0) },
            },
            Msg::SessionEvent { session: 2, event: Event::Exited(3) },
            Msg::SessionEvent { session: 2, event: Event::Clipboard(b"cp") },
            Msg::SessionEvent { session: 4, event: Event::Focus },
            Msg::SessionEvent { session: 4, event: Event::Closed },
            Msg::Text { request: 7, utf8: "sel" },
            Msg::ConfirmClose { session: 4, what: "vim", pinned: true, lines: 14_032 },
            Msg::Error { text: "no session 9" },
            Msg::PasteTaken { session: 4 },
            Msg::List,
        ] {
            apply(&mut s, m);
        }
        let notes = format!("{:?}", s.notes);
        let want = [
            "Bell(1)",
            "Notification { session: 1, title: \"t\", body: \"b\" }",
            "StatusChanged { session: 2, status: TurnDone, message: \"ok\", wait: 7, agents: Some(0) }",
            "Exited { session: 2, code: 3 }",
            "Clipboard { session: 2, data: [99, 112] }",
            "Focus(4)",
            "Closed(4)",
            "Text { request: 7, text: \"sel\" }",
            "Confirm { session: 4, what: \"vim\", pinned: true, lines: 14032 }",
            "Error(\"no session 9\")",
            "PasteTaken(4)",
        ];
        assert_eq!(notes, format!("[{}]", want.join(", ")), "a message the window does not use leaves no note");
        assert!(!s.screen_pending && !s.tabs_changed);
    }

    #[test]
    fn tabs_cycle_in_a_circle_and_by_number() {
        // FR-TAB-4.
        let ids = [4, 7, 9];
        assert_eq!(cycle(&ids, 9, 1), Some(4));
        assert_eq!(cycle(&ids, 4, -1), Some(9));
        assert_eq!(cycle(&ids, 7, 1), Some(9));
        assert_eq!(cycle(&ids, 100, 1), Some(7), "an unknown active tab counts as the first");
        assert_eq!(cycle(&[], 1, 1), None);
        assert_eq!(by_number(&ids, 1), Some(4));
        assert_eq!(by_number(&ids, 3), Some(9));
        assert_eq!(by_number(&ids, 4), None);
        assert_eq!(by_number(&ids, 9), Some(9), "Cmd+9 is the last tab");
        assert_eq!(by_number(&ids, 0), None);
        assert_eq!(by_number(&[], 9), None);
    }

    #[test]
    fn the_menu_of_the_text_has_only_what_applies() {
        // FR-IN-13.
        let titles = |selected, link, find: &str| -> Vec<String> {
            text_menu(selected, link, find).into_iter().map(|i| i.map_or("-".into(), |i| i.1)).collect()
        };
        let rest = ["Copy Last Command Output", "Select All", "-", "Commands…"];
        assert_eq!(titles(false, None, ""), [&["Paste", "-"], &rest[..]].concat());
        assert_eq!(titles(true, None, "make"), [&["Copy", "Paste", "-", "Find “make”"], &rest[..]].concat());
        assert_eq!(titles(true, None, ""), [&["Copy", "Paste", "-"], &rest[..]].concat(), "several lines");
        assert_eq!(titles(false, Some(LinkKind::Url), "")[..5], ["Paste", "-", "Open Link", "Copy Link", "-"]);
        assert_eq!(titles(false, Some(LinkKind::File), "")[2..4], ["Open File", "Copy Path"]);
        assert_eq!(titles(false, Some(LinkKind::Folder), "")[2..4], ["Show in Finder", "Copy Path"]);
        assert_eq!(titles(true, None, &"я".repeat(40))[3], format!("Find “{}…”", "я".repeat(30)));
    }

    #[test]
    fn cmd_j_goes_to_the_next_waiting_tab_after_the_active_one() {
        // FR-AG-7.
        let tabs = [tab(1, Status::Waiting), tab(2, Status::Working), tab(3, Status::Waiting), tab(4, Status::Working)];
        assert_eq!(next_waiting(&tabs, 1), Some(3));
        assert_eq!(next_waiting(&tabs, 3), Some(1), "around the end");
        assert_eq!(next_waiting(&tabs, 2), Some(3));
        let one = [tab(1, Status::Waiting), tab(2, Status::Working)];
        assert_eq!(next_waiting(&one, 1), Some(1), "the only waiting tab is itself");
        assert_eq!(next_waiting(&[tab(1, Status::Working)], 1), None);
        // An agent that stands still until it is answered comes before one that has finished.
        let asks = [tab(1, Status::Waiting), tab(2, Status::Waiting), tab(3, Status::Asking), tab(4, Status::Asking)];
        assert_eq!(next_waiting(&asks, 1), Some(3));
        assert_eq!(next_waiting(&asks, 3), Some(4));
        assert_eq!(next_waiting(&asks, 4), Some(3));
        let one = [tab(1, Status::Asking), tab(2, Status::Waiting)];
        assert_eq!(next_waiting(&one, 1), Some(2), "the one in front is seen already");
        assert_eq!(next_waiting(&[tab(1, Status::Asking)], 1), Some(1));
        assert_eq!(next_waiting(&[], 1), None);
    }

    #[test]
    fn a_muted_tab_tells_nothing() {
        // FR-AG-10.
        let on = Config::default();
        let mut waiting = tab(1, Status::Waiting);
        waiting.muted = true;
        assert_eq!(notification(&on, &waiting, false, None, None, None, None), None);
        assert_eq!(notification(&on, &waiting, false, None, Some("needs input".into()), None, None), None);
    }

    #[test]
    fn notifications_come_for_unseen_tabs_and_not_too_often() {
        // FR-AG-5.
        let on = Config { notifications: true, notify_interval: 10.0, ..Config::default() };
        let waiting = tab(1, Status::Waiting);
        assert_eq!(notification(&on, &waiting, false, None, None, None, None).as_deref(), Some("waiting for input"));
        assert_eq!(
            notification(&on, &tab(1, Status::TurnDone), false, None, None, None, None).as_deref(),
            Some("finished its turn")
        );
        assert_eq!(
            notification(&on, &tab(1, Status::Exited), false, None, None, None, None).as_deref(),
            Some("exited")
        );
        assert_eq!(
            notification(&on, &tab(1, Status::Asking), false, None, None, None, None).as_deref(),
            Some("needs your answer")
        );
        assert_eq!(notification(&on, &tab(1, Status::Working), false, None, None, None, None), None);
        assert_eq!(
            notification(&on, &tab(1, Status::Working), false, None, Some("build done".into()), None, None).as_deref(),
            Some("build done"),
            "the text of the program wins"
        );
        assert_eq!(notification(&on, &waiting, true, None, None, None, None), None, "the user is looking at it");
        assert_eq!(notification(&on, &waiting, false, Some(Duration::from_secs(9)), None, None, None), None);
        assert!(notification(&on, &waiting, false, Some(Duration::from_secs(10)), None, None, None).is_some());
        // An agent that asks stands still: a second question soon after the first is told too.
        let asks = Some("Allow Bash: curl -H 'Authorization: Bearer x' api".to_string());
        let asking = tab(1, Status::Asking);
        // The owner: the tool alone, the command stays in Ferma (a secret in it would be kept by
        // the Notification Center).
        let told = |asks: &str| notification(&on, &asking, false, None, Some(asks.into()), Some(Status::Asking), None);
        assert_eq!(
            notification(&on, &asking, false, Some(Duration::from_secs(1)), asks.clone(), Some(Status::Asking), None)
                .as_deref(),
            Some("Allow Bash")
        );
        assert_eq!(told("Allow github create_issue").as_deref(), Some("Allow github create_issue"));
        assert_eq!(told("Tea or coffee? My password is x").as_deref(), Some("needs your answer"));
        // Review: a question may begin with the same word.
        assert_eq!(told("Allow me to use the key sk-live-123 to deploy?").as_deref(), Some("needs your answer"));
        assert_eq!(told("Allow me: sk-live-123").as_deref(), Some("Allow me"));
        assert_eq!(told("Allow Bash").as_deref(), Some("Allow Bash"));
        assert_eq!(told("The plan is ready for your answer").as_deref(), Some("needs your answer"));
        assert_eq!(notification(&on, &asking, true, None, asks, Some(Status::Asking), None), None, "seen");
        // Only the question: a program that rings or sends notices meanwhile keeps the limit.
        let notice = Some("a notice".to_string());
        assert_eq!(notification(&on, &asking, false, Some(Duration::from_secs(1)), notice, None, None), None);
        let off = Config { notifications: false, ..on.clone() };
        assert_eq!(notification(&off, &waiting, false, None, None, None, None), None);
        // FR-AG-15: the agent answered and its agents go on: a turn as any other; the last end is
        // told however soon, as nothing else will tell it.
        let soon = Some(Duration::from_secs(1));
        let working = tab(1, Status::Working);
        let agents = |n, since, said: Option<&str>| {
            let status = Some(if n == 0 { Status::TurnDone } else { Status::Working });
            notification(&on, &working, false, since, said.map(Into::into), status, Some(n))
        };
        assert_eq!(agents(2, None, None).as_deref(), Some("finished its turn, 2 agents still working"));
        assert_eq!(agents(1, None, None).as_deref(), Some("finished its turn, 1 agent still working"));
        assert_eq!(agents(1, None, Some("API error")).as_deref(), Some("API error, 1 agent still working"));
        assert_eq!(agents(1, soon, None), None);
        assert_eq!(agents(0, soon, None).as_deref(), Some("all its agents have finished"));
        assert_eq!(agents(0, soon, Some("API error")).as_deref(), Some("API error"));
    }

    #[test]
    fn a_status_is_told_before_the_list_of_tabs_has_it() {
        // FR-AG-5: on a busy Mac the window took the event first, and the end of a turn was lost.
        let on = Config::default();
        for was in [Status::Idle, Status::Working, Status::Asking] {
            let told = |now| notification(&on, &tab(1, was), false, None, None, Some(now), None);
            assert_eq!(told(Status::TurnDone).as_deref(), Some("finished its turn"), "{was:?}");
            assert_eq!(told(Status::Waiting).as_deref(), Some("waiting for input"), "{was:?}");
            assert_eq!(told(Status::Asking).as_deref(), Some("needs your answer"), "{was:?}");
        }
    }

    #[test]
    fn a_new_name_replaces_the_selected_title() {
        // FR-TAB-6: as in Finder, the old name is selected when renaming starts.
        let mut e = NameEdit::new(3, "zsh".into());
        assert!(e.selected);
        e.insert("b");
        e.insert("uild");
        assert_eq!((e.text.as_str(), e.selected), ("build", false));
        e.backspace();
        assert_eq!(e.text, "buil");
        let mut e = NameEdit::new(3, "zsh".into());
        e.backspace();
        assert_eq!(e.text, "", "Backspace on the selection clears it");
        let mut e = NameEdit::new(3, "zsh".into());
        e.deselect();
        e.insert("-2");
        assert_eq!(e.text, "zsh-2", "after an arrow key the text is kept and typing adds");
        let e = NameEdit::new(3, String::new());
        assert!(!e.selected, "nothing to select");
    }

    #[test]
    fn a_closing_window_gives_its_tabs_to_another_shown_named_one() {
        // FR-WIN-3, FR-WIN-4.
        let w = |wid, shown, window_id| WindowInfo { wid, shown, window_id };
        assert_eq!(close_target(&[w(0, true, 1), w(1, true, 2)], 0), Some((1, 2)));
        assert_eq!(close_target(&[w(0, true, 1), w(1, false, 2)], 0), None, "a hidden window does not take tabs");
        assert_eq!(close_target(&[w(0, true, 1), w(1, true, 0)], 0), None, "nor one fermad has not named yet");
        assert_eq!(close_target(&[w(0, true, 1)], 0), None, "the last window only hides");
        assert_eq!(close_target(&[w(0, true, 1), w(1, false, 2), w(2, true, 3)], 0), Some((2, 3)));
    }

    #[test]
    fn the_menu_of_a_tab_holds_only_what_applies() {
        // FR-TAB-16.
        let t = |id: u32| Tab { id, cwd: "/tmp".into(), status: Status::Idle, ..Tab::default() };
        let names = |tabs: &[Tab], id: u32| -> Vec<&'static str> {
            tab_menu(tabs, id, Home::Ordinary).iter().map(|i| i.map_or("—", |i| i.1)).collect()
        };
        assert_eq!(
            names(&[t(1), t(2)], 2),
            [
                "Pin Tab",
                "Rename…",
                "Mute Tab",
                "—",
                "Save History to File…",
                "Show Folder in Finder",
                "Copy Folder Path",
                "—",
                "Move Tab to New Window",
                "Keep Tab in Background",
                "—",
                "Close Other Tabs",
                "Close Tab"
            ]
        );
        // Alone, pinned, muted and asleep, its folder not known: no empty group, no double line.
        let alone = Tab { pinned: true, muted: true, asleep: true, cwd: String::new(), ..t(1) };
        assert_eq!(
            names(&[alone], 1),
            [
                "Unpin Tab",
                "Rename…",
                "Unmute Tab",
                "—",
                "Restart Tab Command",
                "Save History to File…",
                "—",
                "Close Tab"
            ]
        );
        // Only pinned tabs beside it: Close Other Tabs would close nothing.
        let pinned = Tab { pinned: true, ..t(1) };
        assert!(!names(&[pinned.clone(), t(2)], 2).contains(&"Close Other Tabs"));
        assert!(names(&[pinned, t(2)], 1).contains(&"Close Other Tabs"));
        let ended = Tab { status: Status::Exited, exit_code: 3, ..t(1) };
        let menu = names(std::slice::from_ref(&ended), 1);
        assert!(menu.contains(&"Restart Tab Command") && !menu.contains(&"Keep Tab in Background"));
        // FR-AG-11: before the command that begins anew; also in a shell, which does not rest.
        let cut = Tab { resumable: true, ..ended };
        let menu = names(std::slice::from_ref(&cut), 1);
        let at = menu.iter().position(|n| *n == "Continue Conversation").unwrap();
        assert_eq!(menu[at + 1], "Restart Tab Command");
        assert!(names(&[Tab { resumable: true, ..t(1) }], 1).contains(&"Continue Conversation"));
        assert!(tab_menu(&[t(1)], 9, Home::Ordinary).is_empty(), "a tab that closed while the button was down");
        // Every act has its own number in the menu.
        for (i, a) in TabAct::ALL.iter().enumerate() {
            assert_eq!(TabAct::ALL.iter().position(|b| b == a), Some(i));
        }
    }

    #[test]
    fn a_pinned_tab_tells_what_closing_it_deletes() {
        // FR-TAB-15, D-2.
        let (title, text) = close_pinned_text("api", "", 14_032);
        assert_eq!(title, "Close pinned tab “api”?");
        assert_eq!(text, "Its saved history (14,032 lines) will be deleted.");
        let (title, text) = close_pinned_text(&"я".repeat(80), "vim", 1);
        assert_eq!(title, format!("Close pinned tab “{}…”?", "я".repeat(60)));
        assert!(text.starts_with("“vim” is still running in it and stops.") && text.contains("(1 line)"), "{text}");
        for (n, want) in [(0, "0 lines"), (999, "999 lines"), (1000, "1,000 lines"), (43_944_093, "43,944,093 lines")] {
            assert_eq!(lines_text(n), want);
        }
    }

    #[test]
    fn room_on_disk_is_told_in_round_numbers() {
        // FR-HIS-9: Settings → History and the card of the limit.
        let mb = 1u64 << 20;
        for (bytes, want) in [
            (0, "0 MB"),
            (3000, "under 1 MB"),
            (412 * mb, "412 MB"),
            (1023 * mb, "1023 MB"),
            (1024 * mb, "1 GB"),
            (9 * 1024 * mb, "9 GB"),
            (1536 * mb, "1.5 GB"),
        ] {
            assert_eq!(room_text(bytes), want, "{bytes}");
        }
    }

    #[test]
    fn the_places_of_windows_and_the_marks_of_pinned_tabs_arrive() {
        // FR-TAB-15.
        let mut s = Shared::default();
        let mut l = ferma_proto::ListBuf::default();
        let place = Frame { x: 1, y: 2, w: 3, h: 4 };
        l.push_frame(7, &place);
        apply(&mut s, Msg::WindowPlaces { own: place, others: l.as_list(), quick: true });
        assert!(s.quick_tabs, "FR-TAB-19: fermad keeps tabs of the quick terminal");
        assert_eq!(s.places, Some((place, vec![(7, place)])));
        let mut tabs = ferma_proto::ListBuf::default();
        tabs.push_session(&ferma_proto::SessionInfo { id: 1, pinned: true, asleep: true, ..Default::default() });
        apply(&mut s, Msg::WindowState { window: 1, active: 1, unclaimed: 0, tabs: tabs.as_list() });
        assert!(s.tabs[0].pinned && s.tabs[0].asleep);
    }

    #[test]
    fn only_smaller_total_limits_ask_before_saving() {
        // FR-HIS-3.
        let old = Config::default();
        assert!(!smaller_history(&old, &old, false));
        let bigger = Config { warm_total_bytes: old.warm_total_bytes * 2, ..old.clone() };
        assert!(!smaller_history(&old, &bigger, false));
        assert!(smaller_history(&old, &Config { warm_total_bytes: old.warm_total_bytes / 2, ..old.clone() }, false));
        assert!(smaller_history(&old, &Config { cold_total_bytes: old.cold_total_bytes / 2, ..old.clone() }, false));
        // FR-HIS-9: the limit of one tab holds for the pinned ones at once; without any, for
        // new tabs only.
        let one = Config { cold_bytes: old.cold_bytes / 2, ..old.clone() };
        assert!(smaller_history(&old, &one, true) && !smaller_history(&old, &one, false));
    }
}
