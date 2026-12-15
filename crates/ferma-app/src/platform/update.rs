//! Updates in the window (FR-UPD-1, ADR-0015): the window runs `ferma-update` next to it at
//! a low priority and reads its reports; the network, the download and the swap are that
//! program's. A check 10 s after the start and, when Ferma comes to the front, once a day:
//! no timer, nothing while idle. A new release is offered at the bottom of every window (no
//! notification of macOS); Skip This Version quiets it until a later one. Check for Updates…
//! (FR-UPD-2) runs the same check at once and tells its outcome, whatever it is.

use std::cell::RefCell;
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use ferma_update::{Release, Report, should_offer};

use super::app;
use crate::draw::{Banner, BannerAction, Kind, Topic};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 24 * 60 * 60;

/// Releases, for Release Page when the release itself is not known (a failed swap).
const RELEASES: &str = "https://github.com/efureev/rust-ferma/releases";

#[derive(Default)]
struct Offer {
    release: Option<Release>,
    /// A check runs: no second one meanwhile. Update still works.
    checking: bool,
    /// FR-UPD-2: the check that runs was asked for; its outcome is told, whatever it is.
    asked: bool,
    /// The release offered was asked for (FR-UPD-2): it stays until answered, whatever
    /// `updates.check` and the skipped version say to the checks Ferma makes by itself.
    by_hand: bool,
    /// An install runs: a second Update does nothing, a check leaves the message alone.
    installing: bool,
    /// × during an install: its next steps stay quiet, its outcome is shown.
    quiet_steps: bool,
    /// What the install does now, as its message says it.
    step: String,
    /// What the message says now, for a window opened later.
    shown: Option<(String, Shown)>,
    /// Counts messages said and taken down: one that had to wait for busy windows is dropped
    /// when a later one overtook it.
    said: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Offer,
    Progress,
    /// FR-UPD-2: a check asked for runs.
    Checking,
    /// FR-UPD-2: the latest version runs already; it goes by itself.
    Latest,
    /// FR-UPD-2: a check asked for found nothing out; a later one that does takes it away.
    CheckFailed,
    Failed,
    /// A swap that failed after the last quit: an offer of a check may take its place.
    Note,
}

thread_local! {
    static OFFER: RefCell<Offer> = RefCell::new(Offer::default());
    static STARTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `ferma-update` next to the window's program; FERMA_UPDATER stands in for tests.
fn updater() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("FERMA_UPDATER") {
        return Some(PathBuf::from(p));
    }
    let p = std::env::current_exe().ok()?.parent()?.join("ferma-update");
    p.exists().then_some(p)
}

/// The skipped version and the time of the last check, in a file of their own: state, not
/// settings, so the settings file stays as the user wrote it. A line of an older Ferma (the
/// version a notification went out for) is left unread and goes at the next write.
fn state_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/Ferma/update-state")
}

#[derive(Default)]
struct State {
    skipped: Option<String>,
    last_check: u64,
}

fn read_state() -> State {
    let text = std::fs::read_to_string(state_path()).unwrap_or_default();
    let get =
        |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    State { skipped: get("skipped="), last_check: get("last_check=").and_then(|v| v.parse().ok()).unwrap_or(0) }
}

