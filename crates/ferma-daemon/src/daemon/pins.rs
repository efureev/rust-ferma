//! Pinned tabs (FR-TAB-15, FR-SES-12, FR-HIS-9, ADR-0021): which tabs are pinned, what of
//! them is on disk and when it is written, and how one sleeps and wakes.
//!
//! A pinned tab is in one of three states: a session with its program; a session without one
//! (the program ended, or nobody has pressed Enter yet); or only an entry here (`Asleep`),
//! with everything else on disk. Showing a tab takes it from the last to the others.
//!
//! The history thread does all the writing, in the order it was asked.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ferma_core::{Modes, RowFlags, Terminal};
use ferma_history::{Budgets, History, Outcome, Ticket};
use ferma_proto::{EndHow, Event, Frame, ListBuf, Msg, Notice, SessionInfo, Status};
use mio::Interest;
use mio::unix::SourceFd;

use super::bytes::{In, Out};
use super::{Daemon, TabWindow, guarded, insert, log, printable, session_token, talks};
use crate::session::{NewSession, Session, Source};
use crate::talk::{Offer, Talk};

/// The list of pinned tabs, beside their folders.
const LIST_FILE: &str = "tabs.state";
const LIST_MAGIC: &[u8; 4] = b"FRMP";
/// Changes of the list that can wait are written together after this long.
const LIST_AFTER: Duration = Duration::from_secs(1);
/// A pinned tab that keeps printing is saved this often; a quiet one not more often.
const SAVE_GAP: Duration = Duration::from_secs(60);
/// A program that erases its screen draws it again at once: the state is taken once it paused
/// this long, between two frames, or after the second time at the latest.
const FRAME_PAUSE: Duration = Duration::from_millis(20);
const FRAME_MAX: Duration = Duration::from_millis(500);
/// A pinned tab says it is near its limit from here on.
const NEAR: f64 = 0.9;
/// The line that says what Enter does starts with this: it is found by it and taken away.
const HINT: &str = "Press Enter ";

/// What a session knows of its pin.
pub struct Pin {
    /// The name of its folder; the number of the tab is only this fermad's.
    pub key: String,
    /// Told that its history is near the limit.
    pub warned: bool,
    /// Its history goes to disk (`history.disk`).
    pub saves: bool,
    /// It woke and nobody has typed yet: nothing is saved, the files are as they were.
    pub fresh: bool,
    /// When what is on disk was saved (Unix seconds); 0: never.
    pub saved: u64,
    /// When it was last in front.
    pub shown: u64,
    /// It was shown since it slept: its last lines say so (`wake`, `rest`).
    told: bool,
    /// The last line is fermad's own and says what Enter does.
    hinted: bool,
    /// There is something to save since then.
    dirty: Option<Instant>,
    /// It is saved without waiting for silence: erased, ending, just pinned.
    urgent: bool,
    /// When its program erased the history last (ED 3).
    erased: Option<Instant>,
    /// What it draws after that is saved at the next silence, however soon after the last save.
    settling: bool,
    /// The save on its way: its number and the moment it tells of.
    saving: Option<(u64, u64)>,
    /// A state that is still to be saved and may not be made again: its program is gone, and
    /// what came after it on the screen is fermad's.
    unsent: Option<Unsent>,
    last_save: Option<Instant>,
    /// Why the last save did not happen.
    failed: Option<String>,
    /// The windows were told of it.
    noticed: bool,
    /// Its program ended while nothing was saved (`history.disk = false`).
    missed: bool,
}

struct Unsent {
    /// When to try.
    due: Instant,
    /// The moment it tells of (Unix seconds).
    at: u64,
    /// The life of the history it tells of: cleared since, it is not written.
    life: Ticket,
    state: Vec<u8>,
}

impl Pin {
    pub fn new(key: String, saves: bool) -> Pin {
        Pin {
            key,
            warned: false,
            saves,
            fresh: false,
            saved: 0,
            shown: 0,
            told: false,
            hinted: false,
            dirty: None,
            urgent: false,
            erased: None,
            settling: false,
            saving: None,
            unsent: None,
            last_save: None,
            failed: None,
            noticed: false,
            missed: false,
        }
    }

    /// There is something to save, now or after the next silence.
    pub fn touch(&mut self, now: Instant) {
        if self.saves && !self.fresh {
            self.dirty.get_or_insert(now);
        }
    }

    /// The same, without waiting.
    pub fn hurry(&mut self, now: Instant) {
        self.touch(now);
        self.urgent = self.dirty.is_some();
    }

    /// Its program erases the history again and again: agents draw all anew with every frame.
    /// The first time the files go at once; from then on they stay until a new state takes
    /// their place, or a crash would find nothing on disk (NFR-REL-8).
    /// Not when no new state comes (`history.disk = false`).
    pub fn redraws(&self, now: Instant) -> bool {
        self.saves && !self.fresh && self.erased.is_some_and(|t| now < t + save_gap())
    }

    /// The program erased what is saved.
    pub fn erase(&mut self, now: Instant) {
        self.warned = false;
        self.touch(now);
        self.urgent |= !self.redraws(now) && self.dirty.is_some();
        self.settling = true;
        self.erased = Some(now);
    }

    /// Something of it is not on disk yet.
    fn unsaved(&self) -> bool {
        self.saving.is_some() || self.unsent.is_some() || self.dirty.is_some()
    }

    /// A save asked for by `end` has neither happened nor failed. What was printed since then
    /// is saved when the program ends (`end_all`).
    fn awaited(&self) -> bool {
        let waits = self.unsent.is_some() || self.urgent && self.dirty.is_some();
        self.saving.is_some() || waits && self.failed.is_none()
    }

    /// Tried at once, whatever an earlier try said; a failure is told again.
    fn retry(&mut self, now: Instant) {
        if self.failed.take().is_some() {
            self.noticed = false;
            self.urgent = self.dirty.is_some();
            if let Some(u) = self.unsent.as_mut() {
                u.due = now;
            }
        }
    }

    /// There was no room for a state: it waits, and what became of an older one is no news.
    fn hold(&mut self, u: Unsent) {
        self.saving = None;
        self.unsent = Some(u);
    }

    /// A state that could not be written comes back, unless a newer one waits already or its
    /// history was cleared since: what is erased never goes to disk again (FR-IN-9).
    fn give_back(&mut self, u: Unsent, history: &History) {
        if self.unsent.is_none() && history.is_current(&u.life) {
            self.unsent = Some(u);
        }
    }

    /// Nothing is saved any more (`history.disk = false`).
    fn stop_saving(&mut self) {
        self.saves = false;
        (self.dirty, self.urgent, self.unsent, self.saving) = (None, false, None, None);
        (self.failed, self.noticed) = (None, false);
    }

    /// When it is to be saved: once the output is silent, at most once in `SAVE_GAP`.
    fn due(&self, last_output: Instant, idle_after: Duration) -> Option<Instant> {
        if self.saving.is_some() {
            return None;
        }
        if let Some(u) = &self.unsent {
            return Some(u.due);
        }
        let since = self.dirty.filter(|_| self.saves && !self.fresh)?;
        let gap = save_gap();
        let quiet = (last_output + idle_after).min(since + gap);
        if self.settling {
            let at = if self.urgent { since } else { quiet };
            let pause = test_ms("FERMA_TEST_FRAME_PAUSE_MS", FRAME_PAUSE);
            let longest = test_ms("FERMA_TEST_FRAME_MAX_MS", FRAME_MAX);
            return Some(at.max((last_output + pause).min(at + longest)));
        }
        if self.urgent {
            return Some(since);
        }
        Some(self.last_save.map_or(quiet, |t| quiet.max(t + gap)))
    }
}

fn save_gap() -> Duration {
    test_ms("FERMA_TEST_SAVE_GAP_MS", SAVE_GAP)
}

/// Debug builds only: tests do not wait a minute between two saves, and a busy machine may take
/// its time over their frames.
pub(super) fn test_ms(_name: &str, real: Duration) -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var(_name).ok().and_then(|v| v.parse().ok()) {
        return Duration::from_millis(ms);
    }
    real
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A pinned tab as the list and its own folder describe it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub key: String,
    pub name: String,
    pub title: String,
    pub cwd: String,
    pub command: String,
    pub argv: Option<Vec<String>>,
    pub default_shell: bool,
    pub muted: bool,
    pub warned: bool,
    /// The last line is a prompt nothing was typed after.
    pub idle_prompt: bool,
    /// Its oldest lines were removed for the limit.
    pub trimmed: bool,
    pub cols: u16,
    pub rows: u16,
    pub saved: u64,
    pub shown: u64,
    /// Rows with text and the bytes they take on disk.
    pub lines: u64,
    pub bytes: u64,
    /// FR-AG-11: the conversation cut short there. Not among the rest (`encode`) but after all of
    /// it, where Ferma 0.1.24 does not look: the files keep their format.
    pub talk: Option<Talk>,
}

impl Meta {
    pub fn encode(&self, o: &mut Out) {
        for v in [&self.key, &self.name, &self.title, &self.cwd, &self.command] {
            o.str(v);
        }
        match &self.argv {
            Some(argv) => {
                o.u8(1);
                o.u32(argv.len() as u32);
                argv.iter().for_each(|a| o.str(a));
            }
            None => o.u8(0),
        }
        for v in [self.default_shell, self.muted, self.warned, self.idle_prompt, self.trimmed] {
            o.u8(u8::from(v));
        }
        o.u32(self.cols as u32);
        o.u32(self.rows as u32);
        for v in [self.saved, self.shown, self.lines, self.bytes] {
            o.u64(v);
        }
    }

    pub fn decode(r: &mut In<'_>) -> Option<Meta> {
        let (key, name, title, cwd, command) = (r.str()?, r.str()?, r.str()?, r.str()?, r.str()?);
        if !is_key(&key) {
            return None;
        }
        let argv = if r.u8()? == 0 {
            None
        } else {
            let mut argv = Vec::new();
            for _ in 0..r.u32()? {
                argv.push(r.str()?);
            }
            Some(argv)
        };
        let mut flag = || r.u8().map(|b| b != 0);
        let (default_shell, muted, warned, idle_prompt, trimmed) = (flag()?, flag()?, flag()?, flag()?, flag()?);
        let (cols, rows) = (r.u32()?.clamp(1, 1000) as u16, r.u32()?.clamp(1, 500) as u16);
        let (saved, shown, lines, bytes) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
        Some(Meta {
            key,
            name,
            title,
            cwd,
            command,
            argv,
            default_shell,
            muted,
            warned,
            idle_prompt,
            trimmed,
            cols,
            rows,
            saved,
            shown,
            lines,
            bytes,
            talk: None,
        })
    }
}

/// The name of a folder under ours, never a way out of it.
fn is_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A pinned tab of which only this is in memory (NFR-MEM-10).
pub struct Asleep {
    pub id: u32,
    pub meta: Meta,
}

