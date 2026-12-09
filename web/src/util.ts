import type { Run } from './api.ts';

export function upsert(list: Run[], run: Run) {
  const i = list.findIndex((r) => r.id === run.id);
  if (i < 0) return [run, ...list];
  const next = list.slice();
  next[i] = run;
  return next;
}

/** First meaningful line, skipping blank lines and code fences (``` / ~~~). */
/** The text without a code fence wrapping the whole of it. */
export const unfence = (s: string) => s.trim().replace(/^(`{3,}|~{3,})[^\n]*\n([\s\S]*?)\n\1\s*$/, '$2');

export const firstLine = (s: string) => s.split('\n').map((l) => l.trim()).find((l) => l && !/^(`{3,}|~{3,})\S*$/.test(l)) ?? '';
