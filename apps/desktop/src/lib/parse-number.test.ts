import { describe, expect, it } from 'vitest';
import { parsePositiveInt, parsePositiveUsd } from './parse-number.ts';

describe('parsePositiveInt', () => {
  it('reads a positive whole number, ignoring surrounding whitespace', () => {
    expect(parsePositiveInt('1')).toBe(1);
    expect(parsePositiveInt('  12 ')).toBe(12);
    expect(parsePositiveInt('007')).toBe(7);
  });

  it('rejects trailing junk that parseInt would silently drop', () => {
    expect(parsePositiveInt('12abc')).toBeUndefined();
    expect(parsePositiveInt('3.5')).toBeUndefined();
    expect(parsePositiveInt('1 2')).toBeUndefined();
  });

  it('rejects the forms Number alone would accept', () => {
    expect(parsePositiveInt('1e3')).toBeUndefined();
    expect(parsePositiveInt('0x10')).toBeUndefined();
    expect(parsePositiveInt('+4')).toBeUndefined();
    expect(parsePositiveInt('')).toBeUndefined();
    expect(parsePositiveInt('   ')).toBeUndefined();
  });

  it('rejects zero, negatives, and counts too large to hold exactly', () => {
    expect(parsePositiveInt('0')).toBeUndefined();
    expect(parsePositiveInt('-1')).toBeUndefined();
    expect(parsePositiveInt('99999999999999999999')).toBeUndefined();
  });
});

describe('parsePositiveUsd', () => {
  it('reads a positive dollar amount, with or without a $', () => {
    expect(parsePositiveUsd('2')).toBe(2);
    expect(parsePositiveUsd(' 0.5 ')).toBe(0.5);
    expect(parsePositiveUsd('$1.25')).toBe(1.25);
    expect(parsePositiveUsd('.75')).toBe(0.75);
  });

  it('rejects blank, zero, negatives and lenient number forms', () => {
    for (const raw of ['', '0', '0.0', '-1', '1e3', '0x10', '1.2.3', '2 dollars', 'Infinity']) {
      expect(parsePositiveUsd(raw)).toBeUndefined();
    }
  });
});
