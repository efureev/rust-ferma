//! A session's history saved as text by a window (FR-HIS-7): a thread of its own writes the
//! blocks as they are into a temporary file beside the one asked for and renames it into place
//! when done; fermad keeps its loop and hears the end through the waker.

use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use ferma_history::search::{Source, Written};

/// The writer's buffer: whole blocks go out in a few writes.
const BUF: usize = 256 * 1024;

pub struct Save {
    pub session: u32,
    pub path: String,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<Written, String>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Saves started by this fermad: with its pid, a name for each temporary file of its own.
static STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Save {
    pub fn start(session: u32, path: String, source: Source, wake: Arc<dyn Fn() + Send + Sync>) -> Save {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let flag = stop.clone();
        let target = PathBuf::from(&path);
        let n = STARTED.fetch_add(1, Ordering::Relaxed);
        let woken = wake.clone();
        let spawned = std::thread::Builder::new().name("ferma-save".into()).spawn(move || {
            let _ = tx.send(write(&target, n, &source, &flag));
            wake();
        });
        match spawned {
            Ok(thread) => Save { session, path, stop, rx, thread: Some(thread) },
            Err(e) => {
                // No thread: the answer now, and a wake so that the loop tells it.
                let (tx, rx) = mpsc::channel();
                let _ = tx.send(Err(e.to_string()));
                woken();
                Save { session, path, stop, rx, thread: None }
            }
        }
    }

    /// Before fermad hands over to a new one (exec): the thread stops at its next block and
    /// takes its temporary file away; nothing of it survives the exec half done.
    pub fn finish(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    /// The end, once it came.
    pub fn done(&self) -> Option<Result<Written, String>> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Save {
    /// The window that asked went away: the thread stops at the next block and leaves no file.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The text into a temporary file beside `target` (the user's only: a history holds what was
/// typed), renamed into place when whole; nothing is left when it is not.
/// A file that is a symbolic link is written where it points.
fn write(target: &std::path::Path, n: u64, source: &Source, stop: &AtomicBool) -> Result<Written, String> {
    if !target.is_absolute() {
        return Err("the path is not absolute".into());
    }
    let resolved = std::fs::symlink_metadata(target)
        .is_ok_and(|m| m.file_type().is_symlink())
        .then(|| std::fs::canonicalize(target).ok())
        .flatten();
    let target = resolved.as_deref().unwrap_or(target);
    let name = target.file_name().ok_or("no file name")?.to_string_lossy().into_owned();
    // Short and of its own: a long name keeps room, two saves never share one.
    let short: String = name.chars().take(64).collect();
    let tmp = target.with_file_name(format!(".{short}.ferma-saving-{}-{n}", std::process::id()));
    let result = (|| -> std::io::Result<Written> {
        let file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        let mut out = std::io::BufWriter::with_capacity(BUF, file);
        let written = source.write_text(&mut out, stop)?;
        if written.stopped {
            return Err(std::io::Error::other("stopped"));
        }
        let file = out.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        std::fs::rename(&tmp, target)?;
        Ok(written)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(|e| e.to_string())
}
