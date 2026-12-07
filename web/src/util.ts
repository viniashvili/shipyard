import type { Run } from './api.ts';

export function upsert(list: Run[], run: Run) {
  const i = list.findIndex((r) => r.id === run.id);
  if (i < 0) return [run, ...list];
  const next = list.slice();
  next[i] = run;
  return next;
}

export const firstLine = (s: string) => s.split('\n')[0];

export const shortId = (id: string) => `SY-${id.slice(0, 4).toUpperCase()}`;
