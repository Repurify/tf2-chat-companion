//! Self-updater — same flow as the TF2 Sound Studio updater.
//!
//! On startup (and from "Check for updates") the latest GitHub release of the repository is
//! queried. When the release tag is newer than `CARGO_PKG_VERSION`, the "Update & restart"
//! button downloads the release's `.exe` asset, swaps the running executable in place
//! (`*.exe` → `*.exe.old`, new bytes written, new build launched, this process exits).
//!
//! The releases endpoint is anonymous, so it only answers once the repository (or at least
//! its releases) is public; a 404 / missing release is reported as "no release published".

use std::io::Read;
use std::time::Duration;

pub const REPO: &str = "Repurify/tf2-chat-translator";
const UA: &str = "tf2-chat-translator";

#[derive(Debug, Clone, PartialEq)]
pub enum UpdState {
    Idle,
    Checking,
    Available { version: String, url: String },
    Downloading { version: String },
    Ready,
    UpToDate(String),
    NoRelease,
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum UpdMsg {
    Checked(Option<(String, String)>),
    CheckFailed(String),
    Downloaded(Result<Vec<u8>, String>),
}

pub fn parse_ver(s: &str) -> Vec<u32> {
    s.trim_start_matches('v')
        .split('.')
        .map(|p| {
            p.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let a = parse_ver(latest);
    let b = parse_ver(current);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

/// Latest GitHub release: `(version without the leading v, direct .exe download url)`.
/// `Ok(None)` when no release exists (or the repository is not public).
pub fn check_latest() -> Result<Option<(String, String)>, String> {
    let resp = match ureq::get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .set("User-Agent", UA)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(8))
        .call()
    {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) | Err(ureq::Error::Status(403, _)) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let body = resp.into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    if tag.is_empty() {
        return Ok(None);
    }
    // Prefer the API asset URL: for a private repository the browser download URL 404s even
    // with a token, while the API asset URL works with `Accept: application/octet-stream`
    // (and also works anonymously for public repositories). Fall back to the browser URL.
    let url = v
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|x| {
                    x.get("name")
                        .and_then(|n| n.as_str())
                        .map_or(false, |n| n.ends_with(".exe"))
                })
                .and_then(|x| x.get("url").and_then(|u| u.as_str()).or_else(|| x.get("browser_download_url").and_then(|u| u.as_str())))
        })
        .map(|s| s.to_string());
    Ok(url.map(|u| (tag, u)))
}

/// Downloads a release asset into memory. The URL is the release asset's API URL
/// (`.../releases/assets/<id>`), which works anonymously for a public repository.
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    let resp = ureq::get(url)
        .set("User-Agent", UA)
        .set("Accept", "application/octet-stream")
        .timeout(Duration::from_secs(60))
        .call()
        .map_err(|e| e.to_string())?;
    let mut v = Vec::new();
    resp.into_reader()
        .read_to_end(&mut v)
        .map_err(|e| e.to_string())?;
    Ok(v)
}

#[cfg(test)]
mod updater_tests {
    use super::{is_newer, parse_ver};

    #[test]
    #[ignore]
    fn live_check() {
        let r = crate::updater::check_latest();
        println!("check_latest() = {:?}", r);
        if let Ok(Some((v, u))) = &r {
            println!("is_newer({v}, 1.0.0) = {}", is_newer(v, "1.0.0"));
            let dl = crate::updater::download(u);
            println!("download -> {:?}", dl.map(|b| b.len()));
        }
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("1.1.0", "1.0.9"));
        assert!(is_newer("v1.2.0", "1.1.9"));
        assert!(is_newer("2.0", "1.9.9"));
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(!is_newer("1.0.9", "1.1.0"));
        assert!(!is_newer("1.1.0", "1.1.0-beta"));
        assert_eq!(parse_ver("v1.2.3"), vec![1, 2, 3]);
    }
}
