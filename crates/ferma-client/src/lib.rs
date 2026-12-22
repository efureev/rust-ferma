//! Blocking connection to fermad used by `fermactl` and the window's network
//! thread, and the way to find or start fermad.

use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ferma_proto::{ClientKind, FrameReader, Msg, STOPPING, VERSION};

pub mod json;

/// Socket file name inside the runtime directory.
pub const SOCKET_NAME: &str = "fermad.sock";

pub struct Conn {
    stream: UnixStream,
    reader: FrameReader,
    out: Vec<u8>,
    /// The run of fermad that answered `Hello` ("" before).
    run: String,
}

impl Conn {
    pub fn connect(path: &Path) -> io::Result<Conn> {
        Ok(Conn {
            stream: UnixStream::connect(path)?,
            reader: FrameReader::default(),
            out: Vec::new(),
            run: String::new(),
        })
    }

    /// Connects, starting `fermad` when nobody listens (docs/architecture.md, section 2), and says
    /// hello; what it answers comes as it is. A fermad that leaves (Cmd+Q a moment ago, its pinned
    /// tabs still being saved) takes the connection and closes it: then another is started. So it
    /// is with one that says it stops: its programs have a few seconds to end.
    pub fn open(path: &Path, daemon: &Path, kind: ClientKind) -> io::Result<(Conn, io::Result<(String, String)>)> {
        use io::ErrorKind::{TimedOut, WouldBlock};
        let mut tries = 3;
        loop {
            let mut c = Conn::connect_or_spawn(path, daemon)?;
            // macOS: a connection made in the microseconds in which the listener closes may stay
            // open with nobody at the other end. The limit is far above what fermad takes to save
            // its tabs and leave. Not set: the other end is closed, and that is read at once.
            let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
            let hello = c.hello_build(kind);
            if hello.is_ok() {
                c.set_read_timeout(None)?;
            }
            tries -= 1;
            if tries > 0 && hello.as_ref().is_err_and(stopping) {
                // It closes the connection as it leaves.
                while c.recv().is_ok() {}
            }
            let gone = |e: &io::Error| closed(e) || stopping(e) || matches!(e.kind(), WouldBlock | TimedOut);
            if tries == 0 || !hello.as_ref().is_err_and(gone) {
                return Ok((c, hello));
            }
            // Its listener closes about now as well.
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn connect_or_spawn(path: &Path, daemon: &Path) -> io::Result<Conn> {
        if let Ok(c) = Conn::connect(path) {
            return Ok(c);
        }
        let start = || {
            Command::new(daemon)
                .arg("--socket")
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| io::Error::new(e.kind(), format!("cannot start {}: {e}", daemon.display())))
        };
        let mut child = start()?;
        let deadline = Instant::now() + Duration::from_secs(3);
        let conn = loop {
            match Conn::connect(path) {
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                done => break done,
            }
            // It found the lock held by one that is about to leave, and left itself.
            if child.try_wait().is_ok_and(|s| s.is_some_and(|s| s.success())) {
                std::thread::sleep(Duration::from_millis(50));
                child = start()?;
            }
        };
        // fermad stays our child after setsid: wait for it so that it does not
        // remain a zombie if it exits first (it outlives fermactl, then launchd reaps it).
        let _ =
            std::thread::Builder::new().name("fermad-reaper".into()).stack_size(64 * 1024).spawn(move || child.wait());
        conn
    }

    /// Sends `Hello` and waits for `Welcome`.
    pub fn hello(&mut self, kind: ClientKind) -> io::Result<String> {
        self.hello_build(kind).map(|(daemon, _)| daemon)
    }

    /// The same; the run of fermad its sessions belong to.
    pub fn hello_run(&mut self, kind: ClientKind) -> io::Result<String> {
        self.hello_build(kind)?;
        Ok(self.run.clone())
    }

    /// The run of fermad this connection is to: sessions of another have the same numbers.
    pub fn run(&self) -> &str {
        &self.run
    }

    /// `Hello`: the version of fermad and what program it runs (see [`build_of`]).
    pub fn hello_build(&mut self, kind: ClientKind) -> io::Result<(String, String)> {
        self.send(&Msg::Hello { version: VERSION, kind })?;
        let (told, run) = match self.recv()? {
            Msg::Welcome { daemon, build, run, .. } => ((daemon.to_string(), build.to_string()), run.to_string()),
            Msg::Error { text } => return Err(refusal(text)),
            other => return Err(io::Error::other(format!("unexpected reply {other:?}"))),
        };
        self.run = run;
        Ok(told)
    }

    pub fn send(&mut self, m: &Msg<'_>) -> io::Result<()> {
        self.out.clear();
        m.encode(&mut self.out);
        self.stream.write_all(&self.out)
    }

    /// Blocks until a whole message arrives.
    pub fn recv(&mut self) -> io::Result<Msg<'_>> {
        // The buffer grows to the largest message; a big copy (up to 12 MiB) is given
        // back, while full screens of a large window (up to about 4 MiB) keep it.
        self.reader.shrink_to(8 << 20);
        while !self.reader.has_frame()? {
            if self.reader.read_from(&mut self.stream)? == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "fermad closed the connection"));
            }
        }
        let (t, payload) = self.reader.next_frame()?.expect("frame checked above");
        Ok(Msg::decode(t, payload)?)
    }

    /// A second handle to the socket, for writing from another thread.
    pub fn writer(&self) -> io::Result<Writer> {
        Ok(Writer { stream: self.stream.try_clone()?, out: Vec::new() })
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        or_gone(self.stream.set_read_timeout(t))
    }

    /// Nothing sent takes longer than this: for a hook, which must never hold its agent.
    pub fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        or_gone(self.stream.set_write_timeout(t))
    }

    /// `hello` that waits no longer than `limit`: a fermad that is there and does not answer holds
    /// nobody for good.
    pub fn hello_within(&mut self, kind: ClientKind, limit: Duration) -> io::Result<String> {
        self.set_read_timeout(Some(limit.max(Duration::from_millis(1))))?;
        let daemon = self.hello(kind).map_err(silent)?;
        self.set_read_timeout(None)?;
        Ok(daemon)
    }
}

