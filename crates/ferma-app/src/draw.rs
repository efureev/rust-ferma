//! Builds a frame from the mirror of the active session: tab bar, cells,
//! selection, cursor and IME text. No AppKit here, so frames can be rendered
//! offscreen in tests and examples.

use ferma_core::{Attrs, CellKind, CursorShape, RowFlags, UnderlineStyle};
use ferma_proto::{Mirror, Status};
use ferma_render::{BOLD, ITALIC, Renderer, Rgba, Underline};

use crate::theme::Theme;

/// Window geometry in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub pad: f32,
    pub bar_h: f32,
    /// FR-WIN-6: the session line under the grid; 0 when it is off.
    pub line_h: f32,
    pub cell_w: f32,
    pub cell_h: f32,
    pub cols: usize,
    pub rows: usize,
}

impl Layout {
    pub fn new(width: f32, height: f32, cell: (f32, f32), scale: f32) -> Layout {
        Layout::with_line(width, height, cell, scale, false)
    }

    /// With the session line under the grid (FR-WIN-6) when `line`.
    pub fn with_line(width: f32, height: f32, cell: (f32, f32), scale: f32, line: bool) -> Layout {
        let pad = (6.0 * scale).round();
        // ADR-0020: the tab bar is the title bar, its height the same at any font size.
        let bar_h = (crate::tabbar::BAR as f32 * scale).round();
        let line_h = if line { (cell.1 + 8.0 * scale).round() } else { 0.0 };
        // fermad keeps screens within 1000 x 500 (ferma_proto MAX_COLS/MAX_ROWS); a
        // larger window would ask for a size it never gets, frame after frame.
        let cols = (((width - 2.0 * pad) / cell.0).floor() as usize).clamp(2, ferma_proto::screen::MAX_COLS as usize);
        let rows = (((height - bar_h - line_h - 2.0 * pad) / cell.1).floor() as usize)
            .clamp(1, ferma_proto::screen::MAX_ROWS as usize);
        Layout { width, height, pad, bar_h, line_h, cell_w: cell.0, cell_h: cell.1, cols, rows }
    }

    pub fn grid_origin(&self) -> (f32, f32) {
        (self.pad, self.bar_h + self.pad)
    }

    /// FR-WIN-6: where the session line starts, in pixels from the top.
    pub fn line_top(&self) -> f32 {
        self.height - self.line_h
    }

    /// Cell under a point in pixels (clamped to the grid); None above the grid.
    pub fn cell_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let (ox, oy) = self.grid_origin();
        if y < self.bar_h {
            return None;
        }
        let col = ((x - ox) / self.cell_w).floor().max(0.0) as usize;
        let row = ((y - oy) / self.cell_h).floor().max(0.0) as usize;
        Some((col.min(self.cols - 1), row.min(self.rows - 1)))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub id: u32,
    pub title: String,
    pub status: Status,
    pub exit_code: i32,
    pub activity: bool,
    pub attention: bool,
    /// FR-AG-10: no notifications, not counted on the Dock; 🔕 beside the title.
    pub muted: bool,
    /// FR-TAB-15: pinned: first in the bar, a pin in place of the close button.
    pub pinned: bool,
    /// FR-SES-12: a pinned tab without a program.
    pub asleep: bool,
    /// FR-AG-11: a conversation with an agent was cut short there and can go on now.
    pub resumable: bool,
    /// The session's process and the folder it reported, where paths of its output start
    /// from (FR-IN-11).
    pub pid: i32,
    pub cwd: String,
    /// When the session started (Unix seconds), for the overview (FR-TAB-12).
    pub started_unix: u64,
    /// FR-WIN-6: the git branch of `cwd`, the command running (its name and when it started)
    /// and the last one that ended (name, exit code, ms).
    pub branch: String,
    pub running: Option<(String, std::time::Instant)>,
    pub last: Option<(String, i32, u32)>,
    /// FR-TAB-17: how far its program says it is: the strip at the bottom of the tab.
    pub progress: ferma_proto::Progress,
    /// FR-AG-1: what its agent asks while it stands still for the answer; empty otherwise.
    pub asks: String,
    /// FR-TAB-18: the agent in the foreground: its sign before the title.
    pub agent: Option<ferma_proto::Agent>,
    /// FR-AG-12: what its agent is doing, empty when nothing; when that call started, None once
    /// it has ended.
    pub doing: String,
    /// FR-TAB-5: the title its agent gives it when the user named the tab; empty otherwise.
    pub topic: String,
    pub doing_since: Option<std::time::Instant>,
    /// FR-AG-13: what its agent tells of itself: model and effort ("" when not told), how full its
    /// context is, in percent.
    pub model: String,
    pub effort: String,
    pub context: Option<u8>,
}

/// Where a tab is in the bar, for mouse hits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabHit {
    pub id: u32,
    /// Position of the tab in the whole list (the bar may be scrolled).
    pub index: usize,
    pub x0: f32,
    pub x1: f32,
    pub close_x0: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMode {
    Char,
    Word,
    Line,
}

/// A selection in absolute rows (it survives scrolling and new output).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (u64, usize),
    pub head: (u64, usize),
    pub rect: bool,
    pub mode: SelectMode,
    /// What the press took: a cell, a word or a line, its first and last cells. It stays in the
    /// selection whichever way the drag goes.
    pub from: CellSpan,
}

impl Selection {
    /// `a` to `b`, taken by one press.
    pub fn new(a: (u64, usize), b: (u64, usize), mode: SelectMode) -> Selection {
        Selection { anchor: a, head: b, rect: false, mode, from: (a, b) }
    }

    /// FR-IN-8: a drag to `to`, a cell, or the word or the line there: after a double or triple
    /// click it goes by words or lines, forwards and back.
    pub fn drag(&mut self, to: CellSpan) {
        if to.0 < self.from.0 {
            (self.anchor, self.head) = (self.from.1, to.0);
        } else {
            (self.anchor, self.head) = (self.from.0, to.1.max(self.from.1));
        }
    }

    pub fn ordered(&self) -> ((u64, usize), (u64, usize)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    /// Some cell of `row` is selected (or may be: a rectangle's columns are not looked at).
    pub fn touches_row(&self, row: u64) -> bool {
        let (a, b) = self.ordered();
        row >= a.0 && row <= b.0
    }

    pub fn contains(&self, row: u64, col: usize) -> bool {
        let (a, b) = self.ordered();
        if row < a.0 || row > b.0 {
            return false;
        }
        if self.rect {
            let (l, r) = (self.anchor.1.min(self.head.1), self.anchor.1.max(self.head.1));
            return col >= l && col <= r;
        }
        (row > a.0 || col >= a.1) && (row < b.0 || col <= b.1)
    }
}

pub struct Frame<'a> {
    pub mirror: &'a Mirror,
    pub theme: &'a Theme,
    pub layout: Layout,
    pub selection: Option<Selection>,
    pub focused: bool,
    pub cursor_on: bool,
    /// IME composition shown at the cursor.
    pub marked: &'a str,
    /// FR-IN-10, FR-IN-11: the link under the pointer while Cmd is held, from its first to
    /// its last cell (absolute row, column); it is underlined.
    pub link: Option<CellSpan>,
    /// FR-HIS-6: the find bar, when open, and the matches on the screen.
    pub find: Option<FindBar<'a>>,
}

