//! Updates of Ferma (FR-UPD-1, ADR-0015): the logic without I/O, shared by the
//! `ferma-update` program and the window. `ferma-update` talks to the window in lines of
//! JSON on its stdout, one [`Report`] a line.

pub mod json;
pub mod notes;

use json::Json;

/// "0.1.8" or "v0.1.8" as (0, 1, 8); None for anything else.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().strip_prefix('v').unwrap_or(s.trim());
    let mut parts = s.split('.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// `candidate` is a later version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

/// The window tells the user about `release` when it is newer than the version running and
/// not the one the user chose to skip.
pub fn should_offer(release: &str, current: &str, skipped: Option<&str>) -> bool {
    is_newer(release, current) && skipped.and_then(parse_version) != parse_version(release)
}

/// A release on GitHub with the files an update takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The release page, for an update done by hand.
    pub page: String,
    pub zip: String,
    pub sha256: String,
}

/// The release of a `GET /repos/…/releases/latest` answer: `tag_name` vX.Y.Z, assets
/// Ferma-X.Y.Z.zip and Ferma-X.Y.Z.zip.sha256. Drafts and pre-releases are not offered.
pub fn release_from_github(text: &str) -> Result<Release, String> {
    let j = json::parse(text)?;
    let tag = j.get("tag_name").and_then(Json::str).ok_or("no tag_name in the answer")?;
    let (a, b, c) = parse_version(tag).ok_or_else(|| format!("not a version: {tag}"))?;
    if j.get("draft") == Some(&Json::Bool(true)) || j.get("prerelease") == Some(&Json::Bool(true)) {
        return Err(format!("{tag} is a draft or a pre-release"));
    }
    let version = format!("{a}.{b}.{c}");
    let page = j.get("html_url").and_then(Json::str).unwrap_or_default().to_string();
    let asset = |name: &str| -> Option<String> {
        let Some(Json::Arr(assets)) = j.get("assets") else { return None };
        assets
            .iter()
            .find(|x| x.get("name").and_then(Json::str) == Some(name))
            .and_then(|x| x.get("browser_download_url").and_then(Json::str))
            .map(str::to_string)
    };
    let zip_name = format!("Ferma-{version}.zip");
    let zip = asset(&zip_name).ok_or_else(|| format!("{tag} has no {zip_name}"))?;
    let sha256 = asset(&format!("{zip_name}.sha256")).ok_or_else(|| format!("{tag} has no {zip_name}.sha256"))?;
    Ok(Release { version, page, zip, sha256 })
}

/// One line of `ferma-update` to the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    /// `check`: a newer release.
    Newer(Release),
    /// `check`: the version running is the latest.
    Current(String),
    /// `check`: this Ferma is not signed with a Developer ID (a build of one's own); it is
    /// not updated from the releases.
    Unsigned,
    /// `install`: what is being done now.
    Progress(String),
    /// `install`: the new app is checked and waits next to the old one.
    Ready(String),
    /// `notes`: the changes, in the markup of the window for text; empty when there are none.
    Notes(String),
    Error(String),
}

impl Report {
    pub fn to_line(&self) -> String {
        let q = json::quote;
        match self {
            Report::Newer(r) => format!(
                "{{\"status\":\"newer\",\"version\":{},\"page\":{},\"zip\":{},\"sha256\":{}}}",
                q(&r.version),
                q(&r.page),
                q(&r.zip),
                q(&r.sha256)
            ),
            Report::Current(v) => format!("{{\"status\":\"current\",\"version\":{}}}", q(v)),
            Report::Unsigned => "{\"status\":\"unsigned\"}".to_string(),
            Report::Progress(s) => format!("{{\"status\":\"progress\",\"step\":{}}}", q(s)),
            Report::Ready(p) => format!("{{\"status\":\"ready\",\"staged\":{}}}", q(p)),
            Report::Notes(t) => format!("{{\"status\":\"notes\",\"text\":{}}}", q(t)),
            Report::Error(e) => format!("{{\"status\":\"error\",\"error\":{}}}", q(e)),
        }
    }

