//! `ferma-update`: what the window runs to update Ferma (FR-UPD-1, ADR-0015). It lives in
//! the app bundle next to `ferma` and does the network, the download and the swap, so the
//! window only reads a line or two. One report a line on stdout ([`Report`]).
//!
//!     ferma-update check   [--current X.Y.Z] [--app PATH]
//!     ferma-update install --version X.Y.Z --zip URL --sha256 URL [--app PATH]
//!     ferma-update swap    --staged PATH --wait-pid PID [--app PATH] [--no-launch]
//!     ferma-update notes   --from X.Y.Z --to X.Y.Z [--lang ru]
//!
//! The network is one `GET` of the latest release on GitHub (FERMA_UPDATE_API overrides it)
//! through the system's curl, and one of its changelog for What's New (FR-UPD-3;
//! FERMA_UPDATE_NOTES): no identifiers, no telemetry. A new app is taken only when it
//! matches its checksum, is signed by the same Developer ID team as this one and is
//! notarized by Apple.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferma_update::notes::{self, Lang};
use ferma_update::{Report, is_newer, release_from_github, sha256_of, team_of};

const API: &str = "https://api.github.com/repos/efureev/rust-ferma/releases/latest";
/// The changelog of a release, as it was when the release came out.
const FILES: &str = "https://raw.githubusercontent.com/efureev/rust-ferma";
/// Ours is tens of KB; a larger file is not ours.
const MAX_NOTES: usize = 1 << 20;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUNDLE_ID: &str = "dev.ferma.Ferma";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (cmd, rest) = match args.split_first() {
        Some((c, r)) => (c.as_str(), r),
        None => ("", &[][..]),
    };
    let mut opts = HashMap::new();
    let mut flags = Vec::new();
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.strip_prefix("--") {
            Some(k) if k == "no-launch" => flags.push(k.to_string()),
            Some(k) => {
                opts.insert(k.to_string(), it.next().cloned().unwrap_or_default());
            }
            None => flags.push(a.clone()),
        }
    }
    let app = opts.get("app").map(PathBuf::from).or_else(own_app);
    let code = match (cmd, app) {
        ("notes", _) => {
            say(&match notes(&opts) {
                Ok(text) => Report::Notes(text),
                Err(e) => Report::Error(e),
            });
            0
        }
        (_, None) => {
            say(&Report::Error("ferma-update is not inside Ferma.app".into()));
            1
        }
        ("check", Some(app)) => {
            let current = opts.get("current").cloned().unwrap_or_else(|| VERSION.to_string());
            say(&check(&app, &current));
            0
        }
        ("install", Some(app)) => match install(&app, &opts) {
            Ok(staged) => {
                say(&Report::Ready(staged.display().to_string()));
                0
            }
            Err(e) => {
                say(&Report::Error(e));
                1
            }
        },
        // FERMA_UPDATE_NO_LAUNCH: a check of the whole update leaves the start of the new app
        // to the one who checks (with its own socket and settings).
        ("swap", Some(app)) => match swap(
            &app,
            &opts,
            flags.iter().any(|f| f == "no-launch") || std::env::var_os("FERMA_UPDATE_NO_LAUNCH").is_some(),
        ) {
            Ok(()) => 0,
            Err(e) => {
                log(&format!("swap: {e}"));
                1
            }
        },
        _ => {
            eprintln!(
                "usage: ferma-update check | install --version V --zip URL --sha256 URL | swap --staged P --wait-pid N | \
                 notes --from V --to V"
            );
            2
        }
    };
    std::process::exit(code);
}

/// One report on stdout. The window may be gone (closed during a download): the work goes
/// on to its end and cleans up instead of dying on the closed pipe.
fn say(r: &Report) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", r.to_line()).and_then(|()| out.flush());
}

/// Ferma.app around this program: Contents/MacOS/ferma-update.
fn own_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?.to_path_buf();
    (app.extension().is_some_and(|e| e == "app")).then_some(app)
}

/// FERMA_UPDATE_TEAM, the team the tests expect; "adhoc" takes an ad hoc signature. Only in
/// a debug build: it skips Gatekeeper, and a release never does.
fn test_team() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("FERMA_UPDATE_TEAM").ok() } else { None }
}

/// The Developer ID team of `app`.
fn team(app: &Path) -> Option<String> {
    if let Some(t) = test_team() {
        return Some(t);
    }
    let out = Command::new("/usr/bin/codesign").args(["-dv", "--verbose=2"]).arg(app).output().ok()?;
    team_of(&String::from_utf8_lossy(&out.stderr))
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let ua = format!("Ferma/{VERSION}");
    let out = Command::new("/usr/bin/curl")
        // -q first: no ~/.curlrc of the user; -g: brackets and braces of an address are not
        // patterns.
        .args(["-q", "-g", "-fsSL", "--proto", "=https,http", "--proto-redir", "=https", "-A", &ua])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if why.is_empty() { format!("curl ended with {}", out.status) } else { why });
    }
    Ok(out.stdout)
}