/// What fermad keeps of all pinned tabs.
#[derive(Default)]
pub(super) struct Pins {
    /// Where they are; None without a home folder.
    root: Option<PathBuf>,
    pub asleep: Vec<Asleep>,
    /// The files are of a newer Ferma: nothing is read, written or deleted.
    foreign: bool,
    /// When the list is to be written, and the number of the write on its way.
    list_due: Option<Instant>,
    list_sent: Option<u64>,
    serial: u64,
    keys: u64,
    /// Told that all of them together are near the limit of all tabs.
    pub total_warned: bool,
    /// Something changed that may bring a history near its limit, or a window that may be told.
    pub check_limits: bool,
    /// The user ends sessions: first the pinned ones are saved (`end`). Several windows may
    /// close at once.
    ending: Vec<Ending>,
    /// Tabs come in front only because others close: none wakes for it.
    pub quiet: bool,
    /// After a hand-over the windows come back in a moment: until then no tab goes out of
    /// memory, or the one in front of them would come back as one just opened (FR-SES-10).
    pub hold_until: Option<Instant>,
}

struct Ending {
    client: usize,
    all: bool,
    how: EndHow,
    ids: Vec<u32>,
    kept: bool,
}

struct SavedWindow {
    /// Its number: a window that stayed open while fermad was killed asks for it.
    id: u32,
    frame: Frame,
    front: String,
    tabs: Vec<Meta>,
    /// The quick terminal (FR-TAB-19).
    quick: bool,
}

enum List {
    Good(Vec<SavedWindow>, bool),
    Newer,
    Bad,
}

/// `magic, format, checksum of the rest, the rest`.
fn pack_list(windows: &[SavedWindow], total_warned: bool) -> Vec<u8> {
    let mut o = Out(Vec::new());
    o.u8(u8::from(total_warned));
    o.u32(windows.len() as u32);
    for w in windows {
        o.u32(w.id);
        for v in [w.frame.x, w.frame.y, w.frame.w, w.frame.h] {
            o.i32(v);
        }
        o.str(&w.front);
        o.u32(w.tabs.len() as u32);
        w.tabs.iter().for_each(|t| t.encode(&mut o));
    }
    let talks: Vec<&Meta> = windows.iter().flat_map(|w| &w.tabs).filter(|t| t.talk.is_some()).collect();
    o.u32(talks.len() as u32);
    for t in talks {
        o.str(&t.key);
        talks::encode(t.talk.as_ref(), &mut o);
    }
    // FR-TAB-19: the window that is the quick terminal, 0 for none; an older Ferma does not look
    // here and opens it as an ordinary one.
    o.u32(windows.iter().find(|w| w.quick).map_or(0, |w| w.id));
    let mut out = LIST_MAGIC.to_vec();
    out.push(ferma_history::SAVED_FORMAT);
    out.extend_from_slice(&ferma_history::checksum(&o.0).to_le_bytes());
    out.extend_from_slice(&o.0);
    out
}

fn unpack_list(file: &[u8]) -> List {
    let Some(rest) = file.strip_prefix(LIST_MAGIC.as_slice()) else { return List::Bad };
    let Some((head, body)) = rest.split_at_checked(5) else { return List::Bad };
    if head[0] > ferma_history::SAVED_FORMAT {
        return List::Newer;
    }
    if head[1..5] != ferma_history::checksum(body).to_le_bytes() {
        return List::Bad;
    }
    let mut r = In(body);
    let mut read = || -> Option<(Vec<SavedWindow>, bool)> {
        let warned = r.u8()? != 0;
        let mut windows = Vec::new();
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let frame = Frame { x: r.i32()?, y: r.i32()?, w: r.i32()?, h: r.i32()? };
            let front = r.str()?;
            let mut tabs = Vec::new();
            for _ in 0..r.u32()? {
                tabs.push(Meta::decode(&mut r)?);
            }
            windows.push(SavedWindow { id, frame, front, tabs, quick: false });
        }
        // Not there in the file of an older Ferma.
        let mut told = || -> Option<()> {
            for _ in 0..r.u32()? {
                let (key, talk) = (r.str()?, talks::decode(&mut r)?);
                let tab = windows.iter_mut().flat_map(|w: &mut SavedWindow| &mut w.tabs).find(|t| t.key == key);
                if let Some(t) = tab {
                    t.talk = talk;
                }
            }
            let quick = r.u32()?;
            for w in &mut windows {
                w.quick = quick != 0 && w.id == quick;
            }
            Some(())
        };
        let _ = told();
        Some((windows, warned))
    };
    read().map_or(List::Bad, |(w, t)| List::Good(w, t))
}

/// What is in the folder of a tab: the tab, its screen, its history outside the segments.
fn pack_tab(meta: &Meta, term: &[u8], history: &[u8]) -> Vec<u8> {
    let mut o = Out(Vec::with_capacity(term.len() + history.len() + 512));
    meta.encode(&mut o);
    o.bytes(term);
    o.bytes(history);
    talks::encode(meta.talk.as_ref(), &mut o);
    o.0
}

/// The same read back: the tab, and the places of the other two.
fn unpack_tab(state: &[u8]) -> Option<(Meta, &[u8], &[u8])> {
    let mut r = In(state);
    let (mut meta, term, history) = (Meta::decode(&mut r)?, r.bytes()?, r.bytes()?);
    meta.talk = talks::decode(&mut r).flatten();
    Some((meta, term, history))
}

impl Session {
    /// The tab as it is now.
    pub fn meta(&self, pin: &Pin) -> Meta {
        Meta {
            key: pin.key.clone(),
            name: self.name.clone(),
            title: self.title.clone(),
            // Not the folder a program named (OSC 7) but the one a new tab would take from it
            // (FR-TAB-14): the next run looks there with no process to vouch for it.
            cwd: self.new_tab_dir().to_string_lossy().into_owned(),
            command: self.command.clone(),
            argv: self.argv.clone(),
            default_shell: self.default_shell,
            muted: self.muted,
            warned: pin.warned,
            // Looked at only for the tab's own file (`save`): it goes through the processes.
            idle_prompt: false,
            trimmed: self.history.trimmed(),
            cols: self.term.cols() as u16,
            rows: self.term.rows() as u16,
            saved: pin.saved,
            shown: pin.shown,
            lines: self.lines(),
            bytes: self.history.cold_bytes(),
            // On disk only an agent that outlives the tab.
            talk: self.talk.clone().map(|mut t| {
                t.ends_with(self.pty.pid());
                Talk { trying: false, ..t }
            }),
        }
    }

    /// The last thing on the screen is a prompt nothing was typed after: the next shell draws
    /// its own in its place. Only when it is sure. A job in the background may have printed
    /// under the prompt, or still may; zsh tells its end there and draws the prompt again.
    fn idle_prompt(&self) -> bool {
        let t = &self.term;
        let waits = |c: &crate::session::CommandRec| c.started.is_none();
        if t.modes().contains(Modes::ALT_SCREEN)
            || self.typed
            || self.exit_code.is_some()
            || self.line.running.is_some()
            || !self.commands.back().is_some_and(waits)
        {
            return false;
        }
        let (x, y) = (t.cursor().x, t.cursor().y);
        let Some(marked) = (0..t.rows()).rev().find(|&y| t.row_flags(y).contains(RowFlags::PROMPT)) else {
            return false;
        };
        // One row, or two, under empty ones; the cursor after its text and nothing below.
        let text = |&y: &usize| t.row(y).iter().any(|c| *c != ferma_core::Cell::EMPTY);
        let shape = (marked..=y).find(text).is_some_and(|first| y - first <= 1);
        shape && x > 0 && y + 1 == t.text_rows() && self.background_job().is_none()
    }

    /// Lines with anything on them, in every tier and on the screen.
    pub fn lines(&self) -> u64 {
        (self.rows_above() + self.term.text_rows()) as u64
    }

    /// Text of fermad's own after the last line of the main screen.
    pub(super) fn say(&mut self, text: &str) {
        let at = self.term.text_rows();
        let go = if at >= self.term.rows() {
            format!("\x1b[0m\x1b[{};1H\r\n", self.term.rows())
        } else {
            format!("\x1b[0m\x1b[{};1H", at + 1)
        };
        self.term.advance(go.as_bytes(), &mut self.history);
        self.term.advance(text.as_bytes(), &mut self.history);
        self.term.drain_events().for_each(drop);
        self.changed = true;
    }

    /// What Enter does, as the last line.
    fn hint(&mut self) {
        let what = if self.default_shell {
            "\x1b[0;2mPress \x1b[0;1mEnter\x1b[0;2m for a new shell\x1b[0m".to_string()
        } else {
            // FR-AG-11: the very command that will run.
            let on = self.continues().zip(self.talk.as_ref());
            let on = on.map(|(a, t)| crate::talk::shown(&a, &t.id, &ferma_pty::home_dir(), 60));
            let (to, again) = if on.is_some() { ("continue:", "") } else { ("run", " again") };
            let command = on.map(|on| printable(&on, 400)).unwrap_or_else(|| {
                let argv = self.argv.as_ref().map_or(self.command.clone(), |a| a.join(" "));
                let mut command = printable(&argv, 60);
                if argv.chars().count() > 60 {
                    command.push('…');
                }
                command
            });
            let dir = home_short(&self.new_tab_dir());
            format!("\x1b[0;2mPress \x1b[0;1mEnter\x1b[0;2m to {to} \x1b[0;1m{command}\x1b[0;2m{again} in {dir}\x1b[0m")
        };
        self.say(&what);
        if let Some(p) = self.pin.as_mut() {
            p.hinted = true;
        }
    }

    /// The hint of a tab without a program, when it is there, as it is true now.
    pub(super) fn hint_again(&mut self) {
        if self.rests() && self.pin.as_ref().is_some_and(|p| p.hinted) {
            guarded(self, |s| {
                s.unhint();
                s.hint();
            });
        }
    }

    /// Where the hint starts: it is the last line, wrapped in a narrow window.
    fn hint_row(&self) -> Option<usize> {
        let last = self.term.text_rows().checked_sub(1)?;
        let wraps = |y: usize| self.term.row_flags(y).contains(RowFlags::WRAPPED);
        let first = (0..last).rev().take_while(|&y| wraps(y)).last().unwrap_or(last);
        let mut s = String::new();
        for y in first..=last {
            ferma_core::cells_to_text(self.term.row(y), self.term.graphemes(), &mut s);
        }
        s.starts_with(HINT).then_some(first)
    }

    /// The hint is taken away, when there is one: what comes next starts in its place. Text of
    /// a program that looks like it stays.
    fn unhint(&mut self) {
        let hinted = self.pin.as_mut().is_some_and(|p| std::mem::take(&mut p.hinted));
        if let Some(y) = self.hint_row().filter(|_| hinted) {
            self.term.advance(format!("\x1b[{};1H\x1b[0m\x1b[J", y + 1).as_bytes(), &mut self.history);
        } else {
            self.say("");
        }
        self.term.drain_events().for_each(drop);
        self.changed = true;
    }

