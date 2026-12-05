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

/// Sends the upgrade request and reads the response head. Returns the status code.
async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, host_header: &str, path: &str) -> Result<u16, String> {
    let mut nonce = [0u8; 16];
    SystemRandom::new().fill(&mut nonce).map_err(|_| "no randomness".to_string())?;
    let key = B64.encode(nonce);
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: {ua}\r\n\
         Cache-Control: no-cache\r\n\r\n",
        ua = crate::checker::USER_AGENT,
    );
    stream.write_all(request.as_bytes()).await.map_err(|e| format!("send failed: {e}"))?;

    let mut head = Vec::with_capacity(512);
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf).await.map_err(|e| format!("read failed: {e}"))?;
        if n == 0 {
            return Err("connection closed during handshake".into());
        }
        head.extend_from_slice(&buf[..n]);
        if head.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if head.len() > MAX_HEAD {
            return Err("not a WebSocket answer".into());
        }
    }

    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "not an HTTP answer".to_string())?;
    if status != 101 {
        return Ok(status);
    }
    let accept = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("sec-websocket-accept"))
        .map(|(_, v)| v.trim().to_owned());
    match accept {
        Some(a) if a == accept_for(&key) => Ok(101),
        Some(_) => Err("wrong Sec-WebSocket-Accept".into()),
        None => Err("no Sec-WebSocket-Accept".into()),
    }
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

async fn run(url: &reqwest::Url) -> Result<u16, String> {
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
        let status = handshake(&mut tls, &host_header, &path).await?;
        close(&mut tls).await;
        Ok(status)
    } else {
        let mut tcp = tcp;
        let status = handshake(&mut tcp, &host_header, &path).await?;
        close(&mut tcp).await;
        Ok(status)
    }
}

/// Time to the `101` answer (DNS + TCP + TLS + upgrade), same as an HTTP check's time to headers.
pub async fn check_ws(url: &str, limit: Duration) -> HttpCheck {
    let started = Instant::now();
    let parsed = match reqwest::Url::parse(url) {
        Ok(u) => u,
        Err(e) => {
            return HttpCheck {
                ok: false,
                status: None,
                latency_ms: 0,
                error: Some(format!("invalid URL: {e}")),
                final_url: None,
            }
        }
    };
    // The timer stops at the handshake; the close frame is not part of the latency.
    let result = timeout(limit, async {
        let r = run(&parsed).await;
        (r, started.elapsed())
    })
    .await;
    let (result, elapsed) = match result {
        Ok((r, e)) => (r, e),
        Err(_) => (Err("timeout".to_string()), started.elapsed()),
    };
    let latency_ms = elapsed.as_millis() as u64;
    match result {
        Ok(101) => HttpCheck {
            ok: true,
            status: Some(101),
            latency_ms,
            error: None,
            final_url: Some(url.to_owned()),
        },
        Ok(status) => HttpCheck {
            ok: false,
            status: Some(status),
            latency_ms,
            error: Some(format!("HTTP {status}: no WebSocket upgrade")),
            final_url: None,
        },
        Err(e) => HttpCheck {
            ok: false,
            status: None,
            latency_ms,
            error: Some(e),
            final_url: None,
        },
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

    #[tokio::test]
    #[ignore]
    async fn public_echo_server() {
        let up = check_ws("wss://echo.websocket.org/", Duration::from_secs(10)).await;
        assert!(up.ok, "{:?}", up.error);
        let page = check_ws("wss://github.com/", Duration::from_secs(10)).await;
        assert!(!page.ok);
        println!("non-socket -> {:?}", page.error);
    }
}
