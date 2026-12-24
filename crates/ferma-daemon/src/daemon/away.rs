//! FR-AG-17: an agent waits, and nobody has touched its tab for a while: a command of the user's is
//! told, once a wait, and carries the word to where the user is (ADR-0024). FR-AG-19: so it is of what
//! concerns all agents of this Mac: none works any more, a limit of the account.

use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use ferma_client::json::quote;
use ferma_proto::{Limits, Status, request_outside};

use super::{Daemon, log};
use crate::session::{Session, Source};

/// Commands that run at once, at most: each has a thread, and one that never ends keeps it.
const MOST: usize = 16;

/// The longest `text`, in characters: an agent's own words may be a page.
const TEXT: usize = 200;
/// A tab that was in front for less than this was not seen: one passes it on the way to another.
const FLASH: Duration = Duration::from_secs(1);

/// What a tab waits for. The same thing told again (a reminder) is no new wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// The request on the screen, by its place (`Prompt::place`); 0: none is known.
    Request(u32),
    /// A message, by the turns that ended (`Session::turns`).
    Turn(u32),
}

/// The wait of a tab, and when the command is to be told of it.
#[derive(Clone, Debug, Default)]
pub struct Away {
    on: Option<On>,
    /// None with a wait: it was told, the user has seen it, or no command was set when it began.
    due: Option<Instant>,
    /// The user came to the tab: when, and the `due` before that. It may only flash by.
    shown: Option<(Instant, Instant)>,
    /// It waits since the end of a turn: what was said of it. The agent's reminder a minute later makes
    /// the status "waiting for input" and says nothing.
    pub ended: Option<String>,
}

impl Away {
    /// The status of the tab was told: it waits for `on`; `after`: the time, when a command is set.
    pub fn waits(&mut self, on: Option<On>, after: Option<Duration>, now: Instant) {
        if self.on != on {
            *self = Away { on, due: on.and(after).map(|a| now + a), ..Away::default() };
        }
    }

    /// The agent told what was known already: the wait is the same, though a request that is asked
    /// again has another number.
    pub fn reminded(&mut self, on: Option<On>) {
        if self.on.is_some() && on.is_some() {
            self.on = on;
        }
    }

    /// The user types in the tab: perhaps the answer, perhaps a draft that is left there.
    pub fn touched(&mut self, after: Duration, now: Instant) {
        if self.due.is_some() {
            self.due = Some(now + after);
        }
    }

    /// The user came to the tab, and sees what it waits for.
    fn shown(&mut self, now: Instant) {
        if let Some(due) = self.due.take() {
            self.shown = Some((now, due));
        }
    }

    /// The user went to another tab: this one was not seen if it was there for a moment only.
    fn left_for_another(&mut self, now: Instant) {
        if let Some((at, due)) = self.shown.take()
            && now.saturating_duration_since(at) < FLASH
        {
            self.due = Some(due);
        }
    }

