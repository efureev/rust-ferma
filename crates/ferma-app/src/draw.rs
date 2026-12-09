//! Builds a frame from the mirror of the active session: tab bar, cells,
//! selection, cursor and IME text. No AppKit here, so frames can be rendered
//! offscreen in tests and examples.

use ferma_core::{Attrs, CellKind, CursorShape, RowFlags, UnderlineStyle};
use ferma_proto::{Mirror, Status};
use ferma_render::{BOLD, ITALIC, Renderer, Rgba};

use crate::theme::{Theme, mix};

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
        let bar_h = (cell.1 + 10.0 * scale).round();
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
    /// The session's process and the folder it reported, where paths of its output start
    /// from (FR-IN-11).
    pub pid: i32,
    pub cwd: String,
    /// FR-WIN-6: the git branch of `cwd`, the command running (its name and when it started)
    /// and the last one that ended (name, exit code, ms).
    pub branch: String,
    pub running: Option<(String, std::time::Instant)>,
    pub last: Option<(String, i32, u32)>,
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
}

impl Selection {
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
    pub tabs: &'a [Tab],
    pub active: u32,
    pub hover_tab: Option<u32>,
    pub selection: Option<Selection>,
    pub focused: bool,
    pub cursor_on: bool,
    /// IME composition shown at the cursor.
    pub marked: &'a str,
    /// A tab being renamed and the name typed so far (FR-TAB-6).
    /// The tab being renamed, its name so far, and whether that name is selected.
    pub renaming: Option<(u32, &'a str, bool)>,
    /// FR-IN-10, FR-IN-11: the link under the pointer while Cmd is held, from its first to
    /// its last cell (absolute row, column); it is underlined.
    pub link: Option<CellSpan>,
    /// FR-VT-12: tabs lit for a moment after a BEL.
    pub flash: &'a [u32],
    /// FR-TAB-13: cells kept free at the right end of the bar for the chip's layer.
    pub chip_cells: usize,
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

/// Where the chip is in the bar, in pixels: its left and right edge.
pub fn chip_span(l: &Layout, c: &Chip) -> (f32, f32) {
    let total = ((l.width - 2.0 * l.pad) / l.cell_w).max(0.0) as usize;
    let x0 = l.pad + total.saturating_sub(c.cells()) as f32 * l.cell_w;
    (x0, x0 + c.cells().min(total) as f32 * l.cell_w)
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
    /// A new release: download and install it (FR-UPD-1).
    Update,
    /// A new release: say nothing about this version again.
    SkipUpdate,
    /// The update failed: the release page, to do it by hand.
    ReleasePage,
}

impl BannerAction {
    pub fn label(self) -> &'static str {
        match self {
            BannerAction::StartFermad => "Start fermad",
            BannerAction::RetryDisk => "Try the disk again",
            BannerAction::StorageSettings => "Storage…",
            BannerAction::OpenSettingsFile => "Open the file",
            BannerAction::Update => "Update",
            BannerAction::SkipUpdate => "Skip This Version",
            BannerAction::ReleasePage => "Release Page",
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
    /// The settings file.
    Settings,
    /// A program wrote to the clipboard (OSC 52): the user must see it, so it waits rather
    /// than goes when another message is in front.
    Clipboard,
    /// A new release of Ferma and its install (FR-UPD-1).
    Update,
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
            Kind::Info => Some(std::time::Duration::from_secs(6)),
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
            Topic::History | Topic::Settings => Kind::Warning,
            Topic::Clipboard => Kind::Security,
            Topic::Update if actions.contains(&BannerAction::Update) => Kind::Offer,
            Topic::Update if actions.contains(&BannerAction::ReleasePage) => Kind::Error,
            Topic::Update => Kind::Progress,
        };
        let (title, text, sep) = split_message(&text.into());
        Banner { title, text, sep, actions: actions.to_vec(), topic, kind }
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
        // A newer message on the same topic replaces the one in front; something to read once
        // gives way to anything as important or more (an error read once stays for a mere copy).
        let replaces = if cur.topic == Topic::Info { b.kind <= cur.kind } else { cur.topic == b.topic };
        if replaces {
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

    /// The message in front is closed (its ×, Cmd+., its button was used, it went by itself).
    pub fn close(&mut self) {
        self.version += 1;
        // The most important waiting one comes to the front.
        let next = self.waiting.iter().enumerate().min_by_key(|(_, w)| w.kind).map(|(i, _)| i);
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

fn status_mark(t: &Tab) -> (&'static str, Rgba) {
    match t.status {
        Status::Working => ("●", WORKING),
        Status::Waiting => ("◆", WAITING),
        Status::TurnDone => ("✓", DONE),
        Status::Idle => ("○", Rgba::rgb(0x80, 0x80, 0x80)),
        Status::Exited if t.exit_code == 0 => ("■", Rgba::rgb(0x80, 0x80, 0x80)),
        Status::Exited => ("✗", Rgba::rgb(0xe0, 0x6c, 0x75)),
        Status::Unknown => (" ", Rgba::rgb(0x80, 0x80, 0x80)),
    }
}

/// Tab widths in cells (FR-TAB-8): shrink to a minimum, then scroll so that the
/// active tab stays visible. Returns (first visible index, width of each tab).
pub fn tab_strip(n: usize, active: usize, avail: usize) -> (usize, usize) {
    const MIN: usize = 12;
    const MAX: usize = 32;
    if n == 0 {
        return (0, MIN);
    }
    // At huge font sizes even one tab of the minimum width may not fit.
    let w = (avail / n).clamp(MIN.min(avail.max(1)), MAX.max(MIN.min(avail.max(1))));
    let fit = (avail / w).max(1);
    let first = if active < fit { 0 } else { active + 1 - fit };
    (first.min(n.saturating_sub(fit)), w)
}

fn draw_tabs(r: &mut Renderer, f: &Frame<'_>, hits: &mut Vec<TabHit>) {
    let l = f.layout;
    let t = f.theme;
    r.fill_px(0.0, 0.0, l.width, l.bar_h, t.bar);
    let y_pad = ((l.bar_h - l.cell_h) / 2.0).floor();
    r.set_origin(l.pad, y_pad);
    let total = ((l.width - 2.0 * l.pad) / l.cell_w) as usize;
    // FR-TAB-13: the chip is a layer of its own over the bar; the frame only leaves it its
    // place, and the tabs take the rest, one cell away from it.
    let avail = total - f.chip_cells.min(total);
    let active = f.tabs.iter().position(|x| x.id == f.active).unwrap_or(0);
    let (first, w) = tab_strip(f.tabs.len(), active, avail);
    let mut col = 0;
    for (i, tab) in f.tabs.iter().enumerate().skip(first) {
        if col + w > avail {
            break;
        }
        let is_active = tab.id == f.active;
        let x0 = l.pad + col as f32 * l.cell_w;
        if f.flash.contains(&tab.id) {
            r.fill_px(x0, 0.0, w as f32 * l.cell_w, l.bar_h, mix(Rgba::rgb(0xff, 0x9e, 0x3d), t.bar, 0.7));
        } else if is_active {
            r.fill_px(x0, 0.0, w as f32 * l.cell_w, l.bar_h, t.bar_active);
        } else if tab.attention {
            r.fill_px(x0, 0.0, w as f32 * l.cell_w, l.bar_h, mix(Rgba::rgb(0xff, 0x9e, 0x3d), t.bar, 0.25));
        }
        let (mark, color) = status_mark(tab);
        r.text(col + 1, 0, mark, 0, color);
        let fg = if is_active || tab.activity { t.bar_text } else { t.bar_dim };
        let hovered = f.hover_tab == Some(tab.id);
        let room = w.saturating_sub(4 + if hovered { 2 } else { 0 });
        // The label is drawn character by character: no strings built per frame.
        let number = (i < 9).then(|| char::from_digit(i as u32 + 1, 10).unwrap_or(' '));
        let renaming = f.renaming.filter(|(id, ..)| *id == tab.id).map(|(_, n, sel)| (n, sel));
        {
            let chars = || -> Box<dyn Iterator<Item = char>> {
                match renaming {
                    Some((name, _)) => Box::new(name.chars().chain(std::iter::once('▏'))),
                    None => Box::new(number.into_iter().chain(number.map(|_| ' ')).chain(tab.title.chars())),
                }
            };
            let (shown, cut) = fit_label(chars().count(), room);
            // A selected name is drawn as selected text: typing replaces it.
            if let Some((name, true)) = renaming {
                r.fill_cells(col + 3, 0, name.chars().count().min(shown), t.selection);
            }
            for (c, ch) in (col + 3..).zip(chars()).take(shown) {
                let mut b = [0u8; 4];
                r.text(c, 0, ch.encode_utf8(&mut b), if is_active { BOLD } else { 0 }, fg);
            }
            if cut && room > 0 {
                r.text(col + 3 + room - 1, 0, "…", 0, fg);
            }
        }
        if hovered && w >= 6 {
            r.text(col + w - 2, 0, "×", 0, t.bar_text);
        }
        if tab.activity && !is_active && w >= 4 {
            r.text(col + w - 1, 0, "•", 0, t.bar_text);
        }
        // Separator.
        r.fill_px(x0 + w as f32 * l.cell_w - 1.0, y_pad, 1.0, l.cell_h, t.bar_dim);
        hits.push(TabHit {
            id: tab.id,
            index: i,
            x0,
            x1: x0 + w as f32 * l.cell_w,
            close_x0: x0 + w.saturating_sub(3) as f32 * l.cell_w,
        });
        col += w;
    }
}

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
/// How many characters of a tab label `len` long go into `room` cells, and whether
/// "…" ends it: a label that does not fit gives its last cell to "…" alone.
fn fit_label(len: usize, room: usize) -> (usize, bool) {
    if len > room { (room.saturating_sub(1), true) } else { (len, false) }
}

/// What the cursor picture shows: made again only when any of this changes.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorKey {
    pub text: String,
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
        key: CursorKey { text, w: px(w), h: px(h), bg: t.cursor.0, fg: t.background.0 },
        x: x + dx,
        y: y + dy,
    })
}

pub fn draw(r: &mut Renderer, f: &Frame<'_>, hits: &mut Vec<TabHit>) {
    let l = f.layout;
    let t = f.theme;
    let m = f.mirror;
    r.begin(l.width, l.height, t.background);
    hits.clear();
    draw_tabs(r, f, hits);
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
    for y in 0..rows {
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
        // The text; the current match's cells take its colour. Rows without it (all but one or
        // two) go through a loop with no look at the matches.
        let current: Option<(usize, usize)> =
            if marking { found.iter().find(|s| s.current).map(|s| (s.from, s.to)) } else { None };
        let mut cell_text = |r: &mut Renderer, x: usize, cell: ferma_core::Cell, in_current: bool| {
            let st = m.style(cell);
            let (fg, _) = t.cell_colors(&st);
            let fg = if in_current { t.found_text } else { fg };
            if !cell.is_empty() {
                text.clear();
                m.text(cell, &mut text);
                let mut v = 0;
                if st.attrs.contains(Attrs::BOLD) {
                    v |= BOLD;
                }
                if st.attrs.contains(Attrs::ITALIC) {
                    v |= ITALIC;
                }
                r.text(x, y, &text, v, fg);
            }
            let width = if cell.kind() == CellKind::Wide { 2 } else { 1 };
            if st.attrs.underline() != UnderlineStyle::None || m.link(cell).is_some() {
                r.line_cells(x, y, width, false, t.underline_color(&st, fg));
            }
            if st.attrs.contains(Attrs::STRIKE) {
                r.line_cells(x, y, width, true, fg);
            }
        };
        match current {
            None => {
                for (x, &cell) in row.iter().enumerate().take(cols) {
                    if cell.kind() != CellKind::WideTail {
                        cell_text(r, x, cell, false);
                    }
                }
            }
            Some((a, b)) => {
                for (x, &cell) in row.iter().enumerate().take(cols) {
                    if cell.kind() != CellKind::WideTail {
                        cell_text(r, x, cell, x >= a && x < b);
                    }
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
    let c = m.cursor;
    let under_bar = c.y == 0 && c.x >= bar_x0;
    if c.visible && f.cursor_on && c.y < rows && c.x < cols && !under_bar {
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
                        r.text(c.x, c.y, &text, 0, t.background);
                    }
                }
                CursorShape::Bar => r.overlay_px(x, y, thick * 2.0, l.cell_h, t.cursor),
                CursorShape::Underline => r.overlay_px(x, y + l.cell_h - thick * 2.0, w, thick * 2.0, t.cursor),
            }
        }
    }
    // IME composition over the cursor (FR-IN-3); wide characters take two cells.
    if !f.marked.is_empty() && c.y < rows {
        use unicode_width::UnicodeWidthChar;
        let n: usize = f.marked.chars().map(|ch| ch.width().unwrap_or(1).max(1)).sum();
        r.fill_cells(c.x, c.y, n.min(cols.saturating_sub(c.x)), t.background);
        let mut x = c.x;
        for ch in f.marked.chars() {
            let w = ch.width().unwrap_or(1).max(1);
            if x + w > cols {
                break;
            }
            let mut b = [0u8; 4];
            r.text(x, c.y, ch.encode_utf8(&mut b), 0, t.foreground);
            x += w;
        }
        r.line_cells(c.x, c.y, x - c.x, false, t.foreground);
    }
    if let Some(bar) = f.find {
        draw_find_bar(r, f, &bar);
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
    r.fill_px(at.x0 as f32 * f.layout.cell_w, 0.0, 1.0, f.layout.cell_h, t.bar_dim);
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

/// Word boundaries around a column (double click, FR-IN-8).
pub fn word_at(m: &Mirror, y: usize, x: usize) -> (usize, usize) {
    if y >= m.rows || m.cols == 0 {
        return (x, x);
    }
    let row = m.row(y);
    let is_word = |c: ferma_core::Cell| {
        let mut s = String::new();
        m.text(c, &mut s);
        s.chars().next().is_some_and(|ch| ch.is_alphanumeric() || "_-./~:@%+".contains(ch))
            || c.kind() == CellKind::WideTail
    };
    if x >= row.len() || !is_word(row[x]) {
        return (x, x);
    }
    let mut a = x;
    while a > 0 && is_word(row[a - 1]) {
        a -= 1;
    }
    let mut b = x;
    while b + 1 < row.len() && is_word(row[b + 1]) {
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

    #[test]
    fn the_chip_ends_at_the_right_edge_of_the_bar() {
        let l = Layout {
            width: 1000.0,
            height: 600.0,
            pad: 10.0,
            cell_w: 10.0,
            cell_h: 20.0,
            bar_h: 30.0,
            line_h: 0.0,
            cols: 98,
            rows: 28,
        };
        let c = Chip::new(3, 0, 1, 0, 98).unwrap();
        let (x0, x1) = chip_span(&l, &c);
        assert_eq!(x1, 990.0, "the right edge of the last cell before the padding");
        assert_eq!(x1 - x0, c.cells() as f32 * 10.0);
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
    fn a_cut_label_leaves_the_last_cell_to_the_ellipsis() {
        // FR-TAB-8: "…" overlapped the last character shown.
        assert_eq!(fit_label(12, 5), (4, true));
        assert_eq!(fit_label(5, 5), (5, false));
        assert_eq!(fit_label(3, 0), (0, true));
    }

    #[test]
    fn active_tab_stays_visible() {
        // FR-TAB-8: 50 tabs in 120 columns.
        let (first, w) = tab_strip(50, 49, 120);
        assert_eq!(w, 12);
        assert!(first + 120 / w > 49 && first <= 49);
        assert_eq!(tab_strip(3, 0, 120), (0, 32));
        assert_eq!(tab_strip(50, 0, 120).0, 0);
    }

    #[test]
    fn tab_bar_fits_even_at_huge_fonts() {
        // Review: fewer than 12 columns showed no tab at all.
        assert_eq!(tab_strip(3, 2, 8), (2, 8));
        assert_eq!(tab_strip(1, 0, 5), (0, 5));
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
    fn selection_shapes() {
        let s = Selection { anchor: (10, 5), head: (12, 2), rect: false, mode: SelectMode::Char };
        assert!(s.contains(10, 5) && s.contains(11, 0) && s.contains(12, 2));
        assert!(!s.contains(10, 4) && !s.contains(12, 3));
        let r = Selection { rect: true, ..s };
        assert!(r.contains(11, 3) && !r.contains(11, 6));
    }
}
