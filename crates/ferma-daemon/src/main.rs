//! fermad: keeps sessions, screens and tabs alive without the window
//! (docs/architecture.md, section 4).

mod daemon;
mod session;

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};

use daemon::{Daemon, Settings};

const USAGE: &str =
    "usage: fermad [--socket PATH] [--foreground] [--stay] [--idle-after SECONDS] [--kill-grace SECONDS]";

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

fn secs(v: Option<String>) -> std::time::Duration {
    let s: f64 = v.and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        eprintln!("{USAGE}");
        std::process::exit(2)
    });
    std::time::Duration::from_secs_f64(s)
}

fn main() {
    // FR-CFG-1: the settings file; command line options below override it.
    let (config, warnings) = ferma_config::load();
    for w in &warnings {
        eprintln!("fermad: settings: {w}");
    }
    let mut settings = Settings {
        socket: default_socket(),
        kill_grace: std::time::Duration::from_secs_f64(config.kill_grace),
        idle_after: std::time::Duration::from_secs_f64(config.idle_after),
        history_rows: config.history_rows,
        budgets: ferma_history::Budgets { warm: config.warm_bytes, cold: config.cold_bytes, disk: config.history_disk },
        warm_total: config.warm_total_bytes,
        cold_total: config.cold_total_bytes,
        default_command: config.command.clone(),
        colors: config.terminal_colors(),
        ..Settings::default()
    };
    let mut foreground = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--socket" => settings.socket = args.next().map(PathBuf::from).unwrap_or_default(),
            "--foreground" => foreground = true,
            "--stay" => settings.exit_when_unused = false,
            "--idle-after" => settings.idle_after = secs(args.next()),
            "--kill-grace" => settings.kill_grace = secs(args.next()),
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
    if let Err(e) = run(settings, foreground) {
        eprintln!("fermad: {e}");
        std::process::exit(1);
    }
}

fn run(settings: Settings, foreground: bool) -> io::Result<()> {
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
        ferma_pty::redirect_stdio(&open_log()?)?;
    }
    let socket = settings.socket.clone();
    let mut settings = settings;
    // History of this daemon lives under a folder named after its socket, so two
    // daemons (another socket, tests) never touch each other's files. Holding the
    // lock, whatever is there belongs to an earlier run that did not clean up.
    settings.history_root =
        settings.history_root.take().map(|r| r.join(format!("{:016x}", fnv(socket.as_os_str().as_encoded_bytes()))));
    if let Some(root) = &settings.history_root {
        ferma_history::remove_stale(root);
    }
    let result = Daemon::new(listener, settings).and_then(|mut d| d.run());
    let _ = std::fs::remove_file(&socket);
    drop(lock);
    result
}
