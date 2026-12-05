//! `dns://name` and `dns://server[:port]/name?type=MX&expect=value`.
//!
//! Up means the name resolves; with `expect`, one of the answers must equal it.
//! Without a server, A and AAAA go through the system resolver (what every
//! other app on the device sees); other record types ask the system's DNS
//! server directly, which needs it to be known (resolv.conf, Windows adapters).

use super::{tidy, Probe, Up, UNSUPPORTED};
use reqwest::Url;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    A,
    Aaaa,
    Cname,
    Mx,
    Ns,
    Txt,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        Some(match s.to_ascii_uppercase().as_str() {
            "A" => Kind::A,
            "AAAA" => Kind::Aaaa,
            "CNAME" => Kind::Cname,
            "MX" => Kind::Mx,
            "NS" => Kind::Ns,
            "TXT" => Kind::Txt,
            _ => return None,
        })
    }
    fn code(self) -> u16 {
        match self {
            Kind::A => 1,
            Kind::Ns => 2,
            Kind::Cname => 5,
            Kind::Mx => 15,
            Kind::Txt => 16,
            Kind::Aaaa => 28,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Kind::A => "A",
            Kind::Aaaa => "AAAA",
            Kind::Cname => "CNAME",
            Kind::Mx => "MX",
            Kind::Ns => "NS",
            Kind::Txt => "TXT",
        }
    }
}

/// What the address asks for.
#[derive(Debug, PartialEq)]
pub(crate) struct Query {
    pub server: Option<SocketAddr>,
    pub name: String,
    pub kind: Kind,
    pub expect: Option<String>,
}

pub(crate) fn parse(u: &Url) -> Result<Query, String> {
    let host = u.host_str().unwrap_or("").trim_start_matches('[').trim_end_matches(']').to_owned();
    let path = u.path().trim_matches('/');
    let (server, name) = if path.is_empty() {
        (None, host)
    } else {
        let ip: IpAddr = host.parse().map_err(|_| "the DNS server must be an IP address, e.g. dns://1.1.1.1/example.com".to_string())?;
        (Some(SocketAddr::new(ip, u.port().unwrap_or(53))), path.to_owned())
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() || name.contains('/') {
        return Err("no name to look up".into());
    }
    let mut kind = Kind::A;
    let mut expect = None;
    for (k, v) in u.query_pairs() {
        match k.as_ref() {
            "type" => kind = Kind::parse(&v).ok_or_else(|| format!("unknown record type {v}; use A, AAAA, CNAME, MX, NS or TXT"))?,
            "expect" if !v.trim().is_empty() => expect = Some(v.trim().to_owned()),
            _ => {}
        }
    }
    Ok(Query { server, name, kind, expect })
}

pub async fn probe(u: &Url, limit: Duration) -> Probe {
    let q = parse(u)?;
    let values = match (q.server, q.kind) {
        (None, Kind::A | Kind::Aaaa) => system_lookup(&q).await?,
        (Some(server), _) => ask(server, &q, limit).await?,
        (None, _) => {
            let server = system_server().ok_or_else(|| {
                format!("{UNSUPPORTED} this device does not say which DNS server it uses; name one: dns://1.1.1.1/{}", q.name)
            })?;
            ask(server, &q, limit).await?
        }
    };
    judge(&q, values)
}

/// The answers decide: none means down, and `expect` must be among them.
fn judge(q: &Query, values: Vec<String>) -> Probe {
    let kind = q.kind.name();
    if values.is_empty() {
        return Err(format!("no {kind} record for {}", q.name));
    }
    let shown = || values.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if let Some(want) = &q.expect {
        if !values.iter().any(|v| same(v, want)) {
            return Err(tidy(&format!("{kind} is {}, expected {want}", shown())));
        }
    }
    Ok(Up::with(tidy(&format!("{kind} {}", shown()))))
}

/// Names compare without case or the trailing dot, addresses by value, MX also by host alone.
fn same(value: &str, want: &str) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches('.').to_ascii_lowercase();
    if let (Ok(a), Ok(b)) = (value.parse::<IpAddr>(), want.parse::<IpAddr>()) {
        return a == b;
    }
    let (v, w) = (norm(value), norm(want));
    v == w || v.split_once(' ').is_some_and(|(prio, host)| prio.parse::<u16>().is_ok() && host == w)
}

