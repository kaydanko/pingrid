import { describe, expect, it } from 'vitest';
import { normalizeSettings } from './defaults';

describe('autoUpdate setting', () => {
  it('is on unless it was switched off', () => {
    expect(normalizeSettings({}).autoUpdate).toBe(true);
    // Settings saved by a version without the updater.
    expect(normalizeSettings({ lang: 'en', keepAwake: false }).autoUpdate).toBe(true);
    expect(normalizeSettings({ autoUpdate: false }).autoUpdate).toBe(false);
    expect(normalizeSettings({ autoUpdate: 'no' }).autoUpdate).toBe(true);
  });
});
