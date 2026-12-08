//! `ferma-update`: what the window runs to update Ferma (FR-UPD-1, ADR-0015). It lives in
//! the app bundle next to `ferma` and does the network, the download and the swap, so the
//! window only reads a line or two. One report a line on stdout ([`Report`]).
//!
//!     ferma-update check   [--current X.Y.Z] [--app PATH]
//!     ferma-update install --version X.Y.Z --zip URL --sha256 URL [--app PATH]
//!     ferma-update swap    --staged PATH --wait-pid PID [--app PATH] [--no-launch]
//!
//! The network is one `GET` of the latest release on GitHub (FERMA_UPDATE_API overrides it)
//! through the system's curl: no identifiers, no telemetry. A new app is taken only when it
//! matches its checksum, is signed by the same Developer ID team as this one and is
//! notarized by Apple.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferma_update::{Report, is_newer, release_from_github, sha256_of, team_of};

const API: &str = "https://api.github.com/repos/efureev/rust-ferma/releases/latest";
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
                "usage: ferma-update check | install --version V --zip URL --sha256 URL | swap --staged P --wait-pid N"
            );
            2
        }
    };
    std::process::exit(code);
}

fn say(r: &Report) {
    println!("{}", r.to_line());
}

/// Ferma.app around this program: Contents/MacOS/ferma-update.
fn own_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?.to_path_buf();
    (app.extension().is_some_and(|e| e == "app")).then_some(app)
}

/// The Developer ID team of `app`; FERMA_UPDATE_TEAM stands in for tests.
fn team(app: &Path) -> Option<String> {
    if let Ok(t) = std::env::var("FERMA_UPDATE_TEAM") {
        return Some(t);
    }
    let out = Command::new("/usr/bin/codesign").args(["-dv", "--verbose=2"]).arg(app).output().ok()?;
    team_of(&String::from_utf8_lossy(&out.stderr))
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let ua = format!("Ferma/{VERSION}");
    let out = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--proto", "=https,http", "-A", &ua])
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
    let team =
        team(app).ok_or("this Ferma is not signed with a Developer ID, so it is not updated from the releases")?;
    let dir = std::env::temp_dir().join(format!("ferma-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let result = (|| {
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
        let requirement = format!("=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
        run(
            "/usr/bin/codesign",
            &["--verify", "--deep", "--strict", &format!("-R{requirement}"), &new.to_string_lossy()],
        )
        .map_err(|e| format!("the new Ferma is not signed by the same developer ({e})"))?;
        if std::env::var_os("FERMA_UPDATE_TEAM").is_none() {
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
        run("/usr/bin/ditto", &[&new.to_string_lossy(), &staged.to_string_lossy()])
            .map_err(|e| format!("cannot write next to {} ({e})", app.display()))?;
        Ok(staged)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// The process is still there: not gone and not a zombie (one that ended but whose parent
/// has not collected it yet has quit for what matters here).
fn alive(pid: &str) -> bool {
    let out = Command::new("/bin/ps").args(["-o", "stat=", "-p", pid]).stderr(Stdio::null()).output();
    let stat = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    !stat.is_empty() && !stat.starts_with('Z')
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
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while alive(&pid) {
        if std::time::Instant::now() > end {
            return Err(format!("Ferma ({pid}) did not quit in 60 s; the update waits in {}", staged.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let launch = |p: &Path| {
        if !no_launch {
            let _ = Command::new("/usr/bin/open").arg(p).status();
        }
    };
    let old_version = plist(app, "CFBundleShortVersionString").unwrap_or_default();
    let old = app.with_file_name(format!(".Ferma-old-{}.app", now()));
    if let Err(e) = std::fs::rename(app, &old) {
        launch(app);
        return Err(format!("cannot move {} aside: {e}", app.display()));
    }
    if let Err(e) = std::fs::rename(&staged, app) {
        let _ = std::fs::rename(&old, app);
        launch(app);
        return Err(format!("cannot put {} in place: {e}", staged.display()));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let trash = home.join(".Trash").join(format!("Ferma {old_version} {}.app", now()));
    if std::fs::rename(&old, &trash).is_err() {
        let _ = std::fs::remove_dir_all(&old);
    }
    log(&format!("updated {} from {old_version}", app.display()));
    launch(app);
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