async fn system_lookup(q: &Query) -> Result<Vec<String>, String> {
    let addrs = tokio::net::lookup_host((q.name.as_str(), 0))
        .await
        .map_err(|e| format!("{} does not resolve: {e}", q.name))?;
    let mut out: Vec<String> = Vec::new();
    for a in addrs {
        let ip = a.ip();
        if ip.is_ipv4() == (q.kind == Kind::A) {
            let s = ip.to_string();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    Ok(out)
}

/// The first DNS server the system is set up with, where it can be read.
fn system_server() -> Option<SocketAddr> {
    #[cfg(windows)]
    {
        windows_server()
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        let conf = std::fs::read_to_string("/etc/resolv.conf").ok()?;
        conf.lines().find_map(|l| {
            let ip = l.trim().strip_prefix("nameserver")?.trim();
            // Drop an IPv6 zone ("fe80::1%en0"): a SocketAddr cannot carry it by name.
            let ip: IpAddr = ip.split('%').next()?.parse().ok()?;
            Some(SocketAddr::new(ip, 53))
        })
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "android")))))]
    {
        None
    }
}

#[cfg(windows)]
fn windows_server() -> Option<SocketAddr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetNetworkParams, FIXED_INFO_W2KSP1};
    let mut len: u32 = 0;
    // First call reports the size needed.
    unsafe { GetNetworkParams(std::ptr::null_mut(), &mut len) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    let info = buf.as_mut_ptr() as *mut FIXED_INFO_W2KSP1;
    if unsafe { GetNetworkParams(info, &mut len) } != 0 {
        return None;
    }
    let raw = unsafe { (*info).DnsServerList.IpAddress.String };
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let text: String = raw[..end].iter().map(|&b| b as u8 as char).collect();
    text.trim().parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, 53))
}

/// One question over UDP; a truncated answer is asked again over TCP.
async fn ask(server: SocketAddr, q: &Query, limit: Duration) -> Result<Vec<String>, String> {
    let id = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(7)
        & 0xFFFF) as u16;
    let msg = encode(id, &q.name, q.kind)?;
    let bind = if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let sock = UdpSocket::bind(bind).await.map_err(|e| format!("socket: {e}"))?;
    sock.connect(server).await.map_err(|e| format!("DNS server {server}: {e}"))?;
    sock.send(&msg).await.map_err(|e| format!("DNS server {server}: {e}"))?;
    let mut buf = vec![0u8; 4096];
    let answer = loop {
        let n = sock.recv(&mut buf).await.map_err(|e| format!("DNS server {server}: {e}"))?;
        if n >= 12 && u16::from_be_bytes([buf[0], buf[1]]) == id {
            break buf[..n].to_vec();
        }
    };
    let answer = if answer[2] & 0x02 != 0 {
        timeout(limit, ask_tcp(server, &msg)).await.map_err(|_| "timeout".to_string())??
    } else {
        answer
    };
    decode(&answer, id, q.kind)
}

async fn ask_tcp(server: SocketAddr, msg: &[u8]) -> Result<Vec<u8>, String> {
    let mut s = TcpStream::connect(server).await.map_err(|e| format!("DNS server {server}: {e}"))?;
    let mut out = (msg.len() as u16).to_be_bytes().to_vec();
    out.extend_from_slice(msg);
    s.write_all(&out).await.map_err(|e| format!("send failed: {e}"))?;
    let mut len = [0u8; 2];
    s.read_exact(&mut len).await.map_err(|e| format!("read failed: {e}"))?;
    let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
    s.read_exact(&mut buf).await.map_err(|e| format!("read failed: {e}"))?;
    Ok(buf)
}

