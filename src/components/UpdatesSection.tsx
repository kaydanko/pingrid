import { ExternalLink, Loader2, RefreshCw, RotateCw } from 'lucide-react';
import { Button, Toggle, cx } from './ui';
import { actions, useApp } from '../lib/store';
import { openExternal } from '../platform/env';
import { checkForUpdates, installNow, isAndroid, postponeRestart, usePendingRestart, useUpdateStatus, type UpdateStatus } from '../platform/updater';
import { useLang, useT } from '../hooks/useT';
import { formatDate, formatTime, type TFn } from '../i18n';
import type { Lang } from '../types';

const STORE_PAGE = 'https://store.syntrope.app/apps/pingrid';

/** Settings → General: the automatic check, the button and what came of it. */
export function UpdatesSection() {
  const t = useT();
  const lang = useLang();
  const auto = useApp((s) => s.settings.autoUpdate);
  const status = useUpdateStatus();
  const busy = status.phase === 'checking' || status.phase === 'downloading' || status.phase === 'installing';
  const line = describe(status, t, lang);

  return (
    <div>
      <Toggle checked={auto} onChange={(v) => actions.setSettings({ autoUpdate: v })} label={t('update.auto')} hint={t('update.autoHint')} />
      <div className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-2">
        <Button size="sm" onClick={() => void checkForUpdates(true)} disabled={busy}>
          {busy ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />}
          {t('update.check')}
        </Button>
        <span className="font-mono text-xs text-muted">{t('update.yours', { v: __APP_VERSION__ })}</span>
      </div>
      {line && (
        <p role="status" className={cx('mt-2.5 flex items-start gap-1.5 text-xs leading-relaxed', TONE[line.tone])}>
          <span className={cx('mt-1 size-1.5 shrink-0 rounded-full', DOT[line.tone])} />
          {line.text}
        </p>
      )}
      {status.phase === 'ready' && (
        <Button size="sm" variant="primary" className="mt-2.5" onClick={() => void installNow()}>
          <RotateCw size={14} />
          {t(isAndroid ? 'update.install' : 'update.restart')}
        </Button>
      )}
      {status.phase === 'manual' && (
        <Button size="sm" variant="ghost" className="mt-1.5 -ml-3" onClick={() => void openExternal(status.page ?? STORE_PAGE)}>
          <ExternalLink size={14} />
          {t('update.openPage')}
        </Button>
      )}
    </div>
  );
}

type Tone = 'ok' | 'info' | 'warn' | 'bad';
const TONE: Record<Tone, string> = { ok: 'text-ok', info: 'text-ink', warn: 'text-warn', bad: 'text-bad' };
const DOT: Record<Tone, string> = { ok: 'bg-ok', info: 'bg-info', warn: 'bg-warn', bad: 'bg-bad' };

function describe(s: UpdateStatus, t: TFn, lang: Lang): { text: string; tone: Tone } | null {
  switch (s.phase) {
    case 'idle':
      return null;
    case 'checking':
      return { text: t('update.checking'), tone: 'info' };
    case 'upToDate':
      return { text: t('update.upToDate', { v: s.version }), tone: 'ok' };
    case 'downloading': {
      const p = s.total > 0 ? Math.floor((s.received / s.total) * 100) : 0;
      return { text: t('update.downloading', { v: s.version, p }), tone: 'info' };
    }
    case 'waiting': {
      const sameDay = new Date(s.untilMs).toDateString() === new Date().toDateString();
      const at = sameDay ? formatTime(lang, s.untilMs) : formatDate(lang, s.untilMs, true);
      return { text: t('update.waiting', { v: s.version, t: at }), tone: 'warn' };
    }
    case 'ready':
      return { text: t('update.ready', { v: s.version }), tone: 'ok' };
    case 'installing':
      return { text: t('update.installing', { v: s.version }), tone: 'info' };
    case 'manual':
      return { text: `${t('update.manual', { v: s.version })} ${t(`update.manual.${s.reason}` as const)}`, tone: 'warn' };
    case 'failed':
      return { text: t(`update.failed.${s.reason}` as const), tone: 'bad' };
  }
}

/** "Update ready — restart?" when a restart would throw away unsaved work. */
export function UpdatePrompt() {
  const t = useT();
  const version = usePendingRestart();
  if (!version) return null;
  return (
    <div role="alertdialog" aria-label={t('update.prompt', { v: version })} className="fixed inset-x-0 bottom-4 z-[70] flex justify-center px-4 pb-[env(safe-area-inset-bottom)]">
      <div className="flex max-w-md animate-rise flex-wrap items-center gap-x-4 gap-y-2 rounded-md border border-line-strong bg-raised px-4 py-3 shadow-xl">
        <span className="text-sm text-ink">{t('update.prompt', { v: version })}</span>
        <span className="flex gap-2">
          <Button size="sm" variant="ghost" onClick={postponeRestart}>
            {t('update.later')}
          </Button>
          <Button size="sm" variant="primary" onClick={() => void installNow()}>
            {t(isAndroid ? 'update.install' : 'update.restart')}
          </Button>
        </span>
      </div>
    </div>
  );
}