/// macOS refuses a time limit (EINVAL) on a connection the other side has closed. It needs none:
/// what came before is read, then its end, and nothing waits. Taken for a failure, it hid that a
/// hand-over had been answered, and that fermad was leaving (`closed`).
fn or_gone(r: io::Result<()>) -> io::Result<()> {
    const EINVAL: i32 = 22;
    r.or_else(|e| if e.raw_os_error() == Some(EINVAL) { Ok(()) } else { Err(e) })
}

/// The time limit ran out: in words, not "Resource temporarily unavailable (os error 35)".
fn silent(e: io::Error) -> io::Error {
    match e.kind() {
        kind @ (io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => io::Error::new(kind, "fermad does not answer"),
        _ => e,
    }
}

/// Whether fermad closed the connection instead of answering: it has left, or is leaving.
pub fn closed(e: &io::Error) -> bool {
    use io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
    matches!(e.kind(), UnexpectedEof | ConnectionReset | BrokenPipe)
}

/// What fermad answered to `Hello` instead of `Welcome`. One that stops is as good as gone, and
/// not `Other`, which is a fermad that goes on and refuses this client (another version).
fn refusal(text: &str) -> io::Error {
    let kind = if text == STOPPING { io::ErrorKind::ConnectionRefused } else { io::ErrorKind::Other };
    io::Error::new(kind, text.to_string())
}

fn stopping(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::ConnectionRefused
}

/// Write half of a connection.
pub struct Writer {
    stream: UnixStream,
    out: Vec<u8>,
}

impl Writer {
    pub fn send(&mut self, m: &Msg<'_>) -> io::Result<()> {
        self.out.clear();
        m.encode(&mut self.out);
        self.stream.write_all(&self.out)
    }

    /// One that reaches nobody, for a window that is made before it is connected.
    pub fn to_nobody() -> io::Result<Writer> {
        Ok(Writer { stream: UnixStream::pair()?.0, out: Vec::new() })
    }

    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

/// `$FERMA_SOCKET`, else `<user temp dir>/ferma/fermad.sock` (docs/architecture.md, section 8).
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("FERMA_SOCKET") {
        return PathBuf::from(p);
    }
    ferma_pty::user_temp_dir().join("ferma").join(SOCKET_NAME)
}

/// What a fermad program file is: its inode, modification time and size. A rebuilt or
/// reinstalled fermad has another; fermad reports its own in `Welcome` (FR-SES-10).
pub fn build_of(path: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(path) {
        // Not ctime: chmod or extended attributes change it without changing the program.
        Ok(m) => format!("{}:{}.{}:{}", m.ino(), m.mtime(), m.mtime_nsec(), m.size()),
        Err(_) => String::new(),
    }
}

/// `version+build` of this program: the crate version and the build number bundle.sh
/// gives (the commit count; 0 for a plain cargo build). fermad reports its own in
/// `Welcome`; a window hands sessions only to a newer fermad (FR-SES-10).
pub fn release() -> String {
    format!("{}+{}", env!("CARGO_PKG_VERSION"), option_env!("FERMA_BUILD").unwrap_or("0"))
}

/// Orders `release` strings: (major, minor, patch, build).
pub fn release_key(s: &str) -> (u64, u64, u64, u64) {
    let (version, build) = s.split_once('+').unwrap_or((s, "0"));
    let mut v = version.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (v.next().unwrap_or(0), v.next().unwrap_or(0), v.next().unwrap_or(0), build.parse().unwrap_or(0))
}

/// Whether a window should ask the fermad it reached to hand its sessions to the
/// window's own fermad (FR-SES-10): only one that is older. `hello` is what `Hello`
/// got back ((release, build) or the error of another protocol version); `ours` is the
/// build of the window's own fermad, `own` the window's release.
pub fn should_hand_over(hello: &Result<(String, String), String>, ours: &str, own: &str) -> bool {
    match hello {
        Ok((release, build)) => !ours.is_empty() && build != ours && release_key(release) < release_key(own),
        // "... (version N)": hand over only to a newer protocol.
        Err(text) => text
            .rsplit_once("(version ")
            .and_then(|(_, v)| v.split(')').next())
            .and_then(|v| v.parse::<u16>().ok())
            .is_some_and(|v| v < VERSION),
    }
}

/// Asks the fermad on `socket`, of any protocol version that knows `Upgrade`, to hand
/// its sessions over to the program `daemon` (FR-SES-10), then waits until it answers
/// as that program.
pub fn upgrade(socket: &Path, daemon: &Path) -> io::Result<()> {
    let daemon = daemon.canonicalize()?;
    let want = build_of(&daemon);
    let mut c = Conn::connect(socket)?;
    let path = daemon.to_str().ok_or_else(|| io::Error::other("the program path is not UTF-8"))?;
    // It comes to rest and writes the state of its sessions first: seconds. Not without end.
    c.set_read_timeout(Some(Duration::from_secs(30)))?;
    c.send(&Msg::Upgrade { path })?;
    match c.recv().map_err(silent)? {
        Msg::Done => {}
        Msg::Error { text } => return Err(io::Error::other(text.to_string())),
        other => return Err(io::Error::other(format!("unexpected reply {other:?}"))),
    }
    // The exec closes this connection: only then does a new hello reach the new program.
    c.set_read_timeout(Some(Duration::from_secs(10)))?;
    loop {
        match c.recv() {
            Ok(Msg::Error { text }) => return Err(io::Error::other(text.to_string())),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err(io::Error::other("fermad did not hand over; it goes on as it was"));
            }
            Err(_) => break,
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        std::thread::sleep(Duration::from_millis(20));
        // One that takes the connection and says nothing holds it no longer than the rest.
        let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(100));
        if let Ok(mut c) = Conn::connect(socket)
            && c.set_read_timeout(Some(left)).is_ok()
            && let Ok((_, build)) = c.hello_build(ClientKind::Ctl)
            && build == want
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("fermad did not come back as the new program; it goes on as it was"));
        }
    }
}

