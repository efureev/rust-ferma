//! Blocking connection to fermad used by `fermactl` and the window's network
//! thread, and the way to find or start fermad.

use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ferma_proto::{ClientKind, FrameReader, Msg, VERSION};

/// Socket file name inside the runtime directory.
pub const SOCKET_NAME: &str = "fermad.sock";

pub struct Conn {
    stream: UnixStream,
    reader: FrameReader,
    out: Vec<u8>,
}

impl Conn {
    pub fn connect(path: &Path) -> io::Result<Conn> {
        Ok(Conn { stream: UnixStream::connect(path)?, reader: FrameReader::default(), out: Vec::new() })
    }

    /// Connects, starting `fermad` when nobody listens (docs/architecture.md, section 2).
    pub fn connect_or_spawn(path: &Path, daemon: &Path) -> io::Result<Conn> {
        if let Ok(c) = Conn::connect(path) {
            return Ok(c);
        }
        let mut child = Command::new(daemon)
            .arg("--socket")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("cannot start {}: {e}", daemon.display())))?;
        // fermad stays our child after setsid: wait for it so that it does not
        // remain a zombie if it exits first (it outlives fermactl, then launchd reaps it).
        let _ =
            std::thread::Builder::new().name("fermad-reaper".into()).stack_size(64 * 1024).spawn(move || child.wait());
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match Conn::connect(path) {
                Ok(c) => return Ok(c),
                Err(e) if Instant::now() >= deadline => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    /// Sends `Hello` and waits for `Welcome`.
    pub fn hello(&mut self, kind: ClientKind) -> io::Result<String> {
        self.send(&Msg::Hello { version: VERSION, kind })?;
        match self.recv()? {
            Msg::Welcome { daemon, .. } => Ok(daemon.to_string()),
            Msg::Error { text } => Err(io::Error::other(text.to_string())),
            other => Err(io::Error::other(format!("unexpected reply {other:?}"))),
        }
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
        self.stream.set_read_timeout(t)
    }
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