/// FR-HIS-6: what the find bar shows.
#[derive(Clone, Copy, Debug)]
pub struct FindBar<'a> {
    pub text: &'a str,
    /// IME composition after the text.
    pub marked: &'a str,
    pub focused: bool,
    /// "3 of 120", "No matches".
    pub label: &'a str,
    /// Matches on the screen by row (`crate::find::visible`).
    pub spans: &'a [crate::find::Span],
}

/// Where the find bar is in the top row of a grid of `cols` cells: its first column and
/// the columns of its buttons (previous match, next, close); None in a window too narrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindLayout {
    pub x0: usize,
    pub up: usize,
    pub down: usize,
    pub close: usize,
}

pub fn find_layout(cols: usize) -> Option<FindLayout> {
    // Narrower than this the bar does not fit: it is not drawn and takes no clicks.
    if cols < 24 {
        return None;
    }
    let w = cols.min(48);
    Some(FindLayout { x0: cols - w, up: cols - 6, down: cols - 4, close: cols - 2 })
}

/// FR-TAB-13: the sessions of hidden windows (kept in the background), at the right end
/// of the tab bar; a click lists them. A Core Animation layer of its own, its picture made
/// when the counts or the width change: no frame draws it (NFR-IDLE-3).
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub mark: &'static str,
    pub color: Rgba,
    pub text: String,
    /// Where in `text` the part about waiting sessions starts, drawn in their colour.
    pub waiting_from: Option<usize>,
}

impl Chip {
    /// None when nothing goes on in the background. The whole text when it takes at most a
    /// third of the bar (`avail` cells), else the number alone.
    pub fn new(background: usize, waiting: usize, working: usize, done: usize, avail: usize) -> Option<Chip> {
        if background == 0 {
            return None;
        }
        // The most urgent first: waiting for input, at work, done with a turn, at rest.
        let (mark, color) = if waiting > 0 {
            ("◆", WAITING)
        } else if working > 0 {
            ("●", WORKING)
        } else if done > 0 {
            ("✓", DONE)
        } else {
            ("○", IDLE)
        };
        let head = format!("{background} in background");
        let long = if waiting > 0 { format!("{head} · {waiting} waiting") } else { head.clone() };
        let (text, waiting_from) = if long.chars().count() + 4 <= avail / 3 {
            let from = (waiting > 0).then(|| head.chars().count() + 1);
            (long, from)
        } else {
            (background.to_string(), None)
        };
        Some(Chip { mark, color, text, waiting_from })
    }

    /// Cells it takes: a space, the mark, a space, the text, a space.
    pub fn cells(&self) -> usize {
        self.text.chars().count() + 4
    }

    /// Its characters in their colours, from the mark on: the text in `text`, the part about
    /// waiting sessions in their colour.
    pub fn chars(&self, text: Rgba) -> Vec<(char, Rgba)> {
        let mark = self.mark.chars().map(|c| (c, self.color));
        let rest = self
            .text
            .chars()
            .enumerate()
            .map(|(i, c)| (c, if self.waiting_from.is_some_and(|w| i >= w) { WAITING } else { text }));
        mark.chain([(' ', text)]).chain(rest).collect()
    }
}

const WORKING: Rgba = Rgba::rgb(0x61, 0xaf, 0xef);
const WAITING: Rgba = Rgba::rgb(0xff, 0x9e, 0x3d);
const IDLE: Rgba = Rgba::rgb(0x80, 0x80, 0x80);
const DONE: Rgba = Rgba::rgb(0x98, 0xc3, 0x79);

/// What a message at the bottom of the window offers to do (clear messages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerAction {
    /// fermad is gone: start it and connect again.
    StartFermad,
    /// History stays in memory after a disk failure: write to disk again.
    RetryDisk,
    /// The disk is full: System Settings, General, Storage.
    StorageSettings,
    /// The settings file has a problem: open it.
    OpenSettingsFile,
    /// Settings → Shell (FR-TAB-14: the folder of new tabs and windows).
    ShellSettings,
    /// Settings → Keyboard (FR-WIN-11: the shortcut of the quick terminal).
    KeyboardSettings,
    /// Settings → History (FR-HIS-9: the limits).
    HistorySettings,
    /// FR-HIS-9: Save History to File… of this tab, before its oldest lines go.
    SaveHistory(u32),
    /// FR-TAB-15: the tab just unpinned is pinned again.
    PinAgain(u32),
    /// A new release: download and install it (FR-UPD-1).
    Update,
    /// A new release: what changed since this one, in a window (FR-UPD-3).
    WhatsNew,
    /// A new release: say nothing about this version again.
    SkipUpdate,
    /// The update failed: the release page, to do it by hand.
    ReleasePage,
    /// FR-WIN-9, the first start: the palette of commands.
    Commands,
    /// FR-WIN-9, the first start: Install Agent Hooks… (FR-AG-3).
    AgentHooks,
    /// FR-AG-14: the reply that did not go to the agent, to the clipboard.
    CopyReply,
}

impl BannerAction {
    pub fn label(self) -> &'static str {
        match self {
            BannerAction::StartFermad => "Start fermad",
            BannerAction::RetryDisk => "Try the disk again",
            BannerAction::StorageSettings => "Storage…",
            BannerAction::OpenSettingsFile => "Open the file",
            BannerAction::ShellSettings | BannerAction::KeyboardSettings => "Settings…",
            BannerAction::HistorySettings => "History Settings…",
            BannerAction::SaveHistory(_) => "Save to File…",
            BannerAction::PinAgain(_) => "Pin Again",
            BannerAction::Update => "Update",
            BannerAction::WhatsNew => "What's New",
            BannerAction::SkipUpdate => "Skip This Version",
            BannerAction::ReleasePage => "Release Page",
            BannerAction::Commands => "Commands…",
            BannerAction::AgentHooks => "Install Agent Hooks…",
            BannerAction::CopyReply => "Copy Reply",
        }
    }
}

/// What a message is about: a newer message on the same topic replaces it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    /// Something to read once (a copy to the clipboard, an error): it goes by itself (or by
    /// its ×), and a message as important or more replaces it.
    Info,
    /// The connection to fermad.
    Connection,
    /// History that the disk did not take (NFR-REL-5).
    History,
    /// A history near its limit (FR-HIS-9): the disk works, the room ends.
    Limit,
    /// The settings file.
    Settings,
    /// A folder of one's own for new tabs or windows that did not open (FR-TAB-14): its own
    /// topic, so a settings file warning is neither replaced by it nor clears it.
    Folder,
    /// A program wrote to the clipboard (OSC 52): the user must see it, so it waits rather
    /// than goes when another message is in front.
    Clipboard,
    /// A new release of Ferma and its install (FR-UPD-1).
    Update,
    /// FR-AG-14: a reply from a notification that did not go to the agent.
    Reply,
    /// FR-WIN-9: the card of the first start; it stays until closed.
    Welcome,
    /// FR-WIN-11: the shortcut of the quick terminal, refused.
    Shortcut,
}

/// What kind of news a message is (ADR-0019): its colour, its icon, how long it stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Something broke and waits for a decision.
    Error,
    /// Something needs attention and waits for a decision.
    Warning,
    /// Something a program did that the user must know of (the clipboard).
    Security,
    /// Something offered (a new release).
    Offer,
    /// Something goes on (a download, a connection).
    Progress,
    /// Something done: goes by itself.
    Done,
    /// Something to read once: goes by itself.
    Info,
}