fn write_state(s: &State) {
    let p = state_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = format!("skipped={}\nlast_check={}\n", s.skipped.as_deref().unwrap_or(""), s.last_check);
    let _ = std::fs::write(p, text);
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn enabled() -> bool {
    app::with(|a| a.update_check()).unwrap_or(false) && updater().is_some()
}

/// At the start: a swap that failed after the last quit is told, and the first check comes
/// 10 s later.
pub fn start() {
    launched();
    check_later(10);
}

/// A swap that failed after the window quit left a note (`ferma-update swap`): told once.
pub fn launched() {
    let path = state_path().with_file_name("update-failed");
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let _ = std::fs::remove_file(&path);
    let mut lines = text.lines();
    let (version, why) = (lines.next().unwrap_or(""), lines.next().unwrap_or("unknown"));
    show(format!("Ferma {version} could not be put in place: {why}."), Shown::Note, false);
}

/// The message in every window, and in windows opened later (`greet`). `asked`: the answer to
/// Check for Updates…, in front of what the window shows.
fn show(text: String, kind: Shown, asked: bool) {
    // What goes by itself is not told again in a window opened later.
    let keep = (kind != Shown::Latest).then(|| (text.clone(), kind));
    OFFER.with(|o| o.borrow_mut().shown = keep);
    in_all(move |a| put(a, &text, kind, asked));
}

fn put(a: &mut app::App, text: &str, kind: Shown, asked: bool) {
    let actions: &[BannerAction] = match kind {
        Shown::Offer => &[BannerAction::Update, BannerAction::SkipUpdate],
        Shown::Progress | Shown::Checking | Shown::Latest => &[],
        Shown::Failed | Shown::CheckFailed | Shown::Note => &[BannerAction::ReleasePage],
    };
    let mut b = Banner::with(Topic::Update, text, actions);
    if kind == Shown::Latest {
        b = b.kind(Kind::Done);
    }
    a.say_update(b, asked);
}

fn take_down() {
    OFFER.with(|o| o.borrow_mut().shown = None);
    in_all(|a| a.take_update_down());
}

/// `f` in every window, at once or when they are free, unless something was said since.
fn in_all(f: impl Fn(&mut app::App) + 'static) {
    let said = OFFER.with(|o| {
        let mut o = o.borrow_mut();
        o.said += 1;
        o.said
    });
    app::later_all(move |a| {
        if OFFER.with(|o| o.borrow().said) == said {
            f(a);
        }
    });
}

/// × on the message: closed in every window, and not shown in windows opened later.
pub fn dismissed() {
    OFFER.with(|o| {
        let mut o = o.borrow_mut();
        o.quiet_steps = o.installing;
        // An offer closed is answered: its version is offered again as any other.
        o.by_hand = false;
    });
    take_down();
}

/// A new window shows what the others do.
pub fn greet(a: &mut app::App) {
    if let Some((text, kind)) = OFFER.with(|o| o.borrow().shown.clone()) {
        put(a, &text, kind, false);
    }
}

/// The settings were applied (a hand edit of the file read when Ferma comes to the front, or
/// anything saved in Settings): with updates off the offer goes (an install goes on, and what
/// Check for Updates… found stays).
pub fn settings_applied(on: bool) {
    let offered = OFFER.with(|o| {
        let o = o.borrow();
        !on && !o.installing && !o.by_hand && o.shown.as_ref().is_some_and(|(_, k)| *k == Shown::Offer)
    });
    if offered {
        OFFER.with(|o| o.borrow_mut().release = None);
        take_down();
    }
}

/// The first check, `secs` after the start; checks on coming to the front wait for it.
pub fn check_later(secs: u64) {
    if let Ok(t) = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(secs)) {
        let _ = dispatch2::DispatchQueue::main().after(t, || {
            STARTED.with(|s| s.set(true));
            check();
        });
    }
}

/// Ferma came to the front: a check when the last one is a day old. Not before the first
/// one: coming to the front at the start would ask at once and again 10 s later.
pub fn check_if_due() {
    if STARTED.with(|s| s.get()) && now().saturating_sub(read_state().last_check) >= DAY {
        check();
    }
}

