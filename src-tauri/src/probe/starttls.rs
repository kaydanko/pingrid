//! Plain-text upgrades that come before a TLS handshake, so certificates of
//! mail servers, FTP and databases can be read like https ones.

use super::conn;
use tokio::net::TcpStream;

/// Leaves `s` at the point where the server expects a TLS ClientHello.
pub async fn upgrade(scheme: &str, s: &mut TcpStream) -> Result<(), String> {
    match scheme {
        "smtp" => smtp(s).await,
        "imap" => imap(s).await,
        "pop3" => pop3(s).await,
        "ftp" => ftp(s).await,
        "postgres" | "postgresql" => postgres(s).await,
        "mysql" => mysql(s).await,
        other => Err(format!("no TLS upgrade for {other}://")),
    }
}

fn no_tls(proto: &str) -> String {
    format!("{proto} server offers no TLS")
}

/// RFC 3207: EHLO, look for STARTTLS among the extensions, then 220.
async fn smtp(s: &mut TcpStream) -> Result<(), String> {
    let (code, _) = conn::reply(s).await?;
    if code != 220 {
        return Err(format!("SMTP {code}"));
    }
    conn::send(s, b"EHLO pingrid.invalid\r\n").await?;
    let (code, lines) = conn::reply(s).await?;
    if code != 250 {
        return Err(format!("SMTP EHLO {code}"));
    }
    if !lines.iter().any(|l| l.get(4..).is_some_and(|x| x.trim().eq_ignore_ascii_case("STARTTLS"))) {
        return Err(no_tls("SMTP"));
    }
    conn::send(s, b"STARTTLS\r\n").await?;
    match conn::reply(s).await? {
        (220, _) => Ok(()),
        (code, _) => Err(format!("SMTP STARTTLS {code}")),
    }
}

/// RFC 9051 6.2.1: tagged STARTTLS, untagged lines may come before the OK.
async fn imap(s: &mut TcpStream) -> Result<(), String> {
    let g = conn::line(s).await?;
    if !g.starts_with("* OK") {
        return Err(format!("IMAP: {}", super::tidy(&g)));
    }
    conn::send(s, b"a1 STARTTLS\r\n").await?;
    for _ in 0..20 {
        let l = conn::line(s).await?;
        if let Some(rest) = l.strip_prefix("a1 ") {
            return if rest.starts_with("OK") { Ok(()) } else { Err(no_tls("IMAP")) };
        }
    }
    Err("IMAP: no answer to STARTTLS".into())
}

/// RFC 2595 4: STLS.
async fn pop3(s: &mut TcpStream) -> Result<(), String> {
    let g = conn::line(s).await?;
    if !g.starts_with("+OK") {
        return Err(format!("POP3: {}", super::tidy(&g)));
    }
    conn::send(s, b"STLS\r\n").await?;
    let r = conn::line(s).await?;
    if r.starts_with("+OK") {
        Ok(())
    } else {
        Err(no_tls("POP3"))
    }
}

/// RFC 4217 4: AUTH TLS answered with 234.
async fn ftp(s: &mut TcpStream) -> Result<(), String> {
    let (code, _) = conn::reply(s).await?;
    if code != 220 {
        return Err(format!("FTP {code}"));
    }
    conn::send(s, b"AUTH TLS\r\n").await?;
    match conn::reply(s).await? {
        (234, _) => Ok(()),
        _ => Err(no_tls("FTP")),
    }
}

async fn postgres(s: &mut TcpStream) -> Result<(), String> {
    conn::send(s, &super::greet::PG_SSL_REQUEST).await?;
    match conn::exact(s, 1).await?[0] {
        b'S' => Ok(()),
        b'N' => Err(no_tls("PostgreSQL")),
        _ => Err("not a PostgreSQL answer".into()),
    }
}

const CLIENT_LONG_PASSWORD: u32 = 0x0001;
const CLIENT_PROTOCOL_41: u32 = 0x0200;
const CLIENT_SSL: u32 = 0x0800;
const CLIENT_SECURE_CONNECTION: u32 = 0x8000;

/// MySQL protocol "SSLRequest": after the v10 handshake, a 32-byte packet with
/// sequence id 1 and CLIENT_SSL set; the TLS handshake follows directly.
pub fn mysql_ssl_request() -> [u8; 36] {
    let mut p = [0u8; 36];
    p[0] = 32; // payload length, 3 bytes LE
    p[3] = 1; // sequence id
    let caps = CLIENT_LONG_PASSWORD | CLIENT_PROTOCOL_41 | CLIENT_SSL | CLIENT_SECURE_CONNECTION;
    p[4..8].copy_from_slice(&caps.to_le_bytes());
    p[8..12].copy_from_slice(&0x0100_0000u32.to_le_bytes()); // max packet 16 MiB
    p[12] = 33; // utf8_general_ci; bytes 13..36 stay zero (filler)
    p
}

/// Lower capability flags sit after the version string, connection id (4),
/// auth data part 1 (8) and a filler byte.
fn mysql_offers_tls(hs: &[u8]) -> Result<bool, String> {
    if hs.first() != Some(&10) {
        return Err("MySQL refused the connection".into());
    }
    let end = hs[1..].iter().position(|&b| b == 0).ok_or("not a MySQL handshake")? + 1;
    let at = end + 1 + 4 + 8 + 1;
    let caps = hs.get(at..at + 2).ok_or("not a MySQL handshake")?;
    Ok(u16::from_le_bytes([caps[0], caps[1]]) as u32 & CLIENT_SSL != 0)
}

async fn mysql(s: &mut TcpStream) -> Result<(), String> {
    let h = conn::exact(s, 4).await?;
    let len = u32::from_le_bytes([h[0], h[1], h[2], 0]) as usize;
    let hs = conn::exact(s, len).await?;
    if !mysql_offers_tls(&hs)? {
        return Err(no_tls("MySQL"));
    }
    conn::send(s, &mysql_ssl_request()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysql_ssl_request_layout() {
        let p = mysql_ssl_request();
        assert_eq!(&p[..4], &[32, 0, 0, 1]);
        assert_eq!(u32::from_le_bytes(p[4..8].try_into().unwrap()) & CLIENT_SSL, CLIENT_SSL);
        assert!(p[13..].iter().all(|&b| b == 0));
    }

    #[test]
    fn reads_mysql_tls_capability() {
        let mut hs = vec![10u8];
        hs.extend_from_slice(b"8.0.36\0");
        hs.extend_from_slice(&[1, 0, 0, 0]); // connection id
        hs.extend_from_slice(&[0u8; 8]); // auth data
        hs.push(0); // filler
        hs.extend_from_slice(&(0xF7FFu16 | 0x0800).to_le_bytes());
        assert!(mysql_offers_tls(&hs).unwrap());
        let n = hs.len();
        hs[n - 2..].copy_from_slice(&0xF7FFu16.to_le_bytes());
        assert!(!mysql_offers_tls(&hs).unwrap());
    }
}
