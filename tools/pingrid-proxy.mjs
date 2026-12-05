#!/usr/bin/env node
/**
 * Pingrid web proxy: optional helper for the browser/PWA build.
 *
 * Browsers cannot read TLS certificates and CORS hides HTTP status codes, so
 * the PWA alone only knows "reachable or not". Run this on any machine you
 * trust and set its URL in Settings → General → CORS / SSL proxy.
 *
 *   node tools/pingrid-proxy.mjs                    # http://127.0.0.1:8787
 *   PORT=9000 HOST=0.0.0.0 PINGRID_ALLOW_ORIGIN=https://pingrid.example.com \
 *     PINGRID_PROXY_HOSTS=nas.local:9000 node tools/pingrid-proxy.mjs
 *
 * Two guards keep other websites out:
 *   - Host: only 127.0.0.1 / localhost / [::1] on PORT, plus PINGRID_PROXY_HOSTS.
 *     This stops DNS rebinding, where a hostile site re-points its own name
 *     at this machine to talk to the proxy as if it were same-origin.
 *   - Origin: /check and /tls answer only pages from PINGRID_ALLOW_ORIGIN.
 *
 * Endpoints (GET):
 *   /check?url=<url>&timeout=<ms>  -> { ok, status?, latencyMs, error?, detail? }
 *   /tls?url=<url>                 -> SslInfo (same shape as the Rust command);
 *                                     smtp/imap/pop3/ftp/postgres/mysql are upgraded with STARTTLS first
 *   /tls?host=<host>&port=<port>   -> SslInfo, for older Pingrid versions
 *
 * Besides http(s), /check speaks tcp, tls, dns, ntp, ssh, smtp(s), imap(s),
 * pop3(s), ftp(s), redis(s), postgres, mysql and mqtt(s), like the native app
 * (src-tauri/src/probe). Ping needs privileges Node does not have.
 *
 * Zero dependencies, Node 18+.
 */
import http from 'node:http';
import tls from 'node:tls';
import net from 'node:net';
import dgram from 'node:dgram';
import { Resolver } from 'node:dns/promises';
import { randomBytes } from 'node:crypto';

const PORT = Number(process.env.PORT || 8787);
const HOST = process.env.HOST || '127.0.0.1';
// Only these page origins may read results. "*" allows any site you visit to
// use this proxy to probe hosts reachable from this machine: avoid it.
const ALLOW = (process.env.PINGRID_ALLOW_ORIGIN || 'http://localhost:4173,http://localhost:5173,http://localhost:1420')
  .split(',')
  .map((s) => s.trim())
  .filter(Boolean);

const HOSTS = new Set(
  [`127.0.0.1:${PORT}`, `localhost:${PORT}`, `[::1]:${PORT}`, ...(process.env.PINGRID_PROXY_HOSTS || '').split(',')]
    .map((h) => h.trim().toLowerCase())
    .filter(Boolean),
);

const hostAllowed = (host) => !!host && HOSTS.has(host.toLowerCase());
const originAllowed = (origin) => ALLOW.includes('*') || (!!origin && ALLOW.includes(origin));

