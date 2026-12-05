//! Checks for everything that is not HTTP or WebSocket: plain TCP ports, TLS
//! services, mail, FTP, SSH, databases, MQTT, NTP, DNS and ping.
//!
//! A service is up when it answers in its own protocol (an SSH banner, an SMTP
//! `220`, a Redis reply...), not merely when its port accepts a connection;
//! `tcp://` is there for "port open" checks. Pingrid never logs in: a server
//! that asks for credentials has answered, so it counts as up.

mod conn;
mod dns;
mod greet;
mod ntp;
mod ping;
pub mod scheme;
pub mod starttls;

use crate::checker::HttpCheck;
use reqwest::Url;
use std::time::{Duration, Instant};
use tokio::time::timeout;

/// What a probe learned. `Err` is a failure message for the tile.
pub(crate) type Probe = Result<Up, String>;

#[derive(Debug)]
pub(crate) struct Up {
    /// Short line for the tile: banner, server version, resolved address...
    pub detail: Option<String>,
    /// Measured round trip, when the probe knows it better than the overall time (ping).
    pub rtt: Option<Duration>,
}

impl Up {
    pub fn with(detail: impl Into<String>) -> Self {
        Up { detail: Some(detail.into()), rtt: None }
    }
}

/// Probes that cannot run on this device (ping where the OS forbids it) say so
/// with this error prefix; the tile shows "unavailable" instead of "down".
pub(crate) const UNSUPPORTED: &str = "unsupported:";

pub fn handles(url: &str) -> bool {
    scheme::of(url).is_some_and(|s| !matches!(s.name, "http" | "https" | "ws" | "wss"))
}

/// Keeps a banner or server message short and printable.
pub(crate) fn tidy(s: &str) -> String {
    let line: String = s.trim().chars().filter(|c| !c.is_control()).collect();
    if line.chars().count() > 80 {
        line.chars().take(79).collect::<String>() + "…"
    } else {
        line
    }
}

pub async fn check(url: &str, limit: Duration) -> HttpCheck {
    let started = Instant::now();
    let out = match Url::parse(url) {
        Err(e) => Err(format!("invalid URL: {e}")),
        Ok(u) => match timeout(limit, run(&u, limit)).await {
            Ok(r) => r,
            Err(_) => Err("timeout".into()),
        },
    };
    let latency_ms = started.elapsed().as_millis() as u64;
    match out {
        Ok(up) => HttpCheck {
            ok: true,
            status: None,
            latency_ms: up.rtt.map_or(latency_ms, |d| d.as_millis() as u64),
            error: None,
            final_url: None,
            detail: up.detail,
            unsupported: None,
        },
        Err(e) => match e.strip_prefix(UNSUPPORTED) {
            Some(reason) => HttpCheck {
                ok: false,
                status: None,
                latency_ms: 0,
                error: Some(reason.trim().to_owned()),
                final_url: None,
                detail: None,
                unsupported: Some(reason.trim().to_owned()),
            },
            None => HttpCheck {
                ok: false,
                status: None,
                latency_ms,
                error: Some(e),
                final_url: None,
                detail: None,
                unsupported: None,
            },
        },
    }
}

async fn run(u: &Url, limit: Duration) -> Probe {
    let s = scheme::of(u.as_str()).ok_or("unsupported scheme")?;
    match s.name {
        "ping" => ping::probe(u, limit).await,
        "dns" => dns::probe(u, limit).await,
        "ntp" => ntp::probe(u).await,
        _ => {
            let (host, port) = scheme::endpoint(u, &s)?;
            let implicit_tls = s.tls == scheme::Tls::Implicit;
            let mut io = conn::connect(&host, port, implicit_tls).await?;
            greet::probe(s.name, &mut io).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_banners() {
        assert_eq!(tidy("  SSH-2.0-OpenSSH_9.6\r\n"), "SSH-2.0-OpenSSH_9.6");
        assert_eq!(tidy(&"x".repeat(100)).chars().count(), 80);
    }

    /// PINGRID_PROBE="ssh://github.com smtp://smtp.gmail.com:587" cargo test --lib probe_from_env -- --ignored --nocapture
    /// prints each status check and, where there is one, the certificate.
    #[tokio::test]
    #[ignore]
    async fn probe_from_env() {
        for url in std::env::var("PINGRID_PROBE").unwrap_or_default().split_whitespace() {
            let c = check(url, Duration::from_secs(8)).await;
            let cert = match scheme::of(url).map(|s| s.tls) {
                Some(scheme::Tls::None) | None => String::new(),
                _ => match crate::tls::inspect_tls(None, None, Some(8000), Some(url.to_owned())).await {
                    Ok(i) => format!("  cert: {} by {}, valid={}", i.subject, i.issuer, i.chain_valid),
                    Err(e) => format!("  cert error: {e}"),
                },
            };
            println!("{url:<40} ok={} {}ms {:?} {:?}{cert}", c.ok, c.latency_ms, c.detail, c.error.or(c.unsupported));
        }
    }

    #[test]
    fn leaves_web_schemes_to_the_http_check() {
        assert!(handles("tcp://a:1"));
        assert!(handles("ping://a"));
        assert!(!handles("https://a"));
        assert!(!handles("wss://a"));
    }
}
