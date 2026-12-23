//! Updates in the window (FR-UPD-1, ADR-0015): the window runs `ferma-update` next to it at
//! a low priority and reads its reports; the network, the download and the swap are that
//! program's. A check 10 s after the start and, when Ferma comes to the front, once an
//! hour: no timer, nothing while idle. A new release is offered at the bottom of every window (no
//! notification of macOS); Skip This Version quiets it until a later one. Check for Updates…
//! (FR-UPD-2) runs the same check at once and tells its outcome, whatever it is. What's New
//! (FR-UPD-3) shows what changed since this version, in the window for text.

use std::cell::{Cell, RefCell};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferma_text::{Say, Told};
use ferma_update::{Release, Report, should_offer};

use super::{app, text_window};
use crate::draw::{Banner, BannerAction, Kind, Topic};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Between two checks Ferma makes by itself, in seconds.
const BETWEEN: u64 = 60 * 60;

/// Releases, for Release Page when the release itself is not known (a failed swap).
const RELEASES: &str = "https://github.com/efureev/rust-ferma/releases";
/// The difference in the code between two versions.
const COMPARE: &str = "https://github.com/efureev/rust-ferma/compare";
/// The purpose of the window What's New opens.
const NEWS: &str = "what's new";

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
    /// FR-UPD-3: the version whose changes the window for text shows.
    news: Option<String>,
    /// The loads of its text so far: only the answer of the last one counts.
    loads: u64,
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
    static STARTED: Cell<bool> = const { Cell::new(false) };
    /// `updates.check` of the settings in force. Kept here and not asked of the windows: busy
    /// ones gave no answer, which read as "off", and a check or what it had found was lost.
    static ON: Cell<bool> = const { Cell::new(false) };
    /// For the AppKit tests ([`at_once`]).
    static AT_ONCE: Cell<bool> = const { Cell::new(false) };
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
    ON.get() && updater().is_some()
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
        Shown::Offer => &[BannerAction::Update, BannerAction::WhatsNew, BannerAction::SkipUpdate],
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

/// `updates.check` as the settings a window starts with say it.
pub fn settings_read(on: bool) {
    ON.set(on);
}

