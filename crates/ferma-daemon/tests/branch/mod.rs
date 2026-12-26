//! FR-WIN-6: the branch of a tab when another program changes it: another tab, an editor, a git
//! client, the agent that runs in the tab itself. Real git; the window only listens, and nothing
//! in the tab prints a prompt.

use super::*;

/// A repository of its own with one commit on `main`, removed at the end.
struct Repo(PathBuf);

impl Repo {
    fn new() -> Repo {
        let r = Repo(std::env::temp_dir().join(format!("ferma-branch-{}-{}", std::process::id(), rand())));
        std::fs::create_dir_all(r.main().join("sub/deep")).unwrap();
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        r
    }

    fn main(&self) -> PathBuf {
        self.0.join("main")
    }

    fn git(&self, args: &[&str]) {
        git(&self.main(), args);
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let mut c = Command::new("git");
    // Not the settings of who runs the tests, nor the repository of a hook they run from.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(name);
    }
    for who in ["AUTHOR", "COMMITTER"] {
        c.env(format!("GIT_{who}_NAME"), "t").env(format!("GIT_{who}_EMAIL"), "t@example.com");
    }
    c.env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1");
    let out = c.args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// A tab in `dir` with a program that prints nothing, as an agent that works.
fn silent_tab(d: &Daemon, dir: &Path) -> u32 {
    let mut c = d.conn(ClientKind::Ctl);
    let mut l = ListBuf::default();
    ["sleep", "120"].iter().for_each(|a| l.push_str(a));
    c.send(&Msg::New { cwd: dir.to_str().unwrap(), name: "", argv: l.as_list(), cols: 40, rows: 10 }).unwrap();
    loop {
        match c.recv().unwrap() {
            Msg::Created { session } => return session,
            Msg::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
}

/// A window whose own shell has said all it will: on a busy machine its prompt came a second and
/// more later, among the turns of the loop that were counted.
fn quiet_window(d: &Daemon) -> Conn {
    let (mut w, _) = attach(d, 0);
    screen_until(&mut w, &mut Mirror::default(), "$");
    w
}

/// The window hears, asking nothing, that the tabs are on these branches.
fn hears(w: &mut Conn, what: &str, want: &[(u32, &str)]) {
    w.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut seen = Vec::new();
    loop {
        match w.recv() {
            Ok(Msg::WindowState { tabs, .. }) => {
                seen = tabs.sessions().map(|s| s.unwrap()).map(|s| (s.id, s.branch.to_string())).collect();
                if want.iter().all(|(id, b)| seen.iter().any(|(i, s)| i == id && s == b)) {
                    return;
                }
            }
            Ok(_) => {}
            Err(e) => panic!("{what}: wanted {want:?}, the window last heard {seen:?} ({e})"),
        }
    }
}

fn head_of(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])[..7].to_string()
}

/// Files named HEAD that fermad holds open.
fn heads_open(d: &Daemon) -> usize {
    let out = Command::new("lsof").args(["-p", &d.pid().to_string()]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.ends_with("/HEAD")).count()
}

#[test]
fn a_branch_changed_by_another_program_is_heard_in_every_tab_of_the_repository() {
    let repo = Repo::new();
    let wt = repo.0.join("wt");
    repo.git(&["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()]);
    let d = Daemon::start(&[]);
    let (mut w, _) = attach(&d, 0);
    let (top, deep) = (silent_tab(&d, &repo.main()), silent_tab(&d, &repo.main().join("sub/deep")));
    let tree = silent_tab(&d, &wt);
    hears(&mut w, "at the start", &[(top, "main"), (deep, "main"), (tree, "side")]);

    repo.git(&["switch", "-q", "-c", "feat/x"]);
    hears(&mut w, "a new branch", &[(top, "feat/x"), (deep, "feat/x"), (tree, "side")]);
    repo.git(&["checkout", "-q", "main"]);
    hears(&mut w, "a checkout back", &[(top, "main"), (deep, "main"), (tree, "side")]);
    repo.git(&["branch", "-m", "trunk"]);
    hears(&mut w, "the branch renamed", &[(top, "trunk"), (deep, "trunk")]);
    repo.git(&["checkout", "-q", "--detach"]);
    hears(&mut w, "a detached HEAD", &[(top, &head_of(&repo.main())), (deep, &head_of(&repo.main()))]);
    repo.git(&["commit", "-q", "--allow-empty", "-m", "two"]);
    hears(&mut w, "a commit on it", &[(top, &head_of(&repo.main()))]);
    // One worktree changes, the other does not.
    git(&wt, &["switch", "-q", "-c", "other"]);
    hears(&mut w, "the worktree", &[(tree, "other"), (top, &head_of(&repo.main()))]);
    repo.git(&["switch", "-q", "trunk"]);
    hears(&mut w, "the main copy", &[(top, "trunk"), (deep, "trunk"), (tree, "other")]);
    // A git client that writes the file in place, with no file put over it.
    std::fs::write(repo.main().join(".git/HEAD"), "ref: refs/heads/in-place\n").unwrap();
    hears(&mut w, "written in place", &[(top, "in-place"), (deep, "in-place")]);
    std::fs::write(repo.main().join(".git/HEAD"), "ref: refs/heads/trunk\n").unwrap();
    hears(&mut w, "and once more", &[(top, "trunk"), (deep, "trunk")]);
}

#[test]
fn a_repository_removed_and_made_again_by_another_program_is_heard() {
    let repo = Repo::new();
    let d = Daemon::start(&[]);
    let mut w = quiet_window(&d);
    let id = silent_tab(&d, &repo.main());
    hears(&mut w, "at the start", &[(id, "main")]);
    std::fs::remove_dir_all(repo.main().join(".git")).unwrap();
    hears(&mut w, "no repository", &[(id, "")]);
    repo.git(&["init", "-q", "-b", "fresh"]);
    hears(&mut w, "made again right after", &[(id, "fresh")]);
    // Long after: nothing waits for it (NFR-IDLE-1), the user who comes to the tab sees it.
    std::fs::remove_dir_all(repo.main().join(".git")).unwrap();
    hears(&mut w, "no repository", &[(id, "")]);
    std::thread::sleep(Duration::from_millis(2500));
    let mut c = d.conn(ClientKind::Ctl);
    let before = wakeups(&mut c);
    std::thread::sleep(Duration::from_secs(1));
    let turns = wakeups(&mut c) - before;
    assert!(turns <= 3, "{turns} turns of the loop in a second with no repository");
    repo.git(&["init", "-q", "-b", "later"]);
    w.send(&Msg::TabActivate { session: id }).unwrap();
    hears(&mut w, "the user came to the tab", &[(id, "later")]);
    repo.git(&["symbolic-ref", "HEAD", "refs/heads/again"]);
    hears(&mut w, "and it is followed from then on", &[(id, "again")]);
}

#[test]
fn git_at_work_on_the_same_branch_wakes_nothing() {
    // NFR-IDLE-1: an agent runs `git status` all day long; each touches .git a dozen times.
    let repo = Repo::new();
    let d = Daemon::start(&["--idle-after", "0.2"]);
    let mut w = quiet_window(&d);
    let id = silent_tab(&d, &repo.main());
    hears(&mut w, "at the start", &[(id, "main")]);
    std::thread::sleep(Duration::from_secs(1));
    let mut c = d.conn(ClientKind::Ctl);
    let before = wakeups(&mut c);
    std::fs::write(repo.main().join("a"), "1").unwrap();
    for args in [&["status"][..], &["add", "."], &["commit", "-q", "-m", "two"], &["log"], &["branch", "spare"]] {
        repo.git(args);
    }
    std::fs::write(repo.main().join("a"), "2").unwrap();
    repo.git(&["stash", "-q"]);
    repo.git(&["stash", "pop", "-q"]);
    std::thread::sleep(Duration::from_millis(700));
    let turns = wakeups(&mut c) - before;
    assert!(turns <= 3, "{turns} turns of the loop, the question itself among them");
}

#[test]
fn a_head_rewritten_without_end_is_read_twice_a_second() {
    // A rebase of a thousand commits writes HEAD for each: the window is not to hear of all.
    let repo = Repo::new();
    let d = Daemon::start(&["--idle-after", "0.2"]);
    let (mut w, _) = attach(&d, 0);
    let id = silent_tab(&d, &repo.main());
    hears(&mut w, "at the start", &[(id, "main")]);
    std::thread::sleep(Duration::from_millis(600));
    let mut c = d.conn(ClientKind::Ctl);
    let before = wakeups(&mut c);
    let (lock, head) = (repo.main().join(".git/HEAD.lock"), repo.main().join(".git/HEAD"));
    let started = Instant::now();
    let mut n = 0;
    while started.elapsed() < Duration::from_secs(2) {
        n += 1;
        std::fs::write(&lock, format!("ref: refs/heads/b{n}\n")).unwrap();
        std::fs::rename(&lock, &head).unwrap();
        // No pause: macOS makes one of 5 ms into 100 and more for a process in the background.
    }
    hears(&mut w, "the last one", &[(id, &format!("b{n}"))]);
    let turns = wakeups(&mut c) - before;
    assert!(n > 100 && turns <= 20, "{turns} turns of the loop for {n} changes");
}

#[test]
fn an_update_goes_on_following_the_branch_and_a_closed_tab_does_not() {
    // FR-SES-10; AT-8: no file stays open behind a tab.
    let repo = Repo::new();
    let d = Daemon::start(&[]);
    let (mut w, _) = attach(&d, 0);
    let id = silent_tab(&d, &repo.main());
    hears(&mut w, "at the start", &[(id, "main")]);
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Upgrade { path: env!("CARGO_BIN_EXE_fermad") }).unwrap();
    assert!(matches!(c.recv().unwrap(), Msg::Done));
    drop((c, w));
    let (mut w, _) = attach(&d, id);
    repo.git(&["switch", "-q", "-c", "after"]);
    hears(&mut w, "after the update", &[(id, "after")]);
    assert_eq!(heads_open(&d), 1, "one of this tab, none of before the update");
    let mut c = d.conn(ClientKind::Ctl);
    c.send(&Msg::Kill { session: id }).unwrap();
    wait_for("the file closed with the tab", Duration::from_secs(10), || heads_open(&d) == 0);
}

#[test]
fn the_tabs_of_a_repository_share_one_file_and_one_look() {
    // Review: a descriptor a tab halved the tabs that fit (macOS gives an app 256), and each tab
    // read the branch for itself, twice a second in a rebase.
    let repo = Repo::new();
    let d = Daemon::start(&["--idle-after", "0.2"]);
    let mut w = quiet_window(&d);
    let tabs: Vec<u32> = (0..12).map(|_| silent_tab(&d, &repo.main().join("sub"))).collect();
    let on = |b| tabs.iter().map(|&id| (id, b)).collect::<Vec<_>>();
    hears(&mut w, "at the start", &on("main"));
    assert_eq!(heads_open(&d), 1);
    std::thread::sleep(Duration::from_millis(600));
    let mut c = d.conn(ClientKind::Ctl);
    let before = wakeups(&mut c);
    repo.git(&["switch", "-q", "-c", "next"]);
    hears(&mut w, "all of them", &on("next"));
    let turns = wakeups(&mut c) - before;
    assert!(turns <= 5, "{turns} turns of the loop, the question itself among them");
    // The one that closes leaves it to the others.
    c.send(&Msg::Kill { session: tabs[0] }).unwrap();
    wait_for("the tab closed", Duration::from_secs(10), || !list(&mut c).iter().any(|r| r.id == tabs[0]));
    repo.git(&["switch", "-q", "main"]);
    hears(&mut w, "the rest", &tabs[1..].iter().map(|&id| (id, "main")).collect::<Vec<_>>());
}

#[test]
fn a_repository_put_where_another_was_followed_is_seen_by_who_comes_to_the_tab() {
    // Review: nothing happens to the HEAD that is watched, so nothing tells of these; the look on
    // coming to a tab was left out when some HEAD was watched.
    let repo = Repo::new();
    let d = Daemon::start(&[]);
    let (mut w, _) = attach(&d, 0);
    let (top, sub) = (silent_tab(&d, &repo.main()), silent_tab(&d, &repo.main().join("sub")));
    hears(&mut w, "at the start", &[(top, "main"), (sub, "main")]);
    git(&repo.main().join("sub"), &["init", "-q", "-b", "inner"]);
    w.send(&Msg::TabActivate { session: sub }).unwrap();
    hears(&mut w, "a repository inside", &[(sub, "inner"), (top, "main")]);
    std::fs::rename(repo.main().join(".git"), repo.0.join("old.git")).unwrap();
    repo.git(&["init", "-q", "-b", "fresh"]);
    w.send(&Msg::TabActivate { session: top }).unwrap();
    hears(&mut w, "another .git in its place", &[(top, "fresh"), (sub, "inner")]);
    // The inner one goes, and the outer is followed; made again a moment later, it is found.
    std::fs::remove_dir_all(repo.main().join("sub/.git")).unwrap();
    hears(&mut w, "the inner one gone", &[(sub, "fresh")]);
    git(&repo.main().join("sub"), &["init", "-q", "-b", "again"]);
    hears(&mut w, "and made again", &[(sub, "again"), (top, "fresh")]);
}

#[test]
fn a_folder_that_only_a_list_saw_is_told_to_the_window() {
    // Review: `fermactl list` looked at the new folder, and the next look found nothing new.
    let repo = Repo::new();
    let d = Daemon::start(&["--idle-after", "60"]);
    let (mut w, _) = attach(&d, 0);
    let go = repo.0.join("go");
    // Without marks, so nothing but the list tells of it.
    let script = format!(
        "cd '{}'; while [ ! -e '{}' ]; do sleep 0.1; done; cd sub; exec sleep 60",
        repo.main().display(),
        go.display()
    );
    let mut c = d.conn(ClientKind::Ctl);
    let id = new_session(&mut c, &["sh", "-c", &script]);
    let cwd = |c: &mut Conn| -> String {
        c.send(&Msg::List).unwrap();
        loop {
            if let Msg::Sessions(l) = c.recv().unwrap() {
                return l.sessions().map(Result::unwrap).find(|s| s.id == id).unwrap().cwd.to_string();
            }
        }
    };
    wait_for("the first folder", Duration::from_secs(5), || cwd(&mut c).ends_with("/main"));
    std::fs::write(&go, "").unwrap();
    wait_for("the second", Duration::from_secs(5), || cwd(&mut c).ends_with("/sub"));
    w.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    loop {
        if let Msg::WindowState { tabs, .. } = w.recv().expect("the window hears of the folder")
            && tabs.sessions().map(Result::unwrap).any(|s| s.id == id && s.cwd.ends_with("/sub"))
        {
            break;
        }
    }
}
