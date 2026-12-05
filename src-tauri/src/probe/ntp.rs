//! SNTP v4 query (RFC 4330): one 48-byte UDP packet each way.

use super::scheme;
use super::{Probe, Up};
use reqwest::Url;
use tokio::net::UdpSocket;

pub async fn probe(u: &Url) -> Probe {
    let s = scheme::of("ntp://").expect("ntp in table");
    let (host, port) = scheme::endpoint(u, &s)?;
    let bind = if host.contains(':') { "[::]:0" } else { "0.0.0.0:0" };
    let sock = UdpSocket::bind(bind).await.map_err(|e| format!("socket: {e}"))?;
    sock.connect((host.as_str(), port)).await.map_err(|e| format!("connect failed: {e}"))?;

    let mut req = [0u8; 48];
    req[0] = 0x23; // LI 0, version 4, mode 3 (client)
    // Transmit timestamp: any value; the server must echo it as the originate timestamp.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
        | 1;
    req[40..48].copy_from_slice(&nonce.to_be_bytes());
    sock.send(&req).await.map_err(|e| format!("send failed: {e}"))?;

    let mut buf = [0u8; 512];
    // The caller's timeout bounds this; stray datagrams are skipped.
    loop {
        let n = sock.recv(&mut buf).await.map_err(|e| format!("no answer: {e}"))?;
        if n >= 48 && buf[24..32] == req[40..48] {
            return judge(&buf[..48]);
        }
    }
}

/// RFC 4330 section 5: mode 4, a synchronised leap indicator, stratum 1..15, a transmit time.
fn judge(r: &[u8]) -> Probe {
    let li = r[0] >> 6;
    let mode = r[0] & 7;
    let stratum = r[1];
    if mode != 4 {
        return Err("not an NTP server answer".into());
    }
    if stratum == 0 {
        // Kiss-o'-Death: the reference id says why (RATE, DENY...).
        let code: String = r[12..16].iter().map(|&b| b as char).filter(|c| c.is_ascii_alphanumeric()).collect();
        return Err(format!("NTP refused ({code})"));
    }
    if li == 3 || stratum > 15 {
        return Err(format!("NTP server not synchronised (stratum {stratum})"));
    }
    if r[40..48].iter().all(|&b| b == 0) {
        return Err("NTP answer without a time".into());
    }
    Ok(Up::with(format!("stratum {stratum}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(li_vn_mode: u8, stratum: u8) -> [u8; 48] {
        let mut r = [0u8; 48];
        r[0] = li_vn_mode;
        r[1] = stratum;
        r[40] = 0xE9;
        r
    }

    #[test]
    fn judges_answers() {
        assert_eq!(judge(&answer(0x24, 2)).unwrap().detail.as_deref(), Some("stratum 2"));
        assert!(judge(&answer(0xE4, 2)).is_err()); // LI = 3
        let mut kod = answer(0x24, 0);
        kod[12..16].copy_from_slice(b"RATE");
        assert_eq!(judge(&kod).unwrap_err(), "NTP refused (RATE)");
        assert!(judge(&answer(0x23, 2)).is_err()); // mode 3
    }

    #[tokio::test]
    #[ignore]
    async fn public_pool() {
        let r = probe(&Url::parse("ntp://pool.ntp.org").unwrap()).await;
        assert!(r.is_ok(), "{:?}", r.err());
    }
}
