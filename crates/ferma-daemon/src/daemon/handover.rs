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
use ferma_proto::Status;
use mio::Interest;
use mio::unix::SourceFd;

use super::{Daemon, TabWindow, insert, log, session_token};
use crate::session::{Kill, KillStage, Session, Source};

const MAGIC: &[u8; 4] = b"FRMD";
const FORMAT: u8 = 1;

/// The state file of a hand-over: next to the socket, readable by the user only.
pub fn state_path(socket: &Path) -> PathBuf {
    socket.with_extension("handover")
}

struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn str(&mut self) -> Option<String> {
        Some(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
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
        // Output already read stays consistent: let parsers come to rest first.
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
            std::thread::sleep(Duration::from_millis(2));
        }
        let state = self.encode_state();
        let file = state_path(&self.settings.socket);
        if let Err(e) = write_private(&file, &state) {
            return e;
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

    fn encode_state(&mut self) -> Vec<u8> {
        let mut o = Out(Vec::new());
        o.0.extend_from_slice(MAGIC);
        o.u8(FORMAT);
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
        let n = self.sessions.iter().flatten().count();
        o.u32(n as u32);
        for s in self.sessions.iter_mut().flatten() {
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
        }
        o.0
    }

    /// Takes over what an older fermad handed over (`--resume`). Sessions that cannot
    /// be read are logged; the rest go on.
    pub fn resume(&mut self, file: &Path) -> io::Result<()> {
        let state = std::fs::read(file)?;
        let _ = std::fs::remove_file(file);
        self.decode_state(&state).ok_or_else(|| io::Error::other("the hand-over state cannot be read"))
    }

    fn decode_state(&mut self, state: &[u8]) -> Option<()> {
        let mut r = In(state);
        if r.take(4)? != MAGIC || r.u8()? != FORMAT {
            return None;
        }
        self.next_id = r.u32()?;
        self.next_window = r.u32()?;
        self.last_window = r.u32()?;
        for _ in 0..r.u32()? {
            let (id, active) = (r.u32()?, r.u32()?);
            let tabs = (0..r.u32()?).map(|_| r.u32()).collect::<Option<Vec<u32>>>()?;
            self.windows.push(TabWindow { id, tabs, active, client: None });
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
            let config = self.term_config();
            let budgets = self.session_budgets();
            let Some(term) = Terminal::restore(config.clone(), snap, &mut ferma_core::NoScrollback) else {
                log!("session {id}: its screen cannot be read; it goes on blank");
                continue;
            };
            let pty = if fd >= 0 {
                match ferma_pty::Pty::adopt(fd, pid) {
                    Ok(p) => p,
                    Err(e) => {
                        log!("session {id}: {e}");
                        continue;
                    }
                }
            } else {
                ferma_pty::Pty::closed(pid)
            };
            let worker = Some(self.worker.clone());
            let history = History::take_over(id as u64, history_dir.clone(), budgets, worker.clone(), history)
                .unwrap_or_else(|| History::new(id as u64, history_dir, budgets, worker));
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
                id,
                pty,
                term,
                history,
                name,
                title,
                cwd,
                start_cwd,
                command,
                default_shell,
                status,
                source,
                status_message,
                exit_code,
                kill,
                started,
                last_output: now,
                last_input: now - Duration::from_secs(60),
                idle_armed: false,
                trim_armed: false,
                activity,
                attention,
                sync_since: None,
                eof,
                writeq,
                write_registered: false,
                changed: true,
                bytes_read,
                panics,
                config,
                paste_waiters: Vec::new(),
                last_shown: now,
            };
            let slot = insert(&mut self.sessions, s);
            if fd >= 0 {
                self.poll.registry().register(&mut SourceFd(&fd), session_token(slot), Interest::READABLE).ok()?;
                self.more.push(slot);
                self.pty_write(slot);
            }
            log!("session {id} taken over");
        }
        self.window_state_dirty = true;
        Some(())
    }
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
