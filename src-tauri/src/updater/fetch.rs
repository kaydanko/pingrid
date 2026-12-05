//! Network side of updates: the feed request and the download (docs/app-updates.md, §1, §3, §4).
//!
//! Nothing is sent but the request itself: no version, no identifier, not
//! even a User-Agent.

use super::feed::Release;
use reqwest::header::{CONTENT_RANGE, RANGE, RETRY_AFTER};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The store's signed link lives 5 minutes; resume on it only well inside that.
const SIGNED_LINK_SAFE: Duration = Duration::from_secs(4 * 60);
/// Resumes (Range on the same signed link) after a dropped connection.
const MAX_RESUMES: u32 = 3;
/// Fresh `GET {url}` per download: each passes the store's gate again.
const MAX_FRESH: u32 = 2;
const FEED_MAX_BYTES: usize = 64 * 1024;

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            // Redirects included: the store's 302 must point at https too.
            .https_only(true)
            .redirect(reqwest::redirect::Policy::limited(5))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .build()
            .expect("failed to build HTTP client")
    })
}

/// `GET` the update file. Returns the status and body for [`super::feed::parse`].
pub async fn get_feed(url: &str) -> Result<(u16, Vec<u8>), String> {
    let mut resp = client()
        .get(url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > FEED_MAX_BYTES {
            return Err("update feed is too large".into());
        }
    }
    Ok((status, body))
}

#[derive(Debug, PartialEq, Eq)]
pub enum DownloadError {
    /// 429 from the store's gate: try again no earlier than this.
    RateLimited(Duration),
    Http(u16),
    Network(String),
    Io(String),
    /// Size or SHA-256 differ from the update file. The file is deleted.
    Corrupt,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::RateLimited(d) => write!(f, "store asks to wait {} s", d.as_secs()),
            DownloadError::Http(s) => write!(f, "download answered HTTP {s}"),
            DownloadError::Network(e) => write!(f, "download failed: {e}"),
            DownloadError::Io(e) => write!(f, "could not write the download: {e}"),
            DownloadError::Corrupt => write!(f, "download does not match the store's size and SHA-256"),
        }
    }
}

impl From<std::io::Error> for DownloadError {
    fn from(e: std::io::Error) -> Self {
        DownloadError::Io(e.to_string())
    }
}

/// `Retry-After` in seconds, as the store sends it. Missing or unreadable:
/// a minute, the gate's shortest wait. Never less than a second, never more
/// than two days.
pub fn retry_after(value: Option<&str>) -> Duration {
    let secs = value.and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(60);
    Duration::from_secs(secs.clamp(1, 2 * 86_400))
}

/// Download `release` into `dest`, then check size and SHA-256. On any
/// failure nothing is left at `dest`.
pub async fn download(release: &Release, dest: &Path, progress: impl Fn(u64, u64)) -> Result<(), DownloadError> {
    let part = dest.with_extension("part");
    let total = release.size;
    let mut file = std::fs::File::create(&part)?;
    let mut received: u64 = 0;
    // The signed dl.syntrope.app link the store redirected to, and when.
    let mut signed: Option<(reqwest::Url, Instant)> = None;
    let mut fresh = 0;
    let mut resumes = 0;

    let result = loop {
        let resume_from = match &signed {
            Some((_, at)) if received > 0 && at.elapsed() < SIGNED_LINK_SAFE && resumes < MAX_RESUMES => Some(received),
            _ => None,
        };
        let request = match (&signed, resume_from) {
            (Some((link, _)), Some(from)) => {
                resumes += 1;
                client().get(link.clone()).header(RANGE, format!("bytes={from}-"))
            }
            _ => {
                if fresh == MAX_FRESH {
                    break Err(DownloadError::Network("connection dropped".into()));
                }
                fresh += 1;
                // Always the store's own url: a dead signed link is never replayed.
                client().get(&release.url)
            }
        };
        let mut resp = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                if resume_from.is_none() && fresh == MAX_FRESH {
                    break Err(DownloadError::Network(e.to_string()));
                }
                continue;
            }
        };

        let status = resp.status().as_u16();
        match status {
            429 => break Err(DownloadError::RateLimited(retry_after(resp.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok())))),
            206 if resume_from.is_some() && content_range_start(&resp) == resume_from => {}
            200 => {
                // A fresh download, or the server ignored Range: start over.
                file.set_len(0)?;
                file = std::fs::File::create(&part)?;
                received = 0;
                if resume_from.is_none() {
                    signed = Some((resp.url().clone(), Instant::now()));
                }
            }
            _ if resume_from.is_some() => {
                // The signed link expired or refused the range: go back to the store.
                signed = None;
                continue;
            }
            other => break Err(DownloadError::Http(other)),
        }

        let streamed: Result<(), DownloadError> = async {
            while let Some(chunk) = resp.chunk().await.map_err(|e| DownloadError::Network(e.to_string()))? {
                received += chunk.len() as u64;
                if received > total {
                    return Err(DownloadError::Corrupt);
                }
                file.write_all(&chunk)?;
                progress(received, total);
            }
            Ok(())
        }
        .await;
        match streamed {
            Ok(()) if received == total => break Ok(()),
            // Cut short: resume on the signed link while it lives, else ask the store again.
            Ok(()) | Err(DownloadError::Network(_)) => continue,
            Err(e) => break Err(e),
        }
    };

    let result = result.and_then(|()| {
        file.flush()?;
        file.sync_all()?;
        drop(file);
        if verify(&part, release)? {
            std::fs::rename(&part, dest)?;
            Ok(())
        } else {
            Err(DownloadError::Corrupt)
        }
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn content_range_start(resp: &reqwest::Response) -> Option<u64> {
    // "bytes 1000-1999/2000"
    let v = resp.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    v.strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}

/// Does the file on disk have the release's exact size and SHA-256?
pub fn verify(path: &Path, release: &Release) -> std::io::Result<bool> {
    let meta = std::fs::metadata(path)?;
    if meta.len() != release.size {
        return Ok(false);
    }
    Ok(sha256_file(path)? == release.sha256)
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
    }
    Ok(hex(ctx.finish().as_ref()))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 0xf) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_is_whole_seconds_from_the_store() {
        assert_eq!(retry_after(Some("120")), Duration::from_secs(120));
        assert_eq!(retry_after(Some(" 3600 ")), Duration::from_secs(3600));
        assert_eq!(retry_after(None), Duration::from_secs(60));
        assert_eq!(retry_after(Some("Wed, 21 Oct 2026 07:28:00 GMT")), Duration::from_secs(60));
        assert_eq!(retry_after(Some("0")), Duration::from_secs(1));
        assert_eq!(retry_after(Some("99999999")), Duration::from_secs(2 * 86_400));
    }

    #[test]
    fn sha256_matches_a_known_digest() {
        let dir = std::env::temp_dir().join(format!("pingrid-sha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("abc");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(sha256_file(&path).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

        let release = Release {
            app: "pingrid".into(),
            os: "mac".into(),
            version: "1.0.0".into(),
            released_at: None,
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            url: "https://store.syntrope.app/download/pingrid/mac?update=1".into(),
            page: None,
        };
        assert!(verify(&path, &release).unwrap());
        assert!(!verify(&path, &Release { size: 4, ..release.clone() }).unwrap());
        assert!(!verify(&path, &Release { sha256: "0".repeat(64), ..release }).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