impl Kind {
    /// How long a message of this kind stays on its own; None: until it is answered.
    pub fn lasts(self) -> Option<std::time::Duration> {
        match self {
            Kind::Done => Some(std::time::Duration::from_millis(3500)),
            // NFR-SEC-3: a program's copy to the clipboard is told, then goes.
            Kind::Info | Kind::Security => Some(std::time::Duration::from_secs(6)),
            _ => None,
        }
    }
}

/// A message of the window, on a card over the terminal (ADR-0019): what happened (the
/// title), what it means (the text), and what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    pub title: String,
    pub text: String,
    /// What stood between the title and the text in the message (": " or "; ").
    pub sep: &'static str,
    pub actions: Vec<BannerAction>,
    pub topic: Topic,
    pub kind: Kind,
}

impl Banner {
    /// A message with nothing to do but read it (it goes by itself).
    pub fn text(text: impl Into<String>) -> Banner {
        let (title, text, sep) = split_message(&text.into());
        Banner { title, text, sep, actions: Vec::new(), topic: Topic::Info, kind: Kind::Info }
    }

    /// A message of `topic`: its kind follows from the topic and what it offers.
    pub fn with(topic: Topic, text: impl Into<String>, actions: &[BannerAction]) -> Banner {
        let kind = match topic {
            Topic::Info => Kind::Info,
            Topic::Connection if actions.is_empty() => Kind::Progress,
            Topic::Connection => Kind::Error,
            Topic::History | Topic::Limit | Topic::Settings | Topic::Folder | Topic::Reply | Topic::Shortcut => {
                Kind::Warning
            }
            Topic::Clipboard => Kind::Security,
            Topic::Update if actions.contains(&BannerAction::Update) => Kind::Offer,
            Topic::Update if actions.contains(&BannerAction::ReleasePage) => Kind::Error,
            Topic::Update => Kind::Progress,
            Topic::Welcome => Kind::Offer,
        };
        let (title, text, sep) = split_message(&text.into());
        Banner { title, text, sep, actions: actions.to_vec(), topic, kind }
    }

    /// A message whose title holds a name a user or a program gave: it is the title whole,
    /// whatever marks are in it.
    pub fn titled(topic: Topic, title: String, text: String, actions: &[BannerAction]) -> Banner {
        Banner { title, text, ..Banner::with(topic, "", actions) }
    }

    pub fn kind(mut self, kind: Kind) -> Banner {
        self.kind = kind;
        self
    }

    /// The whole message in one line: the title, then the text.
    pub fn whole(&self) -> String {
        if self.text.is_empty() { self.title.clone() } else { format!("{}{}{}", self.title, self.sep, self.text) }
    }
}

/// A message's title and text: up to its first ": " or "; " (what happened), and the rest
/// (what it means), as written (the card makes its first letter capital). One part when there
/// is no such break, or the title would be too long for a line.
pub fn split_message(m: &str) -> (String, String, &'static str) {
    let at = [": ", "; "].iter().filter_map(|s| m.find(s).map(|i| (i, *s))).min();
    match at {
        Some((i, sep)) if i > 0 && m[..i].chars().count() <= 60 => {
            (m[..i].to_string(), m[i + sep.len()..].to_string(), sep)
        }
        _ => (m.to_string(), String::new(), ""),
    }
}

/// The messages of a window: the one shown and those waiting behind it. A message that offers
/// something to do is not lost to a later one on another topic: it waits, and comes back when
/// the one in front is closed. Something to read once only shows when nothing else does.
#[derive(Debug, Default)]
pub struct Banners {
    shown: Option<Banner>,
    waiting: Vec<Banner>,
    /// Counts changes: the cards follow it (no work while it stays).
    version: u64,
}

impl Banners {
    pub fn shown(&self) -> Option<&Banner> {
        self.shown.as_ref()
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// The cards to show: the message in front, then up to two waiting ones, the most
    /// important first (they peek out under it).
    pub fn visible(&self) -> Vec<&Banner> {
        let mut rest: Vec<&Banner> = self.waiting.iter().collect();
        rest.sort_by_key(|b| b.kind);
        self.shown.iter().chain(rest.into_iter().take(2)).collect()
    }

    /// A message on `topic` is in front or waits.
    pub fn has(&self, topic: Topic) -> bool {
        self.shown.iter().chain(&self.waiting).any(|b| b.topic == topic)
    }

    /// `b` goes, shown or waiting (a message that went by itself).
    pub fn close_this(&mut self, b: &Banner) {
        if self.shown.as_ref() == Some(b) {
            self.close();
        } else if let Some(i) = self.waiting.iter().position(|w| w == b) {
            self.waiting.remove(i);
            self.version += 1;
        }
    }

    pub fn say(&mut self, b: Banner) {
        self.version += 1;
        let Some(cur) = &self.shown else {
            self.shown = Some(b);
            return;
        };
        // FR-WIN-9: the card of the first start gives way to any other message and comes back
        // after it (it stays until closed: what is read once would be lost behind it).
        if cur.topic == Topic::Welcome && b.topic != Topic::Welcome {
            // An older message on the new one's topic waits no longer (it would come back after).
            self.waiting.retain(|w| w.topic != b.topic);
            if let Some(card) = self.shown.replace(b) {
                self.waiting.insert(0, card);
            }
            return;
        }
        // A newer message on the same topic replaces the one in front; something to read once
        // gives way to anything as important or more (an error read once stays for a mere copy).
        let replaces = if cur.topic == Topic::Info { b.kind <= cur.kind } else { cur.topic == b.topic };
        if replaces {
            // Nor does an older one on its topic wait behind the one it replaces.
            self.waiting.retain(|w| w.topic != b.topic);
            self.shown = Some(b);
        } else if b.topic == Topic::Connection || b.kind < cur.kind {
            // Without fermad nothing else can be done: it goes in front, the rest waits; so
            // does anything more important than the message in front (ADR-0019). An older
            // message on its topic waits no longer.
            if let Some(cur) = self.shown.replace(b) {
                let topic = self.shown.as_ref().map(|s| s.topic);
                self.waiting.retain(|w| w.topic != cur.topic && Some(w.topic) != topic);
                // Something read once does not wait: the message that took its place says
                // what holds now ("connection lost" gives way to "connecting again…").
                if cur.topic != Topic::Info {
                    self.waiting.insert(0, cur);
                }
            }
        } else if b.topic != Topic::Info {
            self.waiting.retain(|w| w.topic != b.topic);
            self.waiting.push(b);
        }
    }

    /// The answer to what the user just asked for (FR-UPD-2) goes in front of anything but a
    /// lost connection, whatever its kind; the message it covers comes back after it.
    pub fn answer(&mut self, b: Banner) {
        if self.shown.as_ref().is_some_and(|cur| cur.topic == Topic::Connection) {
            self.say(b);
            return;
        }
        self.version += 1;
        self.waiting.retain(|w| w.topic != b.topic);
        let topic = b.topic;
        if let Some(cur) = self.shown.replace(b)
            && cur.topic != topic
            && (cur.topic != Topic::Info || cur.kind.lasts().is_none())
        {
            self.waiting.insert(0, cur);
        }
    }

    /// The message in front is closed (its ×, Cmd+., its button was used, it went by itself).
    pub fn close(&mut self) {
        self.version += 1;
        // The most important waiting one comes to the front; an answer that goes by itself
        // (FR-UPD-2) before it, or it would come out long after the question.
        let next = self.waiting.iter().enumerate().min_by_key(|(_, w)| (w.kind != Kind::Done, w.kind)).map(|(i, _)| i);
        self.shown = next.map(|i| self.waiting.remove(i));
    }

    /// Whatever is said about `topic` no longer holds (fermad is back, the settings are fine).
    pub fn clear(&mut self, topic: Topic) {
        self.version += 1;
        self.waiting.retain(|w| w.topic != topic);
        if self.shown.as_ref().is_some_and(|b| b.topic == topic) {
            self.close();
        }
    }
}

/// Cells from the first to the last, each as (absolute row, column).
pub type CellSpan = ((u64, usize), (u64, usize));

/// A command mark is drawn beside this row (FR-HIS-8): its command runs or has ended.
pub fn has_mark(flags: RowFlags) -> bool {
    flags.contains(RowFlags::PROMPT) && (flags.contains(RowFlags::DONE) || flags.contains(RowFlags::RUNNING))
}

/// FR-HIS-8: a thin mark in the left padding beside each prompt row of a command: green
/// when it ended well, red when it failed, grey while it runs.
fn draw_marks(r: &mut Renderer, f: &Frame<'_>) {
    let l = f.layout;
    let m = f.mirror;
    let (ox, oy) = l.grid_origin();
    let w = (ox * 0.4).round().max(2.0);
    let x = ((ox - w) / 2.0).round();
    for y in 0..m.rows.min(l.rows) {
        let flags = m.row_flags(y);
        // A prompt still waiting for a command has no mark: there is nothing to tell yet.
        let color = if !flags.contains(RowFlags::PROMPT) {
            continue;
        } else if flags.contains(RowFlags::FAILED) {
            Rgba::rgb(0xe0, 0x6c, 0x75)
        } else if flags.contains(RowFlags::DONE) {
            DONE
        } else if flags.contains(RowFlags::RUNNING) {
            IDLE
        } else {
            continue;
        };
        let top = oy + y as f32 * l.cell_h;
        r.fill_px(x, (top + l.cell_h * 0.15).round(), w, (l.cell_h * 0.7).round(), color);
    }
}

/// Draws a whole frame; `hits` gets where the tabs are (reused between frames).
/// What the cursor picture shows: made again only when any of this changes.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorKey {
    pub text: String,
    /// The font variant of the letter.
    pub variant: u8,
    pub w: usize,
    pub h: usize,
    pub bg: [u8; 4],
    pub fg: [u8; 4],
}

