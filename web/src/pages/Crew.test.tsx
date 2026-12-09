import { describe, expect, it } from 'vitest';
import { crewNodes } from './Crew.tsx';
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
      { name: 'engineer', state: 'working', label: 'Fix it', activity: 'Edit: greet.js' },
      { name: 'tester', state: 'failed', label: 'Check it', activity: undefined },
      { name: 'general-purpose', state: 'done', label: 'Look around', activity: undefined },
    ]);
  });
});
