//! ferma-update end to end: the real program against a small HTTP server on this machine.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferma_update::Report;

/// Serves `files` (path, bytes) until the test ends; gives the base URL.
fn serve(files: Vec<(String, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            match files.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => {
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(body);
                }
                None => {
                    let _ = write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// A folder that goes with its test, one that failed included.
struct Tmp(PathBuf);

impl std::ops::Deref for Tmp {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> Tmp {
    let d = std::env::temp_dir().join(format!("ferma-update-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Tmp(d)
}

/// A bundle with an Info.plist of `version`, signed ad hoc.
fn fake_app(at: &Path, version: &str) -> PathBuf {
    fake_app_of(at, version, "dev.ferma.Ferma")
}

fn fake_app_of(at: &Path, version: &str, id: &str) -> PathBuf {
    let app = at.join("Ferma.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string>\
             <key>CFBundleExecutable</key><string>ferma</string><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>"
        ),
    )
    .unwrap();
    std::fs::copy("/usr/bin/true", app.join("Contents/MacOS/ferma")).unwrap();
    let ok = Command::new("codesign").args(["--force", "--sign", "-"]).arg(&app).output().unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    app
}

fn latest(base: &str, version: &str) -> Vec<u8> {
    format!(
        r#"{{"tag_name":"v{version}","html_url":"{base}/page","draft":false,"prerelease":false,"assets":[
          {{"name":"Ferma-{version}.zip","browser_download_url":"{base}/Ferma-{version}.zip"}},
          {{"name":"Ferma-{version}.zip.sha256","browser_download_url":"{base}/Ferma-{version}.zip.sha256"}}]}}"#
    )
    .into_bytes()
}

fn update(args: &[&str], env: &[(&str, &str)]) -> Vec<Report> {
    let out = Command::new(env!("CARGO_BIN_EXE_ferma-update")).args(args).envs(env.iter().copied()).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| Report::from_line(l).unwrap_or_else(|| panic!("{l}")))
        .collect()
}

#[test]
fn check_finds_a_newer_release_and_knows_the_latest() {
    // FR-UPD-1: one request for the latest release.
    let dir = tmp("check");
    let app = fake_app(&dir, "0.1.7").display().to_string();
    let files = serve(vec![]);
    let api_base = serve(vec![("/latest".into(), latest(&files, "0.1.9"))]);
    let api = format!("{api_base}/latest");
    let env = [("FERMA_UPDATE_API", api.as_str()), ("FERMA_UPDATE_TEAM", "TEAM")];
    match &update(&["check", "--current", "0.1.7", "--app", &app], &env)[..] {
        [Report::Newer(rel)] => {
            assert_eq!(rel.version, "0.1.9");
            assert_eq!(rel.zip, format!("{files}/Ferma-0.1.9.zip"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(update(&["check", "--current", "0.1.9", "--app", &app], &env), [Report::Current("0.1.9".into())]);
    let down = [("FERMA_UPDATE_API", "http://127.0.0.1:9/latest"), ("FERMA_UPDATE_TEAM", "TEAM")];
    assert!(matches!(&update(&["check", "--app", &app], &down)[..], [Report::Error(_)]), "no network: an error");
}

#[test]
fn an_app_without_a_developer_id_is_not_updated() {
    // A build of one's own (ad hoc) checks nothing.
    let dir = tmp("unsigned");
    let app = fake_app(&dir, "0.1.7").display().to_string();
    assert_eq!(update(&["check", "--app", &app], &[("FERMA_UPDATE_API", "http://127.0.0.1:9/x")]), [Report::Unsigned]);
}

fn zip_of(app_dir: &Path) -> Vec<u8> {
    let zip = app_dir.with_extension("zip");
    let ok = Command::new("ditto").args(["-c", "-k", "--keepParent"]).arg(app_dir.join("Ferma.app")).arg(&zip).status();
    assert!(ok.unwrap().success());
    std::fs::read(zip).unwrap()
}

fn sha(bytes: &[u8], at: &Path) -> String {
    let f = at.join("blob");
    std::fs::write(&f, bytes).unwrap();
    let out = Command::new("shasum").args(["-a", "256"]).arg(&f).output().unwrap();
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap().to_string()
}

#[test]
fn install_refuses_a_wrong_checksum_and_a_foreign_signature() {
    // FR-UPD-1: the download must match its checksum and be signed by the same team.
    let dir = tmp("install");
    let installed = fake_app(&dir.join("Applications"), "0.1.7").display().to_string();
    let new_dir = dir.join("new");
    fake_app(&new_dir, "0.1.9");
    let zip = zip_of(&new_dir);
    let good = sha(&zip, &dir);
    let base = serve(vec![
        ("/Ferma-0.1.9.zip".into(), zip),
        ("/good.sha256".into(), format!("{good}  Ferma-0.1.9.zip\n").into_bytes()),
        ("/bad.sha256".into(), format!("{}  Ferma-0.1.9.zip\n", "0".repeat(64)).into_bytes()),
    ]);
    let env = [("FERMA_UPDATE_TEAM", "TEAM")];
    let (zip_url, sums) = (format!("{base}/Ferma-0.1.9.zip"), |s: &str| format!("{base}/{s}"));
    let install = |sum: &str| {
        let sum = sums(sum);
        update(&["install", "--version", "0.1.9", "--zip", &zip_url, "--sha256", &sum, "--app", &installed], &env)
    };
    let bad = install("bad.sha256");
    assert!(matches!(bad.last(), Some(Report::Error(e)) if e.contains("checksum")), "{bad:?}");
    let foreign = install("good.sha256");
    assert!(
        matches!(foreign.last(), Some(Report::Error(e)) if e.contains("not signed by the same developer")),
        "{foreign:?}"
    );
    assert!(foreign.contains(&Report::Progress("verify".into())));
    assert!(!dir.join("Applications/.Ferma-0.1.9.app").exists(), "nothing staged");
}

fn staged_next_to(apps: &Path, dir: &Path, version: &str) -> PathBuf {
    let staged = fake_app(&dir.join(format!("staged-{version}")), version);
    let at = apps.join(format!(".Ferma-{version}.app"));
    std::fs::rename(&staged, &at).unwrap();
    at
}

fn swap(dir: &Path, app: &Path, staged: &Path) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_ferma-update"))
        .args(["swap", "--staged"])
        .arg(staged)
        .args(["--wait-pid", "1", "--app"])
        .arg(app)
        .arg("--no-launch")
        .env("HOME", dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn version_of(app: &Path) -> String {
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap_or_default();
    ["0.1.7", "0.1.9"].into_iter().find(|v| plist.contains(v)).unwrap_or("none").to_string()
}

#[test]
fn swap_puts_the_new_app_in_place_and_the_old_one_in_the_trash() {
    // FR-UPD-1: only once the window is gone (the end of stdin), by renames on one disk.
    let dir = tmp("swap");
    let apps = dir.join("Applications");
    let app = fake_app(&apps, "0.1.7");
    let staged = staged_next_to(&apps, &dir, "0.1.9");
    std::fs::create_dir_all(dir.join(".Trash")).unwrap();
    let mut child = swap(&dir, &app, &staged);
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_eq!(version_of(&app), "0.1.7", "nothing moves while the window is there");
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(version_of(&app), "0.1.9", "the new app is in place");
    assert!(!staged.exists());
    let trash: Vec<_> = std::fs::read_dir(dir.join(".Trash")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(trash.len(), 1, "{trash:?}");
    assert!(trash[0].to_string_lossy().starts_with("Ferma 0.1.7"));
}

#[test]
fn a_failed_swap_keeps_the_old_app_and_leaves_a_note_for_the_next_start() {
    // FR-UPD-1: the window is gone when the swap fails; the next start says why.
    let dir = tmp("swap-fails");
    let apps = dir.join("Applications");
    let app = fake_app(&apps, "0.1.7");
    let staged = apps.join(".Ferma-0.1.9.app");
    let mut child = swap(&dir, &app, &staged);
    drop(child.stdin.take());
    assert!(!child.wait().unwrap().success());
    assert_eq!(version_of(&app), "0.1.7", "the old app is back in place");
    let note = std::fs::read_to_string(dir.join("Library/Application Support/Ferma/update-failed")).unwrap();
    assert!(note.starts_with("0.1.9\n") && note.contains("cannot put"), "{note}");
}

#[test]
fn install_stages_the_checked_app_and_clears_what_an_earlier_one_left() {
    // FR-UPD-1: the checks pass, the app is put next to the old one; a staged app of an
    // install that never came to the swap goes, an app moved aside by a swap stays.
    let dir = tmp("install-ok");
    let apps = dir.join("Applications");
    let installed = fake_app(&apps, "0.1.7");
    let stale = staged_next_to(&apps, &dir, "0.1.8");
    let aside = apps.join(".Ferma-old-1.app");
    std::fs::create_dir_all(&aside).unwrap();
    let new_dir = dir.join("new");
    fake_app(&new_dir, "0.1.9");
    let zip = zip_of(&new_dir);
    let sum = sha(&zip, &dir);
    let base = serve(vec![
        ("/Ferma-0.1.9.zip".into(), zip),
        ("/Ferma-0.1.9.zip.sha256".into(), format!("{sum}  Ferma-0.1.9.zip\n").into_bytes()),
    ]);
    let installed_s = installed.display().to_string();
    let install = |version: &str| {
        let (zip_url, sum_url) = (format!("{base}/Ferma-0.1.9.zip"), format!("{base}/Ferma-0.1.9.zip.sha256"));
        update(
            &["install", "--version", version, "--zip", &zip_url, "--sha256", &sum_url, "--app", &installed_s],
            &[("FERMA_UPDATE_TEAM", "adhoc")],
        )
    };
    let wrong = install("0.1.10");
    assert!(matches!(wrong.last(), Some(Report::Error(e)) if e.contains("not Ferma 0.1.10")), "{wrong:?}");
    assert!(!apps.join(".Ferma-0.1.10.app").exists());
    let ok = install("0.1.9");
    let staged = apps.join(".Ferma-0.1.9.app");
    assert_eq!(ok.last(), Some(&Report::Ready(staged.display().to_string())), "{ok:?}");
    assert_eq!(version_of(&staged), "0.1.9");
    assert!(!stale.exists(), "the stale staged app goes");
    assert!(aside.exists(), "an app moved aside stays");
}

#[test]
fn install_downloads_only_over_https() {
    let dir = tmp("install-http");
    let installed = fake_app(&dir, "0.1.7").display().to_string();
    let (zip, sum) = ("http://example.com/Ferma.zip", "https://example.com/s");
    let r = update(
        &["install", "--version", "0.1.9", "--zip", zip, "--sha256", sum, "--app", &installed],
        &[("FERMA_UPDATE_TEAM", "adhoc")],
    );
    assert!(matches!(r.last(), Some(Report::Error(e)) if e.contains("not an address")), "{r:?}");
    // A login in the address: the host is example.invalid, over http.
    let zip = "http://localhost:@example.invalid/Ferma.zip";
    let r = update(
        &["install", "--version", "0.1.9", "--zip", zip, "--sha256", sum, "--app", &installed],
        &[("FERMA_UPDATE_TEAM", "adhoc")],
    );
    assert!(matches!(r.last(), Some(Report::Error(e)) if e.contains("not an address")), "{r:?}");
}

#[test]
fn a_window_gone_during_the_download_leaves_nothing_behind() {
    // FR-UPD-1: Ferma closed in the middle: the reports go nowhere, the download is cleaned up.
    let dir = tmp("install-closed");
    let installed = fake_app(&dir.join("Applications"), "0.1.7").display().to_string();
    let base = serve(vec![]);
    let (zip, sum) = (format!("{base}/Ferma-0.1.9.zip"), format!("{base}/Ferma-0.1.9.zip.sha256"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_ferma-update"))
        .args(["install", "--version", "0.1.9", "--zip", &zip, "--sha256", &sum, "--app", &installed])
        .env("FERMA_UPDATE_TEAM", "adhoc")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let work = std::env::temp_dir().join(format!("ferma-update-{}", child.id()));
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert!(!work.exists(), "{} is left", work.display());
}

#[test]
fn install_refuses_another_app_signed_the_same_way() {
    // FR-UPD-1: a well signed app of another bundle is not Ferma.
    let dir = tmp("install-other");
    let installed = fake_app(&dir.join("Applications"), "0.1.7").display().to_string();
    let new_dir = dir.join("new");
    fake_app_of(&new_dir, "0.1.9", "com.example.Other");
    let zip = zip_of(&new_dir);
    let sum = sha(&zip, &dir);
    let base = serve(vec![
        ("/Ferma-0.1.9.zip".into(), zip),
        ("/Ferma-0.1.9.zip.sha256".into(), format!("{sum}  Ferma-0.1.9.zip\n").into_bytes()),
    ]);
    let (zip_url, sum_url) = (format!("{base}/Ferma-0.1.9.zip"), format!("{base}/Ferma-0.1.9.zip.sha256"));
    let r = update(
        &["install", "--version", "0.1.9", "--zip", &zip_url, "--sha256", &sum_url, "--app", &installed],
        &[("FERMA_UPDATE_TEAM", "adhoc")],
    );
    assert!(matches!(r.last(), Some(Report::Error(e)) if e == "the download is not Ferma"), "{r:?}");
    assert!(!dir.join("Applications/.Ferma-0.1.9.app").exists());
}

#[test]
fn install_clears_the_work_of_a_killed_one() {
    // FR-UPD-1: an install killed (no cleanup ran) leaves its folder; an hour later the next
    // install removes it, and leaves a fresh one of another install alone.
    let dir = tmp("install-stale-work");
    let work = dir.join("tmp");
    let (old, fresh) = (work.join("ferma-update-999991"), work.join("ferma-update-999992"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&fresh).unwrap();
    let ok = Command::new("touch").args(["-t", "202001010000"]).arg(&old).status().unwrap();
    assert!(ok.success());
    let installed = fake_app(&dir.join("Applications"), "0.1.7").display().to_string();
    let out = Command::new(env!("CARGO_BIN_EXE_ferma-update"))
        .args(["install", "--version", "0.1.9", "--zip", "http://127.0.0.1:9/z", "--sha256", "http://127.0.0.1:9/s"])
        .args(["--app", &installed])
        .env("FERMA_UPDATE_TEAM", "adhoc")
        .env("TMPDIR", &work)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!old.exists(), "the killed one's folder goes");
    assert!(fresh.exists(), "a fresh one stays");
}

#[test]
fn the_changes_between_two_versions_are_read_from_the_tag() {
    // FR-UPD-3: the changelog of the version offered, in the language asked for; three numbers are
    // all that gets into the address.
    let file = |what: &str| format!("# C\n\n## [0.3.0] — 2026-12-16\n\n- {what} (FR-X-1)\n\n## [0.2.0]\n\n- old\n");
    let base = serve(vec![
        ("/v0.3.0/CHANGELOG.md".into(), file("new").into_bytes()),
        ("/v0.3.0/CHANGELOG.ru.md".into(), file("новое").into_bytes()),
        ("/v0.4.0/CHANGELOG.md".into(), vec![b'x'; (1 << 20) + 1]),
    ]);
    let notes = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ferma-update"))
            .arg("notes")
            .args(args)
            .env("FERMA_UPDATE_NOTES", &base)
            .output()
            .unwrap();
        Report::from_line(String::from_utf8(out.stdout).unwrap().trim()).unwrap()
    };
    let en = "## **Ferma 0.3.0** December 16, 2026\n\n- new";
    assert_eq!(notes(&["--from", "0.2.0", "--to", "0.3.0"]), Report::Notes(en.into()));
    let ru = "## **Ferma 0.3.0** 16 декабря 2026\n\n- новое";
    assert_eq!(notes(&["--from", "0.2.0", "--to", "v0.3.0", "--lang", "ru"]), Report::Notes(ru.into()));
    assert_eq!(notes(&["--from", "0.3.0", "--to", "0.3.0"]), Report::Notes(String::new()));
    for bad in [
        &["--from", "0.2.0", "--to", "0.9.0"][..],
        &["--from", "0.2.0", "--to", "0.4.0"],
        &["--from", "0.2.0", "--to", "0.3.0/../../x"],
        &["--from", "0.2.0"],
    ] {
        assert!(matches!(notes(bad), Report::Error(_)), "{bad:?}: {:?}", notes(bad));
    }
}