/// The cursor for its layer: the picture and its top left corner in layout pixels.
pub struct CursorSpot {
    pub key: CursorKey,
    pub x: f32,
    pub y: f32,
}

/// Where and what the cursor is, as draw::draw would paint a focused one; None when
/// it is not on screen.
pub fn cursor_spot(m: &Mirror, l: &Layout, t: &Theme) -> Option<CursorSpot> {
    let c = m.cursor;
    if !c.visible || c.y >= m.rows || c.x >= m.cols {
        return None;
    }
    let (ox, oy) = l.grid_origin();
    let (x, y) = (ox + c.x as f32 * l.cell_w, oy + c.y as f32 * l.cell_h);
    let cell = m.row(c.y)[c.x];
    let wide = if cell.kind() == CellKind::Wide { 2.0 } else { 1.0 };
    let thick = (l.cell_w / 8.0).ceil().max(1.0);
    let px = |v: f32| v.round().max(1.0) as usize;
    let (dx, dy, w, h, text) = match c.shape {
        CursorShape::Block => {
            let mut text = String::new();
            if !cell.is_empty() {
                m.text(cell, &mut text);
            }
            (0.0, 0.0, l.cell_w * wide, l.cell_h, text)
        }
        CursorShape::Bar => (0.0, 0.0, thick * 2.0, l.cell_h, String::new()),
        CursorShape::Underline => (0.0, l.cell_h - thick * 2.0, l.cell_w * wide, thick * 2.0, String::new()),
    };
    Some(CursorSpot {
        key: CursorKey {
            variant: if text.is_empty() { 0 } else { variant(&m.style(cell)) },
            text,
            w: px(w),
            h: px(h),
            bg: t.cursor.0,
            fg: t.background.0,
        },
        x: x + dx,
        y: y + dy,
    })
}

