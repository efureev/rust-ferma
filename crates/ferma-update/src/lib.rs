//! Updates of Ferma (FR-UPD-1, ADR-0015): the logic without I/O, shared by the
//! `ferma-update` program and the window. `ferma-update` talks to the window in lines of
//! JSON on its stdout, one [`Report`] a line.

pub mod json;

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
