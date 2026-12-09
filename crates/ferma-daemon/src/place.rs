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
        // Not local (MNT_LOCAL off): network disks and automounts (autofs). A folder on one is
        // never looked into (by its device), and its mount point never looked at (by its path,
        // in any case: APFS by default does not tell /NET from /net), nor /net and /Network.
        let mounts = ferma_pty::network_mounts();
        let devs: Vec<u64> = mounts.iter().map(|(_, d)| *d).collect();
        let points: Vec<String> = mounts
            .iter()
            .map(|(m, _)| m.to_string_lossy().to_lowercase())
            .filter(|m| m != "/")
            .chain(["/net".to_string(), "/network".to_string()])
            .collect();
        let remote = |p: &Path, dev: u64| {
            let low = p.to_string_lossy().to_lowercase();
            devs.contains(&dev) || points.iter().any(|m| low == *m || low.starts_with(&format!("{m}/")))
        };
        let head = resolve(dir, &remote).and_then(|real| find_head(&real, &remote));
        let branch = head.as_deref().map(branch_of).unwrap_or_default();
        Place { dir: dir.to_path_buf(), head, branch }
    }

    /// Reads the branch again (a checkout between prompts); true when it changed.
    pub fn reread(&mut self) -> bool {
        // The repository is looked for again too: one made in the folder or in a folder of the
        // repository it was in (git init), or one removed (rm -rf .git), changes it.
        let again = Place::at(&self.dir);
        let changed = again.branch != self.branch;
        *self = again;
        changed
    }
}

/// The HEAD of the repository holding `dir`: `.git/HEAD`, or for a worktree or a submodule
/// (`.git` a file: "gitdir: <path>") the HEAD of the git dir it names.
/// `path` with its `.`, `..` and symlinks resolved a component at a time, each step checked
/// by `remote` before anything is looked at there: a realpath that never looks at a network
/// disk or into an automount (a look at /net/host mounts it). `remote` gets the path about to
/// be looked at and the device of the folder it is in, already looked at: a folder on a
/// device that is not local is never looked into, however its name is spelled. None when the
/// path is not absolute, reaches a remote place, or does not resolve.
fn resolve(path: &Path, remote: &dyn Fn(&Path, u64) -> bool) -> Option<PathBuf> {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::os::unix::fs::MetadataExt;
    use std::path::Component;
    let parts = |p: &Path| -> Option<VecDeque<OsString>> {
        p.components()
            .filter(|c| !matches!(c, Component::RootDir | Component::CurDir))
            .map(|c| match c {
                Component::ParentDir => Some(OsString::from("..")),
                Component::Normal(n) => Some(n.to_os_string()),
                _ => None,
            })
            .collect()
    };
    if !path.is_absolute() {
        return None;
    }
    let root_dev = std::fs::symlink_metadata("/").ok()?.dev();
    let mut out = PathBuf::from("/");
    // Devices of the folders in `out`, from the root: the one `out` is on is the last.
    let mut devs = vec![root_dev];
    let mut rest = parts(path)?;
    let mut links = 0;
    while let Some(name) = rest.pop_front() {
        if name == ".." {
            if out.pop() {
                devs.pop();
            }
            continue;
        }
        let next = out.join(&name);
        if remote(&next, *devs.last()?) {
            return None;
        }
        let meta = std::fs::symlink_metadata(&next).ok()?;
        if dataless(&meta) {
            return None;
        }
        if !meta.file_type().is_symlink() {
            out = next;
            devs.push(meta.dev());
            continue;
        }
        links += 1;
        if links > 32 {
            return None;
        }
        let target = std::fs::read_link(&next).ok()?;
        if target.is_absolute() {
            out = PathBuf::from("/");
            devs.truncate(1);
        }
        for p in parts(&target)?.into_iter().rev() {
            rest.push_front(p);
        }
    }
    Some(out)
}

/// The HEAD of the repository holding `dir` (resolved: no symlinks in it).
fn find_head(dir: &Path, remote: &dyn Fn(&Path, u64) -> bool) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let disk = std::fs::metadata(dir).ok()?.dev();
    for d in dir.ancestors() {
        // Up to the edge of the disk, as git looks by default.
        if std::fs::metadata(d).ok()?.dev() != disk {
            return None;
        }
        let git = d.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&git) else { continue };
        if dataless(&meta) {
            return None;
        }
        if meta.is_dir() {
            return Some(git.join("HEAD"));
        }
        // A symlink to the git folder (repo, a moved .git): where it leads is checked first.
        if meta.file_type().is_symlink() {
            let real = resolve(&git, remote)?;
            return std::fs::metadata(&real).ok().filter(|m| m.is_dir()).map(|_| real.join("HEAD"));
        }
        if !meta.is_file() {
            return None;
        }
        let text = read_small(&git)?;
        let to = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        // Where it points is checked before it is looked at; it may be on another local disk
        // (git worktree add /Volumes/other/wt).
        let gitdir = resolve(&d.join(to), remote)?;
        return std::fs::metadata(&gitdir).ok().filter(|m| m.is_dir()).map(|_| gitdir.join("HEAD"));
    }
    None
}

