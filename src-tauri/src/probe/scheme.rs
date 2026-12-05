//! The Rust side of src/engine/schemes.ts: default ports and TLS kind per scheme.

use reqwest::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // StartTls is the protocol's own name
pub enum Tls {
    None,
    /// TLS from the first byte.
    Implicit,
    /// Plain text first, then an upgrade (STARTTLS, AUTH TLS, SSLRequest...).
    StartTls,
}

#[derive(Debug, Clone, Copy)]
pub struct Scheme {
    pub name: &'static str,
    pub port: Option<u16>,
    pub tls: Tls,
}

const TABLE: &[Scheme] = &[
    Scheme { name: "http", port: Some(80), tls: Tls::None },
    Scheme { name: "https", port: Some(443), tls: Tls::Implicit },
    Scheme { name: "ws", port: Some(80), tls: Tls::None },
    Scheme { name: "wss", port: Some(443), tls: Tls::Implicit },
    Scheme { name: "tcp", port: None, tls: Tls::None },
    Scheme { name: "tls", port: None, tls: Tls::Implicit },
    Scheme { name: "ping", port: None, tls: Tls::None },
    Scheme { name: "dns", port: Some(53), tls: Tls::None },
    Scheme { name: "ntp", port: Some(123), tls: Tls::None },
    Scheme { name: "ssh", port: Some(22), tls: Tls::None },
    Scheme { name: "smtp", port: Some(25), tls: Tls::StartTls },
    Scheme { name: "smtps", port: Some(465), tls: Tls::Implicit },
    Scheme { name: "imap", port: Some(143), tls: Tls::StartTls },
    Scheme { name: "imaps", port: Some(993), tls: Tls::Implicit },
    Scheme { name: "pop3", port: Some(110), tls: Tls::StartTls },
    Scheme { name: "pop3s", port: Some(995), tls: Tls::Implicit },
    Scheme { name: "ftp", port: Some(21), tls: Tls::StartTls },
    Scheme { name: "ftps", port: Some(990), tls: Tls::Implicit },
    Scheme { name: "redis", port: Some(6379), tls: Tls::None },
    Scheme { name: "rediss", port: Some(6380), tls: Tls::Implicit },
    Scheme { name: "postgres", port: Some(5432), tls: Tls::StartTls },
    Scheme { name: "postgresql", port: Some(5432), tls: Tls::StartTls },
    Scheme { name: "mysql", port: Some(3306), tls: Tls::StartTls },
    Scheme { name: "mqtt", port: Some(1883), tls: Tls::None },
    Scheme { name: "mqtts", port: Some(8883), tls: Tls::Implicit },
];

pub fn of(url: &str) -> Option<Scheme> {
    let name = url.split_once(':')?.0.to_ascii_lowercase();
    TABLE.iter().find(|s| s.name == name).copied()
}

/// Host (without IPv6 brackets) and port to connect to.
pub fn endpoint(u: &Url, s: &Scheme) -> Result<(String, u16), String> {
    let host = u.host_str().filter(|h| !h.is_empty()).ok_or("no host in address")?;
    let host = host.trim_start_matches('[').trim_end_matches(']').to_owned();
    let port = u.port().or(s.port).ok_or_else(|| format!("{}:// needs a port", s.name))?;
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_ports_and_tls() {
        let u = Url::parse("imaps://mail.example").unwrap();
        let s = of(u.as_str()).unwrap();
        assert_eq!(endpoint(&u, &s).unwrap(), ("mail.example".into(), 993));
        assert_eq!(s.tls, Tls::Implicit);
        assert_eq!(of("SMTP://x").unwrap().tls, Tls::StartTls);
        let t = Url::parse("tcp://[::1]:22").unwrap();
        assert_eq!(endpoint(&t, &of("tcp://").unwrap()).unwrap(), ("::1".into(), 22));
        assert!(endpoint(&Url::parse("tcp://h").unwrap(), &of("tcp://").unwrap()).is_err());
        assert!(of("gopher://x").is_none());
    }
}
