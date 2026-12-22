//! fermad: keeps sessions, screens and tabs alive without the window
//! (docs/architecture.md, section 4).

mod agent;
mod agent_info;
mod behind;
mod daemon;
mod folder;
mod place;
mod prompt;
mod save;
mod search;
mod session;
mod shell;
mod talk;

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use daemon::{Daemon, Settings};

const USAGE: &str =
    "usage: fermad [--socket PATH] [--foreground] [--stay] [--idle-after SECONDS] [--kill-grace SECONDS]";

/// Set by a fermad handing its sessions over (FR-SES-10): its state and descriptors.
struct Resume {
    state: PathBuf,
    lock_fd: i32,
    listener_fd: i32,
}

fn default_socket() -> PathBuf {
    ferma_client::socket_path()
}

/// Keeps two log files of up to 1 MB (docs/architecture.md, section 8).
fn open_log() -> io::Result<File> {
    let dir = ferma_pty::home_dir().join("Library/Logs/Ferma");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("fermad.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1024 * 1024) {
        let _ = std::fs::rename(&path, dir.join("fermad.log.1"));
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// FNV-1a: a short stable name for a path.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// Where the pinned tabs of the fermad on `socket` are (FR-HIS-9): not among the caches,
/// which macOS clears by itself. None without a home folder.
fn pinned_root(socket: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute() && h.is_dir())?;
    let name = format!("{:016x}", fnv(socket.as_os_str().as_encoded_bytes()));
    Some(home.join("Library/Application Support/Ferma/pinned").join(name))
}

fn secs(v: Option<String>) -> std::time::Duration {
    let s: f64 = v.and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        eprintln!("{USAGE}");
        std::process::exit(2)
    });
    std::time::Duration::from_secs_f64(s)
}

fn main() {
    // A hand-over gives this fermad descriptors on purpose (FR-SES-10); fermactl, a script around
    // it, gives its own by accident.
    if !std::env::args().any(|a| a == "--resume") {
        ferma_pty::close_inherited();
    }
    // FR-CFG-1: the settings file; command line options below override it.
    let (config, warnings) = ferma_config::load();
    for w in &warnings {
        eprintln!("fermad: settings: {w}");
    }
    let mut settings = Settings { socket: default_socket(), ..Settings::default() };
    settings.apply_config(&config);
    let mut foreground = false;
    settings.args = std::env::args().skip(1).collect();
    let (mut state, mut lock_fd, mut listener_fd) = (None, None, None);
    let fd = |v: Option<String>| -> i32 {
        v.and_then(|s| s.parse().ok()).unwrap_or_else(|| {
            eprintln!("{USAGE}");
            std::process::exit(2)
        })
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--socket" => settings.socket = args.next().map(PathBuf::from).unwrap_or_default(),
            "--foreground" => foreground = true,
            "--stay" => settings.exit_when_unused = false,
            "--idle-after" => {
                settings.idle_after = secs(args.next());
                settings.pinned_idle_after = true;
            }
            "--kill-grace" => {
                settings.kill_grace = secs(args.next());
                settings.pinned_kill_grace = true;
            }
            "--resume" => state = args.next().map(PathBuf::from),
            "--lock-fd" => lock_fd = Some(fd(args.next())),
            "--listener-fd" => listener_fd = Some(fd(args.next())),
            "--state-formats" => {
                // FR-SES-10: what a hand-over from another fermad may give this one.
                println!("{}", daemon::state_formats());
                return;
            }
            "--version" => {
                println!("fermad {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            _ => {
                eprintln!("{USAGE}");
                std::process::exit(2);
            }
        }
    }
    let resume = match (state, lock_fd, listener_fd) {
        (Some(state), Some(lock_fd), Some(listener_fd)) => Some(Resume { state, lock_fd, listener_fd }),
        _ => None,
    };
    if let Err(e) = run(settings, foreground, resume) {
        eprintln!("fermad: {e}");
        std::process::exit(1);
    }
}

fn run(settings: Settings, foreground: bool, resume: Option<Resume>) -> io::Result<()> {
    if let Some(r) = resume {
        return run_resumed(settings, r);
    }
    let dir = settings.socket.parent().unwrap_or(Path::new("/")).to_path_buf();
    // A folder we create is private; an existing one is left as it is (the socket
    // itself is 0600 and only the same user is accepted).
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    // A second fermad sees the lock and leaves (docs/architecture.md, section 2).
    let lock_path = settings.socket.with_extension("lock");
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    // Holding the lock means any socket file left there is stale.
    let _ = std::fs::remove_file(&settings.socket);
    let listener = UnixListener::bind(&settings.socket)?;
    std::fs::set_permissions(&settings.socket, std::fs::Permissions::from_mode(0o600))?;
    if !foreground {
        ferma_pty::detach_session()?;
        // Without a log (a full disk, a folder that cannot be written) the sessions still start.
        let log = open_log().or_else(|_| OpenOptions::new().write(true).open("/dev/null"))?;
        ferma_pty::redirect_stdio(&log)?;
        // Out of the folder it was started in, whose disk could not be ejected (`fermactl new` in
        // a script there), unless a path it was given is of that folder.
        if settings.socket.is_absolute() && ferma_config::path().is_absolute() {
            let _ = std::env::set_current_dir("/");
        }
    }
    let socket = settings.socket.clone();
    let mut settings = settings;
    settings.pinned_root = pinned_root(&socket);
    // History of this daemon lives under a folder named after its socket, so two
    // daemons (another socket, tests) never touch each other's files. Holding the
    // lock, whatever is there belongs to an earlier run that did not clean up.
    settings.history_root =
        settings.history_root.take().map(|r| r.join(format!("{:016x}", fnv(socket.as_os_str().as_encoded_bytes()))));
    if let Some(root) = &settings.history_root {
        ferma_history::remove_stale(root);
    }
    // FR-AG-13: what agents of runs whose fermad has gone told of themselves.
    agent_info::remove_stale(&socket);
    settings.lock_fd = Some(std::os::fd::AsRawFd::as_raw_fd(&lock));
    let result = Daemon::new(listener, settings).and_then(|mut d| {
        d.load_pins();
        d.run()
    });
    let _ = std::fs::remove_file(&socket);
    drop(lock);
    result
}

/// The fermad a hand-over started (FR-SES-10): the lock, the listening socket and the
/// PTYs came through exec; the history folders are the sessions' own, not stale.
fn run_resumed(mut settings: Settings, r: Resume) -> io::Result<()> {
    let lock = File::from(ferma_pty::inherited_fd(r.lock_fd).ok_or_else(|| io::Error::other("no lock descriptor"))?);
    let listener = UnixListener::from(
        ferma_pty::inherited_fd(r.listener_fd).ok_or_else(|| io::Error::other("no listening descriptor"))?,
    );
    let socket = settings.socket.clone();
    settings.pinned_root = pinned_root(&socket);
    settings.history_root = settings
        .history_root
        .take()
        .map(|root| root.join(format!("{:016x}", fnv(socket.as_os_str().as_encoded_bytes()))));
    settings.lock_fd = Some(std::os::fd::AsRawFd::as_raw_fd(&lock));
    let mut d = Daemon::new(listener, settings)?;
    if let Err(e) = d.resume(&r.state) {
        // The log may be on a full disk (see `daemon::log`).
        let _ = io::Write::write_all(&mut io::stderr(), format!("fermad: {e}\n").as_bytes());
    }
    let result = d.run();
    let _ = std::fs::remove_file(&socket);
    drop(lock);
    result
}
