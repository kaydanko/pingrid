//! "Is it really that service?" checks over an open connection.

use super::conn::{self, Conn};
use super::{tidy, Probe, Up};
use ring::rand::{SecureRandom, SystemRandom};

pub async fn probe(scheme: &str, io: &mut Conn) -> Probe {
    match scheme {
        "tcp" | "tls" => Ok(Up { detail: None, rtt: None }),
        "ssh" => ssh(io).await,
        "smtp" | "smtps" => numbered(io, "SMTP", 220, b"QUIT\r\n").await,
        "ftp" | "ftps" => numbered(io, "FTP", 220, b"QUIT\r\n").await,
        "imap" | "imaps" => imap(io).await,
        "pop3" | "pop3s" => pop3(io).await,
        "redis" | "rediss" => redis(io).await,
        "postgres" | "postgresql" => postgres(io).await,
        "mysql" => mysql(io).await,
        "mqtt" | "mqtts" => mqtt(io).await,
        other => Err(format!("no check for {other}://")),
    }
}

/// RFC 4253 4.2: the server may send other lines before "SSH-protoversion-softwareversion".
async fn ssh(io: &mut Conn) -> Probe {
    for _ in 0..10 {
        let l = conn::line(io).await?;
        if l.starts_with("SSH-") {
            return Ok(Up::with(tidy(&l)));
        }
    }
    Err("no SSH banner".into())
}

/// SMTP (RFC 5321 4.2) and FTP (RFC 959 4.2) greet with a numbered reply.
async fn numbered(io: &mut Conn, proto: &str, ready: u16, bye: &[u8]) -> Probe {
    let (code, lines) = conn::reply(io).await?;
    let text = lines.first().map(|l| tidy(l.get(4..).unwrap_or(""))).unwrap_or_default();
    if code != ready {
        return Err(format!("{proto} {code}: {text}"));
    }
    let _ = conn::send(io, bye).await;
    Ok(Up::with(text))
}

/// RFC 9051 7.1: "* OK", "* PREAUTH" or "* BYE".
async fn imap(io: &mut Conn) -> Probe {
    let l = conn::line(io).await?;
    if l.starts_with("* OK") || l.starts_with("* PREAUTH") {
        let _ = conn::send(io, b"a1 LOGOUT\r\n").await;
        Ok(Up::with(tidy(&l[2..])))
    } else {
        Err(format!("IMAP: {}", tidy(&l)))
    }
}

/// RFC 1939 4: "+OK" or "-ERR".
async fn pop3(io: &mut Conn) -> Probe {
    let l = conn::line(io).await?;
    if l.starts_with("+OK") {
        let _ = conn::send(io, b"QUIT\r\n").await;
        Ok(Up::with(tidy(&l)))
    } else {
        Err(format!("POP3: {}", tidy(&l)))
    }
}

/// PING answers +PONG; an error reply asking for a password still proves Redis is up.
async fn redis(io: &mut Conn) -> Probe {
    conn::send(io, b"PING\r\n").await?;
    let l = conn::line(io).await?;
    let _ = conn::send(io, b"QUIT\r\n").await;
    redis_reply(&l)
}

fn redis_reply(l: &str) -> Probe {
    if l.starts_with("+PONG") {
        return Ok(Up::with("PONG"));
    }
    match l.strip_prefix('-') {
        // Still loading its dataset or a replica that is not ready: not usable yet.
        Some(e) if e.starts_with("LOADING") || e.starts_with("MASTERDOWN") || e.starts_with("BUSY") => Err(format!("Redis: {}", tidy(e))),
        Some(e) => Ok(Up::with(tidy(e))),
        None => Err(format!("not a Redis answer: {}", tidy(l))),
    }
}

/// SSLRequest (protocol docs 55.2.10): any server answers one byte, 'S' or 'N'.
pub const PG_SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 0x04, 0xD2, 0x16, 0x2F];

async fn postgres(io: &mut Conn) -> Probe {
    conn::send(io, &PG_SSL_REQUEST).await?;
    let b = conn::exact(io, 1).await?;
    match b[0] {
        b'S' => Ok(Up::with("PostgreSQL, TLS available")),
        b'N' => Ok(Up::with("PostgreSQL, no TLS")),
        _ => Err("not a PostgreSQL answer".into()),
    }
}