/// RFC 1035 4.1: header, one question, recursion desired.
pub(crate) fn encode(id: u16, name: &str, kind: Kind) -> Result<Vec<u8>, String> {
    let mut m = Vec::with_capacity(32 + name.len());
    m.extend_from_slice(&id.to_be_bytes());
    m.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 || !label.is_ascii() {
            return Err(format!("{name} is not a valid DNS name"));
        }
        m.push(label.len() as u8);
        m.extend_from_slice(label.as_bytes());
    }
    m.push(0);
    m.extend_from_slice(&kind.code().to_be_bytes());
    m.extend_from_slice(&1u16.to_be_bytes()); // class IN
    Ok(m)
}

/// Reads the answer section, keeping only records of the asked type.
pub(crate) fn decode(m: &[u8], id: u16, kind: Kind) -> Result<Vec<String>, String> {
    let bad = || "malformed DNS answer".to_string();
    if m.len() < 12 || u16::from_be_bytes([m[0], m[1]]) != id || m[2] & 0x80 == 0 {
        return Err(bad());
    }
    match m[3] & 0x0F {
        0 => {}
        2 => return Err("DNS server failed (SERVFAIL)".into()),
        3 => return Err("name not found (NXDOMAIN)".into()),
        5 => return Err("DNS server refused the query (REFUSED)".into()),
        rc => return Err(format!("DNS error {rc}")),
    }
    let qd = u16::from_be_bytes([m[4], m[5]]);
    let an = u16::from_be_bytes([m[6], m[7]]);
    let mut at = 12;
    for _ in 0..qd {
        at = skip_name(m, at).ok_or_else(bad)? + 4;
    }
    let mut out = Vec::new();
    for _ in 0..an {
        at = skip_name(m, at).ok_or_else(bad)?;
        let head = m.get(at..at + 10).ok_or_else(bad)?;
        let rtype = u16::from_be_bytes([head[0], head[1]]);
        let len = u16::from_be_bytes([head[8], head[9]]) as usize;
        let start = at + 10;
        let data = m.get(start..start + len).ok_or_else(bad)?;
        at = start + len;
        if rtype != kind.code() {
            continue; // CNAME hops on the way to an A record, for instance
        }
        let v = match kind {
            Kind::A if len == 4 => IpAddr::from([data[0], data[1], data[2], data[3]]).to_string(),
            Kind::Aaaa if len == 16 => IpAddr::from(<[u8; 16]>::try_from(data).map_err(|_| bad())?).to_string(),
            Kind::Cname | Kind::Ns => read_name(m, start).ok_or_else(bad)?,
            Kind::Mx if len >= 3 => {
                let prio = u16::from_be_bytes([data[0], data[1]]);
                let host = read_name(m, start + 2).ok_or_else(bad)?;
                format!("{prio} {}", if host.is_empty() { "." } else { &host })
            }
            Kind::Txt => {
                let mut s = String::new();
                let mut i = 0;
                while i < data.len() {
                    let n = data[i] as usize;
                    s.push_str(&String::from_utf8_lossy(data.get(i + 1..i + 1 + n).ok_or_else(bad)?));
                    i += 1 + n;
                }
                s
            }
            _ => return Err(bad()),
        };
        out.push(v);
    }
    Ok(out)
}

/// Position right after a (possibly compressed) name.
fn skip_name(m: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let b = *m.get(at)?;
        match b & 0xC0 {
            0x00 if b == 0 => return Some(at + 1),
            0x00 => at += 1 + b as usize,
            0xC0 => return Some(at + 2),
            _ => return None,
        }
    }
}