    pub fn from_line(line: &str) -> Option<Report> {
        let j = json::parse(line).ok()?;
        let s = |k: &str| j.get(k).and_then(Json::str).map(str::to_string);
        Some(match s("status")?.as_str() {
            "newer" => Report::Newer(Release {
                version: s("version")?,
                page: s("page")?,
                zip: s("zip")?,
                sha256: s("sha256")?,
            }),
            "current" => Report::Current(s("version")?),
            "unsigned" => Report::Unsigned,
            "progress" => Report::Progress(s("step")?),
            "ready" => Report::Ready(s("staged")?),
            "notes" => Report::Notes(s("text")?),
            "error" => Report::Error(s("error")?),
            _ => return None,
        })
    }
}

/// `TeamIdentifier=…` of `codesign -dv` (it writes to stderr); None for "not set".
pub fn team_of(codesign_dv: &str) -> Option<String> {
    let v = codesign_dv.lines().find_map(|l| l.strip_prefix("TeamIdentifier="))?.trim();
    (!v.is_empty() && v != "not set").then(|| v.to_string())
}

/// The first word of a `.sha256` file (`shasum` writes "hash  name"), lower case.
pub fn sha256_of(file_text: &str) -> Option<String> {
    let h = file_text.split_whitespace().next()?.to_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

/// The code requirement a new Ferma must meet: signed with a Developer ID Application
/// certificate (Apple's intermediate and leaf markers) of `team`, the team of the running one.
pub fn requirement(team: &str) -> String {
    format!(
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and \
         certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = \"{team}\""
    )
}

/// The arguments of `codesign` that check a new Ferma at `path`: the whole bundle, strictly,
/// against `requirement(team)`. "adhoc" (tests, a debug build only) asks no requirement.
pub fn verify_args(team: &str, path: &str) -> Vec<String> {
    let mut args = vec!["--verify".to_string(), "--deep".into(), "--strict".into()];
    if team != "adhoc" {
        args.push(format!("-R={}", requirement(team)));
    }
    args.push(path.to_string());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codesign_checks_the_whole_bundle_against_the_requirement() {
        assert_eq!(
            verify_args("ABCDE12345", "/x/Ferma.app"),
            ["--verify", "--deep", "--strict", &format!("-R={}", requirement("ABCDE12345")), "/x/Ferma.app"]
        );
        assert_eq!(verify_args("adhoc", "/x/Ferma.app"), ["--verify", "--deep", "--strict", "/x/Ferma.app"]);
    }

    #[test]
    fn the_new_app_must_carry_a_developer_id_of_the_same_team() {
        // FR-UPD-1: an Apple Development signature of the same team, or a Developer ID of
        // another, is not enough.
        let r = requirement("ABCDE12345");
        assert!(r.starts_with("anchor apple generic and "), "{r}");
        assert!(r.contains("certificate 1[field.1.2.840.113635.100.6.2.6]"), "Developer ID intermediate: {r}");
        assert!(r.contains("certificate leaf[field.1.2.840.113635.100.6.1.13]"), "Developer ID Application: {r}");
        assert!(r.ends_with("certificate leaf[subject.OU] = \"ABCDE12345\""), "{r}");
    }

    const GITHUB: &str = r#"{"url":"x","html_url":"https://github.com/efureev/rust-ferma/releases/tag/v0.1.8",
      "tag_name":"v0.1.8","name":"Ferma 0.1.8","draft":false,"prerelease":false,
      "body":"Notes with \"quotes\", \\ and \u00e9 and \ud83d\ude00",
      "assets":[{"name":"Ferma-0.1.8.zip","size":3,"browser_download_url":"https://x/Ferma-0.1.8.zip"},
                {"name":"Ferma-0.1.8.zip.sha256","browser_download_url":"https://x/Ferma-0.1.8.zip.sha256"}]}"#;

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v0.1.8"), Some((0, 1, 8)));
        assert_eq!(parse_version("0.10.0"), Some((0, 10, 0)));
        for bad in ["", "0.1", "0.1.8.1", "v0.1.x", "1.2.3-beta"] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
        assert!(is_newer("0.1.10", "0.1.9"), "not by text");
        assert!(!is_newer("0.1.7", "0.1.7") && !is_newer("0.1.6", "0.1.7") && !is_newer("junk", "0.1.7"));
    }

    #[test]
    fn a_skipped_version_is_not_offered_and_the_next_one_is() {
        // FR-UPD-1: "Skip This Version" quiets that version only.
        assert!(should_offer("0.1.8", "0.1.7", None));
        assert!(!should_offer("0.1.8", "0.1.7", Some("0.1.8")));
        assert!(!should_offer("0.1.8", "0.1.7", Some("v0.1.8")));
        assert!(should_offer("0.1.9", "0.1.7", Some("0.1.8")));
        assert!(!should_offer("0.1.7", "0.1.7", None));
    }

    #[test]
    fn a_release_reads_from_the_github_answer() {
        let r = release_from_github(GITHUB).unwrap();
        assert_eq!(r.version, "0.1.8");
        assert_eq!(r.zip, "https://x/Ferma-0.1.8.zip");
        assert_eq!(r.sha256, "https://x/Ferma-0.1.8.zip.sha256");
        assert!(r.page.ends_with("/tag/v0.1.8"));
        let draft = GITHUB.replace("\"draft\":false", "\"draft\":true");
        assert!(release_from_github(&draft).is_err());
        let pre = GITHUB.replace("\"prerelease\":false", "\"prerelease\":true");
        assert!(release_from_github(&pre).is_err());
        let no_sum = GITHUB.replace("Ferma-0.1.8.zip.sha256\",", "other\",");
        assert!(release_from_github(&no_sum).unwrap_err().contains("sha256"));
        assert!(release_from_github("{\"message\":\"API rate limit exceeded\"}").is_err());
        assert!(release_from_github("<html>").is_err());
    }

    #[test]
    fn reports_go_through_a_line_and_back() {
        let r = release_from_github(GITHUB).unwrap();
        for rep in [
            Report::Newer(r),
            Report::Current("0.1.7".into()),
            Report::Unsigned,
            Report::Progress("download".into()),
            Report::Ready("/Applications/.Ferma-0.1.8.app".into()),
            Report::Notes("## **Ferma 0.1.8**\n\n- a \"b\" \\ é\n".into()),
            Report::Error("cannot \"write\"\nhere \\ é".into()),
        ] {
            let line = rep.to_line();
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(Report::from_line(&line), Some(rep), "{line}");
        }
        assert_eq!(Report::from_line("{\"status\":\"what\"}"), None);
        assert_eq!(Report::from_line("not json"), None);
    }

    #[test]
    fn json_reads_escapes_and_refuses_junk() {
        let j = json::parse(r#"{"a":"\u00e9\ud83d\ude00\n","b":[1,-2.5e3,true,null]}"#).unwrap();
        assert_eq!(j.get("a").and_then(json::Json::str), Some("é😀\n"));
        for bad in ["", "{", "[1,]", "{\"a\" 1}", "\"x", "tru", "{}x", &"[".repeat(100)] {
            assert!(json::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn team_and_checksum_lines_read() {
        let dv = "Executable=/x\nIdentifier=dev.ferma.Ferma\nTeamIdentifier=69GR28DB9M\nSealed Resources=none\n";
        assert_eq!(team_of(dv).as_deref(), Some("69GR28DB9M"));
        assert_eq!(team_of("TeamIdentifier=not set\n"), None);
        assert_eq!(team_of("Signature=adhoc\n"), None);
        let h = "66CF2D9A3DF3A08D23830CE8EC985CCC04F2DB6381220C10BEB61608F1D4BA87  Ferma-0.1.5.zip\n";
        assert_eq!(sha256_of(h).unwrap(), h[..64].to_lowercase());
        assert_eq!(sha256_of("abc  x"), None);
    }
}