/// One MySQL packet: 3-byte little-endian length, sequence id, payload.
pub async fn mysql_packet(io: &mut Conn) -> Result<Vec<u8>, String> {
    let h = conn::exact(io, 4).await?;
    let len = u32::from_le_bytes([h[0], h[1], h[2], 0]) as usize;
    conn::exact(io, len).await
}

/// The server speaks first: a v10 handshake, or an ERR packet (0xFF) when it refuses this client.
async fn mysql(io: &mut Conn) -> Probe {
    let p = mysql_packet(io).await?;
    mysql_greeting(&p)
}

fn mysql_greeting(p: &[u8]) -> Probe {
    match p.first() {
        Some(10) => {
            let end = p[1..].iter().position(|&b| b == 0).unwrap_or(p.len() - 1);
            Ok(Up::with(format!("MySQL {}", tidy(&String::from_utf8_lossy(&p[1..1 + end])))))
        }
        Some(0xFF) if p.len() >= 3 => {
            let code = u16::from_le_bytes([p[1], p[2]]);
            let mut msg = &p[3..];
            if msg.first() == Some(&b'#') && msg.len() >= 6 {
                msg = &msg[6..];
            }
            let text = tidy(&String::from_utf8_lossy(msg));
            // 1040 too many connections, 1203 too many for this user: overloaded, not usable.
            if code == 1040 || code == 1203 {
                Err(format!("MySQL {code}: {text}"))
            } else {
                Ok(Up::with(format!("MySQL {code}: {text}")))
            }
        }
        _ => Err("not a MySQL answer".into()),
    }
}

/// MQTT 3.1.1 CONNECT with a random client id, clean session, 10 s keep-alive.
fn mqtt_connect() -> Vec<u8> {
    let mut rnd = [0u8; 4];
    let _ = SystemRandom::new().fill(&mut rnd);
    let id = format!("pingrid-{}", rnd.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let mut body = vec![0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 10];
    body.extend_from_slice(&(id.len() as u16).to_be_bytes());
    body.extend_from_slice(id.as_bytes());
    let mut pkt = vec![0x10, body.len() as u8];
    pkt.extend(body);
    pkt
}

/// Any CONNACK proves a broker; only "server unavailable" (3) means it cannot serve.
async fn mqtt(io: &mut Conn) -> Probe {
    conn::send(io, &mqtt_connect()).await?;
    let a = conn::exact(io, 4).await?;
    if a[0] != 0x20 || a[1] != 2 {
        return Err("not an MQTT answer".into());
    }
    match a[3] {
        0 => {
            let _ = conn::send(io, &[0xE0, 0]).await; // DISCONNECT
            Ok(Up::with("MQTT, connected"))
        }
        3 => Err("MQTT: server unavailable".into()),
        4 | 5 => Ok(Up::with("MQTT, login required")),
        rc => Ok(Up::with(format!("MQTT, refused ({rc})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_redis_replies() {
        assert_eq!(redis_reply("+PONG").unwrap().detail.as_deref(), Some("PONG"));
        assert!(redis_reply("-NOAUTH Authentication required.").is_ok());
        assert!(redis_reply("-LOADING Redis is loading the dataset in memory").is_err());
        assert!(redis_reply("HTTP/1.1 400 Bad Request").is_err());
    }

    #[test]
    fn reads_mysql_greetings() {
        let mut hs = vec![10u8];
        hs.extend_from_slice(b"8.0.36\0rest");
        assert_eq!(mysql_greeting(&hs).unwrap().detail.as_deref(), Some("MySQL 8.0.36"));
        let mut err = vec![0xFF, 0x6A, 0x04];
        err.extend_from_slice(b"Host 'x' is not allowed to connect to this MySQL server");
        assert!(mysql_greeting(&err).unwrap().detail.unwrap().starts_with("MySQL 1130"));
        let busy = [0xFF, 0x10, 0x04, b'T', b'o', b'o'];
        assert!(mysql_greeting(&busy).is_err());
    }

    #[test]
    fn builds_a_valid_mqtt_connect() {
        let p = mqtt_connect();
        assert_eq!(p[0], 0x10);
        assert_eq!(p[1] as usize, p.len() - 2);
        assert_eq!(&p[2..9], &[0, 4, b'M', b'Q', b'T', b'T', 4]);
    }
}