    /// The user looks through the tab.
    fn seen(&mut self) {
        (self.due, self.shown) = (None, None);
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    #[cfg(test)]
    pub fn age(&mut self, by: Duration) {
        self.due = self.due.map(|t| t - by);
        self.shown = self.shown.map(|(at, due)| (at - by, due - by));
    }

    /// Whether the time has come: once.
    fn take(&mut self, now: Instant) -> bool {
        self.due.take_if(|t| now >= *t).is_some()
    }

    /// For a hand-over (FR-SES-10): the milliseconds left, None when there is nothing to tell.
    pub fn left(&self, now: Instant) -> Option<u32> {
        let left = self.due?.saturating_duration_since(now).as_millis();
        Some(u32::try_from(left).unwrap_or(u32::MAX))
    }

    /// The same in the next fermad, which numbers the requests anew.
    pub fn take_over(on: Option<On>, left: Option<u32>, now: Instant) -> Away {
        Away { on, due: on.and(left).map(|ms| now + Duration::from_millis(ms.into())), ..Away::default() }
    }
}

/// FR-AG-19: from this share of a limit on, in percent, it is told that it is nearly used up; and from
/// which on it may have stopped an agent (its error comes before the last figures).
const NEARLY: u8 = 90;
const USED_UP: u8 = 95;

/// The limits of an account (`Limits`), by their place here: the name in the line of the command, the
/// name in words, how long each lasts at most, in seconds.
const LIMITS: [(&str, &str, u64); 2] =
    [("five_hour", "5-hour limit", 5 * 3600), ("seven_day", "Week limit", 7 * 24 * 3600)];

/// Those that were told and have not reset by `wall` (Unix seconds): place, share, when it resets (0:
/// not told).
fn limits_now(l: &Limits, wall: u64) -> impl Iterator<Item = (usize, u8, u64)> + use<> {
    let all = [l.five_hours, l.seven_days].into_iter().enumerate();
    all.filter_map(|(i, l)| l.map(|(share, resets)| (i, share, resets))).filter(move |l| l.2 == 0 || l.2 > wall)
}

/// The limit an agent stands at that was stopped by one: `by`, what is known of it so far. The agent does
/// not tell which it was: the one more used, of equal the one that holds longer. Known once, only the
/// same limit used up anew takes its place, or another that is used up whole.
fn stands_at(by: (usize, u64), limits: &Limits, wall: u64) -> (usize, u64) {
    let new = |l: &(usize, u8, u64)| l.2 != 0 && l.1 >= USED_UP && (by.1 == 0 || l.0 == by.0 || l.1 == 100);
    limits_now(limits, wall).filter(new).max_by_key(|l| (l.1, l.2)).map_or(by, |(i, _, resets)| (i, resets))
}

/// Unix milliseconds, as `Found::written`.
pub fn wall_clock_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn wall_clock() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// FR-AG-19: what is to be told of all agents of this Mac, each once, when nobody has touched any tab
/// for as long as the command waits.
#[derive(Debug, Default)]
pub struct Mac {
    /// Some agent worked at the last look, by its own word.
    worked: bool,
    /// None works any more: when to tell it.
    stopped: Option<Instant>,
    /// Each limit is nearly used up: when to tell it, and until when that was told (Unix seconds).
    nearly: [(Option<Instant>, u64); 2],
    /// When the first limit resets that an agent stands at (Unix seconds; 0: none).
    ends: u64,
    /// One has reset: when to tell it.
    reset: Option<Instant>,
}

impl Mac {
    /// The user looks at a tab, and sees by the others that none works.
    fn seen(&mut self, after: Duration, now: Instant) {
        self.stopped = None;
        self.touched(after, now);
    }

    /// The user is at the Mac.
    fn touched(&mut self, after: Duration, now: Instant) {
        let [five, seven] = &mut self.nearly;
        for due in [&mut self.stopped, &mut five.0, &mut seven.0, &mut self.reset] {
            if due.is_some() {
                *due = Some(now + after);
            }
        }
    }

    /// When to look again.
    pub fn due(&self, now: Instant) -> Option<Instant> {
        self.due_at(now, if self.ends == 0 { 0 } else { wall_clock() })
    }

    pub fn due_at(&self, now: Instant, wall: u64) -> Option<Instant> {
        // The clock on the wall goes on while the Mac sleeps and this one does not: then it is late,
        // until anything else wakes fermad.
        let left = || Duration::from_secs(self.ends.saturating_sub(wall).max(1));
        let ends = (self.ends != 0).then(|| now.checked_add(left())).flatten();
        [self.stopped, self.nearly[0].0, self.nearly[1].0, self.reset, ends].into_iter().flatten().min()
    }

    #[cfg(test)]
    pub fn age(&mut self, by: Duration) {
        let [five, seven] = &mut self.nearly;
        for due in [&mut self.stopped, &mut five.0, &mut seven.0, &mut self.reset] {
            *due = due.map(|t| t - by);
        }
    }

    /// For a hand-over (FR-SES-10): what was told, and what waits to be.
    pub fn hand_over(&self, now: Instant) -> (u8, u32, [u64; 2]) {
        let left = self.stopped.map_or(0, |t| t.saturating_duration_since(now).as_millis().max(1));
        (self.worked.into(), u32::try_from(left).unwrap_or(u32::MAX), self.nearly.map(|n| n.1))
    }

