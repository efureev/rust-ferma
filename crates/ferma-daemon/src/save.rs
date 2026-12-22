//! A session's history saved as text by a window (FR-HIS-7): a thread of its own writes the
//! blocks as they are into a temporary file beside the one asked for and renames it into place
//! when done; fermad keeps its loop and hears the end through the waker.

use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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

/// Where a symbolic link leads, there or not yet: the file goes there and the link stays.
/// Only a link of the user (`me`) or of the system is followed: in a folder everybody writes to
/// (/tmp, /Users/Shared) another user could lay one under the name asked for, and the history,
/// with what a program printed in it, would become a file in the user's home.
fn points_to(target: &std::path::Path, me: u32) -> Result<PathBuf, String> {
    let mut at = target.to_path_buf();
    for _ in 0..32 {
        // No link, or nothing there: the rename puts the file here and follows nothing.
        let Some(meta) = std::fs::symlink_metadata(&at).ok().filter(|m| m.file_type().is_symlink()) else {
            return Ok(at);
        };
        if meta.uid() != me && meta.uid() != 0 {
            return Err(format!("{} is a link of another user", at.display()));
        }
        let next = std::fs::read_link(&at).map_err(|e| e.to_string())?;
        at = at.parent().map_or_else(|| next.clone(), |p| p.join(&next));
    }
    Err("too many links".into())
}

/// The text into a temporary file beside `target` (the user's only: a history holds what was
/// typed), renamed into place when whole; nothing is left when it is not.
/// A file that is a symbolic link of the user is written where it points.
fn write(target: &std::path::Path, n: u64, source: &Source, stop: &AtomicBool) -> Result<Written, String> {
    if !target.is_absolute() {
        return Err("the path is not absolute".into());
    }
    let target = &points_to(target, ferma_pty::current_uid())?;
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
        ferma_pty::sync_file(&file)?;
        std::fs::rename(&tmp, target)?;
        Ok(written)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_link_leads_to_its_file_there_or_not_yet() {
        // FR-HIS-7: a file that is a link is written where it points; one whose file was not
        // there yet was replaced by the history itself.
        let me = ferma_pty::current_uid();
        let dir = std::env::temp_dir().join(format!("ferma-save-link-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let link = |name: &str, to: &str| {
            let _ = std::fs::remove_file(dir.join(name));
            std::os::unix::fs::symlink(to, dir.join(name)).unwrap();
            super::points_to(&dir.join(name), me)
        };
        assert_eq!(link("a", "to/new.txt"), Ok(dir.join("to/new.txt")));
        assert_eq!(link("b", "a"), Ok(dir.join("to/new.txt")));
        assert_eq!(link("c", "/x/y"), Ok("/x/y".into()));
        assert_eq!(super::points_to(&dir.join("to"), me), Ok(dir.join("to")), "no link");
        assert!(link("ring", "ring").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_link_of_another_user_is_not_followed() {
        // FR-HIS-7: one laid in /tmp under the name asked for led the history, with what
        // programs printed, into a new file of the user's home (~/.zshenv).
        let me = ferma_pty::current_uid();
        let dir = std::env::temp_dir().join(format!("ferma-save-foreign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("there"), "").unwrap();
        for to in ["not-yet", "there"] {
            let link = dir.join(format!("to-{to}"));
            std::os::unix::fs::symlink(to, &link).unwrap();
            assert_eq!(super::points_to(&link, me), Ok(dir.join(to)));
            // The same link for somebody else is a stranger's.
            assert!(super::points_to(&link, me + 1).unwrap_err().ends_with("is a link of another user"));
        }
        // What the system links (/tmp is a link of root) is followed for everybody.
        assert_eq!(super::points_to(std::path::Path::new("/tmp"), me), Ok("/private/tmp".into()));
        // No link: nothing to follow, whoever asks.
        assert_eq!(super::points_to(&dir.join("there"), me + 1), Ok(dir.join("there")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
