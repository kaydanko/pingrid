//! The store's update file: `GET https://store.syntrope.app/updates/{slug}/{os}.json`
//! (selfMarket docs/app-updates.md, §1). Field names are the store's contract.

use serde::{Deserialize, Serialize};

pub const SLUG: &str = "pingrid";
const FEED_BASE: &str = "https://store.syntrope.app/updates";

/// The store's name for this system, or `None` where the store has no builds.
pub fn store_os() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("mac")
    } else if cfg!(target_os = "windows") {
        Some("windows")
    } else if cfg!(target_os = "android") {
        Some("android")
    } else if cfg!(target_os = "linux") {
        Some("linux")
    } else {
        None
    }
}

pub fn feed_url(os: &str) -> String {
    format!("{FEED_BASE}/{SLUG}/{os}.json")
}

/// The current build for one system. Unknown fields are skipped: the store
/// may add new ones at any time.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Release {
    pub app: String,
    pub os: String,
    pub version: String,
    #[serde(default)]
    pub released_at: Option<String>,
    pub size: u64,
    pub sha256: String,
    /// Download with `?update=1`; used exactly as given, never rebuilt.
    pub url: String,
    #[serde(default)]
    pub page: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FeedError {
    /// Anything but 200 or 404: 5xx, a proxy's error page, a redirect loop.
    Status(u16),
    /// 200 with a body that is not this app's update file.
    Malformed(String),
}

impl std::fmt::Display for FeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FeedError::Status(s) => write!(f, "update feed answered HTTP {s}"),
            FeedError::Malformed(why) => write!(f, "update feed is malformed: {why}"),
        }
    }
}

/// Read the store's answer. `Ok(None)` is 404: no build for this system,
/// which means "no updates", not an error.
pub fn parse(status: u16, body: &[u8], app: &str, os: &str) -> Result<Option<Release>, FeedError> {
    match status {
        200 => {}
        404 => return Ok(None),
        other => return Err(FeedError::Status(other)),
    }
    let mut r: Release = serde_json::from_slice(body).map_err(|e| FeedError::Malformed(e.to_string()))?;
    let bad = |why: &str| Err(FeedError::Malformed(why.to_string()));

    if r.app != app {
        return bad("another app's file");
    }
    if r.os != os {
        return bad("another system's file");
    }
    if !super::version::is_valid(&r.version) {
        return bad("version is not a version");
    }
    if r.size == 0 {
        return bad("size is zero");
    }
    r.sha256 = r.sha256.to_ascii_lowercase();
    if r.sha256.len() != 64 || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return bad("sha256 is not 64 hex digits");
    }
    if !is_https(&r.url) {
        return bad("download url is not https");
    }
    // The page is only ever opened in a browser; a bad one is dropped, not fatal.
    if r.page.as_deref().is_some_and(|p| !is_https(p)) {
        r.page = None;
    }
    Ok(Some(r))
}

fn is_https(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| !h.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC_EXAMPLE: &str = r#"{
        "app": "pingrid",
        "os": "mac",
        "version": "0.3.0",
        "released_at": "2026-11-26",
        "size": 19343274,
        "sha256": "4f1c0a9e2b7d4c3f8e6a5b1d0c9f8e7d6c5b4a3f2e1d0c9b8a7f6e5d4c3b2a1f",
        "url": "https://store.syntrope.app/download/pingrid/mac?update=1",
        "page": "https://store.syntrope.app/apps/pingrid"
    }"#;

    #[test]
    fn a_200_is_the_current_build() {
        let r = parse(200, DOC_EXAMPLE.as_bytes(), "pingrid", "mac").unwrap().unwrap();
        assert_eq!(r.version, "0.3.0");
        assert_eq!(r.size, 19_343_274);
        assert_eq!(r.url, "https://store.syntrope.app/download/pingrid/mac?update=1");
        assert_eq!(r.page.as_deref(), Some("https://store.syntrope.app/apps/pingrid"));
        assert_eq!(r.released_at.as_deref(), Some("2026-11-26"));
    }

    #[test]
    fn a_404_means_no_build_for_this_system() {
        assert_eq!(parse(404, b"<html>Not found</html>", "pingrid", "linux"), Ok(None));
        assert_eq!(parse(404, b"", "pingrid", "linux"), Ok(None));
    }

    #[test]
    fn new_fields_are_skipped() {
        let body = DOC_EXAMPLE.replacen(
            "\"app\"",
            r#""arch": "aarch64", "notes": {"uk": "…", "en": "…"}, "min_os": 13, "mirrors": ["https://x"], "app""#,
            1,
        );
        let r = parse(200, body.as_bytes(), "pingrid", "mac").unwrap().unwrap();
        assert_eq!(r.version, "0.3.0");
    }

    #[test]
    fn optional_fields_may_be_missing() {
        let body = r#"{"app":"pingrid","os":"android","version":"1.0.0","size":1,"sha256":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","url":"https://store.syntrope.app/download/pingrid/android?update=1"}"#;
        let r = parse(200, body.as_bytes(), "pingrid", "android").unwrap().unwrap();
        assert_eq!(r.page, None);
        assert_eq!(r.released_at, None);
        assert_eq!(r.sha256, "a".repeat(64), "hex is compared in lower case");
    }

    #[test]
    fn other_statuses_are_errors() {
        for status in [500, 502, 503, 403, 301] {
            assert_eq!(parse(status, DOC_EXAMPLE.as_bytes(), "pingrid", "mac"), Err(FeedError::Status(status)));
        }
    }

    #[test]
    fn a_200_that_is_not_this_apps_file_is_an_error() {
        let cases = [
            ("not json", "<html>captive portal</html>".to_string()),
            ("another app", DOC_EXAMPLE.replace("\"pingrid\"", "\"chytach\"")),
            ("another os", DOC_EXAMPLE.replace("\"mac\"", "\"windows\"")),
            ("plain http", DOC_EXAMPLE.replace("https://store.syntrope.app/download", "http://store.syntrope.app/download")),
            ("short sha", DOC_EXAMPLE.replace("4f1c0a9e", "4f1c")),
            ("bad version", DOC_EXAMPLE.replace("\"0.3.0\"", "\"latest\"")),
            ("zero size", DOC_EXAMPLE.replace("19343274", "0")),
            ("missing url", DOC_EXAMPLE.replace("\"url\"", "\"link\"")),
        ];
        for (what, body) in cases {
            assert!(
                matches!(parse(200, body.as_bytes(), "pingrid", "mac"), Err(FeedError::Malformed(_))),
                "{what} must be rejected"
            );
        }
    }

    #[test]
    fn a_page_that_is_not_https_is_dropped() {
        let body = DOC_EXAMPLE.replace("https://store.syntrope.app/apps/pingrid", "javascript:alert(1)");
        let r = parse(200, body.as_bytes(), "pingrid", "mac").unwrap().unwrap();
        assert_eq!(r.page, None);
    }

    #[test]
    fn the_feed_address_is_the_stores() {
        assert_eq!(feed_url("windows"), "https://store.syntrope.app/updates/pingrid/windows.json");
    }
}