/// A name, following compression pointers (bounded, so a loop cannot hang).
fn read_name(m: &[u8], mut at: usize) -> Option<String> {
    let mut labels: Vec<String> = Vec::new();
    for _ in 0..128 {
        let b = *m.get(at)?;
        match b & 0xC0 {
            0x00 if b == 0 => return Some(labels.join(".")),
            0x00 => {
                let l = m.get(at + 1..at + 1 + b as usize)?;
                labels.push(String::from_utf8_lossy(l).into_owned());
                at += 1 + b as usize;
            }
            0xC0 => at = (((b & 0x3F) as usize) << 8) | *m.get(at + 1)? as usize,
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Result<Query, String> {
        parse(&Url::parse(s).unwrap())
    }

    #[test]
    fn parses_addresses() {
        let a = q("dns://Example.com").unwrap();
        assert_eq!((a.server, a.name.as_str(), a.kind), (None, "example.com", Kind::A));
        let b = q("dns://1.1.1.1/example.com?type=mx&expect=mail.example.com").unwrap();
        assert_eq!(b.server, Some("1.1.1.1:53".parse().unwrap()));
        assert_eq!(b.kind, Kind::Mx);
        assert_eq!(b.expect.as_deref(), Some("mail.example.com"));
        assert_eq!(q("dns://[2606:4700:4700::1111]:5353/a.example").unwrap().server, Some("[2606:4700:4700::1111]:5353".parse().unwrap()));
        assert!(q("dns://resolver.example/a.example").is_err());
        assert!(q("dns://1.1.1.1/a.example?type=SRV").is_err());
    }

    /// A hand-built answer: example.com CNAME (compressed) then A 93.184.215.14.
    fn sample(id: u16) -> Vec<u8> {
        let mut m = encode(id, "www.example.com", Kind::A).unwrap();
        m[2] = 0x81;
        m[3] = 0x80;
        m[7] = 2; // two answers
        // CNAME www.example.com -> example.com (pointer to offset 16, "example.com" in the question)
        m.extend_from_slice(&[0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xC0, 16]);
        m.extend_from_slice(&[0xC0, 16, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 93, 184, 215, 14]);
        m
    }

    #[test]
    fn decodes_answers() {
        let m = sample(0x1234);
        assert_eq!(decode(&m, 0x1234, Kind::A).unwrap(), vec!["93.184.215.14"]);
        assert_eq!(decode(&m, 0x1234, Kind::Cname).unwrap(), vec!["example.com"]);
        assert!(decode(&m, 0x9999, Kind::A).is_err());
        let mut nx = m.clone();
        nx[3] = 0x83;
        assert_eq!(decode(&nx, 0x1234, Kind::A).unwrap_err(), "name not found (NXDOMAIN)");
        // A pointer loop must not hang.
        assert!(read_name(&[0xC0, 0], 0).is_none());
    }

    #[test]
    fn judges_expectations() {
        let query = q("dns://1.1.1.1/a.example?expect=2606:4700::0001").unwrap();
        assert!(judge(&query, vec!["2606:4700::1".into()]).is_ok());
        let mx = q("dns://1.1.1.1/a.example?type=MX&expect=Mail.Example.com.").unwrap();
        assert!(judge(&mx, vec!["10 mail.example.com".into()]).is_ok());
        let err = judge(&q("dns://1.1.1.1/a.example?expect=1.2.3.4").unwrap(), vec!["5.6.7.8".into()]).unwrap_err();
        assert_eq!(err, "A is 5.6.7.8, expected 1.2.3.4");
        assert!(judge(&q("dns://a.example").unwrap(), vec![]).is_err());
    }

    #[tokio::test]
    #[ignore]
    async fn public_resolvers() {
        for u in ["dns://example.com", "dns://1.1.1.1/gmail.com?type=MX", "dns://1.1.1.1/one.one.one.one?expect=1.0.0.1"] {
            let r = probe(&Url::parse(u).unwrap(), Duration::from_secs(5)).await;
            assert!(r.is_ok(), "{u}: {:?}", r.err());
        }
        // Without a named server, TXT needs the system's DNS server; Android does not tell apps which one it is.
        let txt = probe(&Url::parse("dns://example.com?type=TXT").unwrap(), Duration::from_secs(5)).await;
        if cfg!(target_os = "android") {
            assert!(txt.unwrap_err().starts_with(UNSUPPORTED));
        } else {
            assert!(txt.is_ok(), "{:?}", txt.err());
        }
    }
}