function json(res, status, body, origin) {
  const headers = { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', Vary: 'Origin' };
  if (origin && (ALLOW.includes('*') || ALLOW.includes(origin))) headers['Access-Control-Allow-Origin'] = ALLOW.includes('*') ? '*' : origin;
  res.writeHead(status, headers);
  res.end(JSON.stringify(body));
}

async function check(url, timeoutMs) {
  const u0 = new URL(url);
  const scheme = u0.protocol.slice(0, -1);
  if (scheme !== 'http' && scheme !== 'https') return probe(u0, scheme, timeoutMs);
  const t0 = performance.now();
  try {
    const u = u0;
    const res = await fetch(u, {
      redirect: 'follow',
      cache: 'no-store',
      headers: { 'User-Agent': 'Pingrid-proxy/0.1 (uptime monitor)' },
      signal: AbortSignal.timeout(timeoutMs),
    });
    const latencyMs = Math.round(performance.now() - t0);
    res.body?.cancel().catch(() => {});
    return { ok: res.status < 400, status: res.status, latencyMs, ...(res.status >= 400 ? { error: `HTTP ${res.status}` } : {}) };
  } catch (e) {
    const cause = e?.cause?.code || e?.cause?.message;
    const error = e?.name === 'TimeoutError' ? 'timeout' : [e?.message, cause].filter(Boolean).join(': ');
    return { ok: false, latencyMs: Math.round(performance.now() - t0), error };
  }
}

/** `socket`, when given, is a plain connection already upgraded with STARTTLS. */
function inspectTls(host, port, timeoutMs, socket) {
  return new Promise((resolve, reject) => {
    const opts = { servername: net.isIP(host) ? undefined : host, rejectUnauthorized: false, timeout: timeoutMs };
    const sock = tls.connect(socket ? { ...opts, socket } : { ...opts, host, port }, () => {
      const c = sock.getPeerCertificate(false);
      if (!c || !c.valid_to) {
        sock.destroy();
        return reject(new Error('server sent no certificate'));
      }
      const pick = (v) => (Array.isArray(v) ? v[0] : v);
      const sans = String(c.subjectaltname || '')
        .split(',')
        .map((s) => s.trim())
        .filter((s) => s.startsWith('DNS:'))
        .map((s) => s.slice(4));
      resolve({
        notBefore: Date.parse(c.valid_from),
        notAfter: Date.parse(c.valid_to),
        issuer: pick(c.issuer?.CN) || pick(c.issuer?.O) || 'unknown',
        issuerOrg: pick(c.issuer?.O) || null,
        subject: pick(c.subject?.CN) || '',
        sans: sans.slice(0, 50),
        serial: c.serialNumber,
        chainValid: sock.authorized,
        validationError: sock.authorized ? null : String(sock.authorizationError || 'not trusted'),
        protocol: sock.getProtocol(),
      });
      sock.end();
    });
    sock.on('timeout', () => {
      sock.destroy();
      reject(new Error('TLS handshake timeout'));
    });
    sock.on('error', (e) => reject(new Error(`TLS handshake failed: ${e.message}`)));
  });
}

// ---- Non-HTTP checks: the same rules as src-tauri/src/probe ----

const PORTS = {
  tcp: null, tls: null, dns: 53, ntp: 123, ssh: 22, smtp: 25, smtps: 465, imap: 143, imaps: 993,
  pop3: 110, pop3s: 995, ftp: 21, ftps: 990, redis: 6379, rediss: 6380, postgres: 5432,
  postgresql: 5432, mysql: 3306, mqtt: 1883, mqtts: 8883,
};
const IMPLICIT_TLS = new Set(['tls', 'smtps', 'imaps', 'pop3s', 'ftps', 'rediss', 'mqtts', 'https', 'wss']);
const STARTTLS = new Set(['smtp', 'imap', 'pop3', 'ftp', 'postgres', 'postgresql', 'mysql']);
const tidy = (s) => {
  const line = String(s).replace(/[\x00-\x1f\x7f]/g, '').trim();
  return line.length > 80 ? line.slice(0, 79) + '…' : line;
};

function endpoint(u, scheme) {
  const host = u.hostname.replace(/^\[|\]$/g, '');
  if (!host) throw new Error('no host in address');
  const port = u.port ? Number(u.port) : PORTS[scheme];
  if (!port) throw new Error(`${scheme}:// needs a port`);
  return { host, port };
}

/** Byte reader over a socket: lines, exact lengths, SMTP-style replies. */
class Reader {
  constructor(sock) {
    this.sock = sock;
    this.buf = Buffer.alloc(0);
    this.waiters = [];
    this.err = null;
    sock.on('data', (d) => {
      this.buf = Buffer.concat([this.buf, d]);
      this.wake();
    });
    const fail = (e) => {
      this.err = e || new Error('connection closed without an answer');
      this.wake();
    };
    sock.on('error', fail);
    sock.on('end', () => fail(null));
    sock.on('close', () => fail(null));
  }
  wake() {
    const w = this.waiters;
    this.waiters = [];
    w.forEach((f) => f());
  }
  async need(test) {
    for (;;) {
      const r = test();
      if (r !== undefined) return r;
      if (this.err) throw this.err;
      if (this.buf.length > 16384) throw new Error('answer too long');
      await new Promise((res) => this.waiters.push(res));
    }
  }
  line() {
    return this.need(() => {
      const i = this.buf.indexOf(10);
      if (i < 0) return undefined;
      const l = this.buf.subarray(0, i).toString('latin1').replace(/\r$/, '');
      this.buf = this.buf.subarray(i + 1);
      return l;
    });
  }
  exact(n) {
    return this.need(() => {
      if (this.buf.length < n) return undefined;
      const out = this.buf.subarray(0, n);
      this.buf = this.buf.subarray(n);
      return out;
    });
  }
  /** RFC 959 4.2 / RFC 5321 4.2: "NNN-" opens a reply that ends at a line starting "NNN "; lines between may be any text. */
  async reply() {
    const first = await this.line();
    if (!/^\d{3}/.test(first)) throw new Error(`unexpected answer: ${tidy(first)}`);
    const code = Number(first.slice(0, 3));
    const lines = [first];
    if (first[3] === '-') {
      for (;;) {
        const l = await this.line();
        lines.push(l);
        if (l.startsWith(`${first.slice(0, 3)} `) || l === first.slice(0, 3)) break;
        if (lines.length > 100) throw new Error('answer too long');
      }
    }
    return { code, lines };
  }
  send(data) {
    this.sock.write(data);
  }
}

/** Everything one request opens, closed together when it ends or times out, even if it opens late. */
function scope() {
  const closers = new Set();
  let ended = false;
  return {
    track(close) {
      if (ended) close();
      else closers.add(close);
    },
    end() {
      ended = true;
      for (const close of closers) {
        try {
          close();
        } catch {}
      }
      closers.clear();
    },
  };
}

function withTimeout(promise, ms) {
  let timer;
  return Promise.race([promise, new Promise((_, rej) => (timer = setTimeout(() => rej(new Error('timeout')), ms)))]).finally(() =>
    clearTimeout(timer),
  );
}

function connectPlain(host, port, track) {
  return new Promise((resolve, reject) => {
    const s = net.connect({ host, port });
    track(() => s.destroy());
    s.setNoDelay(true);
    s.once('connect', () => resolve(s));
    s.once('error', (e) => reject(new Error(`connect failed: ${e.message}`)));
  });
}

function upgradeTls(host, socket, strict, track) {
  return new Promise((resolve, reject) => {
    const s = tls.connect({ socket, servername: net.isIP(host) ? undefined : host, rejectUnauthorized: strict }, () => resolve(s));
    track(() => s.destroy());
    s.once('error', (e) => reject(new Error(`TLS: ${e.message}`)));
  });
}

async function connect(host, port, implicitTls, track) {
  const s = await connectPlain(host, port, track);
  return implicitTls ? upgradeTls(host, s, true, track) : s;
}

const PG_SSL_REQUEST = Buffer.from([0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f]);

async function mysqlPacket(r) {
  const h = await r.exact(4);
  return r.exact(h[0] | (h[1] << 8) | (h[2] << 16));
}

function mqttConnect() {
  const id = Buffer.from('pingrid-' + randomBytes(4).toString('hex'));
  const body = Buffer.concat([Buffer.from([0, 4, 77, 81, 84, 84, 4, 2, 0, 10, 0, id.length]), id]);
  return Buffer.concat([Buffer.from([0x10, body.length]), body]);
}

/** Returns a detail string when the service answered as itself; throws otherwise. */
async function greet(scheme, r) {
  switch (scheme) {
    case 'tcp':
    case 'tls':
      return undefined;
    case 'ssh':
      for (let i = 0; i < 10; i++) {
        const l = await r.line();
        if (l.startsWith('SSH-')) return tidy(l);
      }
      throw new Error('no SSH banner');
    case 'smtp':
    case 'smtps':
    case 'ftp':
    case 'ftps': {
      const { code, lines } = await r.reply();
      const text = tidy(lines[0].slice(4));
      if (code !== 220) throw new Error(`${scheme.startsWith('smtp') ? 'SMTP' : 'FTP'} ${code}: ${text}`);
      r.send('QUIT\r\n');
      return text;
    }
    case 'imap':
    case 'imaps': {
      const l = await r.line();
      if (!l.startsWith('* OK') && !l.startsWith('* PREAUTH')) throw new Error(`IMAP: ${tidy(l)}`);
      r.send('a1 LOGOUT\r\n');
      return tidy(l.slice(2));
    }
    case 'pop3':
    case 'pop3s': {
      const l = await r.line();
      if (!l.startsWith('+OK')) throw new Error(`POP3: ${tidy(l)}`);
      r.send('QUIT\r\n');
      return tidy(l);
    }
    case 'redis':
    case 'rediss': {
      r.send('PING\r\n');
      const l = await r.line();
      r.send('QUIT\r\n');
      if (l.startsWith('+PONG')) return 'PONG';
      if (l.startsWith('-')) {
        if (/^-(LOADING|MASTERDOWN|BUSY)/.test(l)) throw new Error(`Redis: ${tidy(l.slice(1))}`);
        return tidy(l.slice(1));
      }
      throw new Error(`not a Redis answer: ${tidy(l)}`);
    }
    case 'postgres':
    case 'postgresql': {
      r.send(PG_SSL_REQUEST);
      const b = (await r.exact(1))[0];
      if (b === 0x53) return 'PostgreSQL, TLS available';
      if (b === 0x4e) return 'PostgreSQL, no TLS';
      throw new Error('not a PostgreSQL answer');
    }
    case 'mysql': {
      const p = await mysqlPacket(r);
      if (p[0] === 10) return `MySQL ${tidy(p.subarray(1, p.indexOf(0, 1)).toString('latin1'))}`;
      if (p[0] === 0xff && p.length >= 3) {
        const code = p[1] | (p[2] << 8);
        let msg = p.subarray(3);
        if (msg[0] === 0x23 && msg.length >= 6) msg = msg.subarray(6);
        const text = `MySQL ${code}: ${tidy(msg.toString('latin1'))}`;
        if (code === 1040 || code === 1203) throw new Error(text);
        return text;
      }
      throw new Error('not a MySQL answer');
    }
    case 'mqtt':
    case 'mqtts': {
      r.send(mqttConnect());
      const a = await r.exact(4);
      if (a[0] !== 0x20 || a[1] !== 2) throw new Error('not an MQTT answer');
      if (a[3] === 0) {
        r.send(Buffer.from([0xe0, 0]));
        return 'MQTT, connected';
      }
      if (a[3] === 3) throw new Error('MQTT: server unavailable');
      return a[3] === 4 || a[3] === 5 ? 'MQTT, login required' : `MQTT, refused (${a[3]})`;
    }
    default:
      throw new Error(`no check for ${scheme}://`);
  }
}

/** Names compare without case or trailing dot, addresses by value, MX also by host alone. */
function sameAnswer(value, want) {
  const norm = (x) => x.trim().replace(/\.$/, '').toLowerCase();
  const ip = (x) => (net.isIP(x) ? new URL(`http://${net.isIPv6(x) ? `[${x}]` : x}`).hostname : null);
  if (ip(value) && ip(want)) return ip(value) === ip(want);
  const v = norm(value);
  const w = norm(want);
  return v === w || (/^\d+ /.test(v) && v.slice(v.indexOf(' ') + 1) === w);
}

/** dns://example.com (system resolver) or dns://1.1.1.1/example.com?type=MX&expect=... */
async function dnsProbe(u, track) {
  const path = decodeURIComponent(u.pathname.replace(/^\/+|\/+$/g, ''));
  const server = path ? u.hostname.replace(/^\[|\]$/g, '') : '';
  const name = path || u.hostname;
  const type = (u.searchParams.get('type') || 'A').toUpperCase();
  const expect = u.searchParams.get('expect');
  const r = new Resolver({ timeout: 5000, tries: 1 });
  track(() => r.cancel());
  if (server) r.setServers([u.port ? `${net.isIPv6(server) ? `[${server}]` : server}:${u.port}` : server]);
  const raw = await r.resolve(name, type);
  const values = raw.map((v) =>
    typeof v === 'string' ? v : Array.isArray(v) ? v.join('') : 'exchange' in v ? `${v.priority} ${v.exchange || '.'}` : JSON.stringify(v),
  );
  if (!values.length) throw new Error(`no ${type} record for ${name}`);
  if (expect && !values.some((v) => sameAnswer(v, expect))) {
    throw new Error(`${type} is ${values.slice(0, 3).join(', ')}, expected ${expect}`);
  }
  return tidy(`${type} ${values.slice(0, 3).join(', ')}`);
}

function ntpProbe(u, track) {
  const { host, port } = endpoint(u, 'ntp');
  return new Promise((resolve, reject) => {
    const sock = dgram.createSocket(net.isIPv6(host) ? 'udp6' : 'udp4');
    track(() => sock.close());
    const req = Buffer.alloc(48);
    req[0] = 0x23;
    randomBytes(8).copy(req, 40);
    sock.on('message', (m) => {
      if (m.length < 48 || !m.subarray(24, 32).equals(req.subarray(40, 48))) return;
      sock.close();
      const li = m[0] >> 6;
      const mode = m[0] & 7;
      const stratum = m[1];
      if (mode !== 4) return reject(new Error('not an NTP server answer'));
      if (stratum === 0) return reject(new Error(`NTP refused (${m.subarray(12, 16).toString('latin1').replace(/[^A-Za-z0-9]/g, '')})`));
      if (li === 3 || stratum > 15) return reject(new Error(`NTP server not synchronised (stratum ${stratum})`));
      resolve(`stratum ${stratum}`);
    });
    sock.on('error', (e) => {
      sock.close();
      reject(new Error(`no answer: ${e.message}`));
    });
    sock.send(req, port, host);
  });
}

async function probe(u, scheme, timeoutMs) {
  const t0 = performance.now();
  const sc = scope();
  try {
    const work = (async () => {
      if (scheme === 'dns') return dnsProbe(u, sc.track);
      if (scheme === 'ntp') return ntpProbe(u, sc.track);
      if (!(scheme in PORTS)) throw new Error(`unsupported scheme ${scheme}://`);
      const { host, port } = endpoint(u, scheme);
      const sock = await connect(host, port, IMPLICIT_TLS.has(scheme), sc.track);
      return greet(scheme, new Reader(sock));
    })();
    const detail = await withTimeout(work, timeoutMs);
    return { ok: true, latencyMs: Math.round(performance.now() - t0), ...(detail ? { detail } : {}) };
  } catch (e) {
    return { ok: false, latencyMs: Math.round(performance.now() - t0), error: e instanceof Error ? e.message : String(e) };
  } finally {
    sc.end();
  }
}

/** Plain-text upgrade before TLS, as in src-tauri/src/probe/starttls.rs. */
async function startTls(scheme, r) {
  const noTls = (p) => new Error(`${p} server offers no TLS`);
  switch (scheme) {
    case 'smtp': {
      if ((await r.reply()).code !== 220) throw new Error('SMTP not ready');
      r.send('EHLO pingrid.invalid\r\n');
      const { code, lines } = await r.reply();
      if (code !== 250) throw new Error(`SMTP EHLO ${code}`);
      if (!lines.some((l) => l.slice(4).trim().toUpperCase() === 'STARTTLS')) throw noTls('SMTP');
      r.send('STARTTLS\r\n');
      if ((await r.reply()).code !== 220) throw noTls('SMTP');
      return;
    }
    case 'imap': {
      if (!(await r.line()).startsWith('* OK')) throw new Error('IMAP not ready');
      r.send('a1 STARTTLS\r\n');
      for (let i = 0; i < 20; i++) {
        const l = await r.line();
        if (l.startsWith('a1 ')) {
          if (l.startsWith('a1 OK')) return;
          throw noTls('IMAP');
        }
      }
      throw new Error('IMAP: no answer to STARTTLS');
    }
    case 'pop3':
      if (!(await r.line()).startsWith('+OK')) throw new Error('POP3 not ready');
      r.send('STLS\r\n');
      if (!(await r.line()).startsWith('+OK')) throw noTls('POP3');
      return;
    case 'ftp':
      if ((await r.reply()).code !== 220) throw new Error('FTP not ready');
      r.send('AUTH TLS\r\n');
      if ((await r.reply()).code !== 234) throw noTls('FTP');
      return;
    case 'postgres':
    case 'postgresql': {
      r.send(PG_SSL_REQUEST);
      const b = (await r.exact(1))[0];
      if (b !== 0x53) throw noTls('PostgreSQL');
      return;
    }
    case 'mysql': {
      const hs = await mysqlPacket(r);
      if (hs[0] !== 10) throw new Error('MySQL refused the connection');
      const at = hs.indexOf(0, 1) + 1 + 4 + 8 + 1;
      if (!((hs[at] | (hs[at + 1] << 8)) & 0x0800)) throw noTls('MySQL');
      const p = Buffer.alloc(36);
      p[0] = 32;
      p[3] = 1;
      p.writeUInt32LE(0x0001 | 0x0200 | 0x0800 | 0x8000, 4);
      p.writeUInt32LE(0x01000000, 8);
      p[12] = 33;
      r.send(p);
      return;
    }
    default:
      throw new Error(`no TLS upgrade for ${scheme}://`);
  }
}

/** Opens a socket ready for the TLS handshake, upgrading first where the protocol needs it. */
async function tlsSocketFor(urlStr, track) {
  const u = new URL(urlStr);
  const scheme = u.protocol.slice(0, -1);
  const port = u.port ? Number(u.port) : scheme === 'https' || scheme === 'wss' ? 443 : PORTS[scheme];
  const host = u.hostname.replace(/^\[|\]$/g, '');
  if (!port) throw new Error(`${scheme}:// needs a port`);
  if (!IMPLICIT_TLS.has(scheme) && !STARTTLS.has(scheme)) throw new Error(`${scheme}:// has no certificate`);
  const sock = await connectPlain(host, port, track);
  if (STARTTLS.has(scheme)) {
    const r = new Reader(sock);
    await startTls(scheme, r);
    sock.removeAllListeners('data');
    sock.removeAllListeners('end');
    sock.removeAllListeners('close');
    sock.removeAllListeners('error');
  }
  return { host, port, sock };
}

http
  .createServer(async (req, res) => {
    const origin = req.headers.origin;
    if (!hostAllowed(req.headers.host)) return json(res, 403, { error: 'host not allowed' });
    if (req.method === 'OPTIONS') return json(res, 204, {}, origin);
    if (req.method !== 'GET') return json(res, 405, { error: 'GET only' }, origin);
    const u = new URL(req.url, 'http://proxy');
    const timeout = Math.min(60000, Math.max(1000, Number(u.searchParams.get('timeout')) || 10000));
    // Probing endpoints need a known page origin; a missing Origin is refused too.
    if ((u.pathname === '/check' || u.pathname === '/tls') && !originAllowed(origin)) {
      return json(res, 403, { error: 'origin not allowed' }, origin);
    }
    try {
      if (u.pathname === '/check') {
        const target = u.searchParams.get('url');
        if (!target) return json(res, 400, { error: 'url required' }, origin);
        return json(res, 200, await check(target, timeout), origin);
      }
      if (u.pathname === '/tls') {
        const target = u.searchParams.get('url');
        if (target) {
          const sc = scope();
          try {
            const { host, port, sock } = await withTimeout(tlsSocketFor(target, sc.track), timeout);
            return json(res, 200, await inspectTls(host, port, timeout, sock), origin);
          } finally {
            sc.end(); // also on a failed upgrade or a timeout, and for a socket that opens later
          }
        }
        const host = u.searchParams.get('host');
        const port = Number(u.searchParams.get('port') || 443);
        if (!host) return json(res, 400, { error: 'host required' }, origin);
        return json(res, 200, await inspectTls(host, port, timeout), origin);
      }
      if (u.pathname === '/') return json(res, 200, { app: 'pingrid-proxy', ok: true }, origin);
      return json(res, 404, { error: 'not found' }, origin);
    } catch (e) {
      return json(res, 502, { error: e instanceof Error ? e.message : String(e) }, origin);
    }
  })
  .listen(PORT, HOST, () => {
    console.log(`pingrid-proxy listening on http://${HOST}:${PORT}  (origins: ${ALLOW.join(', ')}; hosts: ${[...HOSTS].join(', ')})`);
  });
