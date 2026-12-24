//! FR-WIN-6: where a session is: its folder and the git branch there, for the session line
//! of the window. Found when the folder changes, read again at each prompt and when the HEAD of
//! the repository changes (another program did a checkout), never polled.

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ferma_pty::{FileWatch, Watched};

/// A changed HEAD is read this long after: who writes it in place has finished by then.
const HEAD_AFTER: Duration = Duration::from_millis(50);
/// And not again sooner than this: a rebase writes it for every commit.
const HEAD_EVERY: Duration = Duration::from_millis(500);
/// Looks for the HEAD of a repository that went (`rm -rf .git && git init`), that far apart.
const HEAD_TRIES: u8 = 3;

/// The folder of a session and the branch of the repository it is in.
#[derive(Debug, Default)]
pub struct Place {
    pub dir: PathBuf,
    /// The repository's HEAD file, followed by `Heads`; None outside a repository (or on a
    /// network disk, where a look could hang the loop of fermad).
    head: Option<Rc<Path>>,
    pub branch: String,
}

impl Place {
    /// Looks at `dir`, again or for the first time; true when the folder or the branch is another
    /// one. The repository is looked for each time: one made in the folder or in a folder of the
    /// repository it was in (git init), or one removed (rm -rf .git), changes it.
    ///
    /// It runs on fermad's loop, and `dir` may come from a program's output (OSC 7) and a `.git`
    /// file from a cloned repository: nothing here may block. No look on a network disk or an
    /// automount (/net), none past the disk `dir` is on (as git by default), and only regular
    /// files are read, opened without waiting (a FIFO named HEAD would hang the loop otherwise).
    pub fn look(&mut self, dir: &Path, heads: &mut Heads, now: Instant) -> bool {
        let remote = ferma_pty::not_local();
        let head = ferma_pty::resolve(dir, &remote).and_then(|real| find_head(&real, &remote));
        // Read after it is followed: what changes from here on is told.
        let head = head.map(|h| heads.at(&h, now));
        let branch = head.as_deref().map(branch_of).unwrap_or_default();
        let news = dir != self.dir || branch != self.branch;
        self.branch = branch;
        if dir != self.dir {
            self.dir = dir.to_path_buf();
        }
        if head != self.head {
            self.head = head;
            heads.forget();
        }
        news
    }

    /// What became of a HEAD that changed; true when the branch here is another one.
    pub fn hears(&mut self, news: &News, heads: &mut Heads, now: Instant) -> bool {
        let here = self.head.as_deref() == Some(&*news.path);
        match &news.branch {
            // Read once for all the tabs that are there.
            Some(branch) if !news.back => {
                let other = here && self.branch != *branch;
                if other {
                    self.branch.clone_from(branch);
                }
                other
            }
            None if !here => false,
            // Gone: there may be a repository further up. Back: it may be this tab's again.
            _ => {
                let dir = std::mem::take(&mut self.dir);
                let was = std::mem::take(&mut self.branch);
                self.look(&dir, heads, now);
                self.branch != was
            }
        }
    }
}

/// The HEAD files of the repositories the sessions are in, each watched and read once however many
/// tabs are there.
pub struct Heads {
    watch: FileWatch,
    files: Vec<Head>,
    /// So many are watched at most: a descriptor each, and macOS gives an app 256 of them, which
    /// the tabs need. The branch of the others is read at a prompt and when the user comes to the tab.
    most: usize,
    tags: u32,
}

#[derive(Debug)]
struct Head {
    /// Shared with the places that are there: with none left it is forgotten.
    path: Rc<Path>,
    tag: u32,
    /// Watched for its next change.
    file: Option<Watched>,
    /// It changed: when to read it.
    due: Option<Instant>,
    /// The last time it was read because of that.
    looked: Option<Instant>,
    /// How many times more a HEAD that is gone is looked for.
    tries: u8,
}

/// A HEAD that changed. It keeps nothing followed: the path is a copy.
pub struct News {
    path: PathBuf,
    /// None: it is gone.
    branch: Option<String>,
    /// It was gone and is there again.
    back: bool,
}

impl Head {
    fn changed(&mut self, now: Instant) {
        self.file = None;
        self.tries = HEAD_TRIES;
        let soon = now + HEAD_AFTER;
        self.due.get_or_insert(self.looked.map_or(soon, |t| soon.max(t + HEAD_EVERY)));
    }
}

