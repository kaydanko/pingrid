//! `ping://host`: ICMP echo without root or admin rights.
//!
//! macOS, Linux and Android open an ICMP datagram socket ("ping socket").
//! Linux allows it only for groups in `net.ipv4.ping_group_range`; systemd
//! distributions and Android open it to everyone, the bare kernel and Debian
//! 12 do not. Windows uses the IP Helper API (IcmpSendEcho2), which needs no
//! admin rights. Where the system forbids ping, the tile says so instead of
//! reporting the host down. Up to three echoes are sent, a second apart; the
//! first reply wins and its round trip is the latency.

use super::{Probe, Up, UNSUPPORTED};
use reqwest::Url;
use std::net::IpAddr;
use std::time::Duration;

/// Echo payload: lets us tell our replies from anyone else's.
const TOKEN: &[u8; 16] = b"pingrid-echo-v1!";
const TRIES: u16 = 3;
const GAP: Duration = Duration::from_secs(1);

pub async fn probe(u: &Url, limit: Duration) -> Probe {
    let host = u.host_str().ok_or("no host in address")?.trim_start_matches('[').trim_end_matches(']').to_owned();
    let ip = resolve(&host).await?;
    let rtt = sys::echo(ip, limit).await?;
    let ms = rtt.as_secs_f64() * 1000.0;
    let mut up = Up::with(if host == ip.to_string() { format!("{ms:.1} ms") } else { format!("{ip}, {ms:.1} ms") });
    up.rtt = Some(rtt);
    Ok(up)
}

async fn resolve(host: &str) -> Result<IpAddr, String> {
    if let Ok(ip) = host.parse() {
        return Ok(ip);
    }
    let mut addrs = tokio::net::lookup_host((host, 0)).await.map_err(|e| format!("{host} does not resolve: {e}"))?;
    addrs.next().map(|a| a.ip()).ok_or_else(|| format!("{host} does not resolve"))
}

/// RFC 1071 Internet checksum.
fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]) as u32).sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

/// Echo request: type 8 (IPv4) or 128 (ICMPv6), code 0, id, sequence, token.
fn request(v4: bool, id: u16, seq: u16) -> Vec<u8> {
    let mut p = vec![if v4 { 8 } else { 128 }, 0, 0, 0];
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(TOKEN);
    if v4 {
        // The kernel fills it in for ICMPv6 (and Linux for both); macOS needs it for IPv4.
        let c = checksum(&p);
        p[2..4].copy_from_slice(&c.to_be_bytes());
    }
    p
}

/// The sequence number of our echo reply, if `pkt` is one. macOS hands IPv4
/// replies over with their IP header; Linux does not, so it is stripped when
/// present. The id is not compared: Linux replaces it with the socket's own.
fn reply_seq(v4: bool, pkt: &[u8]) -> Option<u16> {
    let icmp = if v4 && pkt.first().is_some_and(|b| b >> 4 == 4) {
        pkt.get(((pkt[0] & 0x0F) as usize) * 4..)?
    } else {
        pkt
    };
    let want = if v4 { 0 } else { 129 };
    if icmp.len() < 8 + TOKEN.len() || icmp[0] != want || icmp[1] != 0 || &icmp[8..8 + TOKEN.len()] != TOKEN {
        return None;
    }
    Some(u16::from_be_bytes([icmp[6], icmp[7]]))
}

#[cfg(unix)]
mod sys {
    use super::*;
    use socket2::{Domain, Protocol, Socket, Type};
    use std::net::SocketAddr;
    use tokio::net::UdpSocket;
    use tokio::time::{interval, Instant};

