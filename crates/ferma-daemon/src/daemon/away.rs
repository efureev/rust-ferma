//! FR-AG-17: an agent waits, and nobody has touched its tab for a while: a command of the user's is
//! told, once a wait, and carries the word to where the user is (ADR-0024).

use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ferma_client::json::quote;
use ferma_proto::{Status, request_outside};

use super::{Daemon, log};
use crate::session::{Session, Source};

/// Commands that run at once, at most: each has a thread, and one that never ends keeps it.
const MOST: usize = 16;

/// The longest `text`, in characters: an agent's own words may be a page.
const TEXT: usize = 200;

/// What a tab waits for. The same thing told again (a reminder) is no new wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    /// The request on the screen, by its place (`Prompt::place`); 0: none is known.
    Request(u32),
    /// A message, by the turns that ended (`Session::turns`).
    Turn(u32),
}

/// The wait of a tab, and when the command is to be told of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Away {
    on: Option<On>,
    /// None with a wait: it was told, or no command was set when it began.
    due: Option<Instant>,
}

impl Away {
    /// The status of the tab was told: it waits for `on`; `after`: the time, when a command is set.
    pub fn waits(&mut self, on: Option<On>, after: Option<Duration>, now: Instant) {
        if self.on != on {
            *self = Away { on, due: on.and(after).map(|a| now + a) };
        }
    }

    /// The agent told what was known already: the wait is the same, though a request that is asked
    /// again has another number.
    pub fn reminded(&mut self, on: Option<On>) {
        if self.on.is_some() && on.is_some() {
            self.on = on;
        }
    }

    /// The user is at the tab.
    pub fn touched(&mut self, after: Duration, now: Instant) {
        if self.due.is_some() {
            self.due = Some(now + after);
        }
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    #[cfg(test)]
    pub fn age(&mut self, by: Duration) {
        self.due = self.due.map(|t| t - by);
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
        Away { on, due: on.and(left).map(|ms| now + Duration::from_millis(ms.into())) }
    }
}

impl Session {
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

    /// The line the command gets: what a macOS notification says, and which wait it is of; `prefix`:
    /// which Ferma calls.
    fn told_away(&mut self, run: &str, prefix: &str) -> String {
        let (fg, _) = self.look_in_front();
        let dir = self.current_dir();
        let cwd = dir.to_string_lossy().into_owned();
        // It leaves the Mac. The home folder has the name of the user; so may the title of a shell, or
        // the line that was typed, and the command of the tab has all its arguments.
        let agent = self.seen.agent.map_or(fg.as_str(), |a| a.name());
        let mut info = self.info(agent, if is_home(&dir) { "~" } else { &cwd });
        if self.seen.titled.is_none() || self.seen.titled != self.seen.group {
            info.title = "";
        }
        info.command = info.command.split(' ').next().unwrap_or_default();
        let title = info.display_title();
        // Only what the agent told itself: Codex writes the command it asks for into OSC 9. And not
        // the question of a form.
        let said = self.source == Source::Explicit && !self.status_message.is_empty() && self.prompt.takes_a_message();
        let text = match self.status {
            Status::Asking => request_outside(&self.status_message),
            _ if said => self.status_message.chars().take(TEXT).collect(),
            status => status.words().unwrap_or_default().to_string(),
        };
        format!(
            "{{\"status\":{},\"text\":{},\"title\":{},\"cwd\":{},\"agent\":{},\"session\":{},\"run\":{},\"wait\":{},\
             \"background\":{},\"prefix\":{}}}\n",
            quote(self.status.name()),
            quote(&text),
            quote(&title),
            quote(&cwd),
            self.seen.agent.map_or("null".into(), |a| quote(a.name())),
            self.id,
            quote(run),
            self.wait(),
            // In the middle of a turn it is not known.
            if matches!(self.waits_on(), Some(On::Turn(_))) { self.background } else { 0 },
            quote(prefix),
        )
    }
}

impl Daemon {
    /// How long a tab waits before the command is told; None: no command is set.
    fn away_after(&self) -> Option<Duration> {
        let c = &self.settings.config;
        (!c.notify_command.is_empty()).then(|| Duration::from_secs_f64(c.notify_command_after))
    }

    /// The status of the tab in `slot` was told.
    pub(super) fn away_waits(&mut self, slot: usize) {
        let after = self.away_after();
        let Some(s) = self.sessions[slot].as_mut() else { return };
        s.away.waits(s.waits_on(), after, Instant::now());
    }

    /// The agent in the tab told its status, which is no news.
    pub(super) fn away_reminded(&mut self, session: u32) {
        if let Some(s) = self.session(session) {
            s.away.reminded(s.waits_on());
        }
    }

    /// The user did something in the tab: it is no time to call them there.
    pub(super) fn at_the_tab(&mut self, session: u32) {
        let after = self.away_after().unwrap_or_default();
        if let Some(s) = self.session(session) {
            s.away.touched(after, Instant::now());
        }
    }

    /// Tells the command of the tabs whose time has come.
    pub(super) fn away_due(&mut self, now: Instant) {
        if self.stops() {
            return;
        }
        for (id, line) in self.away_lines(now) {
            let command = &self.settings.config.notify_command;
            if command.is_empty() {
                continue;
            }
            log!("session {id} waits: running {}", command[0]);
            if let Err(e) = start(command, line, &self.settings.socket) {
                log!("notifications.command: {e}");
            }
        }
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
            lines.push((s.id, s.told_away(&self.run_id, &self.settings.config.notify_prefix)));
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