/// `fermad` next to the running executable, or `$FERMA_DAEMON`.
pub fn daemon_path() -> PathBuf {
    if let Some(p) = std::env::var_os("FERMA_DAEMON") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("fermad")))
        .unwrap_or_else(|| PathBuf::from("fermad"))
}

/// FR-AG-11: the arguments of an agent that answers one prompt and ends (`claude -p`, also written
/// together with other letters, `-cp`): not a conversation somebody would go on with.
pub fn answers_once(args: &[String]) -> bool {
    let letters = |a: &str| a.starts_with('-') && a.len() > 1 && a[1..].bytes().all(|b| b.is_ascii_alphabetic());
    args.iter().take_while(|a| *a != "--").any(|a| a == "--print" || letters(a) && a.contains('p'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_answer_is_no_conversation() {
        let of = |s: &str| answers_once(&s.split(' ').map(str::to_string).collect::<Vec<_>>());
        for once in ["claude -p hi", "claude --print", "claude -cp hi", "claude --model opus -p hi"] {
            assert!(of(once), "{once}");
        }
        for not in ["claude", "claude -c", "claude --permission-mode plan", "claude -- -p", "claude --plugin-dir p"] {
            assert!(!of(not), "{not}");
        }
    }

    #[test]
    fn only_an_older_fermad_is_asked_to_hand_over() {
        // FR-SES-10, review: no downgrade, and two installed builds do not take fermad
        // from each other.
        let ours = "100:1.0:5";
        let older = Ok(("0.1.0+118".to_string(), "99:1.0:5".to_string()));
        let newer = Ok(("0.1.0+121".to_string(), "99:1.0:5".to_string()));
        let same = Ok(("0.1.0+120".to_string(), "100:1.0:5".to_string()));
        let dev = Ok(("0.1.0+0".to_string(), "98:1.0:5".to_string()));
        assert!(should_hand_over(&older, ours, "0.1.0+120"));
        assert!(!should_hand_over(&newer, ours, "0.1.0+120"), "never to an older program");
        assert!(!should_hand_over(&same, ours, "0.1.0+120"), "the same program");
        assert!(should_hand_over(&dev, ours, "0.1.0+120"), "a plain cargo build is older");
        assert!(!should_hand_over(&older, ours, "0.1.0+0"), "a plain cargo build takes nothing over");
        assert!(!should_hand_over(&older, "", "0.1.0+120"), "no program of our own");
        assert!(should_hand_over(&older, ours, "0.2.0+1"), "a newer version");
    }

    #[test]
    fn another_protocol_is_taken_over_only_when_older() {
        let msg = |v: u16| {
            Err(format!("protocol version {VERSION} is not supported by fermad 0.1.0 (version {v}); restart Ferma"))
        };
        assert!(should_hand_over(&msg(VERSION - 1), "x", "0.1.0+1"));
        assert!(!should_hand_over(&msg(VERSION + 1), "x", "0.1.0+1"));
        assert!(!should_hand_over(&Err("connection refused".into()), "x", "0.1.0+1"));
    }

    #[test]
    fn a_new_program_file_has_another_build_and_chmod_keeps_it() {
        // Review: build_of followed ctime, which chmod changes without changing the program.
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("ferma-build-of-{}", std::process::id()));
        std::fs::write(&path, b"one").unwrap();
        let first = build_of(&path);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(build_of(&path), first);
        std::thread::sleep(Duration::from_millis(20));
        let tmp = path.with_extension("new");
        std::fs::write(&tmp, b"two!").unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        assert_ne!(build_of(&path), first);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn releases_are_ordered() {
        assert!(release_key("0.1.0+120") < release_key("0.1.0+121"));
        assert!(release_key("0.1.9+500") < release_key("0.2.0+1"));
        assert!(release_key("0.1.0") == release_key("0.1.0+0"));
    }
}
