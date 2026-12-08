import { describe, expect, it } from 'vitest';
import { firstLine, unfence } from './util.ts';

describe('run prompt text', () => {
  const fenced = '```\nAdd search to the products list.\n\n- Backend: filter by status\n```';
  it('firstLine skips blank lines and code fences', () => {
    expect(firstLine(fenced)).toBe('Add search to the products list.');
    expect(firstLine('\n  ~~~md\nTitle\nrest')).toBe('Title');
    expect(firstLine('Plain title\nmore')).toBe('Plain title');
    expect(firstLine('```\n```')).toBe('');
  });
  it('unfence drops a fence wrapping the whole prompt only', () => {
    expect(unfence(fenced)).toBe('Add search to the products list.\n\n- Backend: filter by status');
    const inner = 'Fix this:\n```\ncode\n```';
    expect(unfence(inner)).toBe(inner);
  });
});