/// A file or folder whose data is in the cloud (iCloud Drive with "Optimise Mac Storage",
/// SF_DATALESS): opening it or looking into it waits for the download, so it is left alone.
fn dataless(m: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    m.st_flags() & SF_DATALESS != 0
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
    // Not a file of iCloud Drive whose data is in the cloud: opening it waits for the download.
    let m = std::fs::symlink_metadata(path).ok()?;
    if !m.is_file() || dataless(&m) {
        return None;
    }
    // O_NONBLOCK and O_NOFOLLOW of macOS (sys/fcntl.h): no wait, and a symlink in place of the
    // file is not followed (it could lead anywhere, a network disk too).
    const O_NONBLOCK: i32 = 0x0004;
    const O_NOFOLLOW: i32 = 0x0100;
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK | O_NOFOLLOW).open(path).ok()?;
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
    fn nothing_is_looked_at_on_a_network_place_however_it_is_named() {
        // Security review: a look at /net/host mounts it; `..`, a symlink or a gitdir must
        // not get there past the check. Here a real folder stands for the network place: a
        // path that reaches it any way must stop before it.
        let root = temp("net");
        std::fs::create_dir_all(root.join("far/x/.git")).unwrap();
        std::fs::write(root.join("far/x/.git/HEAD"), "ref: refs/heads/far\n").unwrap();
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::os::unix::fs::symlink(root.join("far"), root.join("link")).unwrap();
        std::fs::write(root.join("a/.git"), format!("gitdir: {}\n", root.join("far/x/.git").display())).unwrap();
        let far = std::fs::canonicalize(root.join("far")).unwrap();
        let remote = |p: &Path, _dev: u64| p.starts_with(&far);
        assert_eq!(resolve(&root.join("link/x"), &remote), None, "through a symlink");
        assert_eq!(resolve(&root.join("a/../far/x"), &remote), None, "through ..");
        let a = resolve(&root.join("a"), &remote).unwrap();
        assert!(find_head(&a, &remote).is_none(), "through a gitdir");
        assert_eq!(resolve(Path::new("relative/path"), &remote), None);
        // Nothing stands in the way: the real path.
        assert_eq!(resolve(&root.join("a/./../link/x"), &|_, _| false), std::fs::canonicalize(root.join("far/x")).ok());
        // Each look is asked about with the device of the folder it is in (through a symlink
        // and a `..` too): that is what tells a network disk or an automount, whatever its name.
        use std::os::unix::fs::MetadataExt;
        let asked = std::cell::RefCell::new(Vec::new());
        let record = |p: &Path, dev: u64| {
            asked.borrow_mut().push((p.to_path_buf(), dev));
            false
        };
        // /dev is a file system of its own: its device differs from the one above it.
        std::os::unix::fs::symlink("/dev", root.join("devlink")).unwrap();
        assert!(resolve(&root.join("a/../link/x"), &record).is_some());
        assert!(resolve(&root.join("devlink/null"), &record).is_some());
        let asked = asked.into_inner();
        assert!(asked.len() > 3);
        for (p, dev) in asked {
            assert_eq!(dev, std::fs::metadata(p.parent().unwrap()).unwrap().dev(), "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_symlink_in_place_of_head_is_not_followed() {
        let repo = temp("headlink");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join("elsewhere"), "ref: refs/heads/nope\n").unwrap();
        std::os::unix::fs::symlink(repo.join("elsewhere"), repo.join(".git/HEAD")).unwrap();
        assert_eq!(Place::at(&repo).branch, "");
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn a_repository_made_in_the_folder_is_seen_at_the_next_prompt() {
        let d = temp("init");
        let mut p = Place::at(&d);
        if find_head(&d, &|_, _| false).is_none() {
            assert_eq!(p.branch, "");
            std::fs::create_dir_all(d.join(".git")).unwrap();
            std::fs::write(d.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            assert!(p.reread(), "git init in the folder");
            assert_eq!(p.branch, "main");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_repository_made_inside_another_is_seen_at_the_next_prompt() {
        let outer = temp("nested");
        std::fs::create_dir_all(outer.join(".git")).unwrap();
        std::fs::write(outer.join(".git/HEAD"), "ref: refs/heads/outer\n").unwrap();
        std::fs::create_dir_all(outer.join("inner")).unwrap();
        let mut p = Place::at(&outer.join("inner"));
        assert_eq!(p.branch, "outer");
        std::fs::create_dir_all(outer.join("inner/.git")).unwrap();
        std::fs::write(outer.join("inner/.git/HEAD"), "ref: refs/heads/inner\n").unwrap();
        assert!(p.reread(), "git init inside");
        assert_eq!(p.branch, "inner");
        std::fs::remove_dir_all(outer.join("inner/.git")).unwrap();
        assert!(p.reread(), "rm -rf .git inside");
        assert_eq!(p.branch, "outer");
        let _ = std::fs::remove_dir_all(&outer);
    }

    #[test]
    fn a_git_folder_reached_by_a_symlink_has_its_branch() {
        // Review: repo (Android) and a moved .git leave .git a symlink to the git folder.
        let root = temp("gitlink");
        std::fs::create_dir_all(root.join("store/proj.git")).unwrap();
        std::fs::write(root.join("store/proj.git/HEAD"), "ref: refs/heads/linked\n").unwrap();
        std::fs::create_dir_all(root.join("work/deep")).unwrap();
        std::os::unix::fs::symlink(root.join("store/proj.git"), root.join("work/.git")).unwrap();
        assert_eq!(Place::at(&root.join("work/deep")).branch, "linked");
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
        if find_head(&d, &|_, _| false).is_none() {
            assert_eq!(p.branch, "");
            assert!(!p.reread());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
