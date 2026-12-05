//! WebSocket health check: opens the connection, completes the RFC 6455
//! handshake, then closes it politely.
//!
//! A WebSocket endpoint is up when it answers the upgrade request with
//! `101 Switching Protocols` and the matching `Sec-WebSocket-Accept`. A plain
//! GET (what `check_http` does) cannot tell: many socket servers answer it
//! with 400 or 426 even when they work, and a reverse proxy may answer 200
//! from a page while the socket behind it is dead.

use crate::checker::HttpCheck;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// The handshake answer is a few hundred bytes; anything past this is not a WebSocket server.
const MAX_HEAD: usize = 16 * 1024;

pub fn is_ws(url: &str) -> bool {
    let l = url.get(..6).unwrap_or(url).to_ascii_lowercase();
    l.starts_with("ws://") || l.starts_with("wss://")
}

/// Normal certificate validation, like a browser: an invalid certificate fails the check.
fn tls_config() -> Arc<ClientConfig> {
    static C: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    C.get_or_init(|| {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let mut cfg = ClientConfig::builder_with_provider(crate::tls::provider())
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        // The upgrade handshake is HTTP/1.1 only.
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(cfg)
    })
    .clone()
}

fn accept_for(key: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, format!("{key}{GUID}").as_bytes());
    B64.encode(digest.as_ref())
}

/// What the server answered to the upgrade request.
#[derive(Debug, PartialEq)]
enum Answer {
    Upgraded,
    /// Any status other than 101, with the server's own explanation when it gave a short one.
    Refused { status: u16, reason: Option<String> },
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n")
        .skip(1)
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
        .map(|(_, v)| v.trim())
}

/// First line of a short plain-text body ("Sec-WebSocket-Protocol: x is required").
/// HTML error pages and binary bodies are not worth showing on a tile.
fn reason_from_body(body: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    if line.starts_with('<') || line.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(line.chars().take(160).collect())
}

/// Checks a complete response head (and whatever body arrived with it) against the request.
fn judge(raw: &[u8], key: &str, offered: &[String]) -> Result<Answer, String> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "incomplete answer".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "not an HTTP answer".to_string())?;
    if status != 101 {
        return Ok(Answer::Refused {
            status,
            reason: reason_from_body(&raw[split + 4..]),
        });
    }
    match header(&head, "sec-websocket-accept") {
        Some(a) if a == accept_for(key) => {}
        Some(_) => return Err("wrong Sec-WebSocket-Accept".into()),
        None => return Err("no Sec-WebSocket-Accept".into()),
    }
    // RFC 6455 4.1: the server must pick one of the offered subprotocols, or none
    // when none were offered. Browsers drop the connection otherwise, so do we.
    match (header(&head, "sec-websocket-protocol"), offered.is_empty()) {
        (None, true) => Ok(Answer::Upgraded),
        (Some(p), false) if offered.iter().any(|o| o == p) => Ok(Answer::Upgraded),
        (None, false) => Err(format!("server accepted no subprotocol (offered {})", offered.join(", "))),
        (Some(p), _) => Err(format!("server chose subprotocol {p}, which was not offered")),
    }
}

/// Sends the upgrade request and reads the answer.
async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    host_header: &str,
    path: &str,
    offered: &[String],
) -> Result<Answer, String> {
    let mut nonce = [0u8; 16];
    SystemRandom::new().fill(&mut nonce).map_err(|_| "no randomness".to_string())?;
    let key = B64.encode(nonce);
    let protocol_line = if offered.is_empty() {
        String::new()
    } else {
        format!("Sec-WebSocket-Protocol: {}\r\n", offered.join(", "))
    };
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n{protocol_line}User-Agent: {ua}\r\n\
         Cache-Control: no-cache\r\n\r\n",
        ua = crate::checker::USER_AGENT,
    );
    stream.write_all(request.as_bytes()).await.map_err(|e| format!("send failed: {e}"))?;

    let mut raw = Vec::with_capacity(512);
    let mut buf = [0u8; 1024];
    let head_end = loop {
        let n = stream.read(&mut buf).await.map_err(|e| format!("read failed: {e}"))?;
        if n == 0 {
            return Err("connection closed during handshake".into());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if raw.len() > MAX_HEAD {
            return Err("not a WebSocket answer".into());
        }
    };
    // A refusal's body often explains it but may arrive in the next packet: wait briefly for it.
    let refused = !raw.starts_with(b"HTTP/1.1 101") && !raw.starts_with(b"HTTP/1.0 101");
    if refused && raw.len() == head_end {
        if let Ok(Ok(n)) = timeout(Duration::from_millis(500), stream.read(&mut buf)).await {
            raw.extend_from_slice(&buf[..n]);
        }
    }
    judge(&raw, &key, offered)
}

/// Close frame, code 1000, masked as RFC 6455 requires from clients. Best effort.
async fn close<S: AsyncWrite + Unpin>(stream: &mut S) {
    let mut mask = [0u8; 4];
    let _ = SystemRandom::new().fill(&mut mask);
    let payload = [0x03u8, 0xE8];
    let frame = [0x88, 0x82, mask[0], mask[1], mask[2], mask[3], payload[0] ^ mask[0], payload[1] ^ mask[1]];
    let _ = timeout(Duration::from_secs(2), async {
        let _ = stream.write_all(&frame).await;
        let _ = stream.shutdown().await;
    })
    .await;
}