    /// Where the program was, for the next one: the process tells it while it runs; of one that
    /// ended, the last look at it, when that folder is on a local disk (FR-TAB-14: a program
    /// may have named it) and this computer named it. Before the last save, which keeps it.
    pub fn keep_folder(&mut self) {
        let dir = self.new_tab_dir();
        let last = &self.line.place.dir;
        let trusted = !self.cwd_foreign && last.is_absolute() && ferma_pty::local_path(last).is_some();
        self.start_cwd = if dir == self.start_cwd && trusted { last.clone() } else { dir };
    }

    /// A screen saved while its program ran becomes one another program can go on under: a
    /// full-screen program leaves its last frame at the end (AT-5), an empty prompt goes.
    fn settle(&mut self, idle_prompt: bool) {
        let mut frame: Vec<Vec<u8>> = Vec::new();
        if self.term.modes().contains(Modes::ALT_SCREEN) {
            let base = self.term.first_abs_row() + self.term.history_len() as u64;
            let mut scratch = Vec::new();
            for y in 0..self.term.text_rows() as u64 {
                frame.push(self.encoded_row_plain(base + y, &mut scratch));
            }
        }
        self.term.program_gone();
        if idle_prompt {
            let prompt = |y: &usize| self.term.row_flags(*y).contains(RowFlags::PROMPT);
            if let Some(y) = (0..self.term.rows()).rev().find(prompt) {
                self.term.advance(format!("\x1b[{};1H\x1b[J", y + 1).as_bytes(), &mut self.history);
                self.term.set_row_marks(y, RowFlags::default());
            }
        }
        if !frame.is_empty() {
            let mut text = Vec::new();
            for row in frame {
                text.extend_from_slice(&row);
                text.extend_from_slice(b"\x1b[0m\x1b]8;;\x1b\\\r\n");
            }
            self.say(&String::from_utf8_lossy(&text));
        }
        self.term.drain_events().for_each(drop);
        self.term.clear_responses();
        self.changed = true;
    }
}

/// `dir` with the home folder as "~".
fn home_short(dir: &Path) -> String {
    let home = ferma_pty::home_dir();
    let s = match dir.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    };
    printable(&s, 200)
}

/// "Dec 15, 20:14"; with the year when it is not this one.
fn moment(unix: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some(t) = ferma_pty::local_time(unix) else { return String::new() };
    let this_year = ferma_pty::local_time(unix_now()).is_none_or(|n| n.year == t.year);
    let year = if this_year { String::new() } else { format!(" {}", t.year) };
    format!("{} {}{year}, {:02}:{:02}", MONTHS[(t.month as usize - 1) % 12], t.day, t.hour, t.minute)
}

impl Daemon {
    // ---- which tabs ----

    /// Whether tab `id` is pinned; None when there is no such tab.
    pub(super) fn pinned(&self, id: u32) -> Option<bool> {
        if self.pins.asleep.iter().any(|a| a.id == id) {
            return Some(true);
        }
        self.slot_of(id).map(|s| self.sessions[s].as_ref().is_some_and(|s| s.pin.is_some()))
    }

    pub(super) fn asleep(&mut self, id: u32) -> Option<&mut Asleep> {
        self.pins.asleep.iter_mut().find(|a| a.id == id)
    }