    pub fn take_over(worked: u8, left: u32, told: [u64; 2], now: Instant) -> Mac {
        Mac {
            worked: worked != 0,
            stopped: (left != 0).then(|| now + Duration::from_millis(left.into())),
            nearly: told.map(|until| (None, until)),
            ..Mac::default()
        }
    }
}

/// What a line for the command has beside its own: the same in all of them.
struct Around {
    limits: String,
    /// Tabs with agents, without the one the line is of.
    working: usize,
    waiting: usize,
    prefix: String,
}

impl Around {
    /// The end of the line.
    fn json(&self) -> String {
        let Around { limits, working, waiting, prefix } = self;
        format!("\"limits\":{{{limits}}},\"working\":{working},\"waiting\":{waiting},\"prefix\":{}}}\n", quote(prefix))
    }
}

fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl Session {
    /// Whose status is of an agent: a known one in front, or a program that tells it itself.
    fn of_an_agent(&self) -> bool {
        (self.source == Source::Explicit || self.seen.agent.is_some()) && !self.asleep && self.kill.is_none()
    }

    /// What the tab waits for the user to do.
    pub fn waits_on(&self) -> Option<On> {
        if self.asleep || self.kill.is_some() {
            return None;
        }
        match self.status {
            Status::Asking => Some(On::Request(self.prompt.place().unwrap_or(0))),
            Status::Waiting => Some(self.prompt.front_n().map_or(On::Turn(self.turns), On::Request)),
            Status::TurnDone => Some(On::Turn(self.turns)),
            _ => None,
        }
    }

    /// The end of the turn it waits since, whatever a reminder has made of the status.
    fn ended(&self) -> Option<&str> {
        self.away.ended.as_deref().filter(|_| self.away.on == self.waits_on())
    }

    /// It stands until it is answered: the message of it comes with a sound (`ferma-telegram`).
    fn asks(&self) -> bool {
        matches!(self.status, Status::Asking | Status::Waiting) && self.ended().is_none()
    }

    /// The line the command gets: what a macOS notification says, and which wait it is of.
    fn told_away(&mut self, run: &str, around: &Around) -> String {
        let (fg, _) = self.look_in_front();
        let dir = self.current_dir();
        let cwd = dir.to_string_lossy().into_owned();
        // It leaves the Mac. The home folder has the name of the user; so may a title that no agent
        // set (of a shell, here or behind `ssh`), or the line that was typed, and the command of the
        // tab has all its arguments.
        let agent = self.seen.agent.map_or(fg.as_str(), |a| a.name());
        let mut info = self.info(agent, if is_home(&dir) { "~" } else { &cwd });
        if self.seen.agent.is_none() || self.seen.titled.is_none() || self.seen.titled != self.seen.group {
            info.title = "";
        }
        info.command = info.command.split(' ').next().unwrap_or_default();
        let title = info.display_title();
        // Only what the agent told itself: Codex writes the command it asks for into OSC 9. And not
        // the question of a form.
        let (status, message) = self.ended().map_or((self.status, &*self.status_message), |m| (Status::TurnDone, m));
        let said = self.source == Source::Explicit && !message.is_empty() && self.prompt.takes_a_message();
        let text = match status {
            Status::Asking => request_outside(message),
            _ if said => message.chars().take(TEXT).collect(),
            status => status.words().unwrap_or_default().to_string(),
        };
        format!(
            "{{\"event\":\"wait\",\"status\":{},\"text\":{},\"title\":{},\"cwd\":{},\
             \"agent\":{},\"session\":{},\"run\":{},\"wait\":{},\
             \"background\":{},\"context\":{},{}",
            quote(status.name()),
            quote(&text),
            quote(&title),
            quote(&cwd),
            self.seen.agent.map_or("null".into(), |a| quote(a.name())),
            self.id,
            quote(run),
            self.wait(),
            // In the middle of a turn it is not known.
            if matches!(self.waits_on(), Some(On::Turn(_))) { self.background } else { 0 },
            self.agent_info.context.map_or("null".into(), |c| c.to_string()),
            around.json(),
        )
    }
}

impl Daemon {
    /// How long a tab waits before the command is told; None: no command is set.
    fn away_after(&self) -> Option<Duration> {
        let c = &self.settings.config;
        (!c.notify_command.is_empty()).then(|| Duration::from_secs_f64(c.notify_command_after))
    }

    /// The same for a question: it may have a time of its own.
    fn question_after(&self) -> Option<Duration> {
        let own = self.settings.config.notify_question_after;
        self.away_after().map(|after| if own > 0.0 { Duration::from_secs_f64(own) } else { after })
    }

    /// The status of the tab in `slot` was told.
    pub(super) fn away_waits(&mut self, slot: usize) {
        let (after, question) = (self.away_after(), self.question_after());
        let Some(s) = self.sessions[slot].as_mut() else { return };
        s.away.waits(s.waits_on(), if s.asks() { question } else { after }, Instant::now());
        if s.status == Status::TurnDone {
            s.away.ended = Some(s.status_message.clone());
        }
    }

