/**
 * What a run spent, spelled the one way every surface of the run page shows
 * it: a step's pill, a stage's header and the run's total. Pure, like
 * stage-rollup.ts; core's `spend_line` and `run_usage` in run_tree.rs.
 */
import type { StepState } from '../state/store.ts';
import type { LeafNode } from './run-tree.ts';
import { formatUsd } from '../shared/format.ts';
import { sumUsage, usageParts, type UsageCounters } from '../shared/log-rows.ts';

/**
 * `3 turns · $0.75 · 120 tokens`: one usage's reported parts; null when
 * nothing was reported, so a surface shows nothing rather than zeroes.
 */
export function spendLine(usage: UsageCounters): string | null {
  const parts = usageParts(usage, formatUsd);
  return parts.length === 0 ? null : parts.join(' · ');
}

/** Every row's usage, and its earlier attempts' cost, added up; empty when none reported any. */
function sumRows(rows: readonly StepState[]): UsageCounters {
  let total: UsageCounters = {};
  for (const row of rows) {
    if (row.progress !== undefined) total = sumUsage(total, row.progress);
    // Earlier attempts' cost counts, as a step's budget counts it (core's `sum_rows`).
    if (row.earlierCostUsd !== undefined) total = sumUsage(total, { costUsd: row.earlierCostUsd });
  }
  return total;
}

/**
 * What one step spent across every execution folded into its pill: each loop
 * iteration (or round of an outer loop) is its own row holding only that
 * execution's spend, since step:start starts a row's usage over, so they add
 * up. Core's `leaf_usage`.
 */
export function leafUsage(node: LeafNode): UsageCounters {
  return sumRows(node.executions);
}

/**
 * What the whole run spent: every row's usage added up, every execution of
 * every step and iteration (each row holds only its own execution's spend),
 * `modelUsage` per model. Turns are left out: a sum of turns across
 * unrelated sessions says nothing. Empty when no step reported anything.
 */
export function runUsage(steps: readonly StepState[]): UsageCounters {
  const total = sumRows(steps);
  delete total.turns;
  return total;
}
