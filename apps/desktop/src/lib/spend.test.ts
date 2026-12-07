import { describe, expect, it } from 'vitest';
import { runUsage, spendLine } from './spend.ts';
import { step } from '../test/step-fixture.ts';

describe('runUsage', () => {
  it('adds up every execution of every step, per model, and leaves turns out', () => {
    // The same rows as core's run_spend test in run_tree.rs.
    const usage = runUsage([
      step({ id: 'plan', status: 'done', progress: {
        turns: 1, costUsd: 0.5, inputTokens: 1_000, outputTokens: 200,
        modelUsage: { opus: { inputTokens: 1_000, outputTokens: 200, costUsd: 0.5 } },
      } }),
      step({ id: 'cycle', kind: 'loop', status: 'done' }),
      // Every iteration counts: each row holds only its own execution's spend.
      step({ id: 'edit', loopId: 'cycle', iteration: 1, status: 'done', progress: {
        turns: 4, costUsd: 0.25, cacheReadTokens: 10_000,
        modelUsage: { opus: { cacheReadTokens: 10_000, costUsd: 0.25 } },
      } }),
      step({ id: 'edit', loopId: 'cycle', iteration: 2, status: 'done', progress: {
        costUsd: 0.125, outputTokens: 1_300,
        modelUsage: { haiku: { outputTokens: 1_300, costUsd: 0.125 } },
      } }),
      step({ id: 'check', status: 'done', progress: { turns: 2, premiumRequests: 3 } }),
      step({ id: 'tests', kind: 'command', status: 'done' }),
    ]);
    expect(spendLine(usage)).toBe('$0.88 · 12.5k tokens · 3 premium requests');
    expect(usage.modelUsage).toEqual({
      opus: { inputTokens: 1_000, cacheReadTokens: 10_000, outputTokens: 200, costUsd: 0.75 },
      haiku: { outputTokens: 1_300, costUsd: 0.125 },
    });
  });

  it("counts earlier attempts' cost, with or without a current report", () => {
    // The same rows as core's earlier-cost test in run_tree.rs.
    const usage = runUsage([
      step({ id: 'execute', status: 'done', earlierCostUsd: 0.5, progress: { turns: 2, costUsd: 0.25, inputTokens: 500 } }),
      step({ id: 'review', status: 'pending', earlierCostUsd: 0.125 }),
    ]);
    expect(spendLine(usage)).toBe('$0.88 · 500 tokens');
    expect(spendLine(runUsage([step({ id: 'review', status: 'pending', earlierCostUsd: 0.125 })]))).toBe('$0.13');
  });

  it('is empty for a run that reported no spend, so nothing is shown', () => {
    const usage = runUsage([
      step({ id: 'plan', status: 'done', progress: { lastAction: 'Read a.ts' } }),
      step({ id: 'tests', kind: 'command', status: 'done' }),
    ]);
    expect(usage).toEqual({});
    expect(spendLine(usage)).toBeNull();
    // Turns alone are not a run total.
    expect(spendLine(runUsage([step({ id: 'plan', status: 'done', progress: { turns: 3 } })]))).toBeNull();
  });
});
