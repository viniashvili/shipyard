import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach } from 'vitest';
import { cleanup } from '@testing-library/react';

type Listener = (e: MediaQueryListEvent) => void;
let systemDark = false;
const listeners = new Set<{ q: string; fn: Listener }>();

/** Flip the mocked OS colour scheme and notify every `(prefers-color-scheme: dark)` listener. */
export function setSystemDark(dark: boolean) {
  systemDark = dark;
  for (const l of [...listeners]) if (l.q.includes('prefers-color-scheme: dark')) l.fn({ matches: dark, media: l.q } as MediaQueryListEvent);
}
export function systemListenerCount(): number { return listeners.size; }

function matches(q: string): boolean {
  return q.includes('prefers-color-scheme: dark') ? systemDark : false;
}

beforeEach(() => {
  systemDark = false;
  listeners.clear();
  window.matchMedia = ((q: string) => ({
    get matches() { return matches(q); },
    media: q,
    onchange: null,
    addEventListener: (_: string, fn: Listener) => { listeners.add({ q, fn }); },
    removeEventListener: (_: string, fn: Listener) => { for (const l of listeners) if (l.fn === fn) listeners.delete(l); },
    addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
  })) as unknown as typeof window.matchMedia;
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  const el = document.documentElement;
  for (const a of [...el.attributes]) if (a.name.startsWith('data-')) el.removeAttribute(a.name);
});
