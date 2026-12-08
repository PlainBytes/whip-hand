import { describe, expect, it } from 'vitest';
import { mergeLogRows } from './merge-log-rows.ts';
import type { LogRow } from '../shared/log-rows.ts';

/** `text` names the source and position, so equal-`seq` ordering shows. */
function rows(source: string, ...seqs: number[]): LogRow[] {
  return seqs.map((seq, i) => ({ seq, ts: 't', kind: 'step:log', text: `${source}${i}` }));
}

const texts = (list: LogRow[]) => list.map(r => r.text);
const reference = (a: LogRow[], b: LogRow[]) => [...a, ...b].sort((x, y) => x.seq - y.seq);

describe('mergeLogRows', () => {
  it('merges two sorted inputs into seq order', () => {
    expect(texts(mergeLogRows(rows('a', 1, 4, 5), rows('b', 2, 3, 6)))).toEqual(['a0', 'b0', 'b1', 'a1', 'a2', 'b2']);
  });

  it('puts rows from a before rows from b on equal seq', () => {
    expect(texts(mergeLogRows(rows('a', 1, 2, 2), rows('b', 1, 2)))).toEqual(['a0', 'b0', 'a1', 'a2', 'b1']);
  });

  it('returns the other input in order when either is empty', () => {
    expect(texts(mergeLogRows([], rows('b', 1, 2)))).toEqual(['b0', 'b1']);
    expect(texts(mergeLogRows(rows('a', 1, 2), []))).toEqual(['a0', 'a1']);
    expect(mergeLogRows([], [])).toEqual([]);
  });

  it('sorts an unsorted input the way a stable sort of a then b does', () => {
    for (const [a, b] of [
      [rows('a', 3, 1, 2), rows('b', 2, 4)],
      [rows('a', 1, 2), rows('b', 5, 1, 2)],
      [rows('a', 420, 1), rows('b', 2, 1)],
    ]) {
      expect(mergeLogRows(a, b)).toEqual(reference(a, b));
    }
  });

  it('matches the reference expression across many generated inputs', () => {
    // A seeded generator, so a failure reproduces.
    let state = 42;
    const next = (n: number) => {
      state = (state * 48271) % 2147483647;
      return state % n;
    };
    for (let round = 0; round < 500; round++) {
      // A narrow seq range, so duplicates are common.
      const seqs = () => Array.from({ length: next(12) }, () => next(8));
      const sorted = round % 4 !== 0;
      const make = (source: string) => {
        const values = seqs();
        return rows(source, ...(sorted ? values.sort((x, y) => x - y) : values));
      };
      const a = make('a');
      const b = make('b');
      expect(mergeLogRows(a, b)).toEqual(reference(a, b));
    }
  });
});