/// Returns the answer and the time it took to get it (the close frame is not counted).
async fn run(url: &reqwest::Url, offered: &[String], started: Instant) -> Result<(Answer, Duration), String> {
    let secure = url.scheme() == "wss";
    let host = url.host_str().ok_or("no host")?;
    let port = url.port_or_known_default().unwrap_or(if secure { 443 } else { 80 });
    let bare_host = host.trim_start_matches('[').trim_end_matches(']').to_owned();
    let host_header = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_owned(),
    };
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };

    let tcp = TcpStream::connect((bare_host.as_str(), port))
        .await
        .map_err(|e| format!("connect failed: {e}"))?;
    let _ = tcp.set_nodelay(true);
    if secure {
        let name = ServerName::try_from(bare_host).map_err(|e| format!("invalid host: {e}"))?;
        let mut tls = TlsConnector::from(tls_config())
            .connect(name, tcp)
            .await
            .map_err(|e| format!("TLS: {e}"))?;
        let answer = handshake(&mut tls, &host_header, &path, offered).await?;
        let took = started.elapsed();
        close(&mut tls).await;
        Ok((answer, took))
    } else {
        let mut tcp = tcp;
        let answer = handshake(&mut tcp, &host_header, &path, offered).await?;
        let took = started.elapsed();
        close(&mut tcp).await;
        Ok((answer, took))
    }
}

/// Time to the `101` answer (DNS + TCP + TLS + upgrade), same as an HTTP check's time to headers.
/// `offered`: subprotocols for `Sec-WebSocket-Protocol`; some servers refuse the handshake without one.
pub async fn check_ws(url: &str, limit: Duration, offered: &[String]) -> HttpCheck {
    let started = Instant::now();
    let failed = |status: Option<u16>, latency_ms: u64, error: String| HttpCheck {
        ok: false,
        status,
        latency_ms,
        error: Some(error),
        final_url: None,
        detail: None,
        unsupported: None,
    };
    let parsed = match reqwest::Url::parse(url) {
        Ok(u) => u,
        Err(e) => return failed(None, 0, format!("invalid URL: {e}")),
    };
    let result = match timeout(limit, run(&parsed, offered, started)).await {
        Ok(r) => r,
        Err(_) => Err("timeout".to_string()),
    };
    match result {
        Ok((Answer::Upgraded, took)) => HttpCheck {
            ok: true,
            status: Some(101),
            latency_ms: took.as_millis() as u64,
            error: None,
            final_url: Some(url.to_owned()),
            detail: None,
            unsupported: None,
        },
        Ok((Answer::Refused { status, reason }, took)) => failed(
            Some(status),
            took.as_millis() as u64,
            match reason {
                Some(r) => format!("HTTP {status}: {r}"),
                None => format!("HTTP {status}: no WebSocket upgrade"),
            },
        ),
        Err(e) => failed(None, started.elapsed().as_millis() as u64, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_matches_rfc_example() {
        // RFC 6455, section 1.3.
        assert_eq!(accept_for("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn detects_scheme() {
        assert!(is_ws("wss://a.b/v2/ws"));
        assert!(is_ws("WS://a.b"));
        assert!(!is_ws("https://a.b"));
        assert!(!is_ws("ws"));
    }

    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
    const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

    fn upgraded(extra: &str) -> Vec<u8> {
        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {ACCEPT}\r\n{extra}\r\n").into_bytes()
    }

    #[test]
    fn judges_subprotocol_negotiation() {
        let offered = vec!["pda-relay.cbor.v2".to_string()];
        assert_eq!(judge(&upgraded(""), KEY, &[]), Ok(Answer::Upgraded));
        assert_eq!(judge(&upgraded("Sec-WebSocket-Protocol: pda-relay.cbor.v2\r\n"), KEY, &offered), Ok(Answer::Upgraded));
        assert!(judge(&upgraded(""), KEY, &offered).unwrap_err().contains("no subprotocol"));
        assert!(judge(&upgraded("Sec-WebSocket-Protocol: other\r\n"), KEY, &offered).unwrap_err().contains("not offered"));
        assert!(judge(&upgraded("Sec-WebSocket-Protocol: x\r\n"), KEY, &[]).is_err());
    }

    #[test]
    fn keeps_the_servers_reason_for_a_refusal() {
        let raw = b"HTTP/1.1 426 Upgrade Required\r\nContent-Length: 53\r\n\r\nSec-WebSocket-Protocol: pda-relay.cbor.v2 is required\n";
        assert_eq!(
            judge(raw, KEY, &[]),
            Ok(Answer::Refused { status: 426, reason: Some("Sec-WebSocket-Protocol: pda-relay.cbor.v2 is required".into()) })
        );
        let html = b"HTTP/1.1 404 Not Found\r\n\r\n<!doctype html><title>x</title>";
        assert_eq!(judge(html, KEY, &[]), Ok(Answer::Refused { status: 404, reason: None }));
    }

    #[tokio::test]
    #[ignore]
    async fn public_echo_server() {
        let up = check_ws("wss://echo.websocket.org/", Duration::from_secs(10), &[]).await;
        assert!(up.ok, "{:?}", up.error);
        let page = check_ws("wss://github.com/", Duration::from_secs(10), &[]).await;
        assert!(!page.ok);
        println!("non-socket -> {:?}", page.error);
    }
}