pub fn draw(r: &mut Renderer, f: &Frame<'_>) {
    let l = f.layout;
    let t = f.theme;
    let m = f.mirror;
    r.begin(l.width, l.height, t.background);
    // ADR-0020: the tab bar is layers of its own over the frame; the frame leaves its place.
    draw_marks(r, f);
    // FR-WIN-6: the ground of the session line and a hairline over it; its text is on layers
    // of its own (ADR-0018), so a change of it draws no frame.
    if l.line_h > 0.0 {
        let top = l.line_top();
        r.fill_px(0.0, top, l.width, l.line_h, t.bar);
        r.fill_px(0.0, top, l.width, (l.pad / 6.0).round().max(1.0), t.rule);
    }
    let (ox, oy) = l.grid_origin();
    r.set_origin(ox, oy);
    let mut text = String::new();
    let rows = m.rows.min(l.rows);
    let cols = m.cols.min(l.cols);
    // FR-HIS-6: the cells under the find bar are not drawn (it is drawn over them).
    let bar_x0 = f.find.and_then(|_| find_layout(l.cols)).map_or(usize::MAX, |b| b.x0);
    let spans = f.find.map_or(&[][..], |b| b.spans);
    let composed = composition(f.marked, m.cursor.x, cols).filter(|_| m.cursor.y < rows);
    // The letter under a solid block is drawn with the block, in the colour of the ground; its
    // own would stand out around it.
    let c = m.cursor;
    let block = c.visible && f.cursor_on && f.focused && composed.is_none() && c.shape == CursorShape::Block;
    for y in 0..rows {
        // Columns whose text the composition covers, and the one the block does.
        let hidden = composed.as_ref().filter(|_| y == c.y).map_or(0..0, |s| s.from..s.to);
        let under = if block && y == c.y { c.x } else { usize::MAX };
        let abs = m.abs_row(y);
        let row = m.row(y);
        // In the top row the cells under the find bar are not drawn, nor a wide character whose
        // second half would be under it.
        let cols = if y == 0 {
            let c = cols.min(bar_x0);
            if c > 0 && c < cols && row[c - 1].kind() == CellKind::Wide { c - 1 } else { c }
        } else {
            cols
        };
        // Matches on this row: a binary search, then a look at a few spans per cell. A row
        // without matches (every row while the find bar is closed) is drawn as before it.
        let found = if spans.is_empty() {
            spans
        } else {
            &spans[spans.partition_point(|s| s.y < y)..spans.partition_point(|s| s.y <= y)]
        };
        // The row's spans are in order and apart, and the cells are asked left to right (each
        // twice): a cursor over them, not a look through all of them for each cell.
        let next = std::cell::Cell::new(0usize);
        let found_at = |x: usize| {
            let mut i = next.get();
            while i < found.len() && found[i].to <= x {
                i += 1;
            }
            next.set(i);
            found.get(i).filter(|s| s.from <= x).map(|s| s.current)
        };
        let ground = |x: usize| {
            let (_, bg) = t.cell_colors(&m.style(row[x]));
            if f.selection.is_some_and(|s| s.contains(abs, x)) { t.selection } else { bg }
        };
        // A row with matches and no selection: its backgrounds as without them, then a fill per
        // span over them (fills are drawn in order). With a selection, cell by cell: the selection
        // stays on top of a match.
        let selected = f.selection.is_some_and(|s| s.touches_row(abs));
        if found.is_empty() || !selected {
            backgrounds(r, y, cols, ground, t.background);
            for s in found {
                let to = s.to.min(cols);
                if s.from < to {
                    r.fill_cells(s.from, y, to - s.from, if s.current { t.found_current } else { t.found });
                }
            }
        } else {
            let marked = |x: usize| match found_at(x) {
                _ if f.selection.is_some_and(|s| s.contains(abs, x)) => t.selection,
                Some(true) => t.found_current,
                Some(false) => t.found,
                None => ground(x),
            };
            backgrounds(r, y, cols, marked, t.background);
        }
        let marking = !found.is_empty();
        // The text; the current match's cells take its colour. Rows without it, the cursor or a
        // composition (all but one or two) go through a loop with no look at any of them: two
        // comparisons a cell made a frame of text a third longer.
        let current: Option<(usize, usize)> =
            if marking { found.iter().find(|s| s.current).map(|s| (s.from, s.to)) } else { None };
        let mut cell_text = |r: &mut Renderer, x: usize, cell: ferma_core::Cell, in_current: bool, letter: bool| {
            let st = m.style(cell);
            let (fg, _) = t.cell_colors(&st);
            let fg = if in_current { t.found_text } else { fg };
            if letter && !cell.is_empty() {
                text.clear();
                m.text(cell, &mut text);
                r.text(x, y, &text, variant(&st), fg);
            }
            let width = if cell.kind() == CellKind::Wide { 2 } else { 1 };
            let shape = match st.attrs.underline() {
                // A link of the program (OSC 8) without an underline of its own.
                UnderlineStyle::None => m.link(cell).map(|_| Underline::Single),
                UnderlineStyle::Single => Some(Underline::Single),
                UnderlineStyle::Double => Some(Underline::Double),
                UnderlineStyle::Curly => Some(Underline::Curly),
                UnderlineStyle::Dotted => Some(Underline::Dotted),
                UnderlineStyle::Dashed => Some(Underline::Dashed),
            };
            if let Some(shape) = shape {
                r.underline_cells(x, y, width, shape, t.underline_color(&st, fg));
            }
            if st.attrs.contains(Attrs::STRIKE) {
                r.line_cells(x, y, width, true, fg);
            }
        };
        if current.is_none() && hidden.is_empty() && under == usize::MAX {
            for (x, &cell) in row.iter().enumerate().take(cols) {
                if cell.kind() != CellKind::WideTail {
                    cell_text(r, x, cell, false, true);
                }
            }
        } else {
            for (x, &cell) in row.iter().enumerate().take(cols) {
                let end = x + if cell.kind() == CellKind::Wide { 2 } else { 1 };
                if cell.kind() != CellKind::WideTail && !(x < hidden.end && end > hidden.start) {
                    cell_text(r, x, cell, current.is_some_and(|(a, b)| x >= a && x < b), x != under);
                }
            }
        }
        // FR-IN-11: the link under the pointer while Cmd is held; rows without it pay one check.
        if let Some((a, b)) = f.link
            && abs >= a.0
            && abs <= b.0
        {
            let (from, to) = (if abs == a.0 { a.1 } else { 0 }, if abs == b.0 { b.1 + 1 } else { cols });
            for (x, &cell) in row.iter().enumerate().take(to.min(cols)).skip(from) {
                let st = m.style(cell);
                if cell.kind() == CellKind::WideTail
                    || hidden.contains(&x)
                    || st.attrs.underline() != UnderlineStyle::None
                    || m.link(cell).is_some()
                {
                    continue;
                }
                let (fg, _) = t.cell_colors(&st);
                let width = if cell.kind() == CellKind::Wide { 2 } else { 1 };
                r.line_cells(x, y, width, false, t.underline_color(&st, fg));
            }
        }
    }
    // Cursor.
    let under_bar = c.y == 0 && c.x >= bar_x0;
    if c.visible && f.cursor_on && c.y < rows && c.x < cols && !under_bar && composed.is_none() {
        let (x, y) = (ox + c.x as f32 * l.cell_w, oy + c.y as f32 * l.cell_h);
        let cell = m.row(c.y)[c.x];
        let wide = if cell.kind() == CellKind::Wide { 2.0 } else { 1.0 };
        let w = l.cell_w * wide;
        let thick = (l.cell_w / 8.0).ceil().max(1.0);
        if !f.focused {
            r.overlay_px(x, y, w, thick, t.cursor);
            r.overlay_px(x, y + l.cell_h - thick, w, thick, t.cursor);
            r.overlay_px(x, y, thick, l.cell_h, t.cursor);
            r.overlay_px(x + w - thick, y, thick, l.cell_h, t.cursor);
        } else {
            match c.shape {
                CursorShape::Block => {
                    r.fill_px(x, y, w, l.cell_h, t.cursor);
                    if !cell.is_empty() {
                        text.clear();
                        m.text(cell, &mut text);
                        r.text(c.x, c.y, &text, variant(&m.style(cell)), t.background);
                    }
                }
                CursorShape::Bar => r.overlay_px(x, y, thick * 2.0, l.cell_h, t.cursor),
                CursorShape::Underline => r.overlay_px(x, y + l.cell_h - thick * 2.0, w, thick * 2.0, t.cursor),
            }
        }
    }
    // IME composition over the cursor (FR-IN-3), in place of the text there.
    if let Some(at) = composed {
        r.fill_cells(at.from, c.y, at.to - at.from, t.background);
        let mut x = at.from;
        let mut b = [0u8; 4];
        for (ch, w) in f.marked[at.skip..].chars().map(|ch| (ch, marked_width(ch))) {
            r.text(x, c.y, ch.encode_utf8(&mut b), 0, t.foreground);
            x += w;
        }
        r.line_cells(at.from, c.y, at.to - at.from, false, t.foreground);
        // What is typed next goes after it.
        let thick = (l.cell_w / 8.0).ceil().max(1.0) * 2.0;
        let end = (at.to as f32 * l.cell_w).min(cols as f32 * l.cell_w - thick);
        r.overlay_px(ox + end, oy + c.y as f32 * l.cell_h, thick, l.cell_h, t.cursor);
    }
    if let Some(bar) = f.find {
        draw_find_bar(r, f, &bar);
    }
}

/// The font variant of a cell.
fn variant(st: &ferma_core::Style) -> u8 {
    let bold = if st.attrs.contains(Attrs::BOLD) { BOLD } else { 0 };
    bold | if st.attrs.contains(Attrs::ITALIC) { ITALIC } else { 0 }
}

/// Columns a character of an IME composition takes.
fn marked_width(c: char) -> usize {
    use unicode_width::UnicodeWidthChar;
    c.width().unwrap_or(1).max(1)
}

/// Where an IME composition stands in the cursor's row.
struct Composition {
    from: usize,
    to: usize,
    /// The byte of it that is shown first.
    skip: usize,
}

