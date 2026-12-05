//! A connection that is either plain TCP or TLS, plus line/packet readers.

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use std::sync::{Arc, OnceLock};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

pub type Conn = Box<dyn Io>;

/// Longest single line or packet a probe reads; greetings are far shorter.
const MAX_READ: usize = 16 * 1024;

/// Ordinary WebPKI validation, as for https: a bad certificate fails the check.
pub fn strict_config() -> Arc<ClientConfig> {
    static C: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    C.get_or_init(|| {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        Arc::new(
            ClientConfig::builder_with_provider(crate::tls::provider())
                .with_safe_default_protocol_versions()
                .expect("TLS versions")
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    })
    .clone()
}

pub async fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let s = TcpStream::connect((host, port)).await.map_err(|e| format!("connect failed: {e}"))?;
    let _ = s.set_nodelay(true);
    Ok(s)
}

pub async fn wrap_tls<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(host: &str, stream: S) -> Result<Conn, String> {
    let name = ServerName::try_from(host.to_owned()).map_err(|e| format!("invalid host: {e}"))?;
    let tls = TlsConnector::from(strict_config())
        .connect(name, stream)
        .await
        .map_err(|e| format!("TLS: {e}"))?;
    Ok(Box::new(tls))
}

pub async fn connect(host: &str, port: u16, implicit_tls: bool) -> Result<Conn, String> {
    let s = tcp(host, port).await?;
    if implicit_tls {
        wrap_tls(host, s).await
    } else {
        Ok(Box::new(s))
    }
}

/// Reads one CRLF- or LF-terminated line, without the terminator.
pub async fn line<S: AsyncRead + Unpin + ?Sized>(s: &mut S) -> Result<String, String> {
    let mut out = Vec::with_capacity(128);
    let mut b = [0u8; 1];
    loop {
        let n = s.read(&mut b).await.map_err(|e| format!("read failed: {e}"))?;
        if n == 0 {
            if out.is_empty() {
                return Err("connection closed without an answer".into());
            }
            break;
        }
        if b[0] == b'\n' {
            break;
        }
        out.push(b[0]);
        if out.len() > MAX_READ {
            return Err("answer too long".into());
        }
    }
    if out.last() == Some(&b'\r') {
        out.pop();
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// SMTP/FTP reply (RFC 959 4.2, RFC 5321 4.2): "NNN-" opens a reply that ends at
/// a line starting "NNN "; lines in between may be any text. Returns (code, all lines).
pub async fn reply<S: AsyncRead + Unpin + ?Sized>(s: &mut S) -> Result<(u16, Vec<String>), String> {
    let first = line(s).await?;
    let code: u16 = first
        .get(..3)
        .filter(|c| c.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| format!("unexpected answer: {}", super::tidy(&first)))?;
    let more = first.as_bytes().get(3) == Some(&b'-');
    let end = format!("{} ", &first[..3]);
    let bare = first[..3].to_owned();
    let mut lines = vec![first];
    if more {
        loop {
            let l = line(s).await?;
            let last = l.starts_with(&end) || l == bare;
            lines.push(l);
            if last {
                break;
            }
            if lines.len() > 100 {
                return Err("answer too long".into());
            }
        }
    }
    Ok((code, lines))
}

pub async fn send<S: AsyncWrite + Unpin + ?Sized>(s: &mut S, data: &[u8]) -> Result<(), String> {
    s.write_all(data).await.map_err(|e| format!("send failed: {e}"))?;
    s.flush().await.map_err(|e| format!("send failed: {e}"))
}

pub async fn exact<S: AsyncRead + Unpin + ?Sized>(s: &mut S, n: usize) -> Result<Vec<u8>, String> {
    if n > MAX_READ {
        return Err("answer too long".into());
    }
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => "connection closed mid-answer".to_string(),
        _ => format!("read failed: {e}"),
    })?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_multiline_replies() {
        let mut input: &[u8] = b"220-mail.example ESMTP\r\n220-second\r\n220 ready\r\n250 next";
        let (code, lines) = reply(&mut input).await.unwrap();
        assert_eq!(code, 220);
        assert_eq!(lines.len(), 3);
        assert_eq!(line(&mut input).await.unwrap(), "250 next");
        assert!(line(&mut input).await.is_err());
    }

    #[tokio::test]
    async fn reads_replies_with_free_text_lines() {
        let mut input: &[u8] = b"220-Welcome\r\nSee https://example.net/ for terms.\r\n220 ready\r\n";
        let (code, lines) = reply(&mut input).await.unwrap();
        assert_eq!(code, 220);
        assert_eq!(lines.last().unwrap(), "220 ready");
        let mut bad: &[u8] = b"HTTP/1.1 400 Bad Request\r\n";
        assert!(reply(&mut bad).await.is_err());
    }
}