/// Runs `ferma-update` with `args` off the main thread, at background priority when
/// `background` (a check; a download the user asked for goes at the normal one); every
/// report goes to `on` on the main thread.
fn run(args: Vec<String>, background: bool, on: fn(Report)) {
    let Some(exe) = updater() else {
        on(Report::Error("ferma-update is not next to Ferma".into()));
        return;
    };
    let _ = std::thread::Builder::new().name("ferma-update".into()).spawn(move || {
        let mut cmd = if background {
            let mut c = Command::new("/usr/sbin/taskpolicy");
            c.arg("-b").arg(&exe);
            c
        } else {
            Command::new(&exe)
        };
        let child = cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                let e = format!("{}: {e}", exe.display());
                dispatch2::DispatchQueue::main().exec_async(move || on(Report::Error(e)));
                return;
            }
        };
        // Every run ends on an outcome; a program killed after a step (Activity Monitor, out
        // of memory) would otherwise leave the window waiting for good.
        let mut ended = false;
        if let Some(out) = child.stdout.take() {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(r) = Report::from_line(&line) {
                    ended = !matches!(r, Report::Progress(_));
                    dispatch2::DispatchQueue::main().exec_async(move || on(r));
                }
            }
        }
        let status = child.wait();
        if !ended {
            let e = format!("ferma-update ended without an outcome ({status:?})");
            dispatch2::DispatchQueue::main().exec_async(move || on(Report::Error(e)));
        }
    });
}

/// Asks `ferma-update` whether a newer release is out.
pub fn check() {
    if !enabled() {
        return;
    }
    let busy = OFFER.with(|o| {
        let mut o = o.borrow_mut();
        let busy = o.checking || o.installing;
        if !busy {
            o.checking = true;
        }
        busy
    });
    if busy {
        return;
    }
    run(vec!["check".into(), "--current".into(), VERSION.into()], true, checked);
}

/// Ferma → Check for Updates… (FR-UPD-2): a check now, whose outcome is told whatever it is.
/// Also with `updates.check = false`, which is about the checks Ferma makes by itself.
pub fn check_now() {
    // With every window hidden or in the Dock there would be nowhere to read the answer.
    app::show_some_window();
    let (step, checking) = OFFER.with(|o| {
        let mut o = o.borrow_mut();
        if o.installing {
            // Its message comes back when it was closed, and the next steps show again.
            o.quiet_steps = false;
            return (Some(o.step.clone()), false);
        }
        o.asked = true;
        (None, std::mem::replace(&mut o.checking, true))
    });
    if let Some(step) = step {
        show(step, Shown::Progress, true);
        return;
    }
    show("Checking for updates…".into(), Shown::Checking, true);
    // A check that runs already answers for this one. The user waits: at the normal priority.
    if !checking {
        run(vec!["check".into(), "--current".into(), VERSION.into()], false, checked);
    }
}

fn checked(r: Report) {
    let (installing, asked, by_hand) = OFFER.with(|o| {
        let mut o = o.borrow_mut();
        o.checking = false;
        let asked = std::mem::take(&mut o.asked);
        (o.installing, asked, asked || o.by_hand && o.release.is_some())
    });
    let mut state = read_state();
    // An error (no network, GitHub down) says nothing, unless asked for, and is tried again
    // in a day.
    state.last_check = now();
    write_state(&state);
    // Asked for, a skipped version is offered too, and a check of Ferma's own leaves it.
    let skipped = state.skipped.filter(|_| !by_hand);
    // An install (going, or failed meanwhile: its message stays until closed) and
    // updates turned off meanwhile leave the message as it is.
    let said = OFFER.with(|o| o.borrow().shown.as_ref().map(|s| s.1));
    let install_said = matches!(said, Some(Shown::Progress | Shown::Failed));
    if installing || !asked && (install_said || !enabled()) {
        return;
    }
    let release = match r {
        Report::Newer(release) if should_offer(&release.version, VERSION, skipped.as_deref()) => release,
        Report::Error(e) => {
            if asked {
                show(format!("Could not check for updates: {e}."), Shown::CheckFailed, true);
            }
            return;
        }
        // Nothing newer any more (a release taken back), or the one offered was skipped.
        r => {
            let offered = OFFER.with(|o| o.borrow_mut().release.take().is_some());
            // The check works again: that it did not no longer holds.
            let failed = said == Some(Shown::CheckFailed) && r != Report::Unsigned;
            if asked && r == Report::Unsigned {
                let text = "This Ferma has no Developer ID; the releases do not update it.";
                show(text.into(), Shown::CheckFailed, true);
            } else if asked {
                show(format!("Ferma {VERSION} is the latest version."), Shown::Latest, true);
            } else if offered || failed {
                take_down();
            }
            return;
        }
    };
    let version = release.version.clone();
    OFFER.with(|o| {
        let mut o = o.borrow_mut();
        (o.release, o.by_hand) = (Some(release), by_hand);
    });
    show(format!("Ferma {version} is out; this is {VERSION}."), Shown::Offer, asked);
}

