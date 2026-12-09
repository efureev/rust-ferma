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
    pub fn at(dir: &Path) -> Place {
        let remote = ferma_pty::network_mounts().iter().any(|(m, _)| dir.starts_with(m) && m != Path::new("/"));
        let head = if remote { None } else { find_head(dir) };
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
    for d in dir.ancestors() {
        let git = d.join(".git");
        let Ok(meta) = std::fs::metadata(&git) else { continue };
        if meta.is_dir() {
            return Some(git.join("HEAD"));
        }
        let text = read_small(&git)?;
        let to = text.strip_prefix("gitdir:")?.trim();
        return Some(d.join(to).join("HEAD"));
    }
    None
}

/// "ref: refs/heads/main" → "main"; a detached HEAD → its first 7 hex digits.
fn branch_of(head: &Path) -> String {
    let Some(text) = read_small(head) else { return String::new() };
    let text = text.trim();
    if let Some(r) = text.strip_prefix("ref:") {
        let r = r.trim();
        return r.strip_prefix("refs/heads/").unwrap_or(r).to_string();
    }
    if text.len() >= 7 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return text[..7].to_string();
    }
    String::new()
}

/// A small file as text: HEAD and `.git` files are a line.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut buf = [0u8; 512];
    let n = std::fs::File::open(path).ok()?.read(&mut buf).ok()?;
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
