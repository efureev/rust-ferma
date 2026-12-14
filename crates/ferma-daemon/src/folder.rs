//! FR-TAB-14: whether a session can start in a folder, found without hanging fermad's loop on
//! a network disk that does not answer.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

/// The longest a look at a folder that is not local holds the loop up.
const WAIT: Duration = Duration::from_millis(200);

/// Looks still out at most: each is a thread a silent disk may hold for good.
const MAX_PENDING: usize = 16;

/// Looks at folders that are not local.
#[derive(Default)]
pub struct Folders {
    /// Looks that did not come back in time, still out.
    pending: Vec<(PathBuf, Receiver<bool>)>,
    /// A folder just found usable, taken as such by the next look at it, once: the start of
    /// the session that follows does not look at a slow disk a second time.
    vouched: Option<PathBuf>,
}

/// Is `dir` a folder a shell can start in (it exists, is a folder, may be entered)?
fn enterable(dir: &Path) -> bool {
    dir.is_dir() && ferma_pty::can_enter(dir)
}

impl Folders {
    /// The next [`Folders::usable`] of `dir`, and only that one, answers yes without a look.
    pub fn vouch(&mut self, dir: &Path) {
        self.vouched = Some(dir.to_path_buf());
    }

    /// Whether `dir` is a folder a session can start in. A folder that is local all the way
    /// is looked at here; any other (a network disk, an automount, a path that does not
    /// resolve) by a thread, waited for at most [`WAIT`]. Yes comes only from a look made now:
    /// a disk may be gone since an older one, and a start in a folder there hangs. A folder
    /// whose look has not come back is no folder, without a wait, until that look comes back.
    pub fn usable(&mut self, dir: &Path) -> bool {
        if self.vouched.take().is_some_and(|v| v == dir) {
            return true;
        }
        if let Some(real) = ferma_pty::local_path(dir) {
            return enterable(&real);
        }
        // Looks that came back make room; this folder's, still out, answers no at once.
        self.pending.retain(|(_, rx)| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        if self.pending.iter().any(|(p, _)| p == dir) || self.pending.len() >= MAX_PENDING {
            return false;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let path = dir.to_path_buf();
        let looked = std::thread::Builder::new().name("ferma-folder".into()).spawn(move || {
            let _ = tx.send(enterable(&path));
        });
        if looked.is_err() {
            return false;
        }
        match rx.recv_timeout(WAIT) {
            Ok(found) => found,
            Err(RecvTimeoutError::Timeout) => {
                self.pending.push((dir.to_path_buf(), rx));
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
        assert!(f.pending.is_empty(), "a missing folder answers at once");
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
    fn a_look_that_came_back_late_says_no_until_a_new_one() {
        // Review, round 3: an old yes for a disk gone since sent the start into a folder
        // there, and a start there hangs fermad.
        let mut f = Folders::default();
        // Not local (it does not resolve), and nothing on the network is asked.
        let dir = std::env::temp_dir().join(format!("ferma-folder-silent-{}", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        f.pending.push((dir.clone(), rx));
        let at = std::time::Instant::now();
        assert!(!f.usable(&dir), "its look is out: no, at once");
        assert!(at.elapsed() < WAIT);
        tx.send(true).unwrap();
        assert!(!f.usable(&dir), "an old yes is no yes: looked at again, and it is not there");
        assert!(f.pending.is_empty());
        for i in 0..MAX_PENDING {
            let (_tx, rx) = std::sync::mpsc::channel();
            std::mem::forget(_tx);
            f.pending.push((PathBuf::from(format!("/x/{i}")), rx));
        }
        assert!(!f.usable(&dir), "no new thread past the limit");
        assert_eq!(f.pending.len(), MAX_PENDING);
    }
}