impl Heads {
    pub fn new() -> io::Result<Heads> {
        let most = usize::try_from(ferma_pty::descriptor_limit() / 4).unwrap_or(usize::MAX);
        Ok(Heads { watch: FileWatch::new()?, files: Vec::new(), most, tags: 0 })
    }

    /// Readable when a HEAD changed.
    pub fn fd(&self) -> std::os::fd::RawFd {
        self.watch.fd()
    }

    /// The HEAD at `path`, followed from now on while the path given back is kept.
    fn at(&mut self, path: &Path, now: Instant) -> Rc<Path> {
        let Some(i) = self.files.iter().position(|h| *h.path == *path) else {
            self.tags = self.tags.wrapping_add(1);
            let path: Rc<Path> = path.into();
            let head = Head { path: Rc::clone(&path), tag: self.tags, file: None, due: None, looked: None, tries: 0 };
            self.files.push(head);
            self.watch(self.files.len() - 1, now);
            return path;
        };
        if self.files[i].due.is_none() {
            let unseen = match &self.files[i].file {
                // Another file is there, and no news of it (`.git` itself was put in its place).
                Some(f) => !f.is_at(path),
                // It could not be watched before.
                None => {
                    self.watch(i, now);
                    self.files[i].file.is_some()
                }
            };
            // Who asks reads it now; the other tabs there are to hear as well.
            if unseen {
                self.files[i].changed(now);
            }
        }
        Rc::clone(&self.files[i].path)
    }

    fn watch(&mut self, i: usize, now: Instant) {
        let watched = self.files.iter().filter(|h| h.file.is_some()).count();
        let h = &mut self.files[i];
        h.file = if watched < self.most { self.watch.once(&h.path, h.tag) } else { None };
        // Replaced just before it was watched: nobody would tell.
        if h.file.as_ref().is_some_and(|f| !f.is_at(&h.path)) {
            h.changed(now);
        }
    }

    /// Takes the news of the kernel: the files that changed are read in a moment, `due`.
    pub fn changed(&mut self, now: Instant) {
        while let Some(tag) = self.watch.next() {
            if let Some(h) = self.files.iter_mut().find(|h| h.tag == tag) {
                h.changed(now);
            }
        }
    }

    pub fn due(&self) -> Option<Instant> {
        self.files.iter().filter_map(|h| h.due).min()
    }

    /// Reads the next HEAD whose time has come, watched for its next change first.
    pub fn read(&mut self, now: Instant) -> Option<News> {
        let i = self.files.iter().position(|h| h.due.is_some_and(|t| now >= t))?;
        (self.files[i].due, self.files[i].looked) = (None, Some(now));
        let gone = self.files[i].tries < HEAD_TRIES;
        // The path was checked when a tab came there, and its folders may be others by now: a
        // symlink to a network disk, or one mounted over them, would hang the loop (`Place::look`).
        // Then it is as good as gone, and the tabs there look anew.
        let local =
            self.files[i].path.parent().is_some_and(|d| ferma_pty::local_path(d).is_some_and(|real| real == *d));
        if local {
            self.watch(i, now);
        }
        let h = &mut self.files[i];
        let there = local && std::fs::symlink_metadata(&h.path).is_ok();
        if !there && h.tries > 0 {
            h.tries -= 1;
            h.due = Some(now + HEAD_EVERY);
        }
        Some(News { path: h.path.to_path_buf(), branch: there.then(|| branch_of(&h.path)), back: there && gone })
    }

