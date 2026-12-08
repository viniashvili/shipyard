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

/** Round of a stage id: 0 = the original run, N = "follow-up-N-*". */
export const roundOf = (stageId: string) => {
  const m = /^follow-up-(\d+)-/.exec(stageId);
  return m ? Number(m[1]) : 0;
};

/** Keeps items of the selected round; 'all' keeps everything. */
export const filterByRound = <T extends { stageId: string }>(items: T[], round: number | 'all') =>
  round === 'all' ? items : items.filter((i) => roundOf(i.stageId) === round);
