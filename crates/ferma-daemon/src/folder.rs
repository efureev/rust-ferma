//! FR-TAB-14: whether a session can start in a folder, found without hanging fermad's loop on
//! a network disk that does not answer.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

/// The longest a look at a folder that is not local holds the loop up: once, the first time.
const WAIT: Duration = Duration::from_millis(200);

/// Slow folders kept at most: each may have a thread a silent disk holds for good.
const MAX_SLOW: usize = 16;

/// A folder that is not local whose look once took longer than [`WAIT`]: it is never waited
/// for again. Its answer is that of its last look; a new look goes out when one comes back.
struct Slow {
    dir: PathBuf,
    /// The look still out, if any.
    look: Option<Receiver<bool>>,
    /// The answer of the last look that came back; none yet: no folder.
    last: bool,
}

/// Looks at folders that are not local.
#[derive(Default)]
pub struct Folders {
    slow: Vec<Slow>,
    /// A folder just found usable, taken as such by the next look at it, once: the start of
    /// the session that follows does not look at a slow disk a second time.
    vouched: Option<PathBuf>,
}

/// Is `dir` a folder a shell can start in (it exists, is a folder, may be entered)?
fn enterable(dir: &Path) -> bool {
    dir.is_dir() && ferma_pty::can_enter(dir)
}

/// A look at `dir` on a thread of its own.
fn look(dir: &Path) -> Option<Receiver<bool>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let path = dir.to_path_buf();
    std::thread::Builder::new()
        .name("ferma-folder".into())
        .spawn(move || {
            let _ = tx.send(enterable(&path));
        })
        .ok()?;
    Some(rx)
}

impl Folders {
    /// The next [`Folders::usable`] of `dir`, and only that one, answers yes without a look.
    pub fn vouch(&mut self, dir: &Path) {
        self.vouched = Some(dir.to_path_buf());
    }

    /// Whether `dir` is a folder a session can start in. A folder that is local all the way
    /// is looked at here; any other (a network disk, an automount, a path that does not
    /// resolve) by a thread, waited for at most [`WAIT`], and only the first time: a folder
    /// whose look took longer is answered from its last look, never waited for again.
    pub fn usable(&mut self, dir: &Path) -> bool {
        if self.vouched.take().is_some_and(|v| v == dir) {
            return true;
        }
        if let Some(real) = ferma_pty::local_path(dir) {
            return enterable(&real);
        }
        if let Some(s) = self.slow.iter_mut().find(|s| s.dir == dir) {
            match s.look.as_ref().map(Receiver::try_recv) {
                Some(Err(TryRecvError::Empty)) => {}
                Some(Ok(found)) => {
                    s.last = found;
                    s.look = look(dir);
                }
                None | Some(Err(TryRecvError::Disconnected)) => s.look = look(dir),
            }
            return s.last;
        }
        let Some(rx) = look(dir) else { return false };
        match rx.recv_timeout(WAIT) {
            Ok(found) => found,
            Err(RecvTimeoutError::Timeout) => {
                // The oldest slow folder whose look came back makes room; with all of them
                // still out, this one is no folder for now.
                if self.slow.len() >= MAX_SLOW {
                    let done = self.slow.iter().position(|s| {
                        !matches!(s.look.as_ref().map(Receiver::try_recv), Some(Err(TryRecvError::Empty)))
                    });
                    let Some(i) = done else { return false };
                    self.slow.remove(i);
                }
                self.slow.push(Slow { dir: dir.to_path_buf(), look: Some(rx), last: false });
                false
            }
            Err(RecvTimeoutError::Disconnected) => false,
        }
    }
}

/// Whether `host`, as a program named it for its folder (OSC 7), is this computer, whose
/// name is `ours`: no host, `localhost`, or our name in any case, with `.local` or without.
pub fn this_host(host: &str, ours: &str) -> bool {
    let bare = |h: &str| {
        let h = h.to_ascii_lowercase();
        h.strip_suffix(".local").map(str::to_string).unwrap_or(h)
    };
    host.is_empty() || host.eq_ignore_ascii_case("localhost") || (!ours.is_empty() && bare(host) == bare(ours))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_of_this_computer_or_another() {
        // FR-TAB-14: a shell over ssh names the other computer.
        for h in ["", "localhost", "LocalHost", "Mac-mini", "mac-mini.local", "Mac-Mini.LOCAL"] {
            assert!(this_host(h, "Mac-mini.local"), "{h}");
            assert!(this_host(h, "Mac-mini"), "{h}");
        }
        for h in ["server", "mac-mini.example.com", "Mac-mini2"] {
            assert!(!this_host(h, "Mac-mini.local"), "{h}");
        }
        assert!(!this_host("server", ""));
    }

    #[test]
    fn local_folders_are_looked_at_here() {
        use std::os::unix::fs::PermissionsExt;
        let mut f = Folders::default();
        let dir = std::env::temp_dir();
        assert!(f.usable(&dir));
        let file = dir.join(format!("ferma-folder-test-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        assert!(!f.usable(&file), "a file is no folder");
        std::fs::remove_file(&file).unwrap();
        assert!(!f.usable(&file), "gone");
        assert!(f.slow.is_empty(), "a missing folder answers at once");
        std::fs::create_dir(&file).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!f.usable(&file), "a folder it may not enter");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(f.usable(&file));
        std::fs::remove_dir(&file).unwrap();
        f.vouch(&file);
        assert!(f.usable(&file), "vouched for: no look");
        assert!(!f.usable(&file), "once");
        f.vouch(&dir);
        assert!(!f.usable(&file), "only for that folder");
        assert!(f.usable(&dir) && f.vouched.is_none());
    }

    #[test]
    fn a_slow_folder_is_answered_from_its_last_look() {
        // A look that never comes back stands in for a silent disk.
        let mut f = Folders::default();
        // Not local (it does not resolve), and nothing on the network is asked.
        let dir = std::env::temp_dir().join(format!("ferma-folder-silent-{}", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        f.slow.push(Slow { dir: dir.clone(), look: Some(rx), last: false });
        let at = std::time::Instant::now();
        assert!(!f.usable(&dir), "no answer yet: no folder");
        assert!(at.elapsed() < WAIT, "not waited for again");
        tx.send(true).unwrap();
        assert!(f.usable(&dir), "the answer that came back");
        assert!(f.slow[0].look.is_some(), "and a new look out");
    }
}
