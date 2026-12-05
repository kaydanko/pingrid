# Pingrid

**Local-first uptime & SSL wallboard.** Part of the Syntrope family: single-purpose tools, no accounts, no cloud, no telemetry.

Pingrid checks your sites and APIs, and also mail servers, databases, SSH, MQTT brokers, DNS, NTP and ping targets. It reads TLS certificates directly (mail and database certificates too), and fills any screen with an equal-tile status board, from an Android phone in portrait to a 4K monitor on the wall. It alerts you via OS notifications, Telegram, or a webhook when something goes down, comes back, or a certificate is about to expire.

**Try it in your browser: [pingrid.syntrope.app](https://pingrid.syntrope.app).** Nothing to install, no account: your list and settings stay in that browser. The browser version sees whether a site answers; the [native apps](#download) also read certificates and keep checking while the window is hidden.

One codebase, three targets:

| Target | Shell | Storage | HTTP / WebSocket check | Other protocols | Certificates |
|---|---|---|---|---|---|
| macOS / Windows / Linux | Tauri v2 | SQLite (`tauri-plugin-sql`) | Rust `reqwest` / handshake over `tokio-rustls` | Rust, `tokio` sockets | Rust `rustls` handshake + `x509-parser` |
| Android | Tauri v2 | SQLite | Rust `reqwest` | Rust | Rust `rustls` |
| Browser / PWA | none | IndexedDB (localStorage fallback) | `fetch` (no-cors) / `WebSocket` | via optional proxy, no ping | via optional proxy |

---

## Download

Ready builds are on the [**Releases**](https://github.com/kaydanko/pingrid/releases/latest) page. Current version: [**0.2.0**](https://github.com/kaydanko/pingrid/releases/tag/v0.2.0).

| Platform | Download |
|---|---|
| **macOS** (Apple Silicon) | [Pingrid_0.2.0_aarch64_macOS.app.zip](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_aarch64_macOS.app.zip) · [.dmg](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_aarch64.dmg) |
| **Windows** x64 | [Installer (.exe)](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_x64-setup.exe) · [MSI](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_x64_en-US.msi) |
| **Linux** x86_64 | [.deb](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_amd64.deb) (Debian, Ubuntu) · [.rpm](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid-0.2.0-1.x86_64.rpm) (Fedora, RHEL) · [.AppImage](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_amd64.AppImage) (any distro) |
| **Linux** arm64 | [.deb](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_arm64.deb) · [.rpm](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid-0.2.0-1.aarch64.rpm) · [.AppImage](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_aarch64.AppImage) |
| **Android** (arm64, armv7) | [Pingrid_0.2.0_android_arm64-armv7.apk](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_android_arm64-armv7.apk) |
| **Web / PWA** | Open [**pingrid.syntrope.app**](https://pingrid.syntrope.app) (install it from the browser menu as an app), or host it yourself: [Pingrid_0.2.0_web-pwa.zip](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/Pingrid_0.2.0_web-pwa.zip) |

Checksums: [SHA256SUMS.txt](https://github.com/kaydanko/pingrid/releases/download/v0.2.0/SHA256SUMS.txt). Put it next to the files you downloaded and run `shasum -a 256 -c --ignore-missing SHA256SUMS.txt` (macOS) or `sha256sum -c --ignore-missing SHA256SUMS.txt` (Linux).

The builds are not code-signed yet, so the first launch needs one extra step:

- **macOS:** move Pingrid to Applications and open it once; then in **System Settings → Privacy & Security** choose **Open Anyway**.
- **Windows:** if SmartScreen says "Windows protected your PC", choose **More info → Run anyway**.
- **Android:** allow installing apps from your browser or file manager when Android asks. The APK is signed with a development key, so a later store build will need a reinstall.

---

## Build from source

### Prerequisites

- Node.js 20+ and npm
- Rust 1.77+ (`rustup`), only for native builds
- Platform deps for Tauri: see <https://v2.tauri.app/start/prerequisites/>
  - macOS: Xcode Command Line Tools
  - Windows: WebView2 (preinstalled on Windows 11) + MSVC build tools
  - Linux: `libwebkit2gtk-4.1-dev build-essential libssl-dev libayatana-appindicator3-dev librsvg2-dev`

```bash
npm install
```

The Tauri CLI is a dev dependency, so `npm run tauri …` works without `cargo install tauri-cli`. If you prefer `cargo tauri build`, install it once with `cargo install tauri-cli --version "^2"`.

### Web / PWA

```bash
npm run dev          # http://localhost:1420
npm run build        # type-check + production build into dist/
npm run preview      # serve dist/ on http://localhost:4173
```

`dist/` is a static site. Host it anywhere (any static host, an nginx folder, a NAS). The service worker caches the app shell so it opens offline, and it can be installed as a PWA from the browser menu.

The public copy at [pingrid.syntrope.app](https://pingrid.syntrope.app) is this `dist/` served as Cloudflare Workers static assets: no server code runs and nothing is stored, every check happens in the visitor's browser. Configuration: `deploy/cloudflare/wrangler.jsonc`. To publish a new version:

```bash
npm run build
npx wrangler deploy -c deploy/cloudflare/wrangler.jsonc
```

### Desktop (macOS / Windows / Linux)

```bash
npm run tauri:dev    # native window with hot reload
npm run tauri:build  # installers in src-tauri/target/release/bundle/
```

Tauri builds installers for the OS it runs on. Each platform has a ready path:

| Platform | How | Output |
|---|---|---|
| **macOS** | `npm run tauri build -- --bundles app` (add `dmg` for a disk image) | `Pingrid.app` |
| **Windows** | GitHub Actions: `.github/workflows/windows.yml`. Run it from the Actions tab or push a `v*` tag; it builds on `windows-latest`, checks the app starts, and uploads both installers as the `pingrid-windows-x64` artifact. | `Pingrid_<v>_x64_en-US.msi`, `Pingrid_<v>_x64-setup.exe` |
| **Linux** | Any machine with Docker: `tools/docker/build-linux.sh amd64` (or `arm64`). Uses official `rust` + `node` Debian bookworm images. `tools/docker/smoke-linux.sh amd64` installs the `.deb` in a clean Debian and launches it on a virtual display. | `.deb`, `.rpm`, `.AppImage` in `artifacts/linux-<arch>/` |

The release profile uses `opt-level = "s"`, LTO, `panic = "abort"` and stripping, and the TLS stack uses the `ring` provider (no cmake/nasm). Sizes are in [Bundle size](#bundle-size).

None of the builds are code-signed yet: macOS Gatekeeper and Windows SmartScreen will warn on other machines until a Developer ID / Authenticode certificate is configured.

### Android

Requires Android Studio (SDK, NDK, its bundled JDK). The generated project is committed in `src-tauri/gen/android`.

```bash
export ANDROID_HOME=~/Library/Android/sdk
export NDK_HOME=$ANDROID_HOME/ndk/<version>
export JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"
rustup target add aarch64-linux-android armv7-linux-androideabi
npm run android:dev                                            # device or emulator
npx tauri android build --apk --target aarch64 --target armv7  # phones: arm64 + old 32-bit
```

The release APK comes out **unsigned** (`src-tauri/gen/android/app/build/outputs/apk/universal/release/`). For your own phone or an emulator, sign it with the Android debug key:

```bash
BT=$ANDROID_HOME/build-tools/36.0.0
$BT/zipalign -f -p 4 app-universal-release-unsigned.apk aligned.apk
$BT/apksigner sign --ks ~/.android/debug.keystore --ks-pass pass:android \
  --ks-key-alias androiddebugkey --key-pass pass:android --out Pingrid.apk aligned.apk
```

For Google Play or public downloads, create your own release keystore and keep it safe: every future update must be signed with the same key. The manifest already has `INTERNET` and, from the notification plugin, `POST_NOTIFICATIONS`.

---

## Using it

1. Start the app. The board is empty, with **+ Add resource** and **Load demo resources**.
2. Add an address: a web URL, or any [supported scheme](#what-can-be-checked) such as `ssh://host` or `dns://example.com`. A bare `example.com` becomes `https://example.com`. On addresses with a certificate Pingrid reads it as soon as you leave the field and suggests **Auto** or **Manual** renewal from the issuer (Let's Encrypt, ZeroSSL, Google Trust Services, Amazon → Auto).
3. Click any tile to edit it: give it its own check interval (the value marked with a dot is the default from Settings; choosing it makes the resource follow the default again), pause it, or delete it. Hover a tile for **Check now**. A tile with its own interval shows it next to the last-check time.
4. **Settings** (gear icon): default check interval (30 s, 1, 2 or 5 min, or any custom value from 10 s), timeout, language, theme, alert channels, SSL thresholds, import/export.

Ukrainian is the default language. Switch with the **УКР | ENG** control in the top bar (or Settings → General). Everything in the interface and in alert messages is translated; resource names you typed stay as they are.

### Supporting the project

The heart icon in the top bar (on phones: Settings → General → Support the project) opens a donation page. It links to a **monobank jar** when the interface is Ukrainian and to **Patreon** when it is English.

Set the links in `src/lib/donate.ts`, or at build time:

```bash
VITE_DONATE_MONOBANK_URL=https://send.monobank.ua/jar/XXXXXXXXXX \
VITE_DONATE_PATREON_URL=https://www.patreon.com/c/<name> \
npm run tauri:build
```

Only `https://send.monobank.ua/jar/…` and `https://(www.)patreon.com/…` (including `/c/<name>`) links are accepted; anything else leaves the button disabled. Native builds open them in the system browser through `tauri-plugin-opener`, whose permission is scoped to exactly those two hosts in `src-tauri/capabilities/default.json`.

### Tile states

| Look | Meaning |
|---|---|
| Neutral/emerald edge, `ONLINE` | Responding below HTTP 400 |
| Amber `RETRYING` | First check failed, confirming in 15 s |
| Amber edge | Certificate inside the warning window |
| Pulsing crimson, `OFFLINE`, live `Down for` counter | Two consecutive failed checks |
| Crimson edge, `SSL EXPIRED` | Certificate past `notAfter` |
| Dimmed, `PAUSED` | Checks paused |
| Grey, `NOT HERE` | This build cannot run the check: a non-web address in the browser without the proxy, ping in the browser, or ping on a system that forbids it. No alerts. |

The renewal badge shows **Auto** or **Manual**. A dashed border means Pingrid inferred it from the issuer and you have not set it yourself.

### Layout rules

- Tiles always split the space below the top bar equally. The layout engine (`computeGrid` in `src/engine/rules.ts`) tries every column count and picks the one closest to a 1.6:1 tile with the fewest empty cells.
- Minimum readable tile: **260 × 170 px**. When equal division would go below that, columns lock to the densest readable count and the board scrolls vertically, with row height chosen so a whole number of rows fits the screen.
- Type inside tiles scales with the tile (CSS container queries), so a 6×4 board on a 4K screen stays readable across a room.
- **Incidents first** (top bar toggle) moves offline, expired, and warning tiles to the top-left, with an animated reorder.
- **Keep the screen on** (eye icon in the top bar, or Settings → General) while resources are on the board. Desktop builds ask the OS directly through the Rust `keep_awake` command: an IOKit power assertion on macOS (visible in `pmset -g assertions`), `SetThreadExecutionState` on Windows, systemd-inhibit on Linux. WKWebView and WebKitGTK have no Screen Wake Lock API. Android and browsers use the Screen Wake Lock API.

---

## Monitoring & alert rules

- **Polling:** each resource is checked on its own interval if it has one (30 s, 1, 2 or 5 min, or a custom value from 10 s to 24 h, set in the resource editor), otherwise on the default from Settings → General (1 min out of the box). The scheduler arms one timer for the earliest due check and sleeps until then; due resources run oldest first, at most 6 in parallel. New or edited resources are checked right away. A check is a `GET` that follows redirects. Latency is time to response headers on a fresh connection (DNS + TCP + TLS included). HTTP status below 400 means online.
- **WebSocket endpoints** (`ws://`, `wss://`): the check opens the socket, completes the handshake and closes it with code 1000. Online means `101 Switching Protocols` with a valid `Sec-WebSocket-Accept`; any other answer (for example `400`, `426` or a page served with `200`) means the socket is not working. Latency is time to the `101`. Servers that only accept a named subprotocol answer `426` without one: put it in the resource's **Subprotocol** field (several separated by commas); it is sent as `Sec-WebSocket-Protocol`, and the server must pick one of them. When a server explains a refusal in a short text body, the tile shows that text. For `wss://` the certificate must be valid, and it is watched like an `https://` one. The browser version uses the browser's own `WebSocket`: it sees whether the socket opens but not why it failed, and it skips the proxy for this check.
- **Other protocols:** see [What can be checked](#what-can-be-checked). The tile shows what the server said (an SSH banner, `MySQL 8.4.3`, `stratum 2`, a resolved address) where an HTTP status would be.
- **Anti-flapping:** a failed check does not alert. Pingrid retries after **15 s**; only a second consecutive failure marks the resource `OFFLINE` and fires the alert. The outage start time is the first failure.
- **State transitions:** `ONLINE → OFFLINE` sends an alert. `OFFLINE → ONLINE` sends a recovery alert with the total downtime. Downtime survives app restarts.
- **SSL schedule:** certificates are re-read every 6 h, every 30 min inside the last 7 days (to catch renewals), and 10 min after an error. Threshold rules run on every check, plus a timer set for the exact `notAfter` moment.
- **SSL thresholds** (default 30/14/7/3/1 days, configurable):
  - each threshold fires once per certificate;
  - if several are crossed at once (you add a site with 5 days left), only the tightest one fires;
  - **at the moment of expiry** a critical alert fires;
  - a newer certificate on a resource you were warned about sends a "certificate renewed" message and resets the thresholds.
- **Auto-renewal resources:** warnings at or above the urgent limit (default 5 days) are skipped. Below 5 days you get one urgent "auto-renewal failed?" alert, because ACME clients renew around 30 days before expiry.

### What can be checked

A service counts as up when it answers in its own protocol, not when its port merely accepts a connection. Pingrid never logs in: a server that asks for a password has answered, so it is up. Latency is the time to that answer, from DNS through the greeting.

| Address | Up when | Default port | Certificate |
|---|---|---|---|
| `https://`, `http://` | HTTP status below 400 | 443 / 80 | `https` |
| `wss://`, `ws://` | `101 Switching Protocols` | 443 / 80 | `wss` |
| `tcp://host:port` | the port accepts a connection | none, required | no |
| `tls://host:port` | a TLS handshake with a valid certificate | none, required | yes |
| `ping://host` | an ICMP echo reply (3 tries, 1 s apart); latency is the round trip | | no |
| `dns://name` or `dns://server/name?type=A` | the name resolves; with `&expect=value`, one answer equals it | 53 | no |
| `ntp://host` | an SNTP answer from a synchronised server (stratum 1–15) | 123 (UDP) | no |
| `ssh://host` | an `SSH-` banner | 22 | no |
| `smtp://`, `smtps://` | greeting `220` | 25 / 465 | STARTTLS / yes |
| `imap://`, `imaps://` | `* OK` or `* PREAUTH` | 143 / 993 | STARTTLS / yes |
| `pop3://`, `pop3s://` | `+OK` | 110 / 995 | STARTTLS / yes |
| `ftp://`, `ftps://` | greeting `220` | 21 / 990 | `AUTH TLS` / yes |
| `redis://`, `rediss://` | `PING` gets `+PONG` or a password request; `LOADING`, `MASTERDOWN` and `BUSY` mean down | 6379 / 6380 | no / yes |
| `postgres://` (`postgresql://`) | an answer to `SSLRequest` | 5432 | if the server offers TLS |
| `mysql://` | a v10 handshake, or a refusal other than "too many connections" | 3306 | if the server offers TLS |
| `mqtt://`, `mqtts://` | a `CONNACK`; "server unavailable" (3) means down | 1883 / 8883 | no / yes |

- **DNS:** `dns://example.com` asks the device's own resolver, as every other app does. `dns://1.1.1.1/example.com` asks that server (an IP address, optional `:port`). `type` is `A` (default), `AAAA`, `CNAME`, `MX`, `NS` or `TXT`. `expect` compares names without case or the trailing dot and addresses by value; for MX it may be just the mail host. `NXDOMAIN`, `SERVFAIL` and an answer without that record type count as down. Types other than A and AAAA without a named server need the system's DNS server to be readable (`/etc/resolv.conf`, Windows adapter settings); on Android, name one.
- **Ping** needs no admin rights. macOS and Android always allow it; Windows uses the IP Helper API. Linux allows it only for groups in `net.ipv4.ping_group_range`: systemd sets that open, Debian 12 and a bare kernel do not. Where ping is forbidden the tile says so instead of reporting the host down; `sudo sysctl -w net.ipv4.ping_group_range="0 2147483647"` allows it.
- **Certificates** on STARTTLS addresses are read after the upgrade (`STARTTLS`, `STLS`, `AUTH TLS`, PostgreSQL `SSLRequest`, MySQL `CLIENT_SSL`) and get the same expiry alerts as `https`. A server that does not offer TLS there is reported as a certificate error, while its status check still passes.
- **In the browser** only web addresses can be checked. Everything else needs the [proxy](#browser-mode-and-the-optional-proxy), which handles all of the above except ping. Without it these tiles stay grey with `NOT HERE`.

### Delivery channels

All delivery happens on the device. There is no Pingrid server.

| Channel | Native (Tauri) | Browser |
|---|---|---|
| OS notification | `tauri-plugin-notification` | Notifications API (through the service worker on Android Chrome) |
| Sound | WebAudio two-tone chime, no audio files | same |
| Telegram | Rust `POST` to `api.telegram.org/bot<token>/sendMessage` | urlencoded `fetch` (CORS simple request) |
| Webhook | Rust `POST` JSON | `fetch` JSON; falls back to a `no-cors` `text/plain` POST when the endpoint refuses CORS (Slack) |

**Telegram setup:** create a bot with @BotFather, send it any message, then get your chat ID (for example from `https://api.telegram.org/bot<token>/getUpdates`). Paste both into Settings → Alerts and press **Send test**.

**Webhook payload** (one shape for Slack, Discord, and custom receivers):

```json
{
  "text": "🔴 Billing API is down — api.example.com is not responding. timeout",
  "content": "…same line, for Discord…",
  "source": "pingrid",
  "event": "down",
  "severity": "critical",
  "title": "Billing API is down",
  "message": "api.example.com is not responding. timeout",
  "resource": { "id": "…", "name": "Billing API", "url": "https://api.example.com/" },
  "at": "2026-11-26T09:58:00.000Z",
  "error": "timeout"
}
```

`event` is one of `down`, `up`, `ssl-warning`, `ssl-expired`, `ssl-autorenew-broken`, `ssl-renewed`, `test`. Optional fields: `downtimeMs`, `daysLeft`, `sslExpiresAt`.

---

## Browser mode and the optional proxy

A browser cannot read TLS certificates, and CORS hides HTTP status codes from cross-origin requests. Without help the PWA can only tell whether a host answered (a `no-cors` fetch) and how long it took. Tiles then show `SSL n/a`.

For full data in the browser, run the bundled zero-dependency proxy on a machine you trust:

```bash
node tools/pingrid-proxy.mjs
# pingrid-proxy listening on http://127.0.0.1:8787

# Hosted PWA on your own domain, proxy reachable on the LAN:
HOST=0.0.0.0 PORT=8787 PINGRID_ALLOW_ORIGIN=https://pingrid.example.com \
  PINGRID_PROXY_HOSTS=nas.local:8787 node tools/pingrid-proxy.mjs
```

Then set **Settings → General → CORS / SSL proxy URL** to `http://127.0.0.1:8787`. The field saves when you leave it or press Enter.

**With [pingrid.syntrope.app](https://pingrid.syntrope.app):** start the proxy with `PINGRID_ALLOW_ORIGIN=https://pingrid.syntrope.app`. Browsers also restrict public websites from reaching addresses on your own machine: Chromium blocks the requests to `127.0.0.1` unless the site is allowed to access your local network, and in a headless test it refused them outright. If the proxy does not respond from the public site, serve the web build from your own machine instead (unzip `Pingrid_0.2.0_web-pwa.zip` into any local static server) and add that address, for example `http://localhost:3000`, to `PINGRID_ALLOW_ORIGIN`. Pages on `localhost` are not affected.

The proxy keeps other websites out in two ways. `/check` and `/tls` answer only pages from the origins in `PINGRID_ALLOW_ORIGIN` (by default the local Vite ports); requests without an `Origin` are refused. And it answers only when addressed by its own name: `127.0.0.1`, `localhost` or `[::1]` on its port, plus anything in `PINGRID_PROXY_HOSTS` (set it to the LAN name or IP when you bind to `0.0.0.0`). That blocks DNS rebinding, where a hostile site points its own domain at your machine to reach the proxy as if it were same-origin. Avoid `PINGRID_ALLOW_ORIGIN=*`: it lets any website you visit use the proxy to probe hosts reachable from that machine.

Proxy contract (if you want to write your own):

```
GET /check?url=<url>&timeout=<ms>  → { ok, status?, latencyMs, error?, detail? }
GET /tls?url=<url>&timeout=<ms>    → { notBefore, notAfter, issuer, issuerOrg, subject, sans, chainValid, validationError, protocol }
GET /tls?host=<host>&port=<port>   → the same, for Pingrid 0.2 and older (direct TLS only)
```

The native apps never need the proxy.

---

## Data & portability

Everything lives on the device: SQLite file `pingrid.db` in the app data folder (native) or IndexedDB `pingrid` (browser).

**Settings → Data:**

- **Export JSON:** resources and all settings, including alert channels. The file contains your Telegram token and webhook URL, so treat it as a secret.
- **Export CSV:** resources only, columns `name,url,checkSsl,autoRenew,paused,intervalSec` (`autoRenew` is `auto`, `manual`, or `auto-detect`; `intervalSec` is whole seconds from `10` to `86400`, or empty for the default). Older CSVs without the last column still import.
- **Import** JSON or CSV, either **merge** (skips URLs you already have) or **replace**. Settings from a JSON file are applied, but your alert channels (Telegram, webhook) and proxy are kept unless you switch on **Also import alert channels and proxy**: a file from someone else must not be able to redirect your alerts. A CSV can also be a bare list like `My site,example.org`; missing schemes default to `https://`.

This is how you move a setup between desktop, Android, and the PWA.

---

## Updates

Native builds installed from the [syntrope store](https://store.syntrope.app/apps/pingrid) update themselves, following the store's update protocol. With **Settings → General → Check for updates automatically** on (the default), every launch fetches `https://store.syntrope.app/updates/pingrid/{mac|windows|linux|android}.json`. That request is all the store gets: no version, no identifier, no User-Agent. **Check for updates** in the same place works with the setting off too, and says what it found.

If the file's `version` is newer (numbers compared part by part, `1.0.0-beta` below `1.0.0`), Pingrid downloads its `url`: the store answers with a 302 to a signed `dl.syntrope.app` link that lives 5 minutes, and a dropped connection resumes with `Range` while the link is valid. A `429` from the store's download limits is waited out for exactly as long as `Retry-After` says. The file must match `size` and `sha256`, or it is deleted. Then:

| System | Store build | Install |
|---|---|---|
| macOS | `.dmg` | Mounted read-only; `Pingrid.app` is copied next to the running bundle once its identifier, version and CPU check out. A helper script swaps the bundles after Pingrid exits and opens the new one. |
| Windows | NSIS `.exe` | Started with `/S /UPDATE /R`: silent, keeps shortcuts, starts Pingrid again. |
| Linux | `.AppImage` | Copied next to the file in `$APPIMAGE`, renamed over it, started after Pingrid exits. |
| Android | `.apk` | Handed to `PackageInstaller`. Android asks, and accepts only an APK signed with the same key. |

Pingrid restarts by itself unless the resource editor holds unsaved changes; then it asks first. A copy that cannot replace itself links to the store page instead: `.deb`, `.rpm` and MSI installs, an app started from a read-only place (the disk image, or a copy macOS translocated), or a store build made for another CPU. tauri-plugin-updater is not used: it needs minisign signatures and `.app.tar.gz` archives, and the store serves ordinary installers.

---

## Project layout

```
src/
  platform/            ← the only code that knows which platform it runs on
    env.ts             isTauri detection, lazy invoke()
    storageAdapter.ts  SQLite | IndexedDB | localStorage
    networkChecker.ts  Rust commands | fetch | proxy
    notifier.ts        OS, sound, Telegram, webhook
    updater.ts         follows the Rust updater, restarts when nothing is unsaved
  engine/
    rules.ts           pure logic: anti-flapping, SSL thresholds, issuer heuristics, grid math (unit-tested)
    monitor.ts         polling loop, 15 s confirmation, SSL schedule, expiry timers
  lib/                 store (useSyncExternalStore + debounced persistence), import/export, demo data
  components/          TopBar, Dashboard, Tile, ResourceEditor, SettingsPanel
  i18n/                uk.ts (default), en.ts
src-tauri/
  src/checker.rs       check_http, post_json, post_form
  src/awake.rs         keep_awake: OS display/idle-sleep assertion held on its own thread (desktop only)
  src/tls.rs           inspect_tls: rustls handshake that always completes, records real WebPKI verdict, parses leaf with x509-parser
  src/updater/         updates from the syntrope store: version order, update file, download, per-OS install
  src/lib.rs           plugins, SQLite migrations, command registration, mobile entry point
  gen/android/…/UpdaterPlugin.kt  PackageInstaller session for Android updates
tools/pingrid-proxy.mjs  optional browser proxy
public/                manifest, service worker, icons
```

## Diagnostics

Launch with `PINGRID_LOG_CHECKS=1` to print every check with a millisecond timestamp to stderr, for example to see how often checks really run:

```bash
open --env PINGRID_LOG_CHECKS=1 --stderr /tmp/pingrid-checks.log src-tauri/target/release/bundle/macos/Pingrid.app
```

`PINGRID_UPDATE_AS=0.0.1` makes the updater treat the running app as that version, so a real update can be tried against the live store. Every try spends one of the store's downloads (two per app per address per day).

## Tests

```bash
npm test                                   # alert rules, anti-flapping, issuer detection, grid layout, import/export
cd src-tauri && cargo test                 # update protocol: version order, update file, file checks
cd src-tauri && cargo test -- --ignored    # live network tests for check_http and inspect_tls
```

## Bundle size

| Artifact | Size |
|---|---|
| Web build (`dist/`, fonts included) | ~0.65 MB, ~98 KB gzipped JS |
| macOS `.app` (arm64) | 6.5 MB |
| Windows `.msi` / NSIS `-setup.exe` (x64) | 3.7 MB / 2.9 MB (6.7 MB installed binary) |
| Linux `.deb` / `.rpm` (x86_64, arm64) | 4.1–4.3 MB |
| Linux `.AppImage` | 91–96 MB: it carries its own WebKitGTK, so it runs on distros without it |
| Android APK (arm64 + armv7) | 16 MB |

## Resource use

Pingrid is meant to run for days on a wallboard, so idle cost matters more than peak speed.

- **No polling.** The monitor sleeps until the earliest due check and arms one timer for it. With nothing due, the process does not wake at all.
- **Shared, aligned clocks.** All tiles share one timer per granularity, aligned to whole minutes (whole seconds only during the first minute of an outage). The top-bar clock shows minutes, not seconds.
- **Compositor-only animations.** The outage pulse and status blinks animate only `opacity` on their own layer, so the GPU runs them without repainting the page.
- **Quiet storage.** Status updates that change nothing are dropped before they reach React or SQLite. Status history is written at most every 30 s and when the window hides or closes.

Measured on macOS (Apple Silicon, one resource, 60 s sample, `top` + `footprint`):

| | Before | After |
|---|---|---|
| Memory, all 4 processes | ~125 MB | ~95 MB |
| CPU | ~1.2 % | ~0.1 % |
| Idle wake-ups/min, `pingrid` process | 10 | 0 |

With two resources down (pulsing tiles), the browser build went from 153 % to 40 % of one core in headless Chromium (software rendering, so the real app with GPU compositing is lower).

## Known limits

- **Android background:** Android pauses WebViews of apps in the background, so checks stop while Pingrid is not on screen. Keep it in the foreground (it holds a wake lock) on a wallboard device. True background monitoring would need a native foreground service.
- **Minimised or hidden window (macOS):** checks keep their schedule. By default WebKit suspends a page about 5 minutes after it stops being visible, which stopped monitoring completely; `backgroundThrottling: "disabled"` in `src-tauri/tauri.conf.json` turns that off (macOS 14+, iOS 17+). Verified on macOS: 7 minutes minimised and hidden, a check every ~60.5 s as configured.
- **Windows and Linux:** Tauri cannot change the webview's background policy there. On Chromium-based webviews (WebView2, Android) Pingrid holds a Web Lock, the documented way to avoid intensive throttling. This is not verified on Windows yet; WebKitGTK on Linux is untested. On WebKit the lock is skipped: it cost ~100 extra wake-ups a minute and gave nothing.
- **Browser background tabs** throttle timers. Install the PWA or use a native build for unattended monitoring.
- `HEAD`/custom methods, expected status codes, and keyword checks are not supported yet: any status below 400 counts as up.
- Favicons are loaded straight from each site's `/favicon.ico`. If a site has none, the tile shows a letter monogram.

## License

MIT
