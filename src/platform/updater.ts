/**
 * Updates from the syntrope store (native builds only). The Rust side
 * (src-tauri/src/updater) checks, downloads, verifies and installs; this
 * module follows its status and decides when to restart.
 */
import { useSyncExternalStore } from 'react';
import { invoke, isTauri } from './env';
import { flushPersistence, getState } from '../lib/store';
import { hasUnsaved } from '../lib/unsaved';
import { makeT } from '../i18n';
import { toast } from '../components/toast';

export type ManualReason = 'location' | 'package' | 'arch';
export type FailReason = 'check' | 'download' | 'corrupt' | 'install';

export type UpdateStatus =
  | { phase: 'idle' }
  | { phase: 'checking' }
  | { phase: 'upToDate'; version: string }
  | { phase: 'downloading'; version: string; received: number; total: number }
  | { phase: 'waiting'; version: string; untilMs: number }
  | { phase: 'ready'; version: string }
  | { phase: 'installing'; version: string }
  | { phase: 'manual'; version: string; page: string | null; reason: ManualReason }
  | { phase: 'failed'; reason: FailReason };

/** Android hands the APK to the system's installer; the app is not restarted by us. */
export const isAndroid = typeof navigator !== 'undefined' && /Android/i.test(navigator.userAgent);

/** Seconds between an update being ready and the restart, so the toast can be read. */
const RESTART_DELAY_MS = 2500;

let status: UpdateStatus = { phase: 'idle' };
const subs = new Set<() => void>();
/** A restart that waits for an answer because something is unsaved. */
let pending: string | null = null;
const pendingSubs = new Set<() => void>();
/** Versions already installed or asked about in this session: never twice on its own. */
const handled = new Set<string>();

function emit(set: Set<() => void>) {
  set.forEach((f) => f());
}

function setStatus(next: UpdateStatus) {
  status = next;
  emit(subs);
  if (next.phase === 'ready' && !handled.has(next.version)) {
    handled.add(next.version);
    void restartInto(next.version);
  }
}

export function useUpdateStatus(): UpdateStatus {
  return useSyncExternalStore(
    (l) => (subs.add(l), () => void subs.delete(l)),
    () => status,
  );
}

/** Version waiting for "restart now?", or null. */
export function usePendingRestart(): string | null {
  return useSyncExternalStore(
    (l) => (pendingSubs.add(l), () => void pendingSubs.delete(l)),
    () => pending,
  );
}

function setPending(v: string | null) {
  pending = v;
  emit(pendingSubs);
}

let started = false;

/** Once per launch: follow the Rust side, and check if the setting says so. */
export async function startUpdater(autoCheck: boolean): Promise<void> {
  if (!isTauri || started) return;
  started = true;
  try {
    const { listen } = await import('@tauri-apps/api/event');
    await listen<UpdateStatus>('updater://status', (e) => setStatus(e.payload));
    setStatus(await invoke<UpdateStatus>('update_status'));
  } catch (e) {
    console.warn('[pingrid] updater unavailable', e);
    return;
  }
  // Let the first round of checks go out before asking the store.
  if (autoCheck) setTimeout(() => void checkForUpdates(false), 3000);
}

/** The button (manual) or the launch check (auto). Failures of an auto check stay silent. */
export async function checkForUpdates(manual: boolean): Promise<void> {
  if (!isTauri) return;
  if (manual) setStatus({ phase: 'checking' });
  try {
    setStatus(await invoke<UpdateStatus>('update_check', { manual }));
  } catch (e) {
    console.warn('[pingrid] update check', e);
    if (manual) setStatus({ phase: 'failed', reason: 'check' });
  }
}

/** Save everything and hand over to the installer. On desktop the app exits here. */
export async function installNow(): Promise<void> {
  setPending(null);
  await flushPersistence().catch(() => undefined);
  try {
    await invoke('update_install');
  } catch (e) {
    console.warn('[pingrid] update install', e);
  }
}

export function postponeRestart() {
  setPending(null);
}

/** Ready: restart on its own unless something on screen would be lost; then ask. */
async function restartInto(version: string) {
  if (hasUnsaved()) {
    setPending(version);
    return;
  }
  const t = makeT(getState().settings.lang);
  toast(t(isAndroid ? 'update.installingToast' : 'update.restartingToast', { v: version }), 'info');
  await new Promise((r) => setTimeout(r, RESTART_DELAY_MS));
  // The person may have started editing during the delay.
  if (hasUnsaved()) {
    setPending(version);
    return;
  }
  await installNow();
}