    /// A row of a tab list for a tab that is only an entry here.
    pub(super) fn asleep_info(a: &Asleep) -> SessionInfo<'_> {
        let m = &a.meta;
        SessionInfo {
            id: a.id,
            status: Status::Idle,
            name: &m.name,
            title: &m.title,
            cwd: &m.cwd,
            command: &m.command,
            cols: m.cols,
            rows: m.rows,
            started_unix: m.saved,
            muted: m.muted,
            pinned: true,
            asleep: true,
            conversation: m.talk.as_ref().map_or("", |t| t.id.as_str()),
            resumable: m.talk.as_ref().is_some_and(|t| {
                let argv = m.argv.as_ref();
                !t.lives() && (m.default_shell || argv.is_some_and(|a| crate::talk::arguments(a, &t.id).is_some()))
            }),
            ..SessionInfo::default()
        }
    }

    /// The pinned tabs of window `w` before the others, each part in its order: called after
    /// every change of a window's tabs, so no move or insert crosses the border (FR-TAB-15).
    pub(super) fn settle_tabs(&mut self, w: usize) {
        let mut tabs = std::mem::take(&mut self.windows[w].tabs);
        tabs.sort_by_key(|&id| self.pinned(id) != Some(true));
        self.windows[w].tabs = tabs;
        self.window_state_dirty = true;
        self.list_soon();
    }

    fn folder(&self, key: &str) -> Option<PathBuf> {
        self.pins.root.as_ref().map(|r| r.join(key))
    }

    /// The folder of an ordinary session's history.
    fn cache_folder(&self, id: u32) -> PathBuf {
        let name = format!("{}-{id}", std::process::id());
        self.settings.history_root.as_ref().map(|r| r.join(name)).unwrap_or_default()
    }

    /// FR-TAB-15: pins tab `id` or makes it an ordinary one again.
    pub(super) fn set_pinned(&mut self, id: u32, on: bool) -> Result<(), String> {
        let live = |s: &Session| s.kill.is_none();
        let known = self.asleep(id).is_some() || self.session(id).is_some_and(|s| live(s));
        if !known {
            return Err(format!("no session {id}"));
        }
        if self.pinned(id) == Some(on) {
            return Ok(());
        }
        let now = Instant::now();
        if on {
            if self.pins.foreign {
                return Err("Can't pin: the pinned tabs here were saved by a newer Ferma; update Ferma first".into());
            }
            let Some(root) = self.pins.root.clone() else { return Err("Can't pin: there is no home folder".into()) };
            prepare_root(&root).map_err(|e| format!("Can't pin: {}: {e}", root.display()))?;
            self.pins.keys += 1;
            let ms = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
            let key = format!("p{ms}-{}", self.pins.keys);
            let saves = self.session_budgets().disk;
            let cold = self.settings.budgets.cold;
            let Some(s) = self.session(id) else { return Err(format!("no session {id}")) };
            let mut pin = Pin::new(key.clone(), saves);
            pin.shown = unix_now();
            pin.hurry(now);
            s.pin = Some(pin);
            if saves {
                s.history.set_cold_budget(cold);
                s.history.keep(root.join(&key));
            }
        } else {
            // Asleep, it comes into memory first: an ordinary tab that ended, with its history.
            let Some(slot) = self.load(id) else { return Err(format!("no session {id}")) };
            let dir = self.cache_folder(id);
            let Some(s) = self.sessions[slot].as_mut() else { return Err(format!("no session {id}")) };
            if s.rests() {
                if s.pin.as_ref().is_some_and(|p| p.hinted) {
                    s.unhint();
                }
                s.asleep = false;
            }
            s.term.hold_scrollback(false);
            s.history.unkeep(dir);
            s.pin = None;
        }
        if let Some(w) = self.window_of(id) {
            self.settle_tabs(w);
        }
        self.pins.check_limits = true;
        self.list_now();
        self.window_state_dirty = true;
        Ok(())
    }

    /// The tab is closed for good: its history goes from the disk at once. True when it was
    /// only an entry here and nothing else is left to end.
    pub(super) fn forget_pin(&mut self, id: u32) -> bool {
        if let Some(i) = self.pins.asleep.iter().position(|a| a.id == id) {
            let a = self.pins.asleep.remove(i);
            if let Some(dir) = self.folder(&a.meta.key) {
                self.worker.discard(&dir);
            }
            self.remove_tab(id);
            self.list_now();
            self.nothing_left();
            return true;
        }
        let Some(slot) = self.slot_of(id) else { return false };
        let Some(s) = self.sessions[slot].as_mut() else { return false };
        if s.pin.take().is_some() {
            let dir = PathBuf::new();
            let none = Budgets { disk: false, ..Budgets::default() };
            let empty = History::new(s.id as u64, dir, none, None);
            std::mem::replace(&mut s.history, empty).forget();
            self.list_now();
        }
        false
    }

    /// Where the pinned tabs of the closing window `w` go: another window the user sees, and
    /// not one that closes as well (Close All).
    /// The quick terminal is none (FR-TAB-19): with nothing else they stay in their own.
    fn pins_go_to(&self, w: usize) -> Option<usize> {
        let shown = |i: usize| {
            let Some(slot) = self.windows[i].client.filter(|_| !self.windows[i].quick) else { return false };
            let closing = self.pins.ending.iter().any(|e| e.client == slot);
            let c = self.clients.get(slot).and_then(Option::as_ref);
            i != w && !closing && c.is_some_and(|c| !c.hidden && !c.leaving)
        };
        self.win(self.last_window).filter(|&i| shown(i)).or_else(|| (0..self.windows.len()).find(|&i| shown(i)))
    }

    // ---- sleeping and waking ----

    /// The tab as a session, read from the disk when it was only an entry here. Its program is
    /// not started (`wake`).
    pub(super) fn load(&mut self, id: u32) -> Option<usize> {
        if let Some(slot) = self.slot_of(id) {
            return Some(slot);
        }
        let i = self.pins.asleep.iter().position(|a| a.id == id)?;
        let meta = self.pins.asleep[i].meta.clone();
        let dir = self.folder(&meta.key)?;
        let config = self.term_config();
        let budgets = self.session_budgets();
        let owner = self.next_owner();
        let worker = self.worker.clone();
        let read = || {
            let state = ferma_history::read_state(&dir)?;
            let (saved, term, history) = unpack_tab(&state)?;
            let mut h = History::open(owner, dir.clone(), budgets, Some(worker.clone()), history)?;
            let t = Terminal::restore(config.clone(), term, &mut h)?;
            Some((saved, t, h))
        };
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok().flatten();
        // Cleared, and fermad was killed before the empty screen was saved: nothing is lost.
        let empty = || std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_none());
        let lost = read.is_none() && meta.saved > 0 && !empty();
        let (mut saved, term, history) = read.unwrap_or_else(|| {
            // NFR-REL-6: the rows on disk are still there.
            let h = History::recover(owner, dir, budgets, Some(worker));
            let mut t = Terminal::new(meta.cols as usize, meta.rows as usize, config.clone());
            t.start_rows_at(h.range().1);
            (meta.clone(), t, h)
        });
        self.pins.asleep.remove(i);
        // The list is written after the state (fermad may have been killed in between): where
        // the tab was and when is the state's word; its name and Mute Tab the list's.
        if saved.saved < meta.saved {
            (saved.saved, saved.cwd) = (meta.saved, meta.cwd.clone());
        }
        // The conversation is told by the list at once, unless it was not written any more.
        let talk = if saved.saved > meta.saved { saved.talk.take() } else { meta.talk.clone() };
        let mut s = Session {
            name: meta.name,
            title: meta.title,
            start_cwd: PathBuf::from(&saved.cwd),
            cwd: saved.cwd,
            command: meta.command,
            argv: meta.argv,
            default_shell: meta.default_shell,
            muted: meta.muted,
            talk,
            status: Status::Exited,
            source: Source::Explicit,
            exit_code: Some(0),
            eof: true,
            asleep: true,
            typed: !saved.idle_prompt,
            changed: true,
            ..Session::bare(id, ferma_pty::Pty::closed(0), term, history, config)
        };
        s.history.set_trimmed(s.history.trimmed() || saved.trimmed);
        let mut pin = Pin::new(meta.key, budgets.disk);
        pin.fresh = true;
        pin.warned = meta.warned;
        pin.saved = saved.saved;
        pin.shown = meta.shown;
        s.pin = Some(pin);
        guarded(&mut s, |s| {
            s.settle(saved.idle_prompt);
            if lost {
                s.say("\x1b[0;2m[the last screen could not be read; the history above it is whole]\x1b[0m\r\n");
            }
        });
        if lost {
            log!("session {id}: its saved screen cannot be read");
        }
        Some(insert(&mut self.sessions, s))
    }

    /// FR-SES-12: the tab is shown: its history is there, then its shell starts; one with a
    /// command of its own waits for Enter. `size`: the window's, when it is known.
    pub(super) fn wake(&mut self, id: u32, size: Option<(u16, u16)>) {
        // A session already, or loaded only to be read (Save History of a tab in the back).
        let asleep = |s: &Session| s.rests() && s.asleep && s.pin.as_ref().is_some_and(|p| !p.told);
        if self.pins.quiet || self.session(id).is_some_and(|s| !asleep(s)) {
            return;
        }
        let here = self.slot_of(id).is_some();
        let Some(slot) = self.load(id) else { return };
        if let Some((cols, rows)) = size {
            self.resize_session(id, cols, rows);
        }
        let Some(s) = self.sessions[slot].as_mut() else { return };
        let saved = s.pin.as_ref().map_or(0, |p| p.saved);
        if let Some(p) = s.pin.as_mut() {
            p.told = true;
        }
        if s.pin.as_ref().is_some_and(|p| p.hinted) {
            // Its program ended a moment ago, and the tab has not left memory yet.
            if here && !s.default_shell {
                // It still says what Enter does.
                return;
            }
            guarded(s, Session::unhint);
        }
        let when = if saved > 0 { format!("saved {} ", moment(saved)) } else { String::new() };
        if !s.default_shell {
            guarded(s, |s| {
                if saved > 0 {
                    s.say(&format!("\x1b[0;2m── {when}──\x1b[0m\r\n"));
                }
                s.hint();
            });
            return;
        }
        let dir = s.new_tab_dir();
        let there = self.folders.usable(&dir);
        if there {
            self.folders.vouch(&dir);
        }
        let is_shell = self.settings.default_command.is_empty();
        let Some(s) = self.sessions[slot].as_mut() else { return };
        guarded(s, |s| {
            if saved > 0 {
                let gone = if there { String::new() } else { format!(" in ~, {} is gone", home_short(&dir)) };
                s.say(&format!("\x1b[0;2m── {when}· new shell{gone} ──\x1b[0m\r\n"));
            }
            s.offer(is_shell);
            // Its start-up files erase nothing of what was saved.
            s.term.hold_scrollback(true);
        });
        if let Err(e) = self.start_program(id, false) {
            log!("session {id}: {e}");
            if let Some(s) = self.session(id) {
                guarded(s, |s| {
                    s.say(&format!("\x1b[0;2m[{}]\x1b[0m\r\n", printable(&e, 300)));
                    s.hint();
                });
            }
        }
    }

    /// A pinned tab without a program gets it, under what is on its screen: the same tab, the
    /// same number. `go_on`: with the conversation that was cut short in it (FR-AG-11). The
    /// error is for the user.
    pub(super) fn start_program(&mut self, id: u32, go_on: bool) -> Result<(), String> {
        let Some(slot) = self.slot_of(id) else { return Err("Can't restart: no such tab".into()) };
        let Some(s) = self.sessions[slot].as_ref() else { return Err("Can't restart: no such tab".into()) };
        if !s.rests() {
            return Err("Can't restart: its command is still running".into());
        }
        let Some(argv) = s.argv.clone().or_else(|| s.default_shell.then(Vec::new)) else {
            return Err(
                "Can't restart: this tab started before Ferma kept its command (an update came in between)".into()
            );
        };
        let (shell, mut cwd) = (s.default_shell, s.new_tab_dir());
        let on = s.continues().filter(|_| go_on);
        let goes_on = on.is_some();
        let argv = on.unwrap_or(argv);
        let (cols, rows) = (s.term.cols() as u16, s.term.rows() as u16);
        let home = ferma_pty::home_dir();
        if !self.folders.usable(&cwd) {
            if !shell {
                let shown = cwd.display();
                return Err(format!("Can't restart: its folder {shown} is gone or its disk does not answer"));
            }
            cwd = home.clone();
        }
        let new = NewSession {
            id,
            argv: if shell { self.settings.default_command.clone() } else { argv },
            cwd,
            name: String::new(),
            cols,
            rows,
            socket: self.settings.socket.clone(),
            history_dir: PathBuf::new(),
            budgets: self.session_budgets(),
            worker: None,
            config: self.term_config(),
            integration: if self.settings.shell_integration { crate::shell::dir() } else { None },
            run: self.run_id.clone(),
        };
        let marks = Session::prints_marks(&new);
        let started = match Session::launch(&new) {
            Err(_) if shell && new.cwd != home => Session::launch(&NewSession { cwd: home, ..new.clone() }),
            r => r,
        };
        let (pty, command) = started.map_err(|e| format!("Can't restart: {e}"))?;
        let Some(s) = self.sessions[slot].as_mut() else { return Err("Can't restart: no such tab".into()) };
        guarded(s, |s| s.unhint());
        let now = Instant::now();
        s.pty = pty;
        // The tab is still that of its own command.
        if !goes_on {
            s.command = command;
        }
        s.talk.iter_mut().for_each(|t| t.trying = goes_on);
        (s.marks, s.prompted, s.touched) = (marks, false, false);
        s.start_cwd = new.cwd;
        s.cwd.clear();
        s.cwd_foreign = false;
        s.exit_code = None;
        s.eof = false;
        s.asleep = false;
        s.typed = false;
        s.status = Status::Unknown;
        s.source = Source::Heuristic;
        s.status_message.clear();
        s.waits_for = 0;
        s.behind = Default::default();
        s.prompt = Default::default();
        s.commands.clear();
        s.line = Default::default();
        self.heads.forget();
        s.started = SystemTime::now();
        s.last_output = now;
        s.changed = true;
        let fd = s.pty.fd();
        if let Err(e) = self.poll.registry().register(&mut SourceFd(&fd), session_token(slot), Interest::READABLE) {
            log!("session {id}: its terminal cannot be watched: {e}");
        }
        self.counters.sessions_started += 1;
        self.window_state_dirty = true;
        log!("session {id} started again");
        Ok(())
    }

    /// Keys for a tab without a program: Enter starts it.
    pub(super) fn input_at_rest(&mut self, slot: usize, id: u32, bytes: &[u8]) {
        // `fermactl send`: nobody would read it, and it said nothing.
        if self.client(slot).is_some_and(|c| c.kind == Some(ferma_proto::ClientKind::Ctl)) {
            return self.reply_error(slot, "the tab has no program running: press Enter in it to start its shell");
        }
        if !bytes.contains(&b'\r') {
            return;
        }
        if let Err(e) = self.start_program(id, true) {
            return self.reply_error(slot, &e);
        }
        self.touched(id);
        // FR-AG-11: a new shell in place of the old one, as when the tab comes back.
        let is_shell = self.settings.default_command.is_empty();
        if let Some(s) = self.session(id).filter(|s| s.default_shell) {
            s.entered = Some(Instant::now());
            guarded(s, |s| s.offer(is_shell));
        }
    }

    /// The user typed into a pinned tab, or cleared it: from now on it is saved again, and what
    /// its program erases is erased.
    pub(super) fn touched(&mut self, id: u32) {
        let now = Instant::now();
        let Some(s) = self.session(id) else { return };
        if let Some(p) = s.pin.as_mut().filter(|p| p.fresh) {
            p.fresh = false;
            // The state that waits tells less than the one made from now on.
            p.unsent = None;
            p.touch(now);
            s.term.hold_scrollback(false);
        }
    }

    /// A tab without a program is saved as it is now, then its last line comes back: after
    /// Cmd+K, and when `history.disk` is turned on.
    pub(super) fn save_at_rest(&mut self, slot: usize) {
        let Some(s) = self.sessions[slot].as_ref() else { return };
        self.save_now(s.id);
        let Some(s) = self.sessions[slot].as_mut() else { return };
        guarded(s, |s| s.hint());
        if let Some(p) = s.pin.as_mut() {
            p.fresh = true;
            p.dirty = None;
            p.urgent = false;
        }
    }

    /// The program of a pinned tab ends and the tab stays (FR-TAB-15): the program goes into a
    /// session of its own without a tab, ended as any other (FR-SES-4). What the tab printed is
    /// saved before.
    pub(super) fn rest(&mut self, slot: usize) {
        let grace = self.settings.kill_grace;
        let now = Instant::now();
        let (none, owner, id) = (Budgets { disk: false, ..Budgets::default() }, self.next_owner(), self.next_id);
        let Some(s) = self.sessions[slot].as_mut().filter(|s| s.pin.is_some()) else { return };
        let fd = s.pty.fd();
        if fd >= 0 {
            let _ = self.poll.registry().deregister(&mut SourceFd(&fd));
        }
        s.keep_folder();
        let program = s.pty.pid();
        s.talk.iter_mut().for_each(|t| t.ends_with(program));
        let code = s.exit_code;
        let waiters = std::mem::take(&mut s.paste_waiters);
        let session = s.id;
        let pty = std::mem::replace(&mut s.pty, ferma_pty::Pty::closed(0));
        let mut husk = Session {
            husk: true,
            exit_code: code,
            ..Session::bare(
                id,
                pty,
                Terminal::new(1, 1, ferma_core::Config { max_history: 0, ..Default::default() }),
                History::new(owner, PathBuf::new(), none, None),
                s.config.clone(),
            )
        };
        self.next_id += 1;
        s.exit_code = Some(code.unwrap_or(0));
        s.asleep = code.is_none() || (s.default_shell && code == Some(0));
        s.status = Status::Exited;
        s.source = Source::Explicit;
        s.eof = true;
        (s.idle_armed, s.trim_armed, s.sync_since) = (false, false, None);
        s.writeq.clear();
        s.write_registered = false;
        s.line.running = None;
        s.line.name_due = None;
        // FR-TAB-17: the next run begins with none; the tab list that follows says so.
        s.progress = Default::default();
        s.offer = Offer::None;
        let note = match code {
            Some(c) if !s.asleep => format!("\x1b[0;2m[process exited with code {c}]\x1b[0m\r\n"),
            _ => String::new(),
        };
        guarded(s, |s| {
            s.settle(false);
            if !note.is_empty() {
                s.say(&note);
            }
            s.hint();
        });
        if let Some(p) = s.pin.as_mut() {
            p.missed = !p.saves;
            // What follows on the screen is only for who looks at it now.
            p.fresh = true;
            p.told = true;
            p.dirty = None;
            p.urgent = false;
        }
        // The husk's own end is nobody's news.
        husk.begin_kill(now, grace);
        self.more.retain(|&m| m != slot);
        insert(&mut self.sessions, husk);
        for w in waiters {
            self.reply(w, &Msg::PasteTaken { session });
        }
        self.screen_reset(session);
        self.window_state_dirty = true;
    }

    /// Tabs without a program that nobody looks at and that are on disk as they are go out of
    /// memory (NFR-MEM-10).
    pub(super) fn unload(&mut self) {
        if self.pins.hold_until.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.pins.hold_until = None;
        for slot in 0..self.sessions.len() {
            let Some(id) = self.sessions[slot].as_ref().filter(|s| s.rests()).map(|s| s.id) else { continue };
            let seen = self
                .clients
                .iter()
                .flatten()
                .any(|c| c.view == Some(id) || c.save.as_ref().is_some_and(|x| x.session == id));
            if seen {
                continue;
            }
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            let Some(p) = s.pin.as_mut() else { continue };
            // Shown again it wakes as any tab asleep, whether the disk has it already or not.
            p.told = false;
            let Some((s, p)) = self.sessions[slot].as_ref().and_then(|s| Some((s, s.pin.as_ref()?))) else { continue };
            // One that ended badly says so until Ferma quits.
            // Nor is one on disk that is not saved (`history.disk = false`).
            if !s.asleep || !p.saves || p.unsaved() || s.history.pending_writes() > 0 {
                continue;
            }
            let meta = s.meta(p);
            self.sessions[slot] = None;
            self.heads.forget();
            self.more.retain(|&m| m != slot);
            self.pins.asleep.push(Asleep { id, meta });
        }
    }

    /// A number no other history of this fermad has: what is still on its way to disk for a tab
    /// that slept never meets its next life.
    fn next_owner(&mut self) -> u64 {
        self.pins.serial += 1;
        (1 << 32) + self.pins.serial
    }

    // ---- saving ----

    /// The state of the session in `slot` goes to the history thread: as it is now, or the one
    /// that waits when nothing after it is to be saved.
    fn save(&mut self, slot: usize, now: Instant) {
        self.pins.serial += 1;
        let serial = self.pins.serial;
        let Some(dir) = self.sessions[slot].as_ref().and_then(|s| s.pin.as_ref()).and_then(|p| self.folder(&p.key))
        else {
            return;
        };
        let Some(s) = self.sessions[slot].as_mut() else { return };
        let Some(mut pin) = s.pin.take() else { return };
        let waiting = pin.unsent.take().filter(|u| s.history.is_current(&u.life)).map(|u| (u.at, u.state));
        let state = if pin.saves && !pin.fresh && pin.dirty.is_some() {
            let at = unix_now();
            let meta = Meta { saved: at, idle_prompt: s.idle_prompt(), ..s.meta(&pin) };
            Some((at, pack_tab(&meta, &s.term.snapshot(), &s.history.save_state())))
        } else {
            waiting
        };
        if let Some((at, state)) = state {
            // One made at once may hold half of what is drawn after the erasing.
            pin.settling &= pin.urgent;
            (pin.dirty, pin.urgent, pin.last_save) = (None, false, Some(now));
            let life = s.history.ticket(serial);
            match self.worker.save(life, &dir, state) {
                Ok(()) => {
                    s.history.saved();
                    pin.saving = Some((serial, at));
                }
                Err(state) => pin.hold(Unsent { due: now, at, life, state }),
            }
        }
        s.pin = Some(pin);
    }

    /// What the tab holds is saved now: its program has ended or is about to.
    pub(super) fn save_now(&mut self, id: u32) {
        let now = Instant::now();
        if let Some(slot) = self.slot_of(id)
            && let Some(p) = self.sessions[slot].as_mut().and_then(|s| s.pin.as_mut())
        {
            p.hurry(now);
            self.save(slot, now);
        }
    }

    /// Saves that are due, and the list of tabs.
    pub(super) fn save_due(&mut self, now: Instant) {
        let idle_after = self.settings.idle_after;
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_ref() else { continue };
            let Some(p) = s.pin.as_ref() else { continue };
            let is_due = |last_output| p.due(last_output, idle_after).is_some_and(|t| now >= t);
            // A state is made only for a thread that takes it: it costs milliseconds, and a
            // flood comes by here at every turn of the loop.
            if !is_due(s.last_output) || !self.worker.has_room() {
                continue;
            }
            // The loop was held up since it read last: the rest of a frame is no silence.
            if p.settling && !s.eof && s.pty.has_output() && !is_due(now) {
                continue;
            }
            self.save(slot, now);
        }
        let due = self.pins.list_sent.is_none() && self.pins.list_due.is_some_and(|t| now >= t);
        if due && self.worker.has_room() {
            self.write_list();
        }
    }

    /// The nearest deadline of `save_due`.
    pub(super) fn next_save(&self) -> Option<Instant> {
        // The history thread wakes the loop when it has room again.
        if !self.worker.has_room() {
            return None;
        }
        let idle_after = self.settings.idle_after;
        let tabs = self.sessions.iter().flatten();
        let tab = tabs.filter_map(|s| s.pin.as_ref()?.due(s.last_output, idle_after)).min();
        let list = self.pins.list_due.filter(|_| self.pins.list_sent.is_none());
        tab.into_iter().chain(list).min()
    }

    /// What the history thread has done of it.
    pub(super) fn saves_done(&mut self, now: Instant) {
        self.take_saves(now);
        self.finish_ending();
    }

    pub(super) fn take_saves(&mut self, now: Instant) {
        for d in self.worker.results() {
            if d.owner == 0 {
                if self.pins.list_sent == Some(d.serial) {
                    self.pins.list_sent = None;
                    if let Outcome::Failed { error, .. } = d.outcome {
                        log!("the list of pinned tabs was not saved: {error}");
                        self.pins.list_due = Some(now + save_gap());
                    }
                }
                continue;
            }
            let mine = |s: &&mut Session| s.history.owner() == d.owner;
            let Some(s) = self.sessions.iter_mut().flatten().find(mine) else { continue };
            let id = s.id;
            let Some(p) = s.pin.as_mut() else { continue };
            // Also of a save nobody waits for any more (`stop_saving`): what is erased goes.
            if let Some((ticket, _)) = &d.state {
                s.history.not_saved(ticket);
                if !p.saves {
                    s.history.erase_now();
                }
            }
            let Some((_, at)) = p.saving.filter(|x| x.0 == d.serial) else { continue };
            p.saving = None;
            match d.outcome {
                Outcome::Done => {
                    p.saved = at;
                    p.failed = None;
                    // The disk takes it again: the blocks of the history too, without Try Again.
                    let again = s.history.retry_disk();
                    if (std::mem::take(&mut p.noticed) || again) && s.disk_notice.take().is_some() {
                        let retried = Event::Notice { kind: Notice::HistoryDiskRetried, detail: "" };
                        self.broadcast_event(id, retried);
                    }
                    self.list_soon();
                }
                // Erased meanwhile: the state after that is due already.
                Outcome::Skipped => p.touch(now),
                Outcome::Failed { error, full } => {
                    if !p.fresh {
                        p.dirty.get_or_insert(now);
                    } else if let Some((life, state)) = d.state {
                        // Its program is gone: this may be the only state there is.
                        p.give_back(Unsent { due: now + save_gap(), at, life, state }, &s.history);
                    }
                    p.failed = Some(error.clone());
                    if !std::mem::replace(&mut p.noticed, true) && s.disk_notice.is_none() {
                        log!("session {id}: not saved: {error}");
                        let kind = if full { Notice::HistoryDiskFull } else { Notice::HistoryDiskFailed };
                        s.disk_notice = Some((kind, printable(&error, 512)));
                        self.broadcast_event(id, Event::Notice { kind, detail: &printable(&error, 512) });
                    }
                }
            }
        }
    }

    /// Try Again (NFR-REL-5): what could not be saved is saved now, or its failure told again.
    pub(super) fn retry_saves(&mut self) {
        let now = Instant::now();
        for p in self.sessions.iter_mut().flatten().filter_map(|s| s.pin.as_mut()) {
            p.retry(now);
        }
        if self.pins.list_due.is_some() {
            self.list_now();
        }
    }

    /// The list is written in a moment, with whatever else changes until then.
    pub(super) fn list_soon(&mut self) {
        if self.pins.list_due.is_none() {
            self.pins.list_due = Some(Instant::now() + LIST_AFTER);
        }
    }

    fn list_now(&mut self) {
        self.pins.list_due = Some(Instant::now());
    }

    fn write_list(&mut self) {
        let Some(root) = self.pins.root.clone().filter(|_| !self.pins.foreign) else {
            self.pins.list_due = None;
            return;
        };
        let file = root.join(LIST_FILE);
        let windows = self.saved_windows();
        if windows.is_empty() && !file.exists() {
            self.pins.list_due = None;
            return;
        }
        self.pins.serial += 1;
        let serial = self.pins.serial;
        if self.worker.put(serial, &file, pack_list(&windows, self.pins.total_warned)) {
            self.pins.list_due = None;
            self.pins.list_sent = Some(serial);
        }
    }

    /// The windows with their pinned tabs, as the list tells them.
    fn saved_windows(&self) -> Vec<SavedWindow> {
        let meta = |id: u32| -> Option<Meta> {
            if let Some(a) = self.pins.asleep.iter().find(|a| a.id == id) {
                return Some(a.meta.clone());
            }
            let s = self.sessions.iter().flatten().find(|s| s.id == id)?;
            Some(s.meta(s.pin.as_ref()?))
        };
        let saved = |w: &TabWindow| {
            let tabs: Vec<(u32, Meta)> = w.tabs.iter().filter_map(|&id| Some((id, meta(id)?))).collect();
            // In front as it was, else the pinned one that was in front last.
            let front = tabs.iter().find(|t| t.0 == w.active).or_else(|| tabs.iter().max_by_key(|t| t.1.shown));
            let front = front.map(|t| t.1.key.clone())?;
            let tabs = tabs.into_iter().map(|t| t.1).collect();
            Some(SavedWindow { id: w.id, frame: w.frame, front, tabs, quick: w.quick })
        };
        self.windows.iter().filter_map(saved).collect()
    }

    /// Everything on disk before fermad leaves: waits for the history thread, not for ever.
    pub(super) fn flush_pins(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        self.pins.list_due = Some(Instant::now());
        loop {
            let now = Instant::now();
            for p in self.sessions.iter_mut().flatten().filter_map(|s| s.pin.as_mut()) {
                p.urgent = p.dirty.is_some() && p.failed.is_none();
                if p.failed.is_some() {
                    (p.dirty, p.unsent) = (None, None);
                }
            }
            self.save_due(now);
            let waits = self.pins.list_due.is_some_and(|t| now >= t)
                || self.sessions.iter().flatten().any(|s| s.pin.as_ref().is_some_and(|p| p.awaited()));
            if (!waits && self.worker.idle()) || now >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
            for s in self.sessions.iter_mut().flatten() {
                s.history.collect();
            }
            self.saves_done(now);
        }
    }

    // ---- ending (FR-WIN-3) ----

    /// `End`: the sessions of this window, or all of them, end. With `EndHow::Ask` and work in
    /// one of them nothing ends and the window asks. Pinned tabs are saved first and stay;
    /// those of a window closed beside another go there, programs and all.
    pub(super) fn end(&mut self, client: usize, all: bool, how: EndHow) {
        let me = self.client_window(client);
        let target = me.filter(|_| !all).and_then(|w| self.pins_go_to(w));
        let mut ids: Vec<u32> = if all {
            self.sessions.iter().flatten().filter(|s| s.kill.is_none()).map(|s| s.id).collect()
        } else {
            me.map(|w| self.windows[w].tabs.clone()).unwrap_or_default()
        };
        if target.is_some() {
            ids.retain(|&id| self.pinned(id) != Some(true));
        }
        let mut busy = Vec::new();
        for &id in &ids {
            if let Some(what) = self.session(id).and_then(|s| s.busy_with()) {
                busy.push((id, what));
            }
        }
        if how == EndHow::Ask && !busy.is_empty() {
            let mut what = ListBuf::default();
            busy.iter().for_each(|b| what.push_str(&b.1));
            let pinned = busy.iter().filter(|b| self.pinned(b.0) == Some(true)).count() as u32;
            self.reply(client, &Msg::ConfirmEnd { all, what: what.as_list(), pinned });
            return;
        }
        let keep = how == EndHow::KeepBusy;
        ids.retain(|id| !(keep && busy.iter().any(|b| b.0 == *id)));
        let now = Instant::now();
        for &id in &ids {
            if let Some(slot) = self.slot_of(id)
                && let Some(p) = self.sessions[slot].as_mut().and_then(|s| s.pin.as_mut())
                && how != EndHow::Unsaved
                && (p.dirty.is_some() || p.unsent.is_some())
            {
                // A save on its way is of a moment ago, and the one after it counts.
                p.retry(now);
                if p.redraws(now) && p.dirty.is_some() {
                    // Half a frame is nothing to keep: in the next pause (`due`).
                    (p.dirty, p.urgent, p.settling) = (Some(now), true, true);
                } else {
                    self.save(slot, now);
                }
            }
        }
        self.ending_client_gone(client);
        self.pins.ending.push(Ending { client, all, how, ids, kept: keep && !busy.is_empty() });
        self.finish_ending();
    }

    /// The client is gone before its tabs were saved (the app was killed): they go on in the
    /// background, and the client that takes its number hears nothing of it.
    pub(super) fn ending_client_gone(&mut self, client: usize) {
        self.pins.ending.retain(|e| e.client != client);
    }

    /// Sessions wait for their last save: not the moment for a hand-over.
    pub(super) fn is_ending(&self) -> bool {
        !self.pins.ending.is_empty()
    }

    /// The pinned tabs are saved, or the user lets their newest output go: the sessions end.
    fn finish_ending(&mut self) {
        // One after another: each sees which others are closing too.
        for _ in 0..self.pins.ending.len() {
            if !self.pins.ending.is_empty() {
                let e = self.pins.ending.remove(0);
                self.finish_one(e);
            }
        }
    }

    fn finish_one(&mut self, e: Ending) {
        let pin = |d: &Daemon, id: u32| -> Option<(bool, Option<String>)> {
            let s = d.sessions.iter().flatten().find(|s| s.id == id)?;
            s.pin.as_ref().map(|p| (p.awaited(), p.failed.clone()))
        };
        if e.how != EndHow::Unsaved {
            let states: Vec<_> = e.ids.iter().filter_map(|&id| pin(self, id)).collect();
            if states.iter().any(|s| s.0) {
                self.pins.ending.push(e);
                return;
            }
            let failed: Vec<&String> = states.iter().filter_map(|s| s.1.as_ref()).collect();
            if let Some(error) = failed.first() {
                let tabs = failed.len() as u32;
                self.reply(e.client, &Msg::ConfirmUnsaved { all: e.all, tabs, error });
                return;
            }
        }
        let me = self.client_window(e.client);
        let target = me.filter(|_| !e.all).and_then(|w| self.pins_go_to(w));
        // Fronts as they are: the tabs that end first put others in front.
        let fronts: Vec<(u32, u32)> = self.windows.iter().map(|w| (w.id, w.active)).collect();
        self.pins.quiet = true;
        if let (Some(me), Some(to)) = (me, target) {
            let to = self.windows[to].id;
            let pinned: Vec<u32> =
                self.windows[me].tabs.iter().copied().filter(|&id| self.pinned(id) == Some(true)).collect();
            for id in pinned {
                self.take_tab(id);
                if let Some(w) = self.win(to) {
                    self.windows[w].tabs.push(id);
                }
            }
            if let Some(w) = self.win(to) {
                self.settle_tabs(w);
            }
            self.tell_window_again(to);
        }
        self.end_all(&e.ids, e.how != EndHow::Unsaved);
        self.pins.quiet = false;
        for (window, front) in fronts {
            if let Some(w) = self.win(window)
                && self.windows[w].tabs.contains(&front)
            {
                self.windows[w].active = front;
            }
        }
        // With the quick terminal on only Cmd+Q ends Ferma (FR-WIN-11).
        let seen = e.all || (target.is_none() && !self.stays());
        let live = self.sessions.iter().flatten().any(|s| s.kill.is_none() && !s.rests());
        self.reply(e.client, &Msg::Ended { all: e.all, kept: e.kept });
        if let Some(c) = self.client(e.client) {
            c.leaving = true;
        }
        if seen && !live && !e.kept {
            // Ferma quits: the next one finds these windows free, also before this one is gone.
            for c in self.clients.iter_mut().flatten().filter(|c| c.is_window()) {
                c.send(&Msg::NoSessions);
                c.view = None;
            }
            for w in &mut self.windows {
                w.client = None;
            }
            self.windows.retain(|w| !w.tabs.is_empty());
        }
        self.list_now();
        self.unload();
    }

    /// Ends sessions: a pinned tab stays without its program. `save`: with what it printed since
    /// its last save.
    pub(super) fn end_all(&mut self, ids: &[u32], save: bool) {
        for &id in ids {
            match self.slot_of(id) {
                Some(slot) if self.pinned(id) == Some(true) => {
                    if self.sessions[slot].as_ref().is_some_and(|s| !s.rests()) {
                        // One that draws all again was saved between two frames a moment ago: after
                        // the user asked for the end, so whatever was erased before that is gone.
                        // Once more would keep half of the next frame.
                        let now = Instant::now();
                        let drawing =
                            |s: &Session| s.pin.as_ref().is_some_and(|p| p.redraws(now) && p.last_save.is_some());
                        if save && !self.sessions[slot].as_ref().is_some_and(drawing) {
                            self.save(slot, now);
                        }
                        self.rest(slot);
                    }
                }
                Some(_) => {
                    self.close_session(id);
                }
                None => {}
            }
        }
    }

    /// fermad stops (a signal, `fermactl shutdown`): what is pinned is saved, then all ends.
    pub(super) fn stop_pins(&mut self) {
        let now = Instant::now();
        for slot in 0..self.sessions.len() {
            let pin = self.sessions[slot].as_ref().and_then(|s| s.pin.as_ref());
            if pin.is_some_and(|p| p.dirty.is_some()) {
                self.save(slot, now);
            }
        }
        self.pins.quiet = true;
    }

    // ---- limits (FR-HIS-9) ----

    /// Bytes on disk of every pinned tab.
    pub(super) fn pinned_bytes(&self) -> (u64, u64) {
        let open = self.sessions.iter().flatten().filter(|s| s.pin.is_some()).map(|s| s.history.cold_bytes());
        let asleep = self.pins.asleep.iter().map(|a| a.meta.bytes);
        open.chain(asleep).fold((0, 0), |(n, b), x| (n + 1, b + x))
    }

    /// Tells, once each, the windows of tabs whose history is near its limit.
    pub(super) fn limits(&mut self) {
        if !std::mem::take(&mut self.pins.check_limits) {
            return;
        }
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_ref() else { continue };
            let Some(p) = s.pin.as_ref() else { continue };
            let (id, full, trimmed) = (s.id, s.history.fullness(), s.history.trimmed());
            if p.warned || full < NEAR && !trimmed {
                continue;
            }
            let client = self.window_of(id).and_then(|w| self.windows[w].client);
            let Some(c) = client.and_then(|c| self.clients[c].as_mut()).filter(|c| !c.hidden) else { continue };
            let detail = if trimmed { "full" } else { "" };
            c.send(&Msg::SessionEvent { session: id, event: Event::Notice { kind: Notice::HistoryNearLimit, detail } });
            if let Some(p) = self.sessions[slot].as_mut().and_then(|s| s.pin.as_mut()) {
                p.warned = true;
            }
            self.list_soon();
        }
        let (_, used) = self.pinned_bytes();
        let limit = self.settings.cold_total;
        let near = limit > 0 && used as f64 >= limit as f64 * NEAR;
        if near && !self.pins.total_warned {
            let shown = |c: &&mut super::Client| c.is_window() && !c.hidden;
            if let Some(c) = self.clients.iter_mut().flatten().find(shown) {
                let detail = format!("{used} {limit}");
                let event = Event::Notice { kind: Notice::PinnedNearLimit, detail: &detail };
                c.send(&Msg::SessionEvent { session: 0, event });
                self.pins.total_warned = true;
                self.list_soon();
            }
        } else if !near && self.pins.total_warned {
            self.pins.total_warned = false;
            self.list_soon();
        }
    }

    /// The pinned tab with the most on disk gives its oldest segment up for the limit of all
    /// tabs. False when there is nothing to give.
    pub(super) fn trim_largest_pin(&mut self) -> bool {
        let open = self.sessions.iter().enumerate().filter_map(|(i, s)| {
            let s = s.as_ref().filter(|s| s.pin.is_some())?;
            Some((s.history.cold_bytes(), true, i))
        });
        let asleep = self.pins.asleep.iter().enumerate().map(|(i, a)| (a.meta.bytes, false, i));
        let Some((bytes, open, i)) = open.chain(asleep).max_by_key(|x| x.0).filter(|x| x.0 > 0) else { return false };
        self.pins.check_limits = true;
        if open {
            return self.sessions[i].as_mut().is_some_and(|s| s.history.drop_oldest_segment() > 0);
        }
        let Some(dir) = self.folder(&self.pins.asleep[i].meta.key) else { return false };
        let freed = ferma_history::drop_oldest_segment(&dir).unwrap_or(bytes);
        let m = &mut self.pins.asleep[i].meta;
        m.bytes = bytes.saturating_sub(freed.max(1));
        m.trimmed = true;
        self.list_soon();
        true
    }

    /// The settings changed: the limit of one tab and `history.disk` hold for the pinned ones at
    /// once. With the disk off nothing more of them is written; what was saved stays.
    pub(super) fn pin_budgets(&mut self) {
        let cold = self.settings.budgets.cold;
        let disk = self.session_budgets().disk;
        let now = Instant::now();
        let root = self.pins.root.clone();
        for slot in 0..self.sessions.len() {
            let waits = |s: &Session| s.pin.as_ref().is_some_and(|p| p.saves) && s.history.erase_waits();
            if !disk && self.sessions[slot].as_ref().is_some_and(waits) {
                // What is on disk was erased and waits for a state to take its place. It goes in
                // any case; the last state follows when the disk takes it.
                if let Some(s) = self.sessions[slot].as_mut() {
                    s.history.erase_now();
                }
                self.save(slot, now);
            }
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            let Some(p) = s.pin.as_mut() else { continue };
            if p.saves != disk {
                s.history.set_disk(disk);
                if !disk {
                    p.stop_saving();
                } else if let Some(root) = &root {
                    p.saves = true;
                    if !s.history.is_kept() {
                        s.history.keep(root.join(&p.key));
                    }
                    p.hurry(now);
                    if std::mem::take(&mut p.missed) && s.rests() {
                        // Its last words, without the line that says what Enter does.
                        guarded(s, Session::unhint);
                        if let Some(p) = s.pin.as_mut() {
                            p.fresh = false;
                        }
                        self.save_at_rest(slot);
                    }
                }
            }
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            let Some(p) = s.pin.as_mut() else { continue };
            s.history.set_cold_budget(cold);
            p.warned &= s.history.fullness() >= NEAR;
        }
        for a in &mut self.pins.asleep {
            a.meta.warned &= a.meta.bytes as f64 >= cold as f64 * NEAR;
        }
        self.pins.check_limits = true;
    }

    // ---- the start ----

    /// Where pinned tabs are kept (`~/Library/Application Support/Ferma/pinned/<socket>`).
    pub(super) fn pins_at(&mut self, root: Option<PathBuf>) {
        self.pins.root = root;
    }

    /// The pinned tabs of the last run: their windows with their tabs, all asleep. After a
    /// hand-over from a fermad that told nothing of them, those it did not know: in the window
    /// used last.
    pub fn load_pins(&mut self) {
        let Some(root) = self.pins.root.clone() else { return };
        ferma_history::finish_wipes(&root);
        let mut known: Vec<String> = self.pins.asleep.iter().map(|a| a.meta.key.clone()).collect();
        known.extend(self.sessions.iter().flatten().filter_map(|s| s.pin.as_ref()).map(|p| p.key.clone()));
        let folders: Vec<String> = std::fs::read_dir(&root)
            .map(|d| {
                let dirs = d.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
                dirs.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
            })
            .unwrap_or_default();
        let list = match std::fs::read(root.join(LIST_FILE)) {
            Ok(bytes) => unpack_list(&bytes),
            Err(_) if folders.is_empty() => return,
            Err(_) => List::Bad,
        };
        let mut windows = match list {
            List::Newer => {
                log!("the pinned tabs in {} are of a newer Ferma; left alone", root.display());
                self.pins.foreign = true;
                return;
            }
            List::Good(windows, warned) => {
                self.pins.total_warned |= warned;
                windows
            }
            List::Bad => {
                log!("the list of pinned tabs cannot be read; made again from their folders");
                self.list_now();
                Vec::new()
            }
        };
        if let Err(e) = prepare_root(&root) {
            log!("{}: {e}", root.display());
        }
        // One that was saved and has no folder was closed, and fermad was killed before the list
        // said so: the folder goes first.
        let closed = |t: &Meta| t.saved > 0 && !folders.contains(&t.key);
        for w in &mut windows {
            w.tabs.retain(|t| !known.contains(&t.key) && !closed(t));
        }
        // NFR-REL-6: a folder tells its own tab. The list may not have been written since (a
        // full disk, fermad killed); a tab that was closed has no folder of this name.
        let mut found: Vec<Meta> = Vec::new();
        for f in &folders {
            if known.contains(f) || windows.iter().any(|w| w.tabs.iter().any(|t| t.key == *f)) {
                continue;
            }
            let state = || ferma_history::read_state(&root.join(f)).unwrap_or_default();
            let told = || unpack_tab(&state()).map(|t| t.0).filter(|m| m.key == *f);
            let tab = if f.starts_with(ferma_history::GONE) { None } else { told().or_else(|| nameless(&root, f)) };
            match tab {
                Some(meta) => found.push(meta),
                None => self.worker.discard(&root.join(f)),
            }
        }
        if !found.is_empty() {
            log!("{} pinned tabs were not in the list", found.len());
            found.sort_by(|a, b| a.key.cmp(&b.key));
            self.list_now();
            match windows.iter_mut().find(|w| !w.quick) {
                Some(w) => w.tabs.append(&mut found),
                None => {
                    let front = found.iter().max_by_key(|t| t.shown).map(|t| t.key.clone()).unwrap_or_default();
                    windows.push(SavedWindow { id: 0, frame: Frame::default(), front, tabs: found, quick: false });
                }
            }
        }
        let handed_over = !self.windows.is_empty();
        for saved in windows.into_iter().filter(|w| !w.tabs.is_empty()) {
            // After a hand-over: with their own kind.
            let there = match saved.quick {
                _ if !handed_over => None,
                true => self.quick_group(),
                false => self.win(self.last_window).or_else(|| self.ordinary(|_| true)),
            };
            let w = there.unwrap_or_else(|| self.add_window());
            self.windows[w].quick = saved.quick;
            if !handed_over {
                self.windows[w].frame = saved.frame;
                if saved.id != 0 && self.win(saved.id).is_none() {
                    self.windows[w].id = saved.id;
                    self.next_window = self.next_window.max(saved.id.saturating_add(1));
                }
            }
            for meta in saved.tabs {
                let id = self.next_id;
                self.next_id += 1;
                if self.windows[w].tabs.is_empty() || (!handed_over && meta.key == saved.front) {
                    self.windows[w].active = id;
                }
                self.windows[w].tabs.push(id);
                self.pins.asleep.push(Asleep { id, meta });
            }
            if handed_over {
                self.settle_tabs(w);
            }
        }
        if !handed_over && let Some(w) = self.ordinary(|_| true) {
            self.last_window = self.windows[w].id;
        }
        if !self.pins.asleep.is_empty() {
            log!("{} pinned tabs", self.pins.asleep.len());
        }
    }

    /// What a hand-over did not tell (an older fermad, a part cut short) is told by the disk: a
    /// session whose history is in a folder of a pinned tab is that tab, and the tabs no session
    /// has are asleep.
    pub(super) fn pins_from_disk(&mut self) {
        let Some(root) = self.pins.root.clone() else { return };
        let saves = self.session_budgets().disk;
        let now = Instant::now();
        for s in self.sessions.iter_mut().flatten().filter(|s| s.pin.is_none() && s.kill.is_none()) {
            let dir = s.history.dir().to_path_buf();
            let key = dir.strip_prefix(&root).ok().and_then(Path::to_str).filter(|k| is_key(k));
            if let Some(key) = key {
                let mut p = Pin::new(key.to_string(), saves);
                p.shown = unix_now();
                p.hurry(now);
                s.history.still_kept();
                s.pin = Some(p);
            }
        }
        self.load_pins();
    }

    // ---- the hand-over (FR-SES-10) ----

    /// Format 4: Mute Tab and the pin of every session, the tabs asleep, the places of windows.
    pub(super) fn encode_pins(&self, o: &mut Out) {
        let sessions: Vec<&Session> = self.sessions.iter().flatten().collect();
        o.u32(sessions.len() as u32);
        for s in sessions {
            o.u32(s.id);
            for v in [s.muted, s.asleep, s.history.trimmed(), s.pin.is_some()] {
                o.u8(u8::from(v));
            }
            if let Some(p) = &s.pin {
                o.str(&p.key);
                let dirty = p.dirty.is_some() || p.saving.is_some();
                for v in [p.warned, p.saves, p.fresh, p.told, p.hinted, dirty, s.history.erase_waits()] {
                    o.u8(u8::from(v));
                }
                o.u64(p.saved);
                o.u64(p.shown);
                // Its only state, when the disk did not take it yet; else nothing.
                let unsent = p.unsent.as_ref().filter(|u| s.history.is_current(&u.life));
                o.u64(unsent.map_or(0, |u| u.at));
                o.bytes(unsent.map_or(&[], |u| &u.state));
            }
        }
        o.u32(self.pins.asleep.len() as u32);
        for a in &self.pins.asleep {
            o.u32(a.id);
            a.meta.encode(o);
        }
        o.u32(self.windows.len() as u32);
        for w in &self.windows {
            o.u32(w.id);
            for v in [w.frame.x, w.frame.y, w.frame.w, w.frame.h] {
                o.i32(v);
            }
        }
        o.u8(u8::from(self.pins.total_warned));
        o.u8(u8::from(self.pins.foreign));
    }

    pub(super) fn decode_pins(&mut self, r: &mut In<'_>) -> Option<()> {
        let now = Instant::now();
        let root = self.pins.root.clone();
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let (muted, asleep, trimmed, pinned) = (r.u8()? != 0, r.u8()? != 0, r.u8()? != 0, r.u8()? != 0);
            let pin = if pinned {
                let mut p = Pin::new(r.str()?, true);
                (p.warned, p.saves, p.fresh) = (r.u8()? != 0, r.u8()? != 0, r.u8()? != 0);
                (p.told, p.hinted) = (r.u8()? != 0, r.u8()? != 0);
                if r.u8()? != 0 {
                    p.touch(now);
                }
                let erased = r.u8()? != 0;
                (p.saved, p.shown) = (r.u64()?, r.u64()?);
                let (at, state) = (r.u64()?, r.bytes()?);
                Some((p, at, state, erased))
            } else {
                None
            };
            let Some(s) = self.sessions.iter_mut().flatten().find(|s| s.id == id) else { continue };
            (s.muted, s.asleep) = (muted, asleep);
            // Whether the prompt is an empty one is not known any more: it is kept. Nor what was
            // typed ahead for the next one (FR-AG-11).
            (s.typed, s.ahead) = (true, true);
            if let Some((mut p, at, state, erased)) = pin {
                if !state.is_empty() {
                    let life = s.history.ticket(0);
                    p.unsent = Some(Unsent { due: now, at, life, state: state.to_vec() });
                }
                // With `history.disk` off since as well: its files are those of a pinned tab.
                if p.saves || root.as_ref().is_some_and(|r| s.history.dir().starts_with(r)) {
                    s.history.still_kept();
                    s.history.set_trimmed(trimmed);
                    s.history.set_erase_waits(erased);
                }
                s.term.hold_scrollback(p.fresh && s.exit_code.is_none());
                s.pin = Some(p);
            }
        }
        for _ in 0..r.u32()? {
            let (id, meta) = (r.u32()?, Meta::decode(r)?);
            self.pins.asleep.push(Asleep { id, meta });
        }
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let frame = Frame { x: r.i32()?, y: r.i32()?, w: r.i32()?, h: r.i32()? };
            if let Some(w) = self.win(id) {
                self.windows[w].frame = frame;
            }
        }
        self.pins.total_warned = r.u8()? != 0;
        self.pins.foreign = r.u8()? != 0;
        self.list_soon();
        Some(())
    }
}

