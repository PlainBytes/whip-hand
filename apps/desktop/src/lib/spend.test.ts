import { describe, expect, it } from 'vitest';
import { costReport, runUsage, spendLine } from './spend.ts';
import { step } from '../test/step-fixture.ts';

describe('spendLine', () => {
  it('is the price alone', () => {
    expect(spendLine({ costUsd: 0.4213, inputTokens: 5 })).toBe('$0.42');
    expect(spendLine({ turns: 2, costUsd: 1 })).toBe('$1.00');
  });

  it('is null without a USD cost', () => {
    expect(spendLine({ inputTokens: 5, premiumRequests: 1 })).toBeNull();
    expect(spendLine({})).toBeNull();
  });
});

describe('costReport', () => {
  // The same rows as core's cost_report tests in run_tree.rs.
  const rows = [
    step({ id: 'plan', status: 'done', progress: {
      turns: 1, costUsd: 0.5, inputTokens: 1_000, outputTokens: 200,
      modelUsage: { opus: { inputTokens: 1_000, outputTokens: 200, costUsd: 0.5 } },
    } }),
    step({ id: 'cycle', kind: 'loop', status: 'done' }),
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
  ];

  it('totals the run, lists each model first seen first and each execution that reported', () => {
    const report = costReport(rows);
    expect(report.total).toEqual(runUsage(rows));
    expect(report.models.map(m => m.model)).toEqual(['opus', 'haiku']);
    expect(report.models[0]).toStrictEqual({
      model: 'opus', costUsd: 0.75, inputTokens: 1_000, cacheReadTokens: 10_000, outputTokens: 200,
    });
    expect(report.models[1].inputTokens).toBeUndefined();
    expect(report.steps.map(s => s.label)).toEqual(['plan', 'edit · cycle 1', 'edit · cycle 2', 'check']);
    // A copilot row: absent figures stay absent, never 0.
    expect(report.steps[3]).toStrictEqual({ key: rows[4].key, label: 'check', turns: 2, premiumRequests: 3 });
  });

  it("names the execution and counts earlier attempts' cost", () => {
    const row = step({
      id: 'execute', loopId: 'cycle', iteration: 2, status: 'done',
      outerLoops: [{ id: 'build', iteration: 1, stage: '01-a' }],
      runner: 'claude', model: 'opus', earlierCostUsd: 0.5, progress: { costUsd: 0.25 },
    });
    const report = costReport([row]);
    expect(report.steps).toStrictEqual([{
      key: row.key, label: 'execute · build 01-a › cycle 2', runner: 'claude', model: 'opus', costUsd: 0.75,
    }]);
    expect(report.models).toEqual([]);
    const retried = step({
      id: 'accept', stagesId: 'build', loopId: 'build', iteration: 2, stage: '01-a', status: 'done',
      progress: { turns: 1 },
    });
    expect(costReport([retried]).steps[0].label).toBe('accept · build 01-a attempt 2');
  });

  it('is empty when nothing reported usage', () => {
    expect(costReport([
      step({ id: 'plan', status: 'pending' }),
      step({ id: 'go', status: 'done', progress: { lastAction: 'Read a' } }),
    ])).toEqual({ total: {}, models: [], steps: [] });
  });
});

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
    expect(spendLine(usage)).toBe('$0.88');
    expect(usage.premiumRequests).toBe(3);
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
    expect(spendLine(usage)).toBe('$0.88');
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
