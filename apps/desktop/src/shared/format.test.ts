import { describe, expect, it } from 'vitest';
import { formatTokens, formatUsd } from './format.ts';

// The same cases as core's format.rs tests, so the desktop,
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
