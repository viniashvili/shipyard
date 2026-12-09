import { describe, expect, it } from 'vitest';
import { byGroup } from './groups.ts';

describe('byGroup', () => {
  it('orders built-in groups first, then custom ones, then ungrouped', () => {
    const items = [
      { name: 'helper' }, { name: 'cto', group: 'C-level' }, { name: 'mine', group: 'Data' },
      { name: 'engineer', group: 'Engineering' }, { name: 'tester', group: 'Quality' }, { name: 'frontend', group: 'Engineering' },
    ];
    expect(byGroup(items).map(([g, list]) => [g, list.map((i) => i.name)])).toEqual([
      ['Engineering', ['engineer', 'frontend']], ['Quality', ['tester']], ['C-level', ['cto']], ['Data', ['mine']], ['Other', ['helper']],
    ]);
  });
});
