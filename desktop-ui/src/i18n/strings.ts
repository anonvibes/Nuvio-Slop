import { useEffect, useState } from 'react';
import { useFeatureSnapshot } from '../bridge';
import enTables from '../generated/locales/en.json';
import manifest from '../generated/locales/manifest.json';

export type LocaleTables = { strings: Record<string, string>; plurals: Record<string, Record<string, string>> };

const loaded = new Map<string, LocaleTables>([['en', enTables as LocaleTables]]);
const pending = new Map<string, Promise<LocaleTables>>();
let activeLocale = 'en';

/** Module-level locale for non-hook call sites (migrated copy shims). */
export function setActiveLocale(code: string): void {
  activeLocale = code;
}

export function translateActive(key: string, params: ReadonlyArray<string | number> = []): string {
  return translate(activeLocale, key, params);
}

export function availableLocales(): string[] {
  return (manifest as { locales: string[] }).locales;
}

export function isRtl(code: string): boolean {
  return ((manifest as { rtl: string[] }).rtl ?? []).some((entry) => entry.toLowerCase() === code.toLowerCase());
}

/** Resolve the saved language (or device default) to a generated catalog code. */
export function pickLocale(saved: string | undefined, deviceLanguages: readonly string[]): string {
  const codes = availableLocales();
  const match = (candidate: string): string | undefined => {
    const needle = candidate.toLowerCase();
    return codes.find((code) => code.toLowerCase() === needle)
      ?? codes.find((code) => code.toLowerCase() === needle.split('-')[0]);
  };
  if (saved && saved.toLowerCase() !== 'device') {
    return match(saved) ?? 'en';
  }
  for (const language of deviceLanguages) {
    const found = match(language);
    if (found) return found;
  }
  return 'en';
}

export function loadLocale(code: string): Promise<LocaleTables> {
  const existing = loaded.get(code);
  if (existing) return Promise.resolve(existing);
  const inflight = pending.get(code);
  if (inflight) return inflight;
  const request = import(`../generated/locales/${code}.json`)
    .then((module) => {
      const tables = (module.default ?? module) as LocaleTables;
      loaded.set(code, tables);
      pending.delete(code);
      return tables;
    })
    .catch(() => {
      pending.delete(code);
      return loaded.get('en')!;
    });
  pending.set(code, request);
  return request;
}

/** Substitute Android positional placeholders (%1$s, %2$d) and %% escapes. */
export function formatPattern(pattern: string, params: ReadonlyArray<string | number> = []): string {
  let positional = false;
  const replaced = pattern.replace(/%(\d+)\$([sd])/g, (_, index: string, kind: string) => {
    positional = true;
    const value = params[Number(index) - 1];
    if (value === undefined) return _;
    return kind === 'd' ? String(Math.trunc(Number(value))) : String(value);
  });
  if (positional) return replaced.replace(/%%/g, '%');
  let sequential = 0;
  return replaced.replace(/%[sd]/g, (token) => {
    const value = params[sequential++];
    return value === undefined ? token : String(value);
  }).replace(/%%/g, '%');
}

/** Typed lookup with visible English fallback for missing keys. */
export function translate(locale: string, key: string, params: ReadonlyArray<string | number> = []): string {
  const pattern = loaded.get(locale)?.strings[key] ?? loaded.get('en')?.strings[key] ?? key;
  return formatPattern(pattern, params);
}

/** Quantity-aware lookup via Intl.PluralRules with other → English fallback. */
export function translatePlural(locale: string, key: string, count: number, params: ReadonlyArray<string | number> = []): string {
  const tables = loaded.get(locale);
  const quantities = tables?.plurals[key];
  let pattern: string | undefined;
  if (quantities) {
    pattern = quantities[new Intl.PluralRules(locale).select(count)] ?? quantities.other;
  }
  pattern ??= loaded.get('en')?.plurals[key]?.other ?? loaded.get('en')?.plurals[key]?.one ?? key;
  return formatPattern(pattern, [count, ...params]);
}

export function applyDocumentLocale(code: string): void {
  document.documentElement.lang = code;
  document.documentElement.dir = isRtl(code) ? 'rtl' : 'ltr';
}

type AboutLocale = { language?: string; languages?: Array<{ code: string; label: string }> };

/** Current UI locale from the saved language (device → navigator), preloading its catalog. */
export function useLocale(): { code: string; t: (key: string, params?: ReadonlyArray<string | number>) => string; tp: (key: string, count: number, params?: ReadonlyArray<string | number>) => string } {
  const about = useFeatureSnapshot<AboutLocale>('about');
  // English until the table is in, so that its arrival changes `code` and redraws.
  const [code, setCode] = useState(() => { const first = pickLocale(about?.language, navigator.languages ?? []); return loaded.has(first) ? first : 'en'; });
  useEffect(() => {
    const next = pickLocale(about?.language, navigator.languages ?? []);
    let active = true;
    void loadLocale(next).then(() => { if (active) { setCode(next); setActiveLocale(next); applyDocumentLocale(next); } });
    return () => { active = false; };
  }, [about?.language]);
  useEffect(() => { applyDocumentLocale(code); }, [code]);
  return {
    code,
    t: (key, params) => translate(code, key, params),
    tp: (key, count, params) => translatePlural(code, key, count, params),
  };
}
