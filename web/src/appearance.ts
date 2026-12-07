import { useSyncExternalStore } from 'react';

export type Mode = 'dark' | 'light' | 'system';
export type TemplateId = 'tide' | 'shipyard' | 'harbor' | 'slate' | 'ember' | 'meadow' | 'graphite';
export type Resolved = 'dark' | 'light';
export interface AppearanceState { mode: Mode; template: TemplateId; resolved: Resolved; persistFailed: boolean }

export const TEMPLATES = [
  { id: 'tide', name: 'Tide', vibe: 'Teal-blue accent, soft glass and glow' },
  { id: 'shipyard', name: 'Shipyard', vibe: 'Orange on navy, the original' },
  { id: 'harbor', name: 'Harbor', vibe: 'Teal accent, cool blue-grey' },
  { id: 'slate', name: 'Slate', vibe: 'Violet accent, neutral grey, sans headings' },
  { id: 'ember', name: 'Ember', vibe: 'Coral accent, warm tones, firm lines' },
  { id: 'meadow', name: 'Meadow', vibe: 'Green accent, soft tinted surfaces' },
  { id: 'graphite', name: 'Graphite', vibe: 'Monochrome black and grey, silver accent' },
] as const satisfies readonly { id: TemplateId; name: string; vibe: string }[];
// Compile-time guard: typecheck fails if a TemplateId is missing from TEMPLATES.
type MissingTemplates = Exclude<TemplateId, (typeof TEMPLATES)[number]['id']>;
const _templatesComplete: [MissingTemplates] extends [never] ? true : never = true;
void _templatesComplete;
export const MODES: readonly Mode[] = ['dark', 'light', 'system'];

// Duplicate of the validation in the inline script in index.html. Keep in sync.
const KEY_TEMPLATE = 'shipyard.appearance.template';
const KEY_MODE = 'shipyard.appearance.mode';
const DEFAULT_TEMPLATE: TemplateId = 'tide';
const DEFAULT_MODE: Mode = 'dark';

const validTemplate = (v: unknown): v is TemplateId => TEMPLATES.some((t) => t.id === v);
const validMode = (v: unknown): v is Mode => MODES.includes(v as Mode);

function read(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}

function mql(): MediaQueryList | null {
  try { return typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)') : null; } catch { return null; }
}

function resolve(mode: Mode): Resolved {
  if (mode !== 'system') return mode;
  const m = mql();
  return m && !m.matches ? 'light' : 'dark';
}

function apply(s: AppearanceState) {
  const d = document.documentElement.dataset;
  d.theme = s.resolved;
  d.template = s.template;
}

const initialMode = (() => { const v = read(KEY_MODE); return validMode(v) ? v : DEFAULT_MODE; })();
const initialTemplate = (() => { const v = read(KEY_TEMPLATE); return validTemplate(v) ? v : DEFAULT_TEMPLATE; })();
let state: AppearanceState = { mode: initialMode, template: initialTemplate, resolved: resolve(initialMode), persistFailed: false };
apply(state);

const listeners = new Set<() => void>();
const notify = () => listeners.forEach((l) => l());

function commit(next: Partial<AppearanceState>) {
  const merged = { ...state, ...next };
  merged.resolved = resolve(merged.mode);
  if (merged.mode === state.mode && merged.template === state.template && merged.resolved === state.resolved && merged.persistFailed === state.persistFailed) return;
  state = merged;
  apply(state);
  syncMediaListener();
  notify();
}

// Only listen to the OS preference while following it.
let watching: MediaQueryList | null = null;
const onMedia = () => commit({});
function syncMediaListener() {
  if (state.mode === 'system' && !watching) {
    watching = mql();
    watching?.addEventListener?.('change', onMedia);
  } else if (state.mode !== 'system' && watching) {
    watching.removeEventListener?.('change', onMedia);
    watching = null;
  }
}
syncMediaListener();

function persist(key: string, value: string): boolean {
  try { localStorage.setItem(key, value); return true; } catch { return false; }
}

export function setMode(m: Mode) {
  if (!validMode(m)) return;
  // DOM first (commit applies it), then storage, then notify.
  const prev = state;
  state = { ...state, mode: m, resolved: resolve(m) };
  apply(state);
  const ok = persist(KEY_MODE, m);
  state = prev;
  commit({ mode: m, persistFailed: !ok });
}

export function setTemplate(t: TemplateId) {
  if (!validTemplate(t)) return;
  const prev = state;
  state = { ...state, template: t };
  apply(state);
  const ok = persist(KEY_TEMPLATE, t);
  state = prev;
  commit({ template: t, persistFailed: !ok });
}

// Changes made in another tab: apply without writing back. null means default.
window.addEventListener('storage', (e) => {
  if (e.key !== null && e.key !== KEY_MODE && e.key !== KEY_TEMPLATE) return;
  const m = read(KEY_MODE);
  const t = read(KEY_TEMPLATE);
  commit({ mode: validMode(m) ? m : DEFAULT_MODE, template: validTemplate(t) ? t : DEFAULT_TEMPLATE });
});

export function getAppearance(): AppearanceState { return state; }

export function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

export function useAppearance(): AppearanceState {
  return useSyncExternalStore(subscribe, getAppearance, getAppearance);
}