    /// The agent in the tab told its status, which is no news.
    pub(super) fn away_reminded(&mut self, session: u32) {
        if let Some(s) = self.session(session) {
            s.away.reminded(s.waits_on());
        }
    }

    /// The user did something in the tab: it is no time to call them there.
    pub(super) fn at_the_tab(&mut self, session: u32) {
        let (after, now) = (self.away_after().unwrap_or_default(), Instant::now());
        let question = self.question_after().unwrap_or_default();
        if let Some(s) = self.session(session) {
            s.away.touched(if s.asks() { question } else { after }, now);
        }
        self.mac.touched(after, now);
    }

    /// The user looks through a tab: scrolls, searches, copies. What it waits for is seen.
    pub(super) fn looks_through(&mut self, session: u32) {
        if let Some(s) = self.session(session) {
            s.away.seen();
        }
        self.mac.seen(self.away_after().unwrap_or_default(), Instant::now());
    }

    /// The user came to a tab: opened it, or its window came to the front with it. A click on a macOS
    /// notification brings a window first, the one used last, and then the tab, be it in another.
    pub(super) fn comes_to(&mut self, session: u32) {
        let now = Instant::now();
        let from = std::mem::replace(&mut self.came_to, session);
        if from != session
            && let Some(s) = self.session(from)
        {
            s.away.left_for_another(now);
        }
        if let Some(slot) = self.slot_of(session)
            && let Some(s) = self.sessions[slot].as_mut()
        {
            s.away.shown(now);
            // FR-WIN-6: a repository another program made here meanwhile, or put in the place of the
            // one that is watched: no news tells of these.
            let dir = s.current_dir();
            self.window_state_dirty |= s.line.place.look(&dir, &mut self.heads, now);
        }
        self.mac.seen(self.away_after().unwrap_or_default(), now);
    }

    /// Tells the command of the tabs whose time has come.
    pub(super) fn away_due(&mut self, now: Instant) {
        if self.stops() {
            return;
        }
        for (id, line) in self.away_lines(now) {
            self.tell_away(format_args!("session {id} waits"), line);
        }
    }

    /// Tells the command what has come due of all agents (FR-AG-19).
    pub(super) fn mac_due(&mut self, now: Instant) {
        if self.stops() {
            return;
        }
        for (what, line) in self.mac_lines(now, wall_clock()) {
            self.tell_away(format_args!("{what}"), line);
        }
    }

    fn tell_away(&self, what: std::fmt::Arguments<'_>, line: String) {
        let command = &self.settings.config.notify_command;
        if command.is_empty() {
            return;
        }
        log!("{what}: running {}", command[0]);
        if let Err(e) = start(command, line, &self.settings.socket) {
            log!("notifications.command: {e}");
        }
    }

    /// How many agents work, and how many wait for the user in tabs that are not muted; not `but`.
    fn agents_now(&self, but: u32) -> (usize, usize) {
        let (mut working, mut waiting) = (0, 0);
        for s in self.sessions.iter().flatten().filter(|s| s.id != but && s.of_an_agent()) {
            if s.status == Status::Working {
                working += 1;
            } else if !s.muted && s.waits_on().is_some() {
                waiting += 1;
            }
        }
        (working, waiting)
    }

    fn around(&self, but: u32) -> Around {
        let (working, waiting) = self.agents_now(but);
        let one = |(i, share, resets): (usize, u8, u64)| {
            format!("\"{}\":{{\"used\":{share},\"resets\":{resets}}}", LIMITS[i].0)
        };
        let limits = limits_now(&self.limits, wall_clock()).map(one).collect::<Vec<_>>().join(",");
        Around { limits, working, waiting, prefix: self.settings.config.notify_prefix.clone() }
    }

