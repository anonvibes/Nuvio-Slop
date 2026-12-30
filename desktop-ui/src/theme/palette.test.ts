import { describe, expect, it } from 'vitest';
import { FALLBACK_THEME, resolveThemeEntry, themeCssVars, type ThemeEntry } from './palette';

// Fixtures mirror composeApp ThemeColors.kt derived projections.
const white: ThemeEntry = {
  id: 'white',
  label: 'White',
  background: '#0D0D0D',
  accent: '#F5F5F5',
  surface: '#222222',
  settingsSurface: '#1A1A1A',
  accentVariant: '#E0E0E0',
  onAccent: '#111111',
  onAccentVariant: '#111111',
  focusRing: '#FFFFFF',
  focusBackground: '#303030',
  accentGradient: ['#F5F5F5'],
  nativeAccent: '#F5F5F5',
};

const graphite: ThemeEntry = {
  id: 'graphite',
  label: 'Graphite',
  background: '#0C0D0F',
  accent: '#AAB2BE',
  surface: '#20242A',
  settingsSurface: '#17191D',
  accentVariant: '#687381',
  onAccent: '#111111',
  onAccentVariant: '#FFFFFF',
  focusRing: '#F3F5F7',
  focusBackground: '#30343A',
  accentGradient: ['#F3F5F7', '#AAB2BE', '#687381'],
  nativeAccent: '#F3F5F7',
};

describe('theme palette mapping', () => {
  it('resolves entries case-insensitively', () => {
    expect(resolveThemeEntry([white, graphite], 'WHITE')).toBe(white);
    expect(resolveThemeEntry([white, graphite], 'Graphite')).toBe(graphite);
    expect(resolveThemeEntry([white], 'custom')).toBeUndefined();
  });

  it('maps the White preset to Kotlin derived surfaces, not raw slots', () => {
    const vars = themeCssVars(white, { amoled: false }) as Record<string, string>;
    expect(vars['--app-bg']).toBe('#0D0D0D');
    expect(vars['--app-accent']).toBe('#F5F5F5');
    // Card surface differs from the legacy '#1A1A1A' direct mapping.
    expect(vars['--app-surface']).toBe('#222222');
    expect(vars['--settings-surface']).toBe('#1A1A1A');
    expect(vars['--app-on-accent']).toBe('#111111');
    expect(vars['--app-focus-ring']).toBe('#FFFFFF');
  });

  it('maps the Graphite focus ring', () => {
    const vars = themeCssVars(graphite) as Record<string, string>;
    expect(vars['--app-focus-ring']).toBe('#F3F5F7');
  });

  it('uses the derived custom entry instead of raw custom slots', () => {
    const customEntry: ThemeEntry = {
      ...graphite,
      id: 'custom',
      label: 'Custom',
      background: '#0E0C10',
      surface: '#241C26',
      settingsSurface: '#1D1620',
    };
    const vars = themeCssVars(customEntry, { amoled: false, customColors: ['#B75AFF', '#EC70A9', '#FFB37A'] }) as Record<string, string>;
    // Must not map raw slots directly (old bug: bg=#B75AFF, accent=#EC70A9, surface=#FFB37A).
    expect(vars['--app-bg']).toBe('#0E0C10');
    expect(vars['--app-accent']).toBe('#AAB2BE');
    expect(vars['--app-surface']).toBe('#241C26');
  });

  it('overrides only the page background for AMOLED, keeping surfaces', () => {
    const vars = themeCssVars(white, { amoled: true }) as Record<string, string>;
    expect(vars['--app-bg']).toBe('#000000');
    expect(vars['--app-surface']).toBe('#222222');
    expect(vars['--settings-surface']).toBe('#1A1A1A');
  });

  it('defaults to AMOLED before appearance settings arrive', () => {
    expect((themeCssVars(white) as Record<string, string>)['--app-bg']).toBe('#000000');
    expect((themeCssVars(undefined) as Record<string, string>)['--app-bg']).toBe('#000000');
  });

  it('falls back safely without an entry', () => {
    const vars = themeCssVars(undefined, { amoled: false }) as Record<string, string>;
    expect(vars['--app-bg']).toBe(FALLBACK_THEME.background);
    expect(vars['--app-accent']).toBe(FALLBACK_THEME.accent);
  });

  it('maps dialog surfaces to the elevated surface', () => {
    const vars = themeCssVars(graphite) as Record<string, string>;
    expect(vars['--app-surface-dialog']).toBe('#17191D');
    expect(vars['--app-surface-popover']).toBe('#20242A');
  });

  it('follows the focus ring with the focus border', () => {
    const vars = themeCssVars(white, { amoled: false }) as Record<string, string>;
    expect(vars['--border-focus']).toBe('#FFFFFF');
  });
});
