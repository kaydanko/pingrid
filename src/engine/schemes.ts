/**
 * Every address scheme Pingrid can check, and what each one means.
 *
 * The native apps check all of them (src-tauri/src/probe). The browser can only
 * reach http(s) and ws(s) itself; the rest need the optional proxy, and ping
 * cannot go through it (Node has no unprivileged ICMP).
 */

/** How a certificate is reached: on connect, after a STARTTLS-style upgrade, or not at all. */
export type TlsMode = 'implicit' | 'starttls' | 'none';

export interface SchemeInfo {
  /** Port used when the address has none; null = the address must name one (or has no port at all). */
  port: number | null;
  tls: TlsMode;
  /** The address must carry an explicit port. */
  needsPort?: boolean;
  /** No port at all (ping). */
  noPort?: boolean;
  /** Can the browser check it without the proxy? */
  browser: boolean;
  /** Can the proxy check it? */
  proxy: boolean;
}

export const SCHEMES: Record<string, SchemeInfo> = {
  http: { port: 80, tls: 'none', browser: true, proxy: true },
  https: { port: 443, tls: 'implicit', browser: true, proxy: true },
  ws: { port: 80, tls: 'none', browser: true, proxy: false },
  wss: { port: 443, tls: 'implicit', browser: true, proxy: false },
  tcp: { port: null, tls: 'none', needsPort: true, browser: false, proxy: true },
  tls: { port: null, tls: 'implicit', needsPort: true, browser: false, proxy: true },
  ping: { port: null, tls: 'none', noPort: true, browser: false, proxy: false },
  dns: { port: 53, tls: 'none', browser: false, proxy: true },
  ntp: { port: 123, tls: 'none', browser: false, proxy: true },
  ssh: { port: 22, tls: 'none', browser: false, proxy: true },
  smtp: { port: 25, tls: 'starttls', browser: false, proxy: true },
  smtps: { port: 465, tls: 'implicit', browser: false, proxy: true },
  imap: { port: 143, tls: 'starttls', browser: false, proxy: true },
  imaps: { port: 993, tls: 'implicit', browser: false, proxy: true },
  pop3: { port: 110, tls: 'starttls', browser: false, proxy: true },
  pop3s: { port: 995, tls: 'implicit', browser: false, proxy: true },
  ftp: { port: 21, tls: 'starttls', browser: false, proxy: true },
  ftps: { port: 990, tls: 'implicit', browser: false, proxy: true },
  redis: { port: 6379, tls: 'none', browser: false, proxy: true },
  rediss: { port: 6380, tls: 'implicit', browser: false, proxy: true },
  postgres: { port: 5432, tls: 'starttls', browser: false, proxy: true },
  postgresql: { port: 5432, tls: 'starttls', browser: false, proxy: true },
  mysql: { port: 3306, tls: 'starttls', browser: false, proxy: true },
  mqtt: { port: 1883, tls: 'none', browser: false, proxy: true },
  mqtts: { port: 8883, tls: 'implicit', browser: false, proxy: true },
};

export function schemeOf(url: string): string {
  const m = /^([a-z][a-z0-9+.-]*):/i.exec(url.trim());
  return m ? m[1].toLowerCase() : '';
}

export const schemeInfo = (url: string): SchemeInfo | undefined => SCHEMES[schemeOf(url)];

/** http(s) and ws(s): addresses that have a web origin (favicon, browser checks). */
export const isWebScheme = (url: string) => /^(https?|wss?):/i.test(url.trim());

/** The server presents a certificate here, directly or after an upgrade. */
export const hasTls = (url: string) => (schemeInfo(url)?.tls ?? 'none') !== 'none';

export const isWebSocket = (url: string) => /^wss?:\/\//i.test(url.trim());

/** Host and port the check connects to (port 0 for ping). Throws on a bad URL. */
export function endpointOf(url: string): { host: string; port: number } {
  const u = new URL(url);
  const info = SCHEMES[u.protocol.slice(0, -1)];
  const port = u.port ? Number(u.port) : (info?.port ?? 0);
  return { host: u.hostname.replace(/^\[|\]$/g, ''), port };
}

/** What the address is about, for a default name: the queried name for dns://server/name, else the host. */
export function subjectOf(url: string): string {
  const u = new URL(url);
  const qname = u.protocol === 'dns:' ? decodeURIComponent(u.pathname.replace(/^\/+|\/+$/g, '')) : '';
  return (qname || u.hostname).replace(/^\[|\]$/g, '');
}

/**
 * Checks a parsed URL against its scheme's rules. Returns an error key for the
 * editor, or null when the address is usable.
 */
export function addressProblem(u: URL): 'scheme' | 'host' | 'port' | 'dnsName' | null {
  const name = u.protocol.slice(0, -1);
  const info = SCHEMES[name];
  if (!info) return 'scheme';
  if (name === 'dns') {
    // dns://example.com (system resolver) or dns://1.1.1.1/example.com
    const qname = u.pathname.replace(/^\/+|\/+$/g, '');
    if (!u.hostname && !qname) return 'dnsName';
    return null;
  }
  if (!u.hostname) return 'host';
  if (info.needsPort && !u.port) return 'port';
  return null;
}