    /// What has come due of all agents: for the log, and the line for the command. `wall`: Unix seconds.
    pub(super) fn mac_lines(&mut self, now: Instant, wall: u64) -> Vec<(&'static str, String)> {
        let mut lines = Vec::new();
        let Some(after) = self.away_after() else {
            // What was told stays told.
            self.mac = Mac { nearly: self.mac.nearly.map(|n| (None, n.1)), ..Mac::default() };
            return lines;
        };
        let (working, waiting) = self.agents_now(0);
        // Of an agent without hooks it is known only that it prints: each repaint would be work that ends.
        let works = |s: &Session| s.of_an_agent() && s.status == Status::Working && s.source == Source::Explicit;
        if self.sessions.iter().flatten().any(works) {
            (self.mac.worked, self.mac.stopped) = (true, None);
        } else if std::mem::take(&mut self.mac.worked) {
            self.mac.stopped = Some(now + after);
        }
        let stopped = self.mac.stopped.is_some();
        if working > 0 && self.mac.stopped.is_some_and(|t| now >= t) {
            self.mac.stopped = Some(now + after);
        } else if self.mac.stopped.is_some_and(|t| now >= t) {
            // The message of a wait that is still to come will tell it.
            let waits = |s: &&Session| !s.muted && s.of_an_agent() && s.waits_on().is_some();
            self.mac.stopped = self.sessions.iter().flatten().filter(waits).filter_map(|s| s.away.due()).min();
        }
        if stopped && self.mac.stopped.is_none() && waiting > 0 {
            let background: usize = self.sessions.iter().flatten().filter(|s| !s.muted).map(|s| s.background).sum();
            let own = format!("\"background\":{background},");
            let text = format!("{waiting} waiting for you");
            lines.push(("all agents have stopped", self.of_all("all-stopped", "All agents have stopped", &text, &own)));
        }
        // Until when each limit holds an agent; when the first of these agents is told of; whether one was.
        let (mut held, mut tells, mut said, mut passed) = ([0; 2], [None; 2], [false; 2], false);
        self.mac.ends = 0;
        for s in self.sessions.iter_mut().flatten().filter(|s| !s.muted && s.waits_on().is_some()) {
            let Some(by) = s.limited.map(|by| stands_at(by, &self.limits, wall)) else { continue };
            s.limited = Some(by);
            let (i, resets) = by;
            held[i] = resets.max(held[i]);
            tells[i] = [s.away.due(), tells[i]].into_iter().flatten().min();
            said[i] |= s.away.due().is_none();
            passed |= resets != 0 && resets <= wall;
            if resets > wall && (self.mac.ends == 0 || resets < self.mac.ends) {
                self.mac.ends = resets;
            }
        }
        let mut full = [None; 2];
        for (i, share, resets) in limits_now(&self.limits, wall).filter(|l| l.1 >= NEARLY) {
            full[i] = Some((share, resets));
        }
        for (i, l) in full.into_iter().enumerate() {
            let (due, told) = &mut self.mac.nearly[i];
            let Some((share, resets)) = l.filter(|_| wall >= *told) else {
                *due = None;
                continue;
            };
            due.get_or_insert(now + after);
            // The agent may go on before that.
            *due = tells[i].filter(|_| !said[i]).max(*due);
            if due.take_if(|t| now >= *t).is_none() {
                continue;
            }
            let (name, words, lasts) = LIMITS[i];
            *told = if resets > wall { resets } else { wall + lasts };
            // Of one that stopped an agent the end of its turn has told, though the agent may go now.
            if held[i] > wall {
                continue;
            }
            let text = if resets > wall { format!("Resets {}", ferma_pty::when(resets, wall)) } else { String::new() };
            let (title, own) = (format!("{words} is at {share}%"), format!("\"limit\":\"{name}\","));
            lines.push(("a limit is nearly used up", self.of_all("limit", &title, &text, &own)));
        }
        if !passed {
            self.mac.reset = None;
            return lines;
        }
        self.mac.reset.get_or_insert(now + after);
        if self.mac.reset.take_if(|t| now >= *t).is_none() {
            return lines;
        }
        for (i, (name, words, _)) in LIMITS.into_iter().enumerate() {
            let mut stopped = 0;
            for s in self.sessions.iter_mut().flatten().filter(|s| !s.muted && s.waits_on().is_some()) {
                stopped += usize::from(s.limited.take_if(|by| by.0 == i && by.1 != 0 && by.1 <= wall).is_some());
            }
            if stopped > 0 {
                let own = format!("\"limit\":\"{name}\",\"stopped\":{stopped},");
                let text = format!("{} stopped because of it", counted(stopped, "agent"));
                let line = self.of_all("limit-reset", &format!("{words} has reset"), &text, &own);
                lines.push(("a limit has reset", line));
            }
        }
        lines
    }

    /// A line that is of no tab; `own`: its own fields, each with a comma after it.
    fn of_all(&self, event: &str, title: &str, text: &str, own: &str) -> String {
        let (title, text, around) = (quote(title), quote(text), self.around(0).json());
        format!("{{\"event\":\"{event}\",\"title\":{title},\"text\":{text},{own}{around}")
    }