    fn open(v4: bool) -> Result<UdpSocket, String> {
        let (domain, proto) = if v4 { (Domain::IPV4, Protocol::ICMPV4) } else { (Domain::IPV6, Protocol::ICMPV6) };
        let s = Socket::new(domain, Type::DGRAM, Some(proto)).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied => {
                format!("{UNSUPPORTED} the system does not let apps ping (Linux: sysctl net.ipv4.ping_group_range)")
            }
            _ => format!("{UNSUPPORTED} ping is not available here: {e}"),
        })?;
        s.set_nonblocking(true).map_err(|e| format!("socket: {e}"))?;
        UdpSocket::from_std(std::net::UdpSocket::from(s)).map_err(|e| format!("socket: {e}"))
    }

    pub async fn echo(ip: IpAddr, _limit: Duration) -> Result<Duration, String> {
        let v4 = ip.is_ipv4();
        let sock = open(v4)?;
        let to = SocketAddr::new(ip, 0);
        let id = std::process::id() as u16;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let base = (nanos >> 8) as u16 ^ id.rotate_left(7);
        let mut sent: Vec<Instant> = Vec::new();
        let mut tick = interval(GAP);
        let mut buf = [0u8; 1500];
        // The caller's timeout ends the wait when nothing answers.
        loop {
            tokio::select! {
                _ = tick.tick(), if sent.len() < TRIES as usize => {
                    let seq = base.wrapping_add(sent.len() as u16);
                    sent.push(Instant::now());
                    if let Err(e) = sock.send_to(&request(v4, id, seq), to).await {
                        return Err(format!("ping failed: {e}"));
                    }
                }
                r = sock.recv_from(&mut buf) => {
                    let (n, from) = r.map_err(|e| format!("ping failed: {e}"))?;
                    if from.ip() != ip {
                        continue;
                    }
                    if let Some(seq) = reply_seq(v4, &buf[..n]) {
                        let i = seq.wrapping_sub(base) as usize;
                        if let Some(at) = sent.get(i) {
                            return Ok(at.elapsed());
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
mod sys {
    use super::*;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        Icmp6CreateFile, Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho2, ICMPV6_ECHO_REPLY_LH, ICMP_ECHO_REPLY,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};

    pub async fn echo(ip: IpAddr, limit: Duration) -> Result<Duration, String> {
        tokio::task::spawn_blocking(move || blocking(ip, limit))
            .await
            .map_err(|e| format!("ping failed: {e}"))?
    }

    /// IP_STATUS codes from ipexport.h.
    fn status_text(code: u32) -> String {
        match code {
            11002 => "destination network unreachable".into(),
            11003 => "destination host unreachable".into(),
            11010 => "no reply".into(),
            11013 => "TTL expired in transit".into(),
            11050 => "ping failed (general failure)".into(),
            c => format!("ping failed (status {c})"),
        }
    }

    fn blocking(ip: IpAddr, limit: Duration) -> Result<Duration, String> {
        let started = Instant::now();
        for _ in 0..TRIES {
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            let wait = left.min(GAP).as_millis().max(1) as u32;
            match once(ip, wait) {
                Ok(rtt) => return Ok(rtt),
                Err(Some(11010)) => {}
                Err(Some(code)) => return Err(status_text(code)),
                Err(None) => return Err(format!("{UNSUPPORTED} ping is not available here")),
            }
        }
        Err(status_text(11010))
    }

    /// One echo. Err(None) when the ICMP handle cannot be opened.
    fn once(ip: IpAddr, wait_ms: u32) -> Result<Duration, Option<u32>> {
        // Room for the reply struct, our payload, 8 bytes of ICMP error data and the IO status block.
        let mut reply = vec![0u64; 64];
        let reply_len = (reply.len() * 8) as u32;
        let t0 = Instant::now();
        unsafe {
            match ip {
                IpAddr::V4(a) => {
                    let h = IcmpCreateFile();
                    if h == INVALID_HANDLE_VALUE {
                        return Err(None);
                    }
                    let n = IcmpSendEcho2(
                        h,
                        std::ptr::null_mut(),
                        None,
                        std::ptr::null(),
                        u32::from_ne_bytes(a.octets()),
                        TOKEN.as_ptr().cast(),
                        TOKEN.len() as u16,
                        std::ptr::null(),
                        reply.as_mut_ptr().cast(),
                        reply_len,
                        wait_ms,
                    );
                    let err = GetLastError();
                    IcmpCloseHandle(h);
                    if n == 0 {
                        return Err(Some(err));
                    }
                    let r = std::ptr::read_unaligned(reply.as_ptr() as *const ICMP_ECHO_REPLY);
                    if r.Status != 0 {
                        return Err(Some(r.Status));
                    }
                    // RoundTripTime is whole milliseconds; keep sub-ms answers from reading as 0.
                    Ok(Duration::from_millis(r.RoundTripTime as u64).max(t0.elapsed().min(Duration::from_millis(1))))
                }
                IpAddr::V6(a) => {
                    let h = Icmp6CreateFile();
                    if h == INVALID_HANDLE_VALUE {
                        return Err(None);
                    }
                    let mut src: SOCKADDR_IN6 = std::mem::zeroed();
                    src.sin6_family = AF_INET6;
                    let mut dst: SOCKADDR_IN6 = std::mem::zeroed();
                    dst.sin6_family = AF_INET6;
                    dst.sin6_addr.u.Byte = a.octets();
                    let n = Icmp6SendEcho2(
                        h,
                        std::ptr::null_mut(),
                        None,
                        std::ptr::null(),
                        &src,
                        &dst,
                        TOKEN.as_ptr().cast(),
                        TOKEN.len() as u16,
                        std::ptr::null(),
                        reply.as_mut_ptr().cast(),
                        reply_len,
                        wait_ms,
                    );
                    let err = GetLastError();
                    IcmpCloseHandle(h);
                    if n == 0 {
                        return Err(Some(err));
                    }
                    let r = std::ptr::read_unaligned(reply.as_ptr() as *const ICMPV6_ECHO_REPLY_LH);
                    if r.Status != 0 {
                        return Err(Some(r.Status));
                    }
                    Ok(Duration::from_millis(r.RoundTripTime as u64).max(t0.elapsed().min(Duration::from_millis(1))))
                }
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
mod sys {
    use super::*;
    pub async fn echo(_ip: IpAddr, _limit: Duration) -> Result<Duration, String> {
        Err(format!("{UNSUPPORTED} ping is not available on this system"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_reads_echoes() {
        let req = request(true, 0x1234, 7);
        assert_eq!(checksum(&req), 0, "a packet with its checksum sums to zero");
        // A Linux-style reply: no IP header, id rewritten, same sequence and token.
        let mut rep = req.clone();
        rep[0] = 0;
        rep[4] = 0xAB;
        assert_eq!(reply_seq(true, &rep), Some(7));
        // A macOS-style reply: 20-byte IPv4 header first.
        let mut with_ip = vec![0x45u8; 1];
        with_ip.extend_from_slice(&[0u8; 19]);
        with_ip.extend_from_slice(&rep);
        assert_eq!(reply_seq(true, &with_ip), Some(7));
        // Our own request echoed back (loopback) or someone else's payload is not a reply.
        assert_eq!(reply_seq(true, &req), None);
        let mut other = rep.clone();
        other[10] ^= 1;
        assert_eq!(reply_seq(true, &other), None);
        let mut v6 = request(false, 1, 9);
        v6[0] = 129;
        assert_eq!(reply_seq(false, &v6), Some(9));
    }

    #[tokio::test]
    #[ignore]
    async fn pings_loopback_and_public_hosts() {
        for u in ["ping://127.0.0.1", "ping://1.1.1.1", "ping://[::1]"] {
            let r = tokio::time::timeout(Duration::from_secs(5), probe(&Url::parse(u).unwrap(), Duration::from_secs(5))).await;
            assert!(matches!(r, Ok(Ok(_))), "{u}: {r:?}");
        }
    }
}
