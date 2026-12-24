//! Handing every session to a new fermad without stopping it (FR-SES-10).
//!
//! The old fermad writes its state to a file next to the socket, keeps the lock, the
//! listening socket and every PTY master open across exec and execs the new program
//! with `--resume`. The process stays the same, so the programs of the sessions stay
//! its children. Clients lose their connections and connect again.

use std::io::{self, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ferma_core::Terminal;
use ferma_history::History;
use ferma_proto::{Limits, Status};
use mio::Interest;
use mio::unix::SourceFd;

use super::bytes::{In, Out};
use super::{Away, Daemon, Mac, TabWindow, insert, log, session_token};
use crate::session::{Kill, KillStage, Session, Source};

const MAGIC: &[u8; 4] = b"FRMD";
/// 2: the ids, descriptors and pids of the sessions come first and never change.
/// 1 (fermad 8d6dcb1..5cee835): the same body without that part; still read.
const FORMAT: u8 = 12;

/// The state file of a hand-over: next to the socket, readable by the user only.
pub fn state_path(socket: &Path) -> PathBuf {
    socket.with_extension("handover")
}

fn source_byte(s: Source) -> u8 {
    match s {
        Source::Explicit => 2,
        Source::Terminal => 1,
        Source::Heuristic => 0,
    }
}

fn source_of(b: u8) -> Source {
    match b {
        2 => Source::Explicit,
        1 => Source::Terminal,
        _ => Source::Heuristic,
    }
}

fn kill_byte(k: &Option<Kill>) -> u8 {
    match k.as_ref().map(|k| k.stage) {
        None => 0,
        Some(KillStage::HungUp) => 1,
        Some(KillStage::Terminated) => 2,
        Some(KillStage::Killed) => 3,
    }
}

impl Daemon {
    /// Hands everything to the fermad at `path` (FR-SES-10). Returns only on failure:
    /// then this fermad goes on as before.
    pub(super) fn upgrade(&mut self, path: &Path) -> io::Error {
        let Some(lock) = self.settings.lock_fd else {
            return io::Error::other("this fermad was started without its lock descriptor");
        };
        if self.stops() {
            return io::Error::other(ferma_proto::STOPPING);
        }
        // Only a fermad that reads every format this one writes: anything else (another
        // program, an older fermad) would leave the sessions without an owner.
        if let Err(e) = check_target(path) {
            return e;
        }
        // Output already read stays consistent: let parsers come to rest first, and act on
        // what they produced (replies to the program, titles, bells).
        for _ in 0..50 {
            if self.sessions.iter().flatten().all(|s| s.term.at_rest() || s.pty.is_closed()) {
                break;
            }
            for slot in 0..self.sessions.len() {
                if self.sessions[slot].is_some() && !self.more.contains(&slot) {
                    self.more.push(slot);
                }
            }
            self.read_sessions();
            self.after_output(Instant::now());
            std::thread::sleep(Duration::from_millis(2));
        }
        self.after_output(Instant::now());
        // FR-HIS-7: saves stop and take their temporary files away; the window says nothing of
        // a save the new fermad does not know.
        for c in self.clients.iter_mut().flatten() {
            if let Some(save) = c.save.take() {
                save.finish();
            }
        }
        // The history thread finishes its writes and deletions: it does not survive exec. Their
        // results are taken first: a save that failed may ask for one more deletion.
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            // Only what is done: a block given to the thread now would be written by it and,
            // waiting in the state as well, by the new fermad once more.
            let quiet = self.worker.idle();
            for s in self.sessions.iter_mut().flatten() {
                s.history.take_results();
            }
            self.take_saves(Instant::now());
            if quiet && self.worker.idle() {
                break;
            }
            if Instant::now() >= end {
                // It would be cut off in the middle: a state that is made once, or the deletion
                // of what was erased or closed (FR-IN-9).
                return io::Error::other("the disk is slow to take the history; try again in a moment");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        #[allow(unused_mut)]
        let mut state = self.encode_state();
        // Debug builds only: tests reach the paths that a real hand-over meets rarely.
        #[cfg(debug_assertions)]
        {
            if std::env::var_os("FERMA_TEST_HANDOVER_CUT").is_some() {
                // Everything but the part every format keeps.
                let n = self.sessions.iter().flatten().count();
                state.truncate(4 + 1 + 4 + n * 12 + 4);
            }
            if std::env::var_os("FERMA_TEST_HANDOVER_FORMAT1").is_some() {
                // What fermad 8d6dcb1..5cee835 wrote: format 1, no part that never changes.
                let n = self.sessions.iter().flatten().count();
                state.drain(5..5 + 4 + n * 12);
                state[4] = 1;
            }
            if std::env::var_os("FERMA_TEST_HANDOVER_FORMAT3").is_some() {
                // What fermad 0.1.23 wrote: nothing is known there of pinned tabs.
                state[4] = 3;
            }
            if std::env::var_os("FERMA_TEST_HANDOVER_FORMAT6").is_some() {
                // What fermad 0.1.36 wrote: whose the requests are, and not what they ask.
                state[4] = 6;
            }
            if std::env::var_os("FERMA_TEST_HANDOVER_FORMAT9").is_some() {
                // Before anything was told of all agents (FR-AG-19).
                state[4] = 9;
            }
            if std::env::var_os("FERMA_TEST_HANDOVER_FORMAT10").is_some() {
                // Before each agent knew the limit it stands at.
                state[4] = 10;
            }
            if std::env::var_os("FERMA_TEST_HANDOVER_FORMAT11").is_some() {
                // Before the end of a turn was kept over a reminder.
                state[4] = 11;
            }
            if let Some(ms) = std::env::var("FERMA_TEST_HANDOVER_DELAY").ok().and_then(|v| v.parse().ok()) {
                std::thread::sleep(Duration::from_millis(ms));
            }
        }
        let file = state_path(&self.settings.socket);
        if let Err(e) = write_private(&file, &state) {
            // A part of it may be there: screens and history, on a disk that is full.
            return undo(&[], &file, e);
        }
        let mut fds: Vec<RawFd> = vec![lock, self.listener.as_raw_fd()];
        fds.extend(self.sessions.iter().flatten().map(|s| s.pty.fd()).filter(|&fd| fd >= 0));
        for &fd in &fds {
            if let Err(e) = ferma_pty::set_inherited(fd, true) {
                return undo(&fds, &file, e);
            }
        }
        let mut args: Vec<String> = Vec::new();
        let mut old = self.settings.args.iter();
        while let Some(a) = old.next() {
            if matches!(a.as_str(), "--resume" | "--lock-fd" | "--listener-fd") {
                old.next();
                continue;
            }
            args.push(a.clone());
        }
        if !args.iter().any(|a| a == "--socket") {
            args.extend(["--socket".into(), self.settings.socket.to_string_lossy().into_owned()]);
        }
        log!("handing {} sessions over to {}", self.sessions.iter().flatten().count(), path.display());
        #[cfg(debug_assertions)]
        let path = &std::env::var_os("FERMA_TEST_HANDOVER_EXEC").map_or_else(|| path.to_path_buf(), PathBuf::from);
        let e = std::process::Command::new(path)
            .args(&args)
            .arg("--resume")
            .arg(&file)
            .arg("--lock-fd")
            .arg(lock.to_string())
            .arg("--listener-fd")
            .arg(self.listener.as_raw_fd().to_string())
            .exec();
        undo(&fds, &file, e)
    }

    pub(super) fn encode_state(&mut self) -> Vec<u8> {
        let mut o = Out(Vec::new());
        o.0.extend_from_slice(MAGIC);
        o.u8(FORMAT);
        // Kept as it is in every format: whatever cannot read the rest still owns the
        // programs and their terminals.
        let n = self.sessions.iter().flatten().count();
        o.u32(n as u32);
        for s in self.sessions.iter().flatten() {
            o.u32(s.id);
            o.i32(s.pty.fd());
            o.i32(s.pty.pid());
        }
        o.u32(self.next_id);
        o.u32(self.next_window);
        o.u32(self.last_window);
        o.u32(self.windows.len() as u32);
        for w in &self.windows {
            o.u32(w.id);
            o.u32(w.active);
            o.u32(w.tabs.len() as u32);
            for &t in &w.tabs {
                o.u32(t);
            }
        }
        let count_at = o.0.len();
        o.u32(n as u32);
        let mut first_record = 0..0;
        for s in self.sessions.iter_mut().flatten() {
            let start = o.0.len();
            o.u32(s.id);
            o.i32(s.pty.fd());
            o.i32(s.pty.pid());
            for v in [&s.name, &s.title, &s.cwd, &s.command, &s.status_message] {
                o.str(v);
            }
            o.str(&s.start_cwd.to_string_lossy());
            o.u8(u8::from(s.default_shell));
            o.u8(s.status as u8);
            o.u8(source_byte(s.source));
            o.u8(u8::from(s.exit_code.is_some()));
            o.i32(s.exit_code.unwrap_or(0));
            o.u64(s.started.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
            o.u8(u8::from(s.activity));
            o.u8(u8::from(s.attention));
            o.u8(u8::from(s.eof));
            o.u8(kill_byte(&s.kill));
            o.u64(s.bytes_read);
            o.u32(s.panics);
            let (a, b) = s.writeq.as_slices();
            o.u32((a.len() + b.len()) as u32);
            o.0.extend_from_slice(a);
            o.0.extend_from_slice(b);
            o.str(&s.history.dir().to_string_lossy());
            o.bytes(&s.term.snapshot());
            o.bytes(&s.history.hand_over());
            if first_record.is_empty() {
                first_record = start..o.0.len();
            }
        }
        // Format 3: each session's arguments (FR-SES-5, Restart Tab Command), after the records,
        // where an older fermad does not look.
        o.u32(n as u32);
        for s in self.sessions.iter().flatten() {
            o.u32(s.id);
            match &s.argv {
                Some(argv) => {
                    o.u8(1);
                    o.u32(argv.len() as u32);
                    for a in argv {
                        o.str(a);
                    }
                }
                None => o.u8(0),
            }
        }
        // Format 4: pinned tabs, Mute Tab and the places of windows (FR-TAB-15), after the rest.
        self.encode_pins(&mut o);
        // Format 5: the conversations with agents (FR-AG-11).
        self.encode_talks(&mut o);
        // Format 6 (FR-AG-14): whether the agent's prompt may have a text that was not sent, and the
        // requests nobody answered yet.
        o.u32(self.sessions.iter().flatten().count() as u32);
        for s in self.sessions.iter().flatten() {
            o.u32(s.id);
            o.u8(s.prompt.text());
            let asks = s.prompt.asks();
            o.u8(asks.len() as u8);
            for (of, what) in asks {
                o.str(of);
                o.u8(what);
            }
        }
        // Format 7 (FR-AG-1): what each of them asks; then (FR-AG-15) the agents that go on behind
        // the agent of each session.
        for s in self.sessions.iter().flatten() {
            let texts = s.prompt.texts();
            o.u8(texts.len() as u8);
            for what in texts {
                o.str(what);
            }
        }
        for s in self.sessions.iter().flatten() {
            let (flags, ms, agents) = s.behind.hand_over();
            o.u8(flags);
            o.u64(ms);
            o.u8(agents.len() as u8);
            for (id, what) in agents {
                o.str(id);
                o.str(what);
            }
        }
        // Format 8 (FR-TAB-19): which window is the quick terminal, 0 for none; whether it is on: 0
        // not told, 1 off, 2 on.
        o.u32(self.quick_group().map_or(0, |w| self.windows[w].id));
        o.u8(self.quick_on.map_or(0, |on| 1 + u8::from(on)));
        // Format 9 (FR-AG-17): how long until the command is told of each session, in milliseconds;
        // 0: nothing to tell. Then what its requests are to each other.
        let now = Instant::now();
        for s in self.sessions.iter().flatten() {
            o.u32(s.away.left(now).map_or(0, |ms| ms.max(1)));
            let (answered, ages) = s.prompt.hand_over_order(now);
            answered.into_iter().for_each(|n| o.u8(n));
            ages.for_each(|ms| o.u32(ms));
        }
        // Format 10: what each agent left in the background (FR-AG-17), whether a limit stopped it; then
        // what was told of all agents (FR-AG-19).
        for s in self.sessions.iter().flatten() {
            o.u32(s.background as u32);
            o.u8(s.limited.is_some().into());
        }
        let (worked, left, told) = self.mac.hand_over(now);
        o.u8(worked);
        o.u32(left);
        told.into_iter().for_each(|t| o.u64(t));
        // In format 10 it was one for all agents.
        let by = self.sessions.iter().flatten().find_map(|s| s.limited).unwrap_or_default();
        o.u64(by.0 as u64);
        o.u64(by.1);
        // Format 11 (FR-AG-19): the limit each agent stands at; the limits of the account (FR-AG-13), a
        // share of 255 for one not told, and when they were.
        for s in self.sessions.iter().flatten() {
            let (i, resets) = s.limited.unwrap_or_default();
            o.u8(i as u8);
            o.u64(resets);
        }
        for l in [self.limits.five_hours, self.limits.seven_days] {
            let (share, resets) = l.unwrap_or((u8::MAX, 0));
            o.u8(share);
            o.u64(resets);
        }
        o.u64(self.limits_at);
        // Format 12 (FR-AG-17): the end of the turn each waits since.
        for s in self.sessions.iter().flatten() {
            o.u8(s.away.ended.is_some().into());
            o.str(s.away.ended.as_deref().unwrap_or_default());
        }
        // Debug builds only: a damaged file naming the first session twice.
        #[cfg(debug_assertions)]
        if std::env::var_os("FERMA_TEST_HANDOVER_DUP").is_some() && !first_record.is_empty() {
            let copy = o.0[first_record.clone()].to_vec();
            o.0.splice(first_record.end..first_record.end, copy);
            o.0[count_at..count_at + 4].copy_from_slice(&(n as u32 + 1).to_le_bytes());
        }
        #[cfg(not(debug_assertions))]
        let _ = (count_at, first_record);
        o.0
    }

    /// Takes over what an older fermad handed over (`--resume`). A session whose state
    /// cannot be read goes on with a blank screen; none is left without an owner.
    pub fn resume(&mut self, file: &Path) -> io::Result<()> {
        let state = std::fs::read(file)?;
        let _ = std::fs::remove_file(file);
        let mut r = In(&state);
        if r.take(4) != Some(MAGIC.as_slice()) {
            return Err(io::Error::other("the hand-over state is not fermad's"));
        }
        let format = r.u8().unwrap_or(0);
        // Descriptors that cannot be a session's terminal: ours, and any seen twice.
        let reserved: Vec<i32> =
            [self.settings.lock_fd, Some(self.listener.as_raw_fd())].into_iter().flatten().collect();
        let mut used = reserved.clone();
        let mut owned: Vec<(u32, i32, i32)> = Vec::new();
        if format >= 2 {
            for _ in 0..r.u32().unwrap_or(0) {
                let Some(entry) = (|| Some((r.u32()?, r.i32()?, r.i32()?)))() else { break };
                if owned.iter().any(|o| o.0 == entry.0) || (entry.1 >= 0 && used.contains(&entry.1)) {
                    log!("hand-over state names session {} or descriptor {} twice; skipped", entry.0, entry.1);
                    continue;
                }
                if entry.1 >= 0 {
                    used.push(entry.1);
                }
                owned.push(entry);
            }
        }
        let mut taken = Vec::new();
        let mut pins_told = false;
        let mut prompts: Vec<(u32, crate::prompt::Prompt)> = Vec::new();
        let mut texts: Vec<Vec<String>> = Vec::new();
        let mut behind: Vec<crate::behind::Behind> = Vec::new();
        let mut away: Vec<u32> = Vec::new();
        let mut left_by: Vec<(usize, Option<(usize, u64)>)> = Vec::new();
        let mut ended: Vec<Option<String>> = Vec::new();
        if (1..=FORMAT).contains(&format) {
            if self.decode_state(&mut r, &reserved, &mut taken).is_none() {
                log!("the hand-over state is cut short; the rest of the sessions go on blank");
            } else if format >= 3 {
                // Only after whole records: past a cut one the bytes are not where they belong.
                let whole = self.decode_argv(&mut r).is_some();
                pins_told = format >= 4 && whole && self.decode_pins(&mut r).is_some();
                if format >= 4 && !pins_told {
                    log!("the hand-over state of the pinned tabs is cut short");
                }
                let talks_told = format >= 5 && pins_told && self.decode_talks(&mut r).is_some();
                if format >= 5 && pins_told && !talks_told {
                    log!("the hand-over state of the conversations is cut short");
                }
                if format >= 6 && talks_told {
                    for _ in 0..r.u32().unwrap_or(0) {
                        let Some(of) = (|| {
                            let (id, text) = (r.u32()?, r.u8()?);
                            let asks: Vec<_> =
                                (0..r.u8()?).map(|_| Some((r.str()?, r.u8()?))).collect::<Option<_>>()?;
                            let mut prompt = crate::prompt::Prompt::default();
                            prompt.take_over(text, asks.into_iter(), Instant::now());
                            Some((id, prompt))
                        })() else {
                            break;
                        };
                        prompts.push(of);
                    }
                    for _ in 0..if format >= 7 { prompts.len() } else { 0 } {
                        let Some(of) = (|| (0..r.u8()?).map(|_| r.str()).collect::<Option<_>>())() else { break };
                        texts.push(of);
                    }
                    for _ in 0..if texts.len() == prompts.len() { texts.len() } else { 0 } {
                        let Some(of) = (|| {
                            let (flags, ms) = (r.u8()?, r.u64()?);
                            let agents = (0..r.u8()?).map(|_| Some((r.str()?, r.str()?))).collect::<Option<_>>()?;
                            Some(crate::behind::Behind::take_over(flags, ms, agents, Instant::now()))
                        })() else {
                            break;
                        };
                        behind.push(of);
                    }
                    // Format 8: which window is the quick terminal, whether it is on (FR-TAB-19).
                    if format >= 8
                        && behind.len() == prompts.len()
                        && let (Some(quick), Some(on)) = (r.u32(), r.u8())
                    {
                        for w in &mut self.windows {
                            w.quick = quick != 0 && w.id == quick;
                        }
                        self.quick_on = [None, Some(false), Some(true)].get(usize::from(on)).copied().flatten();
                        for (_, prompt) in prompts.iter_mut().take(if format >= 9 { usize::MAX } else { 0 }) {
                            let Some((left, answered, ages)) = (|| {
                                let (left, answered) = (r.u32()?, [r.u8()?, r.u8()?]);
                                let ages = (0..prompt.count()).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
                                Some((left, answered, ages))
                            })() else {
                                break;
                            };
                            prompt.take_over_order(answered, &ages, Instant::now());
                            away.push(left);
                        }
                        for _ in 0..if format >= 10 && away.len() == prompts.len() { away.len() } else { 0 } {
                            let (Some(n), Some(limited)) = (r.u32(), r.u8()) else { break };
                            left_by.push((n as usize, (limited != 0).then_some((0, 0))));
                        }
                        if format >= 10
                            && left_by.len() == prompts.len()
                            && let (Some(worked), Some(left)) = (r.u8(), r.u32())
                            && let [Some(a), Some(b), Some(c), Some(d)] = [r.u64(), r.u64(), r.u64(), r.u64()]
                        {
                            self.mac = Mac::take_over(worked, left, [a, b], Instant::now());
                            for by in left_by.iter_mut().filter_map(|l| l.1.as_mut()) {
                                *by = (usize::from(c == 1), d);
                            }
                            let whole = format >= 11 && self.limits_from(&mut r, &mut left_by).is_some();
                            for _ in 0..if format >= 12 && whole { prompts.len() } else { 0 } {
                                let (Some(is), Some(said)) = (r.u8(), r.str()) else { break };
                                ended.push((is != 0).then_some(said));
                            }
                        }
                    }
                }
            }
        } else {
            log!("hand-over state format {format} is not known here; the sessions go on blank");
        }
        for &(id, fd, pid) in owned.iter().filter(|o| !taken.iter().any(|t| t.0 == o.0 || (o.1 >= 0 && t.1 == o.1))) {
            self.adopt_blank(id, fd, pid);
            self.next_id = self.next_id.max(id + 1);
        }
        // FR-AG-14: a fermad older than format 6 told nothing of these: in doubt a reply is given
        // back, until the next message sent in the tab.
        for s in self.sessions.iter_mut().flatten() {
            let mut asks = None;
            let at = prompts.iter().position(|p| p.0 == s.id);
            let left = at.and_then(|i| away.get(i).copied());
            match at {
                Some(i) => {
                    s.prompt = std::mem::take(&mut prompts[i].1);
                    asks = texts.get_mut(i).map(std::mem::take);
                    s.behind = behind.get_mut(i).map(std::mem::take).unwrap_or_default();
                    (s.background, s.limited) = left_by.get(i).copied().unwrap_or_default();
                }
                None => {
                    let asks = (s.status == Status::Asking).then(Default::default);
                    s.prompt.take_over(1, asks.into_iter(), Instant::now());
                }
            }
            s.prompt.take_over_texts(asks, if s.status == Status::Asking { &s.status_message } else { "" });
            if s.agent_free() {
                s.agents_go_on();
            }
            // FR-AG-17: what was told, or began under a fermad that told nobody, is not told now.
            s.away = Away::take_over(s.waits_on(), left.filter(|&ms| ms != 0), Instant::now());
            let now = (s.status == Status::TurnDone).then(|| s.status_message.clone());
            s.away.ended = at.and_then(|i| ended.get_mut(i)?.take()).or(now);
        }
        // Every session in some window: the first, or a new one when none was read. A
        // window reconnecting with a number that is gone gets one no client shows yet.
        let shown: Vec<u32> = self.windows.iter().flat_map(|w| w.tabs.iter().copied()).collect();
        // The program of a pinned tab that ends (`rest`) has no tab.
        let sessions = self.sessions.iter().flatten().filter(|s| s.kill.is_none());
        let orphans: Vec<u32> = sessions.map(|s| s.id).filter(|id| !shown.contains(id)).collect();
        if !orphans.is_empty() {
            let w = self.ordinary(|_| true).unwrap_or_else(|| self.add_window());
            self.windows[w].tabs.extend(orphans);
        }
        if !pins_told {
            self.pins_from_disk();
        }
        self.pins.hold_until = Some(Instant::now() + Duration::from_secs(10));
        // The screens rebuilt here are no new output: without this every tab came back as one at
        // work with something unread.
        let now = Instant::now();
        for s in self.sessions.iter_mut().flatten() {
            s.last_input = now;
        }
        // Programs that ended during the hand-over: their SIGCHLD went to the old process.
        self.reap();
        self.window_state_dirty = true;
        Ok(())
    }

    /// Format 11: the limit each agent stands at, and the limits themselves.
    fn limits_from(&mut self, r: &mut In<'_>, left_by: &mut [(usize, Option<(usize, u64)>)]) -> Option<()> {
        for (_, by) in left_by {
            let (i, resets) = (r.u8()?, r.u64()?);
            *by = by.map(|_| (usize::from(i == 1), resets));
        }
        let mut limit = || Some((r.u8()?, r.u64()?));
        let (five, seven) = (limit()?, limit()?);
        let told = |l: (u8, u64)| (l.0 <= 100).then_some(l);
        self.limits = Limits { five_hours: told(five), seven_days: told(seven) };
        self.limits_at = r.u64()?;
        // The windows come back to what they knew: old ones are not shown as of now for a moment.
        self.limits_as_of = self.limits_known_since(super::away::wall_clock_ms());
        Some(())
    }

    /// `taken`: the id and descriptor of every session rebuilt here.
    /// Format 3: the arguments of the sessions taken over; a session without them (or a part
    /// cut short) has no restart.
    fn decode_argv(&mut self, r: &mut In<'_>) -> Option<()> {
        for _ in 0..r.u32()? {
            let id = r.u32()?;
            let argv = if r.u8()? != 0 {
                let mut argv = Vec::new();
                for _ in 0..r.u32()? {
                    argv.push(r.str()?);
                }
                Some(argv)
            } else {
                None
            };
            if let Some(s) = self.sessions.iter_mut().flatten().find(|s| s.id == id) {
                s.argv = argv;
            }
        }
        Some(())
    }

    fn decode_state(&mut self, r: &mut In<'_>, reserved: &[i32], taken: &mut Vec<(u32, i32)>) -> Option<()> {
        self.next_id = r.u32()?;
        self.next_window = r.u32()?;
        self.last_window = r.u32()?;
        for _ in 0..r.u32()? {
            let (id, active) = (r.u32()?, r.u32()?);
            let tabs = (0..r.u32()?).map(|_| r.u32()).collect::<Option<Vec<u32>>>()?;
            // Format 4 tells its place at the end (`decode_pins`).
            self.windows.push(TabWindow {
                id,
                tabs,
                active,
                client: None,
                frame: Default::default(),
                quick: false,
                used: 0,
            });
        }
        let now = Instant::now();
        for _ in 0..r.u32()? {
            let (id, fd, pid) = (r.u32()?, r.i32()?, r.i32()?);
            let (name, title, cwd, command, status_message) = (r.str()?, r.str()?, r.str()?, r.str()?, r.str()?);
            let start_cwd = PathBuf::from(r.str()?);
            let default_shell = r.u8()? != 0;
            let status = Status::from_u8(r.u8()?).unwrap_or_default();
            let source = source_of(r.u8()?);
            let has_exit = r.u8()? != 0;
            let code = r.i32()?;
            let exit_code = has_exit.then_some(code);
            let started = SystemTime::UNIX_EPOCH + Duration::from_secs(r.u64()?);
            let (activity, attention, eof) = (r.u8()? != 0, r.u8()? != 0, r.u8()? != 0);
            let kill = r.u8()?;
            let (bytes_read, panics) = (r.u64()?, r.u32()?);
            let writeq = r.bytes()?.iter().copied().collect();
            let history_dir = PathBuf::from(r.str()?);
            let snap = r.bytes()?;
            let history = r.bytes()?;
            // The whole record is read: a damaged one is skipped without shifting the next.
            if taken.iter().any(|t| t.0 == id || (fd >= 0 && t.1 == fd)) || (fd >= 0 && reserved.contains(&fd)) {
                log!("hand-over state names session {id} or descriptor {fd} twice; skipped");
                continue;
            }
            let config = self.term_config();
            let budgets = self.session_budgets();
            let worker = Some(self.worker.clone());
            let mut history = History::take_over(id as u64, history_dir.clone(), budgets, worker.clone(), history)
                .unwrap_or_else(|| History::new(id as u64, history_dir, budgets, worker));
            // Rows a smaller hot history of this version does not hold go to the warm tier.
            let term = Terminal::restore(config.clone(), snap, &mut history).unwrap_or_else(|| {
                log!("session {id}: its screen cannot be read; it goes on blank");
                let mut t = Terminal::new(80, 24, config.clone());
                // Its rows go on where the history ends.
                t.start_rows_at(history.range().1);
                t
            });
            let Some(pty) = adopt_pty(id, fd, pid) else { continue };
            let kill = match kill {
                0 => None,
                k => Some(Kill {
                    stage: match k {
                        1 => KillStage::HungUp,
                        2 => KillStage::Terminated,
                        _ => KillStage::Killed,
                    },
                    deadline: now + self.settings.kill_grace,
                }),
            };
            let s = Session {
                name,
                title,
                cwd,
                start_cwd,
                command,
                // Format 3 tells its arguments after the records (`decode_argv`).
                default_shell,
                status,
                source,
                status_message,
                exit_code,
                kill,
                started,
                activity,
                attention,
                eof,
                writeq,
                changed: true,
                bytes_read,
                panics,
                ..Session::bare(id, pty, term, history, config)
            };
            self.install_taken(s, fd);
            taken.push((id, fd));
            log!("session {id} taken over");
        }
        Some(())
    }

    /// A session whose state was lost on the way: its program and terminal go on, with
    /// a blank screen and no history.
    fn adopt_blank(&mut self, id: u32, fd: i32, pid: i32) {
        let Some(pty) = adopt_pty(id, fd, pid) else { return };
        let config = self.term_config();
        let history_dir = self
            .settings
            .history_root
            .as_ref()
            .map(|r| r.join(format!("{}-{id}", std::process::id())))
            .unwrap_or_default();
        let budgets = self.session_budgets();
        let term = Terminal::new(80, 24, config.clone());
        let history = History::new(id as u64, history_dir, budgets, Some(self.worker.clone()));
        let s = Session {
            command: String::from("(continued after an update)"),
            changed: true,
            ..Session::bare(id, pty, term, history, config)
        };
        self.install_taken(s, fd);
        log!("session {id} taken over without its state");
    }

    fn install_taken(&mut self, s: Session, fd: i32) {
        let id = s.id;
        let slot = insert(&mut self.sessions, s);
        if fd >= 0 {
            if let Err(e) = self.poll.registry().register(&mut SourceFd(&fd), session_token(slot), Interest::READABLE) {
                log!("session {id}: its terminal cannot be watched: {e}");
            }
            self.more.push(slot);
            self.pty_write(slot);
        }
    }
}

/// The terminal of a session handed over, or None when its descriptor is gone (the
/// session is then dropped: nothing would read or write it).
fn adopt_pty(id: u32, fd: i32, pid: i32) -> Option<ferma_pty::Pty> {
    if fd < 0 {
        return Some(ferma_pty::Pty::closed(pid));
    }
    match ferma_pty::Pty::adopt(fd, pid) {
        Ok(p) => Some(p),
        Err(e) => {
            log!("session {id}: {e}");
            None
        }
    }
}

/// The formats a program reads, by `--state-formats`: a fermad reads ours or it is not
/// handed anything. Waits at most two seconds for the answer.
fn check_target(path: &Path) -> io::Result<()> {
    use std::io::Read;
    let mut child = std::process::Command::new(path)
        .arg("--state-formats")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // Read on a thread: a program that leaves something holding its output open must not
    // hold fermad past the deadline.
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut o) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = o.read_to_string(&mut s);
            let _ = tx.send(s);
        });
    }
    let answer = rx.recv_timeout(Duration::from_secs(2));
    if child.try_wait()?.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let Ok(out) = answer else {
        return Err(io::Error::other(format!("{} does not answer --state-formats", path.display())));
    };
    let reads = |name: &str, ours: u8| {
        let mut words = out.split_whitespace();
        while let Some(w) = words.next() {
            if w == name {
                return words.next().and_then(|v| v.parse::<u8>().ok()).is_some_and(|v| v >= ours);
            }
        }
        false
    };
    if reads("FRMD", FORMAT) && reads("FRMS", ferma_core::SNAPSHOT_FORMAT) && reads("FRMY", ferma_history::STATE_FORMAT)
    {
        Ok(())
    } else {
        Err(io::Error::other(format!("{} cannot take these sessions over", path.display())))
    }
}

/// What `fermad --state-formats` prints.
pub fn state_formats() -> String {
    format!("FRMD {FORMAT} FRMS {} FRMY {}", ferma_core::SNAPSHOT_FORMAT, ferma_history::STATE_FORMAT)
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// The exec did not happen: descriptors close on exec again, the state goes.
fn undo(fds: &[RawFd], file: &Path, e: io::Error) -> io::Error {
    for &fd in fds {
        let _ = ferma_pty::set_inherited(fd, false);
    }
    let _ = std::fs::remove_file(file);
    log!("hand-over failed: {e}");
    e
}
