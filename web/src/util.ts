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

/** Round of a stage id: 0 = the original run, N = "follow-up-N-*". */
export const roundOf = (stageId: string) => {
  const m = /^follow-up-(\d+)-/.exec(stageId);
  return m ? Number(m[1]) : 0;
};

/** Keeps items of the selected round; 'all' keeps everything. */
export const filterByRound = <T extends { stageId: string }>(items: T[], round: number | 'all') =>
  round === 'all' ? items : items.filter((i) => roundOf(i.stageId) === round);
