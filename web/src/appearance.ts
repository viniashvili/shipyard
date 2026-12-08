export type Theme = 'graphite' | 'light' | 'dark' | 'system';
export type Accent = 'silver' | 'blue' | 'violet' | 'green' | 'orange' | 'rose';
export type Density = 'comfortable' | 'compact';
export type FontSize = 'small' | 'medium' | 'large';
export interface Appearance { theme: Theme; accent: Accent; density: Density; fontSize: FontSize; reducedMotion: boolean }

export const ACCENTS: readonly Accent[] = ['silver', 'blue', 'violet', 'green', 'orange', 'rose'];
export const DEFAULT_APPEARANCE: Appearance = { theme: 'graphite', accent: 'silver', density: 'comfortable', fontSize: 'medium', reducedMotion: false };
export const APPEARANCE_CACHE_KEY = 'shipyard.appearance';

const THEMES: readonly Theme[] = ['graphite', 'light', 'dark', 'system'];
const DENSITIES: readonly Density[] = ['comfortable', 'compact'];
const FONT_SIZES: readonly FontSize[] = ['small', 'medium', 'large'];
const DARK_QUERY = '(prefers-color-scheme: dark)';

function pick<T extends string>(v: unknown, allowed: readonly T[], fallback: T): T {
  return typeof v === 'string' && (allowed as readonly string[]).includes(v) ? (v as T) : fallback;
}

/** Unknown or missing values fall back to the defaults. */
export function normalizeAppearance(x: unknown): Appearance {
  const o = (x && typeof x === 'object' ? x : {}) as Record<string, unknown>;
  const d = DEFAULT_APPEARANCE;
  return {
    theme: pick(o.theme, THEMES, d.theme),
    accent: pick(o.accent, ACCENTS, d.accent),
    density: pick(o.density, DENSITIES, d.density),
    fontSize: pick(o.fontSize, FONT_SIZES, d.fontSize),
    reducedMotion: typeof o.reducedMotion === 'boolean' ? o.reducedMotion : d.reducedMotion,
  };
}

function darkQuery(): MediaQueryList | null {
  try {
    return typeof window !== 'undefined' && typeof window.matchMedia === 'function' ? window.matchMedia(DARK_QUERY) : null;
  } catch { return null; }
}

let watched: { mq: MediaQueryList; fn: () => void } | null = null;

function unwatch() {
  if (!watched) return;
  try { watched.mq.removeEventListener('change', watched.fn); } catch { /* ignore */ }
  watched = null;
}

function paint(a: Appearance, dark: boolean) {
  const el = document.documentElement;
  el.setAttribute('data-theme', a.theme === 'system' ? (dark ? 'dark' : 'light') : a.theme);
  el.setAttribute('data-accent', a.accent);
  el.setAttribute('data-density', a.density);
  el.setAttribute('data-font-size', a.fontSize);
  el.setAttribute('data-reduced-motion', a.reducedMotion ? 'true' : 'false');
}

export function applyAppearance(input: Partial<Appearance>): void {
  const a = normalizeAppearance(input);
  const mq = a.theme === 'system' ? darkQuery() : null;
  paint(a, mq ? mq.matches : true); // without matchMedia, system falls back to the dark default
  unwatch();
  if (mq) {
    const fn = () => paint(a, mq.matches);
    mq.addEventListener('change', fn);
    watched = { mq, fn };
  }
  try { localStorage.setItem(APPEARANCE_CACHE_KEY, JSON.stringify(a)); } catch { /* storage unavailable */ }
}

/** Called before the first render so a saved look shows without a flash. */
export function applyCachedAppearance(): void {
  let cached: unknown = null;
  try {
    const raw = localStorage.getItem(APPEARANCE_CACHE_KEY);
    if (raw) cached = JSON.parse(raw);
  } catch { /* missing storage or invalid JSON: defaults */ }
  applyAppearance(normalizeAppearance(cached));
}
