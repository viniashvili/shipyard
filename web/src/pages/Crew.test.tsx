import { describe, expect, it } from 'vitest';
import { crewDoing, crewNodes, crewRuns } from './Crew.tsx';
import type { Run } from '../types.ts';

const inv = (id: string, agent: string, status: string, label: string, activity?: string) =>
  ({ id, agent, model: 'haiku', label, status, startedAt: '', activity });

describe('crewNodes', () => {
  it('lists only the agents the run called, each working, done or failed', () => {
    const run = { invocations: [
      inv('o1', 'orchestrator', 'running', 'Task'),
      inv('e1', 'engineer', 'done', 'Build it'),
      inv('e2', 'engineer', 'running', 'Fix it', 'Edit: greet.js'),
      inv('t1', 'tester', 'failed', 'Check it'),
      inv('g1', 'general-purpose', 'done', 'Look around'),
    ] } as unknown as Run;
    expect(crewNodes(run)).toEqual([
      { name: 'engineer', state: 'working', calls: 2, label: 'Fix it', activity: 'Edit: greet.js' },
      { name: 'tester', state: 'failed', calls: 1, label: 'Check it', activity: undefined },
      { name: 'general-purpose', state: 'done', calls: 1, label: 'Look around', activity: undefined },
    ]);
  });
});

describe('crewRuns', () => {
  const run = (id: string, status: string, createdAt: string, updatedAt: string) => ({ id, status, createdAt, updatedAt }) as unknown as Run;
  const runs = [run('a', 'completed', '1', '9'), run('b', 'running', '3', '5'), run('c', 'queued', '2', '4')];

  it('lists every working run, oldest first', () => expect(crewRuns(runs).map((r) => r.id)).toEqual(['c', 'b']));
  it('else the most recent run', () => expect(crewRuns([runs[0], run('d', 'failed', '0', '1')]).map((r) => r.id)).toEqual(['a']));
  it('is empty without runs', () => expect(crewRuns([])).toEqual([]));
});

describe('crewDoing', () => {
  const r = (status: string, invocations: unknown[]) => ({ status, invocations }) as unknown as Run;
  it('counts working agents', () => expect(crewDoing(r('running', [inv('e1', 'engineer', 'running', 'x'), inv('t1', 'tester', 'running', 'y')]))).toBe('2 agents working'));
  it('says one agent', () => expect(crewDoing(r('running', [inv('e1', 'engineer', 'running', 'x')]))).toBe('1 agent working'));
  it('says the orchestrator plans when no agent works', () => expect(crewDoing(r('running', [inv('o', 'orchestrator', 'running', 'x')]))).toBe('Orchestrator is planning'));
  it('is silent for finished runs', () => expect(crewDoing(r('completed', []))).toBeUndefined());
});
