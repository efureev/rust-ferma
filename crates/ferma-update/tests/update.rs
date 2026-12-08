//! ferma-update end to end: the real program against a small HTTP server on this machine.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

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

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ferma-update-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A bundle with an Info.plist of `version`, signed ad hoc.
fn fake_app(at: &Path, version: &str) -> PathBuf {
    let app = at.join("Ferma.app");
    std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    std::fs::write(
        app.join("Contents/Info.plist"),
        format!(
            "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.ferma.Ferma</string>\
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

#[test]
fn swap_puts_the_new_app_in_place_and_the_old_one_in_the_trash() {
    // FR-UPD-1: after the window is gone, by renames on one disk.
    let dir = tmp("swap");
    let apps = dir.join("Applications");
    let app = fake_app(&apps, "0.1.7");
    let staged = fake_app(&dir.join("staged"), "0.1.9");
    let staged_at = apps.join(".Ferma-0.1.9.app");
    std::fs::rename(&staged, &staged_at).unwrap();
    std::fs::create_dir_all(dir.join(".Trash")).unwrap();
    let mut gone = Command::new("/bin/sleep").arg("0.3").spawn().unwrap();
    let pid = gone.id().to_string();
    let (staged_s, app_s) = (staged_at.display().to_string(), app.display().to_string());
    let out = Command::new(env!("CARGO_BIN_EXE_ferma-update"))
        .args(["swap", "--staged", &staged_s, "--wait-pid", &pid, "--app", &app_s, "--no-launch"])
        .env("HOME", &dir)
        .output()
        .unwrap();
    let _ = gone.wait();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
    assert!(plist.contains("0.1.9"), "the new app is in place");
    assert!(!staged_at.exists());
    let trash: Vec<_> = std::fs::read_dir(dir.join(".Trash")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(trash.len(), 1, "{trash:?}");
    assert!(trash[0].to_string_lossy().starts_with("Ferma 0.1.7"));
}
