/**
 * What a run spent. A step's pill, a stage's header and the run's total show
 * only the price (`spendLine`); the Costs tab shows the rest (`costReport`).
 * Pure, like stage-rollup.ts; core's `spend_line`, `run_usage` and
 * `cost_report` in run_tree.rs.
 */
import type { StepState } from '../state/store.ts';
import type { LeafNode } from './run-tree.ts';
import { formatUsd } from '../shared/format.ts';
import { sumUsage, type UsageCounters } from '../shared/log-rows.ts';

/**
 * `$0.75`: one usage's price; null without a USD cost, so a surface shows
 * nothing rather than a zero. Core's `spend_line`.
 */
export function spendLine(usage: UsageCounters): string | null {
  return usage.costUsd === undefined ? null : formatUsd(usage.costUsd);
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

/** What one model took across the run. A figure nobody reported is absent. */
export type ModelCost = { model: string } & NonNullable<UsageCounters['modelUsage']>[string];

/** What one step execution took. A figure it did not report is absent. */
export interface StepCost extends Omit<UsageCounters, 'modelUsage'> {
  /** The row's execution key, unique among the rows. */
  key: string;
  /** The step id, then where it ran: `execute · build 01-a › cycle 2`. */
  label: string;
  runner?: string;
  model?: string;
}

/** A run's spend in full: what the Costs tab shows. */
export interface CostReport {
  /** `runUsage` of the rows. */
  total: UsageCounters;
  /** One per model in `total.modelUsage`, first seen first. */
  models: ModelCost[];
  /** One per execution that reported any usage, in run order. */
  steps: StepCost[];
}

/**
 * `execute · build 01-a › cycle 2`: the step id, then the loops and stages
 * around this execution, outermost first. Core's `execution_label`.
 */
function executionLabel(row: StepState): string {
  const frame = (id: string, iteration?: number, stage?: string): string => {
    // A stage's iteration is its attempt: only a retry says so.
    if (stage !== undefined) {
      return iteration !== undefined && iteration > 1 ? `${id} ${stage} attempt ${iteration}` : `${id} ${stage}`;
    }
    return iteration === undefined ? id : `${id} ${iteration}`;
  };
  const around = (row.outerLoops ?? []).map(l => frame(l.id, l.iteration, l.stage));
  const parent = row.loopId ?? row.stagesId;
  if (parent !== undefined) around.push(frame(parent, row.iteration, row.stage));
  return around.length === 0 ? row.id : `${row.id} · ${around.join(' › ')}`;
}

/** The run's spend by total, by model and by step execution. Core's `cost_report`. */
export function costReport(steps: readonly StepState[]): CostReport {
  const total = runUsage(steps);
  const models = Object.entries(total.modelUsage ?? {}).map(([model, one]) => ({ ...one, model }));
  const rows = steps.flatMap((row): StepCost[] => {
    const { modelUsage, ...usage } = sumRows([row]);
    if (Object.keys(usage).length === 0 && modelUsage === undefined) return [];
    return [{
      ...usage,
      key: row.key,
      label: executionLabel(row),
      ...(row.runner === undefined ? {} : { runner: row.runner }),
      ...(row.model === undefined ? {} : { model: row.model }),
    }];
  });
  return { total, models, steps: rows };
}
