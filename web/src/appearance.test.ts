import { describe, expect, it, vi } from 'vitest';
import { APPEARANCE_CACHE_KEY, DEFAULT_APPEARANCE, applyAppearance, applyCachedAppearance, normalizeAppearance } from './appearance.ts';
import { setSystemDark, systemListenerCount } from './test/setup.ts';

const attr = (n: string) => document.documentElement.getAttribute(n);

describe('appearance', () => {
  it('sets every attribute on <html>', () => {
    applyAppearance({ theme: 'light', accent: 'rose', density: 'compact', fontSize: 'large', reducedMotion: true });
    expect(attr('data-theme')).toBe('light');
    expect(attr('data-accent')).toBe('rose');
    expect(attr('data-density')).toBe('compact');
    expect(attr('data-font-size')).toBe('large');
    expect(attr('data-reduced-motion')).toBe('true');
    applyAppearance({ theme: 'dark' });
    expect(attr('data-theme')).toBe('dark');
    expect(attr('data-accent')).toBe('silver');
    expect(attr('data-reduced-motion')).toBe('false');
  });

  it('resolves system through matchMedia and follows OS changes', () => {
    applyAppearance({ theme: 'system' });
    expect(attr('data-theme')).toBe('light');
    setSystemDark(true);
    expect(attr('data-theme')).toBe('dark');
    setSystemDark(false);
    expect(attr('data-theme')).toBe('light');
    expect(systemListenerCount()).toBe(1);
  });

  it('stops following the OS once a theme is explicit', () => {
    applyAppearance({ theme: 'system' });
    applyAppearance({ theme: 'light' });
    expect(systemListenerCount()).toBe(0);
    setSystemDark(true);
    expect(attr('data-theme')).toBe('light');
  });

  it('falls back to defaults for unknown values', () => {
    expect(normalizeAppearance({ theme: 'neon', accent: 'pink', density: 1, fontSize: null, reducedMotion: 'yes' })).toEqual(DEFAULT_APPEARANCE);
    expect(normalizeAppearance(undefined)).toEqual(DEFAULT_APPEARANCE);
    applyAppearance({ accent: 'pink' as never });
    expect(attr('data-accent')).toBe('silver');
  });

  it('defaults to graphite/silver and accepts them', () => {
    expect(DEFAULT_APPEARANCE).toMatchObject({ theme: 'graphite', accent: 'silver' });
    for (const x of [{}, null, { theme: 'purple', accent: 'pink' }]) expect(normalizeAppearance(x)).toEqual(DEFAULT_APPEARANCE);
    expect(normalizeAppearance({ theme: 'graphite', accent: 'silver' })).toMatchObject({ theme: 'graphite', accent: 'silver' });
    for (const theme of ['light', 'dark', 'system'] as const) expect(normalizeAppearance({ theme }).theme).toBe(theme);
    expect(normalizeAppearance({ accent: 'blue' }).accent).toBe('blue');
  });

  it('graphite is applied directly with no system listener', () => {
    applyAppearance({ theme: 'system' });
    expect(systemListenerCount()).toBe(1);
    applyAppearance({ theme: 'graphite' });
    expect(attr('data-theme')).toBe('graphite');
    expect(systemListenerCount()).toBe(0);
    setSystemDark(true);
    expect(attr('data-theme')).toBe('graphite');
  });

  it('round-trips through the cache', () => {
    applyAppearance({ theme: 'dark', accent: 'green', density: 'compact', fontSize: 'small', reducedMotion: true });
    expect(JSON.parse(localStorage.getItem(APPEARANCE_CACHE_KEY)!)).toMatchObject({ accent: 'green', reducedMotion: true });
    for (const a of ['data-theme', 'data-accent', 'data-density', 'data-font-size', 'data-reduced-motion']) document.documentElement.removeAttribute(a);
    applyCachedAppearance();
    expect(attr('data-theme')).toBe('dark');
    expect(attr('data-accent')).toBe('green');
    expect(attr('data-density')).toBe('compact');
    expect(attr('data-font-size')).toBe('small');
    expect(attr('data-reduced-motion')).toBe('true');
  });

  it('ignores invalid cached JSON and missing browser APIs', () => {
    localStorage.setItem(APPEARANCE_CACHE_KEY, '{nope');
    expect(() => applyCachedAppearance()).not.toThrow();
    expect(attr('data-theme')).toBe('graphite');
    expect(attr('data-accent')).toBe('silver');
    const mm = window.matchMedia;
    // @ts-expect-error simulate a missing matchMedia
    window.matchMedia = undefined;
    const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('denied'); });
    expect(() => applyAppearance({ theme: 'system' })).not.toThrow();
    expect(attr('data-theme')).toBe('dark');
    setItem.mockRestore();
    window.matchMedia = mm;
  });
});
