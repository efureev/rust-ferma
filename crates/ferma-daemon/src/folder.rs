//! FR-TAB-14: whether a session can start in a folder, found without hanging fermad's loop on
//! a network disk that does not answer.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

/// The longest a look at a folder that is not local holds the loop up: once, the first time.
const WAIT: Duration = Duration::from_millis(200);

/// Looks still out at most: each is a thread a silent disk may hold for good.
const MAX_PENDING: usize = 16;

/// Looks at folders that are not local, still out.
#[derive(Default)]
pub struct Folders {
    pending: Vec<(PathBuf, Receiver<bool>)>,
    /// A folder just found usable, taken as such by the next look at it, once: the start of
    /// the session that follows does not look at a slow disk a second time.
    vouched: Option<PathBuf>,
}

impl Folders {
    /// The next [`Folders::usable`] of `dir`, and only that one, answers yes without a look.
    pub fn vouch(&mut self, dir: &Path) {
        self.vouched = Some(dir.to_path_buf());
    }

    /// Whether `dir` is a folder a session can start in. A folder that is local all the way
    /// is looked at here; any other (a network disk, an automount, a path that does not
    /// resolve) by a thread, waited for at most [`WAIT`]. A folder whose look has not come back
    /// is no folder for now, without a wait, until that look comes back.
    pub fn usable(&mut self, dir: &Path) -> bool {
        if self.vouched.take().is_some_and(|v| v == dir) {
            return true;
        }
        if let Some(real) = ferma_pty::local_path(dir) {
            return real.is_dir();
        }
        if let Some(i) = self.pending.iter().position(|(p, _)| p == dir) {
            match self.pending[i].1.try_recv() {
                Err(TryRecvError::Empty) => return false,
                // It answered at last: looked at again below, as it may have changed meanwhile.
                Ok(_) | Err(TryRecvError::Disconnected) => drop(self.pending.swap_remove(i)),
            }
        }
        self.pending.retain(|(_, rx)| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        if self.pending.len() >= MAX_PENDING {
            return false;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let path = dir.to_path_buf();
        let looked = std::thread::Builder::new().name("ferma-folder".into()).spawn(move || {
            let _ = tx.send(path.is_dir());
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
        let mut f = Folders::default();
        let dir = std::env::temp_dir();
        assert!(f.usable(&dir));
        let file = dir.join(format!("ferma-folder-test-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        assert!(!f.usable(&file), "a file is no folder");
        std::fs::remove_file(&file).unwrap();
        assert!(!f.usable(&file), "gone");
        assert!(f.pending.is_empty(), "a missing folder answers at once");
        f.vouch(&file);
        assert!(f.usable(&file), "vouched for: no look");
        assert!(!f.usable(&file), "once");
        f.vouch(&dir);
        assert!(!f.usable(&file), "only for that folder");
        assert!(f.usable(&dir) && f.vouched.is_none());
    }
}
