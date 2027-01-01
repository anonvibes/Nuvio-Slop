import { afterEach, describe, expect, it } from 'vitest';
import { cleanup } from '@testing-library/react';
import arTables from '../generated/locales/ar.json';
import manifest from '../generated/locales/manifest.json';
import {
  formatPattern, isRtl, loadLocale, pickLocale, translate, translatePlural,
} from './strings';

afterEach(cleanup);

describe('locale resolution', () => {
  it('maps saved and device languages to catalog codes with English fallback', () => {
    expect(pickLocale('es', [])).toBe('es');
    expect(pickLocale('pt-BR', [])).toBe('pt-BR');
    // Saved by AppLanguage.CHINESE_TRADITIONAL; generated from values-b+zh+Hant.
    expect(pickLocale('zh-Hant', [])).toBe('zh-Hant');
    expect(pickLocale('zh', [])).toBe('zh');
    expect(pickLocale('xx', [])).toBe('en');
    expect(pickLocale('device', ['fr-CA', 'en'])).toBe('fr');
    expect(pickLocale(undefined, [])).toBe('en');
  });

  it('loads the catalog of every listed language', async () => {
    const english = await loadLocale('en');
    for (const code of manifest.locales.filter((code) => code !== 'en')) {
      expect(await loadLocale(code), code).not.toBe(english);
    }
  });

  it('flags supported RTL locales case by case', () => {
    expect(isRtl('ar')).toBe(true);
    expect(isRtl('he')).toBe(true);
    expect(isRtl('ur')).toBe(true);
    expect(isRtl('en')).toBe(false);
    expect(isRtl('fa')).toBe(false);
  });
});

describe('pattern formatting', () => {
  it('substitutes positional placeholders and unescapes percent', () => {
    expect(formatPattern('Connect %1$s first', ['Simkl'])).toBe('Connect Simkl first');
    expect(formatPattern('%1$s is unavailable. Using %2$s until it reconnects.', ['A', 'B'])).toBe('A is unavailable. Using B until it reconnects.');
    expect(formatPattern('100%% ready')).toBe('100% ready');
  });

  it('falls back visibly for missing keys and parameters', async () => {
    expect(translate('en', 'action_cancel')).toBe('Cancel');
    await loadLocale('es');
    expect(translate('es', 'action_cancel')).toBe('Cancelar');
    expect(translate('en', 'missing_key_xyz')).toBe('missing_key_xyz');
    expect(translate('en', 'settings_tracking_disconnect_title')).toBe('Disconnect %1$s?');
  });
});

describe('plurals and catalog', () => {
  it('selects quantity forms with English fallback', () => {
    expect(translatePlural('en', 'details_season_count', 1)).toContain('1');
    expect(translatePlural('en', 'details_season_count', 5)).toContain('5');
    expect(translatePlural('en', 'missing_plural_xyz', 3)).toBe('missing_plural_xyz');
  });

  it('generates the catalog from the files in locales', () => {
    expect((manifest as { locales: string[] }).locales).toContain('ar');
    expect((arTables as { strings: Record<string, string> }).strings['action_back']).toBe('رجوع');
  });
});