/// FR-IN-3: from the cursor on; near the right edge moved left so that all of it shows, and of
/// one longer than the row its end, where the typing goes on.
fn composition(marked: &str, x: usize, cols: usize) -> Option<Composition> {
    let mut n: usize = marked.chars().map(marked_width).sum();
    let mut skip = 0;
    for c in marked.chars() {
        if n <= cols {
            break;
        }
        n -= marked_width(c);
        skip += c.len_utf8();
    }
    let from = x.min(cols.saturating_sub(n));
    (n > 0).then_some(Composition { from, to: from + n, skip })
}

/// The frame, drawn again when the glyph atlas started over in the middle of it: what was queued
/// before points at old places. Each time the atlas is twice as large.
pub fn paint(r: &mut Renderer, f: &Frame<'_>) {
    for _ in 0..4 {
        draw(r, f);
        if !r.take_atlas_reset() {
            break;
        }
    }
}

/// Cell backgrounds of row `y` as runs of one colour; `ground` (the window's) is not drawn.
#[inline]
fn backgrounds(r: &mut Renderer, y: usize, cols: usize, bg_at: impl Fn(usize) -> Rgba, ground: Rgba) {
    let mut x = 0;
    while x < cols {
        let bg = bg_at(x);
        let start = x;
        while x < cols && bg_at(x) == bg {
            x += 1;
        }
        if bg != ground {
            r.fill_cells(start, y, x - start, bg);
        }
    }
}

/// FR-HIS-6: the find bar in the top right of the grid: the query (a bar cursor while typing
/// goes into it), what was found, and the buttons previous, next and close.
fn draw_find_bar(r: &mut Renderer, f: &Frame<'_>, bar: &FindBar<'_>) {
    let t = f.theme;
    let cols = f.layout.cols;
    let Some(at) = find_layout(cols) else { return };
    r.fill_cells(at.x0, 0, cols - at.x0, t.bar_active);
    // A line down its left edge, as between tabs.
    let (ox, oy) = f.layout.grid_origin();
    r.fill_px(ox + at.x0 as f32 * f.layout.cell_w, oy, 1.0, f.layout.cell_h, t.bar_dim);
    let mut b = [0u8; 4];
    for (x, mark) in [(at.up, "↑"), (at.down, "↓"), (at.close, "×")] {
        r.text(x, 0, mark, 0, t.bar_text);
    }
    // The label from the right, when the query keeps 8 cells; the query takes what is left.
    let first = at.x0 + 1;
    let label_w = bar.label.chars().count();
    let label_x = at.up.saturating_sub(1 + label_w);
    let with_label = label_x >= first + 8;
    if with_label {
        for (i, ch) in bar.label.chars().enumerate() {
            r.text(label_x + i, 0, ch.encode_utf8(&mut b), 0, t.bar_dim);
        }
    }
    let end = if with_label { label_x - 1 } else { at.up - 1 };
    let room = end.saturating_sub(first);
    // Drawn character by character, wide ones in two cells: no strings built per frame.
    let typed = || bar.text.chars().chain(bar.marked.chars());
    let n_text = bar.text.chars().count();
    // Cells as the terminal prints them: after a zero-width joiner a character joins the one before.
    let widths = || {
        let mut join = false;
        typed().map(move |ch| {
            let w = if join { 0 } else { ferma_core::find::cells(ch) as usize };
            join = ch == '\u{200D}';
            (ch, w)
        })
    };
    let total: usize = widths().map(|(_, w)| w).sum();
    if total == 0 {
        if bar.focused {
            for (i, ch) in "Find in history".chars().take(room.saturating_sub(1)).enumerate() {
                r.text(first + 1 + i, 0, ch.encode_utf8(&mut b), 0, t.bar_dim);
            }
            r.text(first, 0, "▏", 0, t.cursor);
        }
        return;
    }
    // The end of a long query shows, as in a text field: the cells before it are skipped.
    let mut skip = (total + 1).saturating_sub(room);
    let mut x = first;
    for (i, (ch, w)) in widths().enumerate() {
        if skip > 0 {
            skip = skip.saturating_sub(w);
            continue;
        }
        if w == 0 {
            continue;
        }
        if x + w > end {
            break;
        }
        r.text(x, 0, ch.encode_utf8(&mut b), 0, t.bar_text);
        // IME composition, underlined.
        if i >= n_text {
            r.line_cells(x, 0, w, false, t.bar_text);
        }
        x += w;
    }
    if bar.focused && x < end {
        r.text(x, 0, "▏", 0, t.cursor);
    }
}

/// The first and the last column of the character at column `x` of view row `y`: a wide one is
/// selected whole.
pub fn char_at(m: &Mirror, y: usize, x: usize) -> (usize, usize) {
    let kind = |x: usize| (y < m.rows).then(|| m.row(y).get(x).map(|c| c.kind())).flatten();
    let from = if x > 0 && kind(x) == Some(CellKind::WideTail) { x - 1 } else { x };
    (from, from + usize::from(kind(from) == Some(CellKind::Wide)))
}

