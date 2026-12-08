/**
 * The rows of both feeds, ordered by `seq`: what a stable sort of `a` then `b`
 * gives, in one pass when both already are in order (the live case, run on
 * every store flush).
 */
import type { LogRow } from '../shared/log-rows.ts';

function isSortedBySeq(rows: readonly LogRow[]): boolean {
  for (let i = 1; i < rows.length; i++) {
    if (rows[i].seq < rows[i - 1].seq) return false;
  }
  return true;
}

export function mergeLogRows(a: readonly LogRow[], b: readonly LogRow[]): LogRow[] {
  // A resumed journal restarts `seq`, so order cannot be assumed.
  if (!isSortedBySeq(a) || !isSortedBySeq(b)) return [...a, ...b].sort((x, y) => x.seq - y.seq);
  const merged = new Array<LogRow>(a.length + b.length);
  let i = 0;
  let j = 0;
  for (let k = 0; k < merged.length; k++) {
    merged[k] = j >= b.length || (i < a.length && a[i].seq <= b[j].seq) ? a[i++] : b[j++];
  }
  return merged;
}