    /// The tabs whose time has come, and what to tell of them.
    pub(super) fn away_lines(&mut self, now: Instant) -> Vec<(u32, String)> {
        let mut lines = Vec::new();
        for slot in 0..self.sessions.len() {
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            if !s.away.take(now) {
                continue;
            }
            // The agent may have ended and said nothing.
            self.window_state_dirty |= s.look_in_front().1;
            let agent = s.source == Source::Explicit || s.seen.agent.is_some();
            // Another wait would have a time of its own.
            if s.muted || !agent || s.waits_on().is_none() {
                continue;
            }
            let id = s.id;
            let around = self.around(id);
            if around.working == 0 {
                // This message says so.
                self.mac.stopped = None;
            }
            let Some(s) = self.sessions[slot].as_mut() else { continue };
            lines.push((id, s.told_away(&self.run_id, &around)));
        }
        lines
    }
}

fn is_home(dir: &Path) -> bool {
    let home = ferma_pty::home_dir();
    // A program tells its folder with the links resolved.
    dir == home || home.canonicalize().is_ok_and(|h| dir == h)
}

/// The program as the settings write it: `~/` is the home folder.
fn program(written: &str) -> PathBuf {
    written.strip_prefix("~/").map_or_else(|| PathBuf::from(written), |rest| ferma_pty::home_dir().join(rest))
}

/// Runs `command` with `line` on its stdin. On a thread: the start returns once macOS has checked
/// the program, which takes a new one seconds, and every tab would stand still. The thread waits
/// for the end of the program and writes to the log how it went, when it went wrong.
fn start(command: &[String], line: String, socket: &Path) -> io::Result<()> {
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    struct Runs;
    impl Drop for Runs {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let running = RUNNING.fetch_add(1, Ordering::Relaxed);
    let runs = Runs;
    if running >= MOST {
        return Err(io::Error::other(format!("{MOST} of them run already")));
    }
    let mut c = Command::new(program(&command[0]));
    c.args(&command[1..])
        .env("FERMA_SOCKET", socket)
        // It is of no tab, whatever fermad was started from.
        .env_remove("FERMA_SESSION")
        .env_remove("FERMA_RUN")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        // What it has to say goes to the log of fermad.
        .stderr(Stdio::inherit())
        .process_group(0);
    std::thread::Builder::new().name("ferma-away".into()).spawn(move || {
        let _runs = runs;
        let ended = c.spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                // One that reads nothing is free to.
                let _ = stdin.write_all(line.as_bytes());
            }
            child.wait()
        });
        match ended {
            Ok(status) if status.success() => {}
            Ok(status) => log!("notifications.command ended with {status}"),
            Err(e) => log!("notifications.command: {}: {e}", c.get_program().to_string_lossy()),
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_is_told_once_and_a_touch_puts_it_off() {
        // FR-AG-17.
        let (now, after) = (Instant::now(), Duration::from_secs(60));
        let mut a = Away::default();
        a.waits(Some(On::Turn(1)), Some(after), now);
        a.touched(after, now + after / 2);
        assert!(!a.take(now + after));
        // The reminder of the same turn moves nothing.
        a.waits(Some(On::Turn(1)), Some(after), now + after);
        assert!(a.take(now + after * 3 / 2));
        a.touched(after, now + after * 2);
        assert_eq!((a.due(), a.take(now + after * 9)), (None, false), "told");
        a.waits(Some(On::Request(1)), Some(after), now);
        a.waits(Some(On::Request(2)), Some(after), now + after / 2);
        assert_eq!(a.due(), Some(now + after * 3 / 2), "another request");
        // The same one, asked again.
        a.reminded(Some(On::Request(3)));
        a.waits(Some(On::Request(3)), Some(after), now + after);
        assert_eq!(a.due(), Some(now + after * 3 / 2));
        a.waits(None, Some(after), now);
        assert_eq!(a.due(), None);
        a.waits(Some(On::Turn(2)), None, now);
        assert_eq!(a.due(), None, "no command, no deadline");
    }

    #[test]
    fn the_home_folder_is_known_in_the_path_of_the_command() {
        assert_eq!(program("~/bin/tell"), ferma_pty::home_dir().join("bin/tell"));
        assert_eq!(program("/usr/bin/true"), Path::new("/usr/bin/true"));
    }
}