fn check(app: &Path, current: &str) -> Report {
    if team(app).is_none() {
        return Report::Unsigned;
    }
    let api = std::env::var("FERMA_UPDATE_API").unwrap_or_else(|_| API.to_string());
    let body = match curl(&["--max-time", "20", "-H", "Accept: application/vnd.github+json", &api]) {
        Ok(b) => b,
        Err(e) => return Report::Error(e),
    };
    match release_from_github(&String::from_utf8_lossy(&body)) {
        Ok(r) if is_newer(&r.version, current) => Report::Newer(r),
        Ok(r) => Report::Current(r.version),
        Err(e) => Report::Error(e),
    }
}

/// What's New (FR-UPD-3): the address is made of a version that is three numbers, nothing else.
fn notes(opts: &HashMap<String, String>) -> Result<String, String> {
    let version = |k: &str| {
        let v = opts.get(k).and_then(|v| ferma_update::parse_version(v));
        v.map(|(a, b, c)| format!("{a}.{b}.{c}")).ok_or_else(|| format!("--{k} is not a version"))
    };
    let (from, to) = (version("from")?, version("to")?);
    let lang = Lang::named(opts.get("lang").map_or("", String::as_str));
    let base = std::env::var("FERMA_UPDATE_NOTES").unwrap_or_else(|_| FILES.to_string());
    let url = format!("{base}/v{to}/{}", lang.file());
    if !allowed_url(&url) {
        return Err(format!("not an address to download from: {url}"));
    }
    let file = curl(&["--max-time", "10", "--max-filesize", &MAX_NOTES.to_string(), &url])?;
    if file.len() > MAX_NOTES {
        return Err("the changelog is too large".into());
    }
    Ok(notes::between(&String::from_utf8_lossy(&file), &from, &to, lang))
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{cmd}: {e}"))?;
    if !out.status.success() {
        let mut why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if why.is_empty() {
            why = format!("{cmd} ended with {}", out.status);
        }
        return Err(why);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn plist(app: &Path, key: &str) -> Option<String> {
    let info = app.join("Contents/Info.plist");
    let v = run("/usr/libexec/PlistBuddy", &["-c", &format!("Print :{key}"), &info.to_string_lossy()]).ok()?;
    Some(v.trim().to_string())
}

/// Downloads, checks and puts the new app next to the old one as .Ferma-X.Y.Z.app.
fn install(app: &Path, opts: &HashMap<String, String>) -> Result<PathBuf, String> {
    let get = |k: &str| opts.get(k).filter(|v| !v.is_empty()).cloned().ok_or_else(|| format!("--{k} is missing"));
    let (version, zip_url, sha_url) = (get("version")?, get("zip")?, get("sha256")?);
    for url in [&zip_url, &sha_url] {
        if !allowed_url(url) {
            return Err(format!("not an address to download from: {url}"));
        }
    }
    if ferma_update::parse_version(&version).is_none() {
        return Err(format!("not a version: {version}"));
    }
    let team =
        team(app).ok_or("this Ferma is not signed with a Developer ID, so it is not updated from the releases")?;
    let dir = std::env::temp_dir().join(format!("ferma-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _gone = Gone(dir.clone());
    remove_stale_work(&dir);
    remove_stale_staged(app);
    (|| {
        say(&Report::Progress("download".into()));
        let zip = dir.join("Ferma.zip");
        curl(&["--max-time", "900", "-o", &zip.to_string_lossy(), &zip_url])?;
        let sha_text = String::from_utf8_lossy(&curl(&["--max-time", "60", &sha_url])?).into_owned();
        say(&Report::Progress("verify".into()));
        let want = sha256_of(&sha_text).ok_or("the checksum file has no SHA-256")?;
        let got = sha256_of(&run("/usr/bin/shasum", &["-a", "256", &zip.to_string_lossy()])?).unwrap_or_default();
        if got != want {
            return Err("the download does not match its checksum".to_string());
        }
        let unpacked = dir.join("unpacked");
        run("/usr/bin/ditto", &["-x", "-k", &zip.to_string_lossy(), &unpacked.to_string_lossy()])?;
        let new = unpacked.join("Ferma.app");
        if !new.join("Contents/Info.plist").exists() {
            return Err("the download has no Ferma.app".to_string());
        }
        // "adhoc" comes only from test_team (a debug build): a team id has ten letters and digits.
        let verify = ferma_update::verify_args(&team, &new.to_string_lossy());
        let verify: Vec<&str> = verify.iter().map(String::as_str).collect();
        run("/usr/bin/codesign", &verify)
            .map_err(|e| format!("the new Ferma is not signed by the same developer ({e})"))?;
        if test_team().is_none() {
            run("/usr/sbin/spctl", &["--assess", "--type", "execute", &new.to_string_lossy()])
                .map_err(|e| format!("Apple has not notarized the new Ferma ({e})"))?;
        }
        if plist(&new, "CFBundleIdentifier").as_deref() != Some(BUNDLE_ID) {
            return Err("the download is not Ferma".to_string());
        }
        if plist(&new, "CFBundleShortVersionString").as_deref() != Some(version.as_str()) {
            return Err(format!("the download is not Ferma {version}"));
        }
        say(&Report::Progress("stage".into()));
        let staged = app.with_file_name(format!(".Ferma-{version}.app"));
        let _ = std::fs::remove_dir_all(&staged);
        if let Err(e) = run("/usr/bin/ditto", &[&new.to_string_lossy(), &staged.to_string_lossy()]) {
            let _ = std::fs::remove_dir_all(&staged);
            return Err(format!("cannot write next to {} ({e})", app.display()));
        }
        Ok(staged)
    })()
}

/// Removes a folder when dropped: the download goes whatever way the install ends.
struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Work folders of installs that were killed (no Drop ran): an hour old or more.
fn remove_stale_work(own: &Path) {
    let Some(tmp) = own.parent() else { return };
    let Ok(entries) = std::fs::read_dir(tmp) else { return };
    let hour = std::time::Duration::from_secs(3600);
    for e in entries.flatten() {
        let old =
            e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a >= hour);
        if old && e.path() != own && e.file_name().to_string_lossy().starts_with("ferma-update-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// https, or http to this machine (the check of a whole update in the verify skill). The
/// host is read whole: `http://localhost:@elsewhere/` is elsewhere.
fn allowed_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let (https, rest) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
        (Some(r), _) => (true, r),
        (None, Some(r)) => (false, r),
        _ => return false,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(['@', '\\']) {
        return false;
    }
    if https {
        return true;
    }
    let host = authority.rsplit_once(':').map_or(authority, |(h, port)| {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) { h } else { "" }
    });
    host == "127.0.0.1" || host == "localhost"
}

/// Staged apps of an install that never came to the swap (Ferma closed in the middle, a
/// full disk): `.Ferma-X.Y.Z.app` next to the app, never the app moved aside by a swap.
fn remove_stale_staged(app: &Path) {
    let Some(dir) = app.parent() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let version = name.strip_prefix(".Ferma-").and_then(|n| n.strip_suffix(".app"));
        if version.is_some_and(|v| ferma_update::parse_version(v).is_some()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Waits until the window has quit: it holds the other end of stdin, which the system
/// closes when the process is gone. No polling.
fn window_gone(within: std::time::Duration) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut sink = [0u8; 64];
        let mut stdin = std::io::stdin();
        while matches!(stdin.read(&mut sink), Ok(n) if n > 0) {}
        let _ = tx.send(());
    });
    rx.recv_timeout(within).is_ok()
}

/// A swap that failed after the window quit: the next start of Ferma says it.
fn note_failure(version: &str, why: &str) {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let dir = home.join("Library/Application Support/Ferma");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("update-failed"), format!("{version}\n{why}\n"));
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Once the window is gone: the staged app takes the place of the old one by renames on one
/// disk (never half of each), the old one goes to the Trash, the new one starts and takes
/// the sessions over from the old fermad (FR-SES-10).
fn swap(app: &Path, opts: &HashMap<String, String>, no_launch: bool) -> Result<(), String> {
    let staged = PathBuf::from(opts.get("staged").ok_or("--staged is missing")?);
    let pid = opts.get("wait-pid").ok_or("--wait-pid is missing")?.clone();
    let new_version = staged
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(".Ferma-")?.strip_suffix(".app"))
        .unwrap_or("")
        .to_string();
    if !window_gone(std::time::Duration::from_secs(60)) {
        // The window did not quit: nothing is left behind, and the old app goes on.
        let _ = std::fs::remove_dir_all(&staged);
        return Err(format!("Ferma ({pid}) did not quit in 60 s"));
    }
    let r = put_in_place(app, &staged);
    if let Err(e) = &r {
        // Written before the old app starts again: that start reads it.
        note_failure(&new_version, e);
    }
    if !no_launch {
        let _ = Command::new("/usr/bin/open").arg(app).status();
    }
    r
}

/// The renames; whatever happens, an app is at `app` afterwards (the old one on failure).
fn put_in_place(app: &Path, staged: &Path) -> Result<(), String> {
    let old_version = plist(app, "CFBundleShortVersionString").unwrap_or_default();
    let old = app.with_file_name(format!(".Ferma-old-{}.app", now()));
    if let Err(e) = std::fs::rename(app, &old) {
        return Err(format!("cannot move {} aside: {e}", app.display()));
    }
    if let Err(e) = std::fs::rename(staged, app) {
        let _ = std::fs::rename(&old, app);
        let _ = std::fs::remove_dir_all(staged);
        return Err(format!("cannot put {} in place: {e}", staged.display()));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let trash = home.join(".Trash").join(format!("Ferma {old_version} {}.app", now()));
    if std::fs::rename(&old, &trash).is_err() {
        let _ = std::fs::remove_dir_all(&old);
    }
    log(&format!("updated {} from {old_version}", app.display()));
    Ok(())
}

fn log(line: &str) {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let dir = home.join("Library/Logs/Ferma");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("ferma-update.log")) {
        use std::io::Write;
        let _ = writeln!(f, "{} {line}", now());
    }
}