/// Skip This Version: nothing more about it, a later one is offered again.
pub fn skip() {
    let version = OFFER.with(|o| o.borrow_mut().release.take().map(|r| r.version));
    if let Some(v) = version {
        write_state(&State { skipped: Some(v), ..read_state() });
    }
    take_down();
}

/// Update: `ferma-update install`, then the swap once this app has quit.
pub fn install() {
    let Some(r) = OFFER.with(|o| o.borrow().release.clone()) else { return };
    // A check may run meanwhile: Update goes on anyway; a second Update does nothing.
    if OFFER.with(|o| std::mem::replace(&mut o.borrow_mut().installing, true)) {
        return;
    }
    let step = format!("Downloading Ferma {}…", r.version);
    OFFER.with(|o| {
        let mut o = o.borrow_mut();
        o.quiet_steps = false;
        o.step.clone_from(&step);
    });
    show(step, Shown::Progress, false);
    let args =
        vec!["install".into(), "--version".into(), r.version, "--zip".into(), r.zip, "--sha256".into(), r.sha256];
    run(args, false, installing);
}

fn installing(r: Report) {
    let version = OFFER.with(|o| o.borrow().release.as_ref().map(|r| r.version.clone()).unwrap_or_default());
    match r {
        Report::Progress(step) => {
            let text = match step.as_str() {
                "download" => format!("Downloading Ferma {version}…"),
                "verify" => format!("Checking the signature of Ferma {version}…"),
                _ => format!("Putting Ferma {version} in place…"),
            };
            let quiet = OFFER.with(|o| {
                let mut o = o.borrow_mut();
                o.step.clone_from(&text);
                o.quiet_steps
            });
            if !quiet {
                show(text, Shown::Progress, false);
            }
        }
        Report::Ready(staged) => {
            // The swap waits for this app to quit, takes its place and starts the new one,
            // which takes the sessions over from fermad (FR-SES-10).
            let Some(exe) = updater() else {
                installing(Report::Error("ferma-update is not next to Ferma".into()));
                return;
            };
            let pid = std::process::id().to_string();
            // It waits for the end of its stdin: the system closes this end when the
            // window's process is gone, so the end is kept open for the process's life.
            let spawned = Command::new(exe)
                .args(["swap", "--staged", &staged, "--wait-pid", &pid])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            match spawned {
                Ok(child) => {
                    std::mem::forget(child);
                    app::quit_for_update();
                }
                Err(e) => installing(Report::Error(format!("cannot start the swap: {e}"))),
            }
        }
        Report::Error(e) => {
            OFFER.with(|o| o.borrow_mut().installing = false);
            show(format!("Ferma {version} could not be installed: {e}."), Shown::Failed, false);
        }
        _ => {}
    }
}

/// Release Page: the update by hand.
pub fn open_page() {
    let page = OFFER.with(|o| o.borrow().release.as_ref().map(|r| r.page.clone()));
    let page = page.filter(|p| p.starts_with("https://")).unwrap_or_else(|| RELEASES.to_string());
    // Not waited for on the main thread.
    if let Ok(mut child) = Command::new("/usr/bin/open").arg(page).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// For the AppKit tests: forget the run's state.
pub fn reset() {
    OFFER.with(|o| *o.borrow_mut() = Offer::default());
}
