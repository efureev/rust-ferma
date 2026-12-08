//! Updates in the window (FR-UPD-1, ADR-0015): the window runs `ferma-update` next to it at
//! a low priority and reads its reports; the network, the download and the swap are that
//! program's. A check 10 s after the start and, when Ferma comes to the front, once a day:
//! no timer, nothing while idle. A new release is offered at the bottom of every window and
//! once as a notification; Skip This Version quiets it until a later one.

use std::cell::RefCell;
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use ferma_update::{Release, Report, should_offer};

use super::{app, notify};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 24 * 60 * 60;

#[derive(Default)]
struct Offer {
    release: Option<Release>,
    /// A check or an install runs: no second one meanwhile.
    busy: bool,
    /// The release a notification went out for, once a run.
    notified: Option<String>,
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
/// settings, so the settings file stays as the user wrote it.
fn state_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/Ferma/update-state")
}

fn read_state() -> (Option<String>, u64) {
    let text = std::fs::read_to_string(state_path()).unwrap_or_default();
    let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(|v| v.trim().to_string());
    (get("skipped=").filter(|s| !s.is_empty()), get("last_check=").and_then(|v| v.parse().ok()).unwrap_or(0))
}

fn write_state(skipped: Option<&str>, last_check: u64) {
    let p = state_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, format!("skipped={}\nlast_check={last_check}\n", skipped.unwrap_or("")));
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn enabled() -> bool {
    app::with(|a| a.update_check()).unwrap_or(false) && updater().is_some()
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
    if STARTED.with(|s| s.get()) && now().saturating_sub(read_state().1) >= DAY {
        check();
    }
}

/// Runs `ferma-update` with `args` at background priority off the main thread; every report
/// goes to `on` on the main thread.
fn run(args: Vec<String>, on: fn(Report)) {
    let Some(exe) = updater() else { return };
    let _ = std::thread::Builder::new().name("ferma-update".into()).spawn(move || {
        let child = Command::new("/usr/sbin/taskpolicy")
            .arg("-b")
            .arg(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                let e = format!("{}: {e}", exe.display());
                dispatch2::DispatchQueue::main().exec_async(move || on(Report::Error(e)));
                return;
            }
        };
        let mut got = false;
        if let Some(out) = child.stdout.take() {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(r) = Report::from_line(&line) {
                    got = true;
                    dispatch2::DispatchQueue::main().exec_async(move || on(r));
                }
            }
        }
        let status = child.wait();
        if !got {
            let e = format!("ferma-update ended without a word ({status:?})");
            dispatch2::DispatchQueue::main().exec_async(move || on(Report::Error(e)));
        }
    });
}

/// Asks `ferma-update` whether a newer release is out.
pub fn check() {
    if !enabled() || OFFER.with(|o| std::mem::replace(&mut o.borrow_mut().busy, true)) {
        return;
    }
    run(vec!["check".into(), "--current".into(), VERSION.into()], checked);
}

fn checked(r: Report) {
    OFFER.with(|o| o.borrow_mut().busy = false);
    let (skipped, _) = read_state();
    // An error (no network, GitHub down) says nothing and is tried again in a day.
    write_state(skipped.as_deref(), now());
    let Report::Newer(release) = r else { return };
    if !should_offer(&release.version, VERSION, skipped.as_deref()) {
        return;
    }
    let version = release.version.clone();
    let first = OFFER.with(|o| {
        let mut o = o.borrow_mut();
        o.release = Some(release);
        o.notified.replace(version.clone()) != Some(version.clone())
    });
    if first && app::with(|a| a.notifications_on()).unwrap_or(false) {
        notify::post(0, "A new Ferma", &format!("Ferma {version} is out: Update is at the bottom of the window."));
    }
    app::later_all(move |a| a.say_update(&format!("Ferma {version} is out; this is {VERSION}."), true));
}

/// Skip This Version: nothing more about it, a later one is offered again.
pub fn skip() {
    let version = OFFER.with(|o| o.borrow_mut().release.take().map(|r| r.version));
    if let Some(v) = version {
        write_state(Some(&v), read_state().1);
    }
    app::later_all(|a| a.take_update_down());
}

/// Update: `ferma-update install`, then the swap once this app has quit.
pub fn install() {
    let Some(r) = OFFER.with(|o| o.borrow().release.clone()) else { return };
    if OFFER.with(|o| std::mem::replace(&mut o.borrow_mut().busy, true)) {
        return;
    }
    let v = r.version.clone();
    app::later_all(move |a| a.say_update(&format!("Downloading Ferma {v}…"), false));
    run(
        vec!["install".into(), "--version".into(), r.version, "--zip".into(), r.zip, "--sha256".into(), r.sha256],
        installing,
    );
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
            app::later_all(move |a| a.say_update(&text, false));
        }
        Report::Ready(staged) => {
            // The swap waits for this app to quit, takes its place and starts the new one,
            // which takes the sessions over from fermad (FR-SES-10).
            let Some(exe) = updater() else { return };
            let pid = std::process::id().to_string();
            let spawned = Command::new(exe)
                .args(["swap", "--staged", &staged, "--wait-pid", &pid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            match spawned {
                Ok(_) => app::quit_for_update(),
                Err(e) => installing(Report::Error(format!("cannot start the swap: {e}"))),
            }
        }
        Report::Error(e) => {
            OFFER.with(|o| o.borrow_mut().busy = false);
            let text = format!("Ferma {version} could not be installed: {e}.");
            app::later_all(move |a| a.say_update_failed(&text));
        }
        _ => {}
    }
}

/// Release Page: the update by hand.
pub fn open_page() {
    let page = OFFER.with(|o| o.borrow().release.as_ref().map(|r| r.page.clone()));
    if let Some(p) = page.filter(|p| p.starts_with("https://")) {
        let _ = Command::new("/usr/bin/open").arg(p).status();
    }
}

/// For the AppKit tests: forget the run's state.
pub fn reset() {
    OFFER.with(|o| *o.borrow_mut() = Offer::default());
}
