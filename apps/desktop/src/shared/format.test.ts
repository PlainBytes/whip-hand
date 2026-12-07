import { describe, expect, it } from 'vitest';
import { formatTokens, formatUsd } from './format.ts';
import { usageBreakdown } from './log-rows.ts';

// The same cases as core's format.rs and log_rows.rs tests, so the desktop,
// the TUI and the CLI spell a figure alike.

describe('formatUsd', () => {
  it('rounds to the cent', () => {
    expect(formatUsd(0.4166)).toBe('$0.42');
    expect(formatUsd(3)).toBe('$3.00');
  });
});

describe('formatTokens', () => {
  it.each([
    [0, '0'],
    [950, '950'],
    [1000, '1k'],
    [12_345, '12.3k'],
    [99_960, '100k'],
    [123_456, '123k'],
    [999_499, '999k'],
    [999_500, '1M'],
    [1_234_567, '1.2M'],
    [250_000_000, '250M'],
  ])('%d reads %s', (n, text) => {
    expect(formatTokens(n)).toBe(text);
  });
});

describe('usageBreakdown', () => {
  it('lists the counts reported, then each model', () => {
    expect(usageBreakdown({
      costUsd: 0.42, inputTokens: 12, cacheReadTokens: 30_604, outputTokens: 1_234,
      modelUsage: {
        'claude-opus-4-5': { inputTokens: 10, outputTokens: 1_200, costUsd: 0.4 },
        'claude-haiku-4-5': { cacheReadTokens: 30_604 },
        empty: {},
      },
    })).toEqual([
      'input 12 · cache read 30.6k · output 1.2k',
      'claude-opus-4-5 · $0.40 · 1.2k tokens',
      'claude-haiku-4-5 · 30.6k tokens',
    ]);
  });

  it('is empty for counters with no tokens: copilot, or an older run', () => {
    expect(usageBreakdown({ turns: 3, premiumRequests: 1 })).toEqual([]);
    expect(usageBreakdown({ turns: 3, costUsd: 0.5 })).toEqual([]);
  });
});
