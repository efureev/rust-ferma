//! FR-WIN-6: where a session is: its folder and the git branch there, for the session line
//! of the window. Found when the folder changes and read again at each prompt, never polled.

use std::path::{Path, PathBuf};

/// The folder of a session and the branch of the repository it is in.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Place {
    pub dir: PathBuf,
    /// The repository's HEAD file; None outside a repository (or on a network disk, where a
    /// look could hang the loop of fermad).
    head: Option<PathBuf>,
    pub branch: String,
}

impl Place {
    /// The place of `dir`. It runs on fermad's loop, and `dir` may come from a program's
    /// output (OSC 7) and a `.git` file from a cloned repository: nothing here may block. No
    /// look on a network disk or an automount (/net), none past the disk `dir` is on (as git
    /// by default), and only regular files are read, opened without waiting (a FIFO named
    /// HEAD would hang the loop otherwise).
    pub fn at(dir: &Path) -> Place {
        let mounts = ferma_pty::network_mounts();
        let remote = |p: &Path| {
            p.starts_with("/net")
                || p.starts_with("/Network")
                || mounts.iter().any(|(m, _)| p.starts_with(m) && m != Path::new("/"))
        };
        let head = if remote(dir) { None } else { find_head(dir).filter(|h| !remote(h)) };
        let branch = head.as_deref().map(branch_of).unwrap_or_default();
        Place { dir: dir.to_path_buf(), head, branch }
    }

    /// Reads the branch again (a checkout between prompts); true when it changed.
    pub fn reread(&mut self) -> bool {
        let branch = self.head.as_deref().map(branch_of).unwrap_or_default();
        if branch == self.branch {
            return false;
        }
        self.branch = branch;
        true
    }
}

/// The HEAD of the repository holding `dir`: `.git/HEAD`, or for a worktree or a submodule
/// (`.git` a file: "gitdir: <path>") the HEAD of the git dir it names.
fn find_head(dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let disk = std::fs::metadata(dir).ok()?.dev();
    for d in dir.ancestors() {
        // Up to the edge of the disk, as git looks by default.
        if std::fs::metadata(d).ok()?.dev() != disk {
            return None;
        }
        let git = d.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&git) else { continue };
        if meta.is_dir() {
            return Some(git.join("HEAD"));
        }
        if !meta.is_file() {
            return None;
        }
        let text = read_small(&git)?;
        let to = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        let gitdir = d.join(to);
        return std::fs::metadata(&gitdir).ok().filter(|m| m.is_dir()).map(|_| gitdir.join("HEAD"));
    }
    None
}

/// "ref: refs/heads/main" → "main"; a detached HEAD → its first 7 hex digits.
fn branch_of(head: &Path) -> String {
    let Some(text) = read_small(head) else { return String::new() };
    let text = text.trim();
    if let Some(r) = text.strip_prefix("ref:") {
        let r = r.trim();
        // Shown in the window: one line of printable text, not too long.
        return r.strip_prefix("refs/heads/").unwrap_or(r).chars().filter(|c| !c.is_control()).take(128).collect();
    }
    if text.len() >= 7 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return text[..7].to_string();
    }
    String::new()
}

/// A small regular file as text: HEAD and `.git` files are a line. Opened without waiting
/// (O_NONBLOCK: a FIFO or a device opens at once) and read only when it is a regular file.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    // O_NONBLOCK of macOS (sys/fcntl.h).
    const O_NONBLOCK: i32 = 0x0004;
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = [0u8; 512];
    let n = f.read(&mut buf).ok()?;
    std::str::from_utf8(&buf[..n]).ok().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ferma-place-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_folder_inside_a_repository_has_its_branch() {
        let repo = temp("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/line\n").unwrap();
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        let mut p = Place::at(&repo.join("src/deep"));
        assert_eq!(p.branch, "feat/line");
        assert!(!p.reread(), "nothing changed");
        std::fs::write(repo.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert!(p.reread());
        assert_eq!(p.branch, "0123456", "a detached HEAD: its short commit");
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn a_worktree_reads_the_head_its_git_file_names() {
        let root = temp("wt");
        std::fs::create_dir_all(root.join("main/.git/worktrees/wt")).unwrap();
        std::fs::write(root.join("main/.git/worktrees/wt/HEAD"), "ref: refs/heads/side\n").unwrap();
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::write(root.join("wt/.git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        assert_eq!(Place::at(&root.join("wt")).branch, "side");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_fifo_in_place_of_head_or_gitdir_is_not_waited_for() {
        // Security review: opening a FIFO waits for a writer and would hang fermad's loop.
        let root = temp("fifo");
        std::fs::create_dir_all(root.join("a/.git")).unwrap();
        let mk = |p: &Path| assert!(std::process::Command::new("/usr/bin/mkfifo").arg(p).status().unwrap().success());
        mk(&root.join("a/.git/HEAD"));
        std::fs::create_dir_all(root.join("b")).unwrap();
        mk(&root.join("b/.git"));
        std::fs::create_dir_all(root.join("c")).unwrap();
        mk(&root.join("fifo-dir"));
        std::fs::write(root.join("c/.git"), format!("gitdir: {}\n", root.join("fifo-dir").display())).unwrap();
        let started = std::time::Instant::now();
        for d in ["a", "b", "c"] {
            let mut p = Place::at(&root.join(d));
            assert_eq!(p.branch, "", "{d}");
            assert!(!p.reread(), "{d}");
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_branch_name_is_one_line_of_text() {
        let repo = temp("ctl");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/a\u{1b}[31mb\n").unwrap();
        assert_eq!(Place::at(&repo).branch, "a[31mb", "no escape reaches the window");
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn outside_a_repository_there_is_no_branch() {
        let d = temp("plain");
        let mut p = Place::at(&d);
        // The temp folder may itself sit in a repository on some machines; only "none" is
        // checked where there is no .git above.
        if find_head(&d).is_none() {
            assert_eq!(p.branch, "");
            assert!(!p.reread());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