/// Word boundaries around a column (double click, FR-IN-8).
pub fn word_at(m: &Mirror, y: usize, x: usize) -> (usize, usize) {
    if y >= m.rows || m.cols == 0 {
        return (x, x);
    }
    let row = m.row(y);
    let tail = |i: usize| i > 0 && row.get(i).is_some_and(|c| c.kind() == CellKind::WideTail);
    // The right half of a wide character is what its left half is.
    let is_word = |i: usize| {
        let mut s = String::new();
        m.text(row[if tail(i) { i - 1 } else { i }], &mut s);
        s.chars().next().is_some_and(|ch| ch.is_alphanumeric() || "_-./~:@%+".contains(ch))
    };
    if x >= row.len() {
        return (x, x);
    }
    let mut a = if tail(x) { x - 1 } else { x };
    let mut b = if tail(a + 1) { a + 1 } else { a };
    if !is_word(x) {
        return (a, b);
    }
    while a > 0 && is_word(a - 1) {
        a -= 1;
    }
    while b + 1 < row.len() && is_word(b + 1) {
        b += 1;
    }
    (a, b)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_chip_says_what_goes_on_in_the_background_and_fits_the_bar() {
        // FR-TAB-13.
        assert_eq!(Chip::new(0, 0, 0, 0, 200), None, "nothing in the background: no chip");
        let wide = Chip::new(3, 1, 2, 0, 200).unwrap();
        assert_eq!((wide.mark, wide.text.as_str()), ("◆", "3 in background · 1 waiting"));
        assert_eq!(wide.waiting_from, Some("3 in background".chars().count() + 1));
        assert_eq!(wide.color, WAITING);
        let working = Chip::new(2, 0, 2, 1, 200).unwrap();
        assert_eq!((working.mark, working.text.as_str(), working.waiting_from), ("●", "2 in background", None));
        let idle = Chip::new(1, 0, 0, 0, 200).unwrap();
        assert_eq!(idle.mark, "○");
        assert_eq!(Chip::new(2, 0, 0, 1, 200).unwrap().mark, "✓", "a turn done comes before rest");
        let narrow = Chip::new(3, 1, 0, 0, 60).unwrap();
        assert_eq!((narrow.text.as_str(), narrow.waiting_from), ("3", None), "a narrow bar: the number alone");
        assert!(wide.cells() <= 200 / 3);
        // The whole text when it takes at most a third of the bar, to the cell.
        let fits = "3 in background · 1 waiting".chars().count() + 4;
        assert_eq!(Chip::new(3, 1, 0, 0, fits * 3).unwrap().text, "3 in background · 1 waiting");
        assert_eq!(Chip::new(3, 1, 0, 0, fits * 3 - 1).unwrap().text, "3");
    }

    use super::*;

    fn mirror_of(bytes: &[u8], cols: usize, rows: usize) -> Mirror {
        use ferma_core::{Config as TermConfig, NoScrollback, Terminal};
        use ferma_proto::{FrameReader, Msg, TableMark, ViewInfo, encode_screen};
        let mut t = Terminal::new(cols, rows, TermConfig::default());
        t.advance(bytes, &mut NoScrollback);
        let mut out = Vec::new();
        encode_screen(&mut out, 1, &t, 0, ViewInfo::hot(&t, 0), 0..0, true, &mut TableMark::default());
        let mut reader = FrameReader::default();
        reader.read_from(&mut &out[..]).unwrap();
        let (kind, payload) = reader.next_frame().unwrap().unwrap();
        let Msg::Screen(u) = Msg::decode(kind, payload).unwrap() else { panic!() };
        let mut m = Mirror::default();
        m.apply(&u).unwrap();
        m
    }

    #[test]
    fn the_blinking_cursor_layer_shows_what_the_frame_would() {
        // FR-VT-11, NFR-IDLE-2: the layer's picture and place match draw()'s cursor.
        let t = Theme::from_config(&ferma_config::Config::default());
        let l = Layout::new(400.0, 300.0, (8.0, 16.0), 1.0);
        let (ox, oy) = l.grid_origin();
        let block = cursor_spot(&mirror_of(b"abc\x1b[2D", 20, 5), &l, &t).unwrap();
        assert_eq!(block.key.text, "b", "the character under a block cursor is in its picture");
        assert_eq!((block.key.w, block.key.h), (8, 16));
        assert_eq!((block.key.bg, block.key.fg), (t.cursor.0, t.background.0));
        assert_eq!((block.x, block.y), (ox + 8.0, oy));
        let bar = cursor_spot(&mirror_of(b"\x1b[5 qabc\x1b[2D", 20, 5), &l, &t).unwrap();
        assert_eq!((bar.key.text.as_str(), bar.key.w, bar.key.h), ("", 2, 16));
        let under = cursor_spot(&mirror_of(b"\x1b[3 qabc\x1b[2D", 20, 5), &l, &t).unwrap();
        assert_eq!((under.key.w, under.key.h, under.y), (8, 2, oy + 14.0));
        assert!(cursor_spot(&mirror_of(b"\x1b[?25l", 20, 5), &l, &t).is_none(), "a hidden cursor has no layer");
    }

    #[test]
    fn a_message_with_something_to_do_is_not_lost() {
        // Review round 4: "the disk is full" with its retry button was replaced by a later
        // message and then closed by a key: history stayed in memory for good.
        let disk = Banner::with(Topic::History, "disk full", &[BannerAction::RetryDisk]);
        let mut b = Banners::default();
        b.say(disk.clone());
        b.say(Banner::text("copied 5 bytes"));
        assert_eq!(b.shown(), Some(&disk), "something to read once does not push it out");
        b.say(Banner::with(Topic::Settings, "bad line", &[BannerAction::OpenSettingsFile]));
        assert_eq!(b.shown(), Some(&disk), "another topic waits behind it");
        let again = Banner::with(Topic::History, "disk failed", &[BannerAction::RetryDisk]);
        b.say(again.clone());
        assert_eq!(b.shown(), Some(&again), "the same topic, newer news");
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Settings), "the waiting one comes back");
        b.close();
        assert_eq!(b.shown(), None);
        // A message that no longer holds goes, shown or waiting.
        b.say(Banner::with(Topic::Connection, "fermad gone", &[BannerAction::StartFermad]));
        b.say(Banner::with(Topic::History, "disk full", &[BannerAction::RetryDisk]));
        b.clear(Topic::Connection);
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::History));
        b.say(Banner::with(Topic::Settings, "bad", &[]));
        b.clear(Topic::Settings);
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::History));
        // Security review: a program's write to the clipboard is always told, if later.
        b.say(Banner::with(Topic::Clipboard, "copied 5 bytes", &[]));
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::History));
        b.close();
        assert_eq!(b.shown().map(|x| x.title.as_str()), Some("copied 5 bytes"));
    }

    #[test]
    fn fermad_gone_goes_in_front() {
        // Review round 7: "fermad has stopped" with its Start button waited behind a message
        // with a button; without fermad nothing else can be done.
        let mut b = Banners::default();
        b.say(Banner::with(Topic::Settings, "bad line", &[BannerAction::OpenSettingsFile]));
        b.say(Banner::with(Topic::Connection, "fermad gone", &[BannerAction::StartFermad]));
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Connection));
        b.clear(Topic::Connection);
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Settings), "the other one comes back");
    }

    #[test]
    fn the_more_important_message_goes_in_front() {
        // ADR-0019, review round 1: a full disk waited behind an offer of a new version.
        let mut b = Banners::default();
        b.say(Banner::with(Topic::Update, "Ferma 9.9 is out", &[BannerAction::Update]));
        b.say(Banner::with(Topic::History, "The disk is full: tab 1", &[BannerAction::RetryDisk]));
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::History));
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Update), "the offer comes back");
    }

    #[test]
    fn an_answer_goes_in_front_and_what_it_covered_comes_back() {
        // FR-UPD-2, review: "Ferma is the latest version" waited behind a warning, and came out
        // long after, when the warning was closed.
        let done = || Banner::with(Topic::Update, "Ferma 1 is the latest version.", &[]).kind(Kind::Done);
        let mut b = Banners::default();
        b.say(Banner::with(Topic::Settings, "Some settings are not used: line 1", &[BannerAction::OpenSettingsFile]));
        b.answer(Banner::with(Topic::Update, "Checking for updates…", &[]));
        b.answer(done());
        assert_eq!(b.shown(), Some(&done()));
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Settings), "the warning comes back");
        b.close();
        assert_eq!(b.shown(), None, "and nothing is left of the answer");
        // Review: an error read once stays until closed, so it comes back as well.
        b.say(Banner::text("History not saved: the disk is full").kind(Kind::Error));
        b.answer(done());
        b.close();
        assert_eq!(b.shown().map(|x| x.title.as_str()), Some("History not saved"));
        b.close();
        // What was to be read once and go by itself does not come back.
        b.say(Banner::text("Copied 3 lines"));
        b.answer(done());
        b.close();
        assert_eq!(b.shown(), None);
        // Nor does an older message on the answer's topic that waited.
        b.say(Banner::with(Topic::Settings, "Some settings are not used: line 1", &[BannerAction::OpenSettingsFile]));
        b.say(Banner::with(Topic::Update, "Ferma 9.9 is out", &[BannerAction::Update]));
        b.answer(done());
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Settings));
        b.close();
        assert_eq!(b.shown(), None);
        // Review: covered in its turn (a program's copy), the answer is told before the
        // warning, not once the warning is closed.
        b.say(Banner::with(Topic::Settings, "Some settings are not used: line 1", &[BannerAction::OpenSettingsFile]));
        b.answer(done());
        b.say(Banner::with(Topic::Clipboard, "A program copied 3 characters", &[]));
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Clipboard));
        b.close();
        assert_eq!(b.shown(), Some(&done()));
        b.close();
        b.close();
        assert_eq!(b.shown(), None);
        // Without fermad nothing goes in front of that.
        b.say(Banner::with(Topic::Connection, "fermad is gone", &[BannerAction::StartFermad]));
        b.answer(done());
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Connection));
    }

    #[test]
    fn a_message_replacing_one_read_once_leaves_no_older_one_on_its_topic() {
        // Review: "Checking…" waited behind an error read once; the outcome took the error's
        // place, and "Checking…" came to the front after it, for good.
        let mut b = Banners::default();
        b.say(Banner::text("Agent hooks not installed: no file").kind(Kind::Error));
        b.say(Banner::with(Topic::Update, "Checking for updates…", &[]));
        b.say(Banner::with(Topic::Update, "Could not check for updates: no network", &[BannerAction::ReleasePage]));
        assert_eq!(b.shown().map(|x| x.title.as_str()), Some("Could not check for updates"));
        b.close();
        assert_eq!(b.shown(), None);
    }

    #[test]
    fn a_newer_message_of_a_topic_leaves_no_older_one_waiting() {
        // ADR-0019, review round 2: a failed download went in front of the settings and left
        // "Downloading…" waiting behind them, to come back once they were closed.
        let mut b = Banners::default();
        b.say(Banner::with(Topic::Settings, "Some settings are not used: line 1", &[BannerAction::OpenSettingsFile]));
        b.say(Banner::with(Topic::Update, "Downloading Ferma 9.9…", &[]));
        b.say(
            Banner::with(Topic::Update, "The update failed: no network", &[BannerAction::ReleasePage])
                .kind(Kind::Error),
        );
        assert_eq!(b.shown().map(|x| x.text.as_str()), Some("no network"));
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Settings));
        b.close();
        assert!(b.shown().is_none(), "no Downloading… left: {:?}", b.shown().map(|x| x.whole()));
    }

    #[test]
    fn the_first_start_card_gives_way_and_comes_back() {
        // FR-WIN-9: what is read once is not lost behind the card; review round 2: nor does
        // an older message of the new one's topic stay waiting behind it.
        let welcome = || Banner::with(Topic::Welcome, "Welcome to Ferma: ⌘/ all commands", &[BannerAction::Commands]);
        let mut b = Banners::default();
        b.say(welcome());
        b.say(Banner::text("Copied: 3 lines"));
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Info));
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Welcome), "back after it");
        b.say(Banner::with(Topic::Update, "Downloading Ferma 9.9…", &[]));
        b.say(Banner::with(Topic::Settings, "Some settings are not used: line 1", &[BannerAction::OpenSettingsFile]));
        b.close();
        b.say(
            Banner::with(Topic::Update, "The update failed: no network", &[BannerAction::ReleasePage])
                .kind(Kind::Error),
        );
        assert_eq!(b.shown().map(|x| x.text.as_str()), Some("no network"));
        b.close();
        assert_eq!(b.shown().map(|x| x.topic), Some(Topic::Welcome));
        b.close();
        assert!(b.shown().is_none(), "no Downloading… left: {:?}", b.shown().map(|x| x.whole()));
    }

    #[test]
    fn an_error_read_once_gives_way_to_nothing_less() {
        // ADR-0019, review round 2: an error with nothing to do (Topic::Info) was replaced by
        // a mere copy to the clipboard and lost.
        let mut b = Banners::default();
        b.say(Banner::text("fermad: the session could not start").kind(Kind::Error));
        b.say(Banner::text("Copied: 3 lines"));
        assert_eq!(b.shown().map(|x| x.kind), Some(Kind::Error));
        b.say(Banner::text("Another error: this one").kind(Kind::Error));
        assert_eq!(b.shown().map(|x| x.title.as_str()), Some("Another error"), "as important replaces it");
        // Pushed aside by fermad's state, it does not come back once that is over.
        b.say(Banner::with(Topic::Connection, "fermad restarted; connecting to it again…", &[]));
        b.say(Banner::with(Topic::Connection, "Connected to fermad again", &[]).kind(Kind::Done));
        b.close();
        assert!(b.shown().is_none(), "{:?}", b.shown().map(|x| x.whole()));
    }

    #[test]
    fn word_outside_the_mirror_is_empty() {
        // Review: a click below the mirror's rows panicked.
        let m = Mirror::default();
        assert_eq!(word_at(&m, 5, 1), (1, 1));
    }

    #[test]
    fn layout_stays_within_the_daemon_limits() {
        // Review: a grid over 1000 x 500 asked for a size it never got, forever.
        let l = Layout::new(20_000.0, 20_000.0, (7.0, 14.0), 2.0);
        assert_eq!((l.cols, l.rows), (1000, 500));
    }

    #[test]
    fn a_word_beside_a_wide_sign_ends_at_it() {
        // Review: the right half of any wide character counted as a letter of a word.
        let m = mirror_of("你好。世界 ✅done".as_bytes(), 40, 2);
        // 0-1 你, 2-3 好, 4-5 。, 6-7 世, 8-9 界, 10 a space, 11-12 ✅, 13-16 done.
        assert_eq!([6, 7, 9].map(|x| word_at(&m, 0, x)), [(6, 9); 3]);
        assert_eq!([4, 5].map(|x| word_at(&m, 0, x)), [(4, 5); 2], "the sign itself, whole");
        assert_eq!(word_at(&m, 0, 14), (13, 16));
        assert_eq!(word_at(&m, 0, 0), (0, 3));
    }

    #[test]
    fn a_wide_character_is_selected_whole() {
        // FR-IN-8, review: a click on its right half took half of it, and Cmd+C copied nothing.
        let m = mirror_of("a好b".as_bytes(), 10, 2);
        assert_eq!([0, 1, 2, 3].map(|x| char_at(&m, 0, x)), [(0, 0), (1, 2), (1, 2), (3, 3)]);
        assert_eq!((char_at(&m, 5, 1), char_at(&m, 0, 99)), ((1, 1), (99, 99)), "outside the grid");
    }

    #[test]
    fn a_drag_after_a_double_or_triple_click_goes_by_words_or_lines() {
        // FR-IN-8, review: dragged back, the word or the line clicked was left out.
        let line = |r: u64| ((r, 0), (r, 79));
        let mut s = Selection::new(line(10).0, line(10).1, SelectMode::Line);
        s.drag(line(8));
        assert_eq!(s.ordered(), ((8, 0), (10, 79)));
        s.drag(line(12));
        assert_eq!(s.ordered(), ((10, 0), (12, 79)));
        // "one two three", a double click on "two".
        let mut s = Selection::new((3, 4), (3, 6), SelectMode::Word);
        s.drag(((3, 0), (3, 2)));
        assert_eq!(s.ordered(), ((3, 0), (3, 6)));
        s.drag(((3, 8), (3, 12)));
        assert_eq!(s.ordered(), ((3, 4), (3, 12)));
        s.drag(((3, 4), (3, 6)));
        assert_eq!(s.ordered(), ((3, 4), (3, 6)), "back where it began");
    }

    #[test]
    fn selection_shapes() {
        let s = Selection::new((10, 5), (12, 2), SelectMode::Char);
        assert!(s.contains(10, 5) && s.contains(11, 0) && s.contains(12, 2));
        assert!(!s.contains(10, 4) && !s.contains(12, 3));
        let r = Selection { rect: true, ..s };
        assert!(r.contains(11, 3) && !r.contains(11, 6));
    }
}