    /// Lets go of what no tab is at any more; one that is gone is still looked for a few times.
    pub fn forget(&mut self) {
        self.files.retain(|h| h.due.is_some() || Rc::strong_count(&h.path) > 1);
    }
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
        if ferma_pty::is_dataless(&meta) {
            return None;
        }
        if meta.is_dir() {
            return Some(git.join("HEAD"));
        }
        // A symlink to the git folder (repo, a moved .git): where it leads is checked first.
        if meta.file_type().is_symlink() {
            let real = ferma_pty::resolve(&git, remote)?;
            return std::fs::metadata(&real).ok().filter(|m| m.is_dir()).map(|_| real.join("HEAD"));
        }
        if !meta.is_file() {
            return None;
        }
        let text = read_small(&git)?;
        let to = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        // Where it points is checked before it is looked at; it may be on another local disk
        // (git worktree add /Volumes/other/wt).
        let gitdir = ferma_pty::resolve(&d.join(to), remote)?;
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
        // Branches kept in tables (`git init --ref-format=reftable`): HEAD is a stub for older
        // programs, the branch is in a binary file. No name rather than a wrong one.
        if r == "refs/heads/.invalid" {
            return String::new();
        }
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
    if !m.is_file() || ferma_pty::is_dataless(&m) {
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

    /// A folder looked at again and again, as at the prompts of a tab.
    struct Tab {
        dir: PathBuf,
        place: Place,
        heads: Heads,
    }

    impl Tab {
        fn at(dir: &Path) -> Tab {
            let mut t = Tab { dir: dir.to_path_buf(), place: Place::default(), heads: Heads::new().unwrap() };
            t.reread();
            t
        }

        fn reread(&mut self) -> bool {
            self.place.look(&self.dir, &mut self.heads, Instant::now())
        }
    }

    impl std::ops::Deref for Tab {
        type Target = Place;

        fn deref(&self) -> &Place {
            &self.place
        }
    }

    impl Place {
        fn at(dir: &Path) -> Place {
            Tab::at(dir).place
        }
    }

    /// Another file put over HEAD, as git does it.
    fn put(repo: &Path, branch: &str) {
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD.lock"), format!("ref: refs/heads/{branch}\n")).unwrap();
        std::fs::rename(repo.join(".git/HEAD.lock"), repo.join(".git/HEAD")).unwrap();
    }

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
        let mut p = Tab::at(&repo.join("src/deep"));
        assert_eq!(p.branch, "feat/line");
        assert!(!p.reread(), "nothing changed");
        std::fs::write(repo.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert!(p.reread());
        assert_eq!(p.branch, "0123456", "a detached HEAD: its short commit");
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn a_head_whose_folder_leads_elsewhere_by_now_is_not_read_by_its_old_path() {
        // The path was checked when the tab came there. The project has moved since, to a network
        // disk say, and left a symlink: a look by the old path would hang the loop on that disk.
        let d = temp("moved");
        let (repo, old, new) = (d.join("repo"), d.join("old"), d.join("new"));
        put(&repo, "main");
        put(&new, "elsewhere");
        let mut t = Tab::at(&repo);
        std::fs::rename(&repo, &old).unwrap();
        std::os::unix::fs::symlink(&new, &repo).unwrap();
        // The file that is followed is in the old folder still.
        put(&old, "other");
        let now = Instant::now();
        t.heads.changed(now);
        let later = now + HEAD_AFTER;
        let news = t.heads.read(later).expect("it changed");
        assert_eq!(news.branch, None, "read through the symlink, unchecked");
        assert!(t.heads.files.iter().all(|h| h.file.is_none()), "nor is it followed there");
        // The tab looks at its folder anew, each step checked.
        assert!(t.place.hears(&news, &mut t.heads, later));
        assert_eq!(t.branch, "elsewhere");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_head_that_changes_is_read_a_moment_later_and_once_for_all_tabs() {
        // A rebase writes HEAD for each commit: read at once after a pause, then twice a second.
        let repo = temp("follow");
        put(&repo, "one");
        let mut heads = Heads::new().unwrap();
        let (mut a, mut b) = (Place::default(), Place::default());
        let start = Instant::now();
        for p in [&mut a, &mut b] {
            assert!(p.look(&repo, &mut heads, start) && !p.look(&repo, &mut heads, start));
        }
        assert_eq!((heads.files.len(), heads.due()), (1, None));
        put(&repo, "two");
        heads.changed(start);
        assert_eq!(heads.due(), Some(start + HEAD_AFTER));
        assert!(heads.read(start).is_none(), "its time has not come");
        let at = start + HEAD_AFTER;
        let news = heads.read(at).unwrap();
        assert!(a.hears(&news, &mut heads, at) && b.hears(&news, &mut heads, at) && !b.hears(&news, &mut heads, at));
        assert_eq!((a.branch.as_str(), b.branch.as_str(), heads.due()), ("two", "two", None));
        put(&repo, "three");
        // A prompt of one tab comes before the news: it reads the file, and the other still hears.
        assert!(a.look(&repo, &mut heads, at));
        heads.changed(at);
        assert_eq!((a.branch.as_str(), heads.due()), ("three", Some(at + HEAD_EVERY)));
        let at = at + HEAD_EVERY;
        let news = heads.read(at).unwrap();
        assert!(!a.hears(&news, &mut heads, at) && b.hears(&news, &mut heads, at));
        // Gone: looked for a few times more, then no more (NFR-IDLE-1).
        std::fs::remove_dir_all(repo.join(".git")).unwrap();
        heads.changed(at);
        let (mut at, mut looks) = (at, 0);
        while let Some(due) = heads.due() {
            assert!(due > at, "a deadline ahead, or the loop would spin");
            at = due;
            let news = heads.read(at).unwrap();
            assert_eq!(a.hears(&news, &mut heads, at) && b.hears(&news, &mut heads, at), looks == 0);
            looks += 1;
        }
        heads.forget();
        assert_eq!((looks, a.branch.as_str(), heads.files.len()), (1 + HEAD_TRIES, "", 0));
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn so_many_heads_are_watched_and_the_rest_are_read_at_a_prompt() {
        // Review: the watch is not to take the descriptors the tabs need.
        let root = temp("many");
        let mut heads = Heads::new().unwrap();
        heads.most = 2;
        let now = Instant::now();
        let mut tabs: Vec<(PathBuf, Place)> = (0..3).map(|i| (root.join(format!("r{i}")), Place::default())).collect();
        for (dir, place) in &mut tabs {
            put(dir, "one");
            assert!(place.look(dir, &mut heads, now) && place.branch == "one");
        }
        let watched = |h: &Heads| h.files.iter().map(|h| h.file.is_some()).collect::<Vec<_>>();
        assert_eq!((watched(&heads), heads.due()), (vec![true, true, false], None));
        let (dir, place) = &mut tabs[2];
        put(dir, "two");
        assert!(place.look(dir, &mut heads, now) && place.branch == "two" && heads.due().is_none());
        // A tab goes: there is room for it.
        tabs.remove(0);
        heads.forget();
        let (dir, place) = &mut tabs[1];
        assert!(!place.look(dir, &mut heads, now));
        assert!(heads.read(now + HEAD_AFTER).is_some());
        assert_eq!((watched(&heads), heads.due()), (vec![true, true], None));
        let _ = std::fs::remove_dir_all(&root);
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
            let mut p = Tab::at(&root.join(d));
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
        assert_eq!(ferma_pty::resolve(&root.join("link/x"), &remote), None, "through a symlink");
        assert_eq!(ferma_pty::resolve(&root.join("a/../far/x"), &remote), None, "through ..");
        let a = ferma_pty::resolve(&root.join("a"), &remote).unwrap();
        assert!(find_head(&a, &remote).is_none(), "through a gitdir");
        assert_eq!(ferma_pty::resolve(Path::new("relative/path"), &remote), None);
        // Nothing stands in the way: the real path.
        assert_eq!(
            ferma_pty::resolve(&root.join("a/./../link/x"), &|_, _| false),
            std::fs::canonicalize(root.join("far/x")).ok()
        );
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
        assert!(ferma_pty::resolve(&root.join("a/../link/x"), &record).is_some());
        assert!(ferma_pty::resolve(&root.join("devlink/null"), &record).is_some());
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
        let mut p = Tab::at(&d);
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
        let mut p = Tab::at(&outer.join("inner"));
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
    fn a_repository_with_its_branches_in_tables_shows_no_wrong_name() {
        let repo = temp("reftable");
        std::fs::create_dir_all(repo.join(".git/reftable")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/.invalid\n").unwrap();
        assert_eq!(Place::at(&repo).branch, "");
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn outside_a_repository_there_is_no_branch() {
        let d = temp("plain");
        let mut p = Tab::at(&d);
        // The temp folder may itself sit in a repository on some machines; only "none" is
        // checked where there is no .git above.
        if find_head(&d, &|_, _| false).is_none() {
            assert_eq!(p.branch, "");
            assert!(!p.reread());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