/// The settings were applied (a hand edit of the file read when Ferma comes to the front, or
/// anything saved in Settings): with updates off the offer goes (an install goes on, and what
/// Check for Updates… found stays).
pub fn settings_applied(on: bool) {
    ON.set(on);
    let offered = OFFER.with(|o| {
        let o = o.borrow();
        !on && !o.installing && !o.by_hand && o.shown.as_ref().is_some_and(|(_, k)| *k == Shown::Offer)
    });
    if offered {
        OFFER.with(|o| o.borrow_mut().release = None);
        close_news();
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

/// Ferma came to the front: a check when the last one is an hour old. Not before the
/// first one: coming to the front at the start would ask at once and again 10 s later.
pub fn check_if_due() {
    if STARTED.with(|s| s.get()) && now().saturating_sub(read_state().last_check) >= BETWEEN {
        check();
    }
}

/// At background priority macOS gives a program only what the others leave: on a Mac busy for
/// minutes a check takes as long as that.
fn command(exe: &Path, background: bool) -> Command {
    if !background {
        return Command::new(exe);
    }
    let mut c = Command::new("/usr/sbin/taskpolicy");
    c.arg("-b").arg(exe);
    c
}

/// For the AppKit tests: checks at the normal priority. A scenario waits 10 s for an answer, and
/// beside busy programs one of background priority took longer.
pub fn at_once() {
    AT_ONCE.set(true);
}

/// Runs `ferma-update` with `args` off the main thread, at background priority when
/// `background` (a check; a download the user asked for goes at the normal one); every
/// report goes to `on` on the main thread.
fn run(args: Vec<String>, background: bool, on: impl Fn(Report) + Clone + Send + 'static) {
    let Some(exe) = updater() else {
        on(Report::Error("ferma-update is not next to Ferma".into()));
        return;
    };
    let background = background && !AT_ONCE.get();
    let _ = std::thread::Builder::new().name("ferma-update".into()).spawn(move || {
        let mut cmd = command(&exe, background);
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
                    let on = on.clone();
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
    // in an hour.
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
        // Skipped once, then found by hand: its changes are being read, the window stays.
        Report::Newer(r) if !asked && news_open(&r.version) => return,
        // Nothing newer any more (a release taken back), or the one offered was skipped.
        r => {
            let offered = OFFER.with(|o| o.borrow_mut().release.take().is_some());
            close_news();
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
    close_news();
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
    close_news();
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
                Ok(mut child) => {
                    std::mem::forget(child.stdin.take());
                    // It ends before this app does only when it gave up on it.
                    let _ = std::thread::Builder::new().name("ferma-swap".into()).spawn(move || {
                        let _ = child.wait();
                        dispatch2::DispatchQueue::main().exec_async(|| {
                            app::quit_called_off();
                            installing(Report::Error("Ferma did not quit in time; quit it and try again".into()));
                        });
                    });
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

/// What's New (FR-UPD-3): the changes of every version after this one, up to the one offered. The
/// window is there at once, the text when GitHub has answered. Asked again, it comes to the front.
pub fn whats_new() {
    let (version, shown) = OFFER.with(|o| {
        let o = o.borrow();
        (o.release.as_ref().map(|r| r.version.clone()), o.news.clone())
    });
    let Some(version) = version else { return };
    if shown.as_ref() == Some(&version) && text_window::front(NEWS) {
        return;
    }
    let mut says = vec![Say::Title(format!("What's New in Ferma — since {VERSION}"))];
    says.extend(news_loading(&version));
    says.push(Say::Show);
    if text_window::open(NEWS, says, news_told).is_err() {
        // No window, no changes: at least those of the last version.
        return open_page();
    }
    OFFER.with(|o| o.borrow_mut().news = Some(version.clone()));
    news_load(version);
}

/// The window shows the changes of this version now.
fn news_open(version: &str) -> bool {
    OFFER.with(|o| o.borrow().news.as_deref() == Some(version)) && text_window::say(NEWS, Vec::new())
}

fn close_news() {
    OFFER.with(|o| o.borrow_mut().news = None);
    text_window::close(NEWS);
}

/// The bottom of the window: the link, Close and the main button.
fn news_bottom(link: (String, &str), main: (&str, &str)) -> Vec<Say> {
    let button = |(id, label): (&str, &str), main| Say::Button { id: id.into(), label: label.into(), main };
    vec![
        Say::Clear,
        Say::Link { url: link.0, label: link.1.into() },
        button(("close", "Close"), false),
        button(main, true),
    ]
}

fn news_loading(version: &str) -> Vec<Say> {
    let mut says = news_bottom(code_changes(version), ("update", "Update"));
    says.push(Say::Status("Loading…".into()));
    says
}

/// After Try Again: it stays where it is, and the second click of a double one only tries once more.
fn news_loading_again(version: &str) -> Vec<Say> {
    let mut says = news_bottom(code_changes(version), ("again", "Try Again"));
    says.push(Say::Status("Loading…".into()));
    says
}

fn code_changes(version: &str) -> (String, &'static str) {
    (format!("{COMPARE}/v{VERSION}...v{version}"), "Code Changes on GitHub")
}

fn news_load(version: String) {
    let languages = objc2_foundation::NSLocale::preferredLanguages();
    let lang = languages.firstObject().map(|l| l.to_string()).unwrap_or_default();
    let lang = if lang == "ru" || lang.starts_with("ru-") { "ru" } else { "en" };
    let args = ["notes", "--from", VERSION, "--to", &version, "--lang", lang].map(String::from).to_vec();
    let load = OFFER.with(|o| {
        let mut o = o.borrow_mut();
        o.loads += 1;
        o.loads
    });
    run(args, false, move |r| news_loaded(&version, load, r));
}

fn news_loaded(version: &str, load: u64, r: Report) {
    let (last, page) = OFFER.with(|o| {
        let o = o.borrow();
        (o.loads == load, o.release.as_ref().map(|r| r.page.clone()))
    });
    // The window closed and opened again, or Try Again pressed twice: an answer that came late.
    if !last {
        return;
    }
    let says = match r {
        Report::Notes(text) if !text.is_empty() => {
            let mut says = news_bottom(code_changes(version), ("update", "Update"));
            says.push(Say::Text(text));
            says
        }
        Report::Notes(_) => {
            let page = page.filter(|p| ferma_text::is_https(p)).unwrap_or_else(|| RELEASES.into());
            let mut says = news_bottom((page, "Release Page"), ("update", "Update"));
            says.push(Say::Status(format!("What changed in Ferma {version} is on its release page.")));
            says
        }
        Report::Error(e) => {
            let mut says = news_bottom(code_changes(version), ("again", "Try Again"));
            says.push(Say::Status(format!("Could not load the changes: {e}.")));
            says
        }
        _ => return,
    };
    text_window::say(NEWS, says);
}

fn news_told(t: Told) {
    match t {
        Told::Pressed(id) if id == "update" => install(),
        Told::Pressed(id) if id == "again" => {
            let Some(version) = OFFER.with(|o| o.borrow().news.clone()) else { return };
            text_window::say(NEWS, news_loading_again(&version));
            news_load(version);
        }
        Told::Pressed(_) => close_news(),
        // Asked for again, it opens anew.
        Told::Closed => {}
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
    close_news();
    OFFER.with(|o| *o.borrow_mut() = Offer::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FR-UPD-1: Ferma's own check gives way to every other program; what the user asked for does
    /// not. The scenarios run both at the normal one ([`at_once`]).
    #[test]
    fn only_a_check_of_its_own_runs_in_the_background() {
        let said = |c: Command| -> Vec<String> {
            std::iter::once(c.get_program()).chain(c.get_args()).map(|a| a.to_string_lossy().into_owned()).collect()
        };
        let exe = Path::new("/a/ferma-update");
        assert_eq!(said(command(exe, true)), ["/usr/sbin/taskpolicy", "-b", "/a/ferma-update"]);
        assert_eq!(said(command(exe, false)), ["/a/ferma-update"]);
    }
}
