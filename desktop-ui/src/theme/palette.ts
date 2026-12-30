import type { CSSProperties } from 'react';
import type { Settings } from '../generated/contract';

export type ThemeEntry = Settings['themes'][number];

/** Kotlin `ThemeColors.White` derived values, used when no bridge entry exists. */
export const FALLBACK_THEME: Required<Pick<ThemeEntry, 'background' | 'accent' | 'surface'>> & Partial<ThemeEntry> = {
  background: '#0D0D0D',
  accent: '#F5F5F5',
  surface: '#222222',
};

export function resolveThemeEntry(themes: ThemeEntry[], themeId: string): ThemeEntry | undefined {
  const needle = themeId.toLowerCase();
  return themes.find((item) => item.id.toLowerCase() === needle);
}

/**
 * Map one canonical bridge theme entry to CSS variables.
 *
 * The bridge projects Kotlin's derived `ThemeColorPalette` (see
 * `ThemeColors.getColorPalette` / `CustomThemeColors.toColorPalette`), so the
 * frontend must not re-derive surfaces from raw custom colors. Raw
 * `customThemeColors` are only a fallback when the backend predates the full
 * palette projection (e.g. a custom entry missing from the entitled list).
 * AMOLED only overrides the page background, matching Kotlin's
 * `buildColorScheme(palette, amoled)` which keeps elevated/card surfaces.
 *
 * Surface mapping follows `defaultNuvioThemeTokens`: dialogs resolve to the
 * elevated surface, popover to the card surface.
 */
export function themeCssVars(
  entry: ThemeEntry | undefined,
  options: { amoled?: boolean; customColors?: string[] } = {},
): CSSProperties {
  const { amoled = true, customColors } = options;
  const fallbackBg = customColors?.[0] ?? FALLBACK_THEME.background;
  const fallbackAccent = customColors?.[1] ?? FALLBACK_THEME.accent;
  const fallbackSurface = customColors?.[2] ?? FALLBACK_THEME.surface;
  const background = amoled ? '#000000' : (entry?.background ?? fallbackBg);
  const accent = entry?.accent ?? fallbackAccent;
  const surface = entry?.surface ?? fallbackSurface;
  const settingsSurface = entry?.settingsSurface ?? entry?.surface ?? fallbackSurface;
  const onAccent = entry?.onAccent ?? '#111111';
  const focusRing = entry?.focusRing ?? accent;
  return {
    '--app-bg': background,
    '--app-accent': accent,
    '--app-surface': surface,
    '--settings-surface': settingsSurface,
    '--app-surface-dialog': settingsSurface,
    '--app-surface-popover': surface,
    '--app-on-accent': onAccent,
    '--on-accent': onAccent,
    '--app-focus-ring': focusRing,
    '--border-focus': focusRing,
    '--line': 'rgba(37, 42, 42, 0.55)',
  } as CSSProperties;
}