/// A tab of which only its history on disk is known: a shell in the home folder under it.
fn nameless(root: &Path, key: &str) -> Option<Meta> {
    let mut files = std::fs::read_dir(root.join(key)).ok()?.flatten();
    let ours = |e: &std::fs::DirEntry| {
        e.path().extension().is_some_and(|x| x == "fz") || e.file_name() == ferma_history::SCREEN_FILE
    };
    let segment = files.find(ours)?;
    let written = segment.metadata().ok()?.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let meta = Meta {
        key: key.into(),
        cwd: ferma_pty::home_dir().to_string_lossy().into_owned(),
        argv: Some(Vec::new()),
        default_shell: true,
        cols: 80,
        rows: 24,
        saved: written.as_secs(),
        ..Meta::default()
    };
    let mut o = Out(Vec::new());
    meta.encode(&mut o);
    // Read back: only a key that is a name of ours.
    Meta::decode(&mut In(&o.0))
}

/// The folder of all pinned tabs: of this user only, not in Time Machine (histories hold
/// secrets and change all the time). Made right every time, whoever made it: an error means no
/// tab is pinned there.
fn prepare_root(root: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(root)?;
    // Ours and a real folder: not a link to one somewhere else.
    let meta = std::fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.uid() != ferma_pty::current_uid() {
        return Err(std::io::Error::other("it is not a folder of this user"));
    }
    if meta.permissions().mode() & 0o777 != 0o700 {
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    }
    ferma_pty::exclude_from_backup(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(key: &str) -> Meta {
        Meta {
            key: key.into(),
            name: "имя".into(),
            title: "t".into(),
            cwd: "/tmp".into(),
            command: "claude".into(),
            argv: Some(vec!["claude".into(), "--resume".into()]),
            muted: true,
            idle_prompt: true,
            cols: 120,
            rows: 40,
            saved: 1_797_364_440,
            shown: 7,
            lines: 14_032,
            bytes: 1 << 40,
            ..Meta::default()
        }
    }

    #[test]
    fn the_list_reads_as_it_was_written() {
        let frame = Frame { x: -1200, y: 40, w: 960, h: 620 };
        let tabs = vec![meta("p1-1"), meta("p2-1")];
        let w = SavedWindow { id: 7, frame, front: "p2-1".into(), tabs, quick: false };
        let bytes = pack_list(&[w], true);
        let List::Good(back, warned) = unpack_list(&bytes) else { panic!("not read") };
        assert!(warned && back.len() == 1);
        assert_eq!((back[0].id, back[0].frame, back[0].front.as_str()), (7, frame, "p2-1"));
        assert_eq!(back[0].tabs, [meta("p1-1"), meta("p2-1")]);
    }

    #[test]
    fn the_conversations_are_after_all_that_an_older_ferma_reads() {
        // FR-AG-11: 0.1.24 reads this list and ours reads its one.
        let id = "3f2a9c1e-5b7d-4e21-9a60-8c4f1d2b7e55".to_string();
        let talk = Some(Talk { id, pid: 4711, started: 1_797_364_440_123_456, ..Talk::default() });
        let tabs = vec![meta("p1-1"), Meta { talk: talk.clone(), ..meta("p2-1") }];
        let one = |tabs| SavedWindow { id: 7, frame: Frame::default(), front: String::new(), tabs, quick: false };
        let bytes = pack_list(&[one(tabs.clone())], false);
        let List::Good(back, _) = unpack_list(&bytes) else { panic!("not read") };
        assert_eq!(back[0].tabs, tabs);
        // What 0.1.24 writes ends where its reader stops: the count of none and the number of the
        // quick terminal (FR-TAB-19) less.
        let plain = pack_list(&[one(vec![meta("p1-1"), meta("p2-1")])], false);
        let old = &plain[9..plain.len() - 8];
        assert!(bytes[9..].starts_with(old), "nothing before the end has changed");
        let mut file = plain[..5].to_vec();
        file.extend_from_slice(&ferma_history::checksum(old).to_le_bytes());
        file.extend_from_slice(old);
        let List::Good(back, _) = unpack_list(&file) else { panic!("the list of 0.1.24 is not read") };
        assert_eq!(back[0].tabs, [meta("p1-1"), meta("p2-1")]);
        // The folder of a tab, the same way.
        let state = pack_tab(&tabs[1], b"screen", b"history");
        assert_eq!(unpack_tab(&state), Some((tabs[1].clone(), &b"screen"[..], &b"history"[..])));
        let state = pack_tab(&tabs[0], b"screen", b"history");
        assert_eq!(unpack_tab(&state[..state.len() - 4]).unwrap().0, tabs[0]);
    }

    #[test]
    fn the_quick_terminal_is_after_all_that_an_older_ferma_reads() {
        // FR-TAB-19: 0.1.37 stops before its number and opens its tabs in an ordinary window.
        let one = |id, key, quick| {
            let (frame, front) = (Frame::default(), String::new());
            SavedWindow { id, frame, front, tabs: vec![meta(key)], quick }
        };
        let list = [one(3, "p1-1", false), one(5, "p2-1", true)];
        let bytes = pack_list(&list, false);
        let marks = |file: &[u8]| {
            let List::Good(back, _) = unpack_list(file) else { panic!("not read") };
            back.iter().map(|w| (w.id, w.tabs.len(), w.quick)).collect::<Vec<_>>()
        };
        assert_eq!(marks(&bytes), [(3, 1, false), (5, 1, true)]);
        let old = &bytes[9..bytes.len() - 4];
        let mut file = bytes[..5].to_vec();
        file.extend_from_slice(&ferma_history::checksum(old).to_le_bytes());
        file.extend_from_slice(old);
        assert_eq!(marks(&file), [(3, 1, false), (5, 1, false)], "the list 0.1.37 writes");
    }

    #[test]
    fn a_damaged_list_is_bad_and_a_newer_one_is_left_alone() {
        let (frame, front) = (Frame::default(), String::new());
        let w = SavedWindow { id: 1, frame, front, tabs: vec![meta("p1-1")], quick: false };
        let bytes = pack_list(&[w], false);
        for n in 0..bytes.len() {
            assert!(!matches!(unpack_list(&bytes[..n]), List::Good(..)), "cut at {n}");
            let mut bad = bytes.clone();
            bad[n] ^= 0x55;
            assert!(!matches!(unpack_list(&bad), List::Good(..)), "changed at {n}");
        }
        let mut newer = bytes.clone();
        newer[4] += 1;
        assert!(matches!(unpack_list(&newer), List::Newer));
    }

    #[test]
    fn the_folder_of_a_tab_is_always_one_of_ours() {
        // A list changed by hand must not name a folder elsewhere: closing the tab deletes it.
        for key in ["", "..", "../../Documents", "/etc", "a/b", "a\0b", "p 1"] {
            let mut o = Out(Vec::new());
            meta(key).encode(&mut o);
            assert!(Meta::decode(&mut In(&o.0)).is_none(), "{key:?}");
        }
    }

    #[test]
    fn a_failed_save_brings_back_neither_the_erased_nor_the_older() {
        // FR-IN-9, FR-HIS-9: a save fails while a later state of a tab without a program waits
        // for room, or after Cmd+K.
        let now = Instant::now();
        let mut h = History::new(1, PathBuf::new(), Budgets { disk: false, ..Budgets::default() }, None);
        let state = |h: &History, at: u64| Unsent { due: now, at, life: h.ticket(at), state: vec![at as u8] };
        let mut p = Pin::new("p".into(), true);
        p.fresh = true;
        let first = state(&h, 1);
        p.give_back(state(&h, 1), &h);
        assert_eq!(p.unsent.take().map(|u| u.at), Some(1), "the only one there is");

        p.saving = Some((1, 1));
        p.hold(state(&h, 2));
        assert_eq!(p.saving, None, "the end of the older save is no news");
        p.give_back(state(&h, 1), &h);
        assert_eq!(p.unsent.take().map(|u| u.at), Some(2), "the newer one stays");

        h.saved();
        h.clear();
        p.give_back(first, &h);
        assert!(p.unsent.is_none(), "erased: not kept for another try");
        p.give_back(state(&h, 3), &h);
        assert_eq!(p.unsent.map(|u| u.at), Some(3));
    }

    #[test]
    fn a_screen_drawn_again_is_saved_between_two_frames() {
        // NFR-REL-8: half a frame is what a crash would bring back.
        let t0 = Instant::now();
        let (ms, idle) = (Duration::from_millis, Duration::from_secs(5));
        let mut p = Pin::new("p".into(), true);
        assert!(!p.redraws(t0), "the first time its files go at once");
        p.erase(t0);
        assert_eq!(p.due(t0, idle), Some(t0 + FRAME_PAUSE), "saved at once, with what is drawn after");
        assert_eq!(p.due(t0 + ms(490), idle), Some(t0 + FRAME_MAX), "one that never pauses");
        // Saved; what comes next waits for the silence, not for the gap.
        (p.dirty, p.urgent, p.last_save) = (None, false, Some(t0 + ms(20)));
        assert!(p.redraws(t0 + ms(50)));
        p.touch(t0 + ms(50));
        assert_eq!(p.due(t0 + ms(60), idle), Some(t0 + ms(60) + idle));
        // Frame after frame: once in the gap, in a pause.
        p.erase(t0 + ms(100));
        let last = t0 + SAVE_GAP + ms(49);
        assert_eq!(p.due(last, idle), Some(last + FRAME_PAUSE));
        assert!(!p.urgent && !p.redraws(t0 + ms(100) + SAVE_GAP), "a minute later it is the first time again");
        // Cmd+K and the end of a program wait for nothing.
        let mut p = Pin::new("p".into(), true);
        p.hurry(t0);
        assert_eq!(p.due(t0 + ms(5), idle), Some(t0));
    }

    #[test]
    fn a_tab_is_saved_after_silence_and_at_most_once_in_the_gap() {
        // FR-HIS-9: quiet for `idle_after`; printing without a pause, once in the gap.
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let idle = s(5);
        let mut p = Pin::new("p".into(), true);
        assert_eq!(p.due(t0, idle), None, "nothing to save");
        p.touch(t0);
        assert_eq!(p.due(t0, idle), Some(t0 + idle), "after the silence");
        // Output all the time: not later than the gap after the first of it.
        assert_eq!(p.due(t0 + s(300), idle), Some(t0 + SAVE_GAP));
        // Saved a moment ago: the next one waits for the gap, however quiet it is.
        p.last_save = Some(t0 + s(10));
        p.dirty = Some(t0 + s(12));
        assert_eq!(p.due(t0 + s(12), idle), Some(t0 + s(10) + SAVE_GAP));
        p.hurry(t0);
        assert_eq!(p.due(t0 + s(12), idle), Some(t0 + s(12)), "erased: at once");
        p.saving = Some((1, 0));
        assert_eq!(p.due(t0, idle), None, "one at a time");
        let mut fresh = Pin::new("p".into(), true);
        fresh.fresh = true;
        fresh.hurry(t0);
        assert_eq!(fresh.due(t0, idle), None, "FR-SES-12: looked at, not used");
    }
}
