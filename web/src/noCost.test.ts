import { describe, expect, it } from 'vitest';

const files = import.meta.glob(['./**/*.{ts,tsx,css}', '!./**/*.test.{ts,tsx}'], { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

describe('no cost, budget or usage UI', () => {
  it('has no money helpers, cost fields or usage client in the sources', () => {
    const bad = /money\(|usd\(|maxBudgetUsd|budgetUsd|fetchUsage|costUsd|costs? money|\.usage-/i;
    expect(Object.keys(files).length).toBeGreaterThan(10);
    expect(Object.keys(files).filter((p) => bad.test(files[p]))).toEqual([]);
  });
});
