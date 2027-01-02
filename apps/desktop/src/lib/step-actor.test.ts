import { describe, expect, it } from 'vitest';
import { resolveStep, resolvedRunners } from './step-actor.ts';
import type { AgentStep, Step, WorkspaceConfig } from '../shared/types.ts';

const CONFIG = {
  defaults: { runner: 'opencode' },
  actors: { reviewer: { runner: 'copilot', model: 'actor-model', effort: 'high' } },
} as unknown as WorkspaceConfig;

type Keys = Pick<AgentStep, 'actor' | 'runner' | 'model' | 'effort'>;

/** Runner, model and effort only: the cases of engine/actors.rs's tests. */
function resolved(keys: Keys): Array<string | undefined> {
  const { runner, model, effort } = resolveStep(keys, CONFIG);
  return [runner, model, effort];
}

describe('resolveStep', () => {
  it('takes all three from an actor alone', () => {
    expect(resolved({ actor: 'reviewer' })).toEqual(['copilot', 'actor-model', 'high']);
  });

  it('lets the step\'s own model and effort win', () => {
    expect(resolved({ actor: 'reviewer', model: 'own' })).toEqual(['copilot', 'own', 'high']);
    expect(resolved({ actor: 'reviewer', effort: 'low' })).toEqual(['copilot', 'actor-model', 'low']);
  });

  it('drops the actor\'s model and effort under a different step runner', () => {
    expect(resolved({ actor: 'reviewer', runner: 'claude' })).toEqual(['claude', undefined, undefined]);
    expect(resolved({ actor: 'reviewer', runner: 'claude', model: 'own' })).toEqual(['claude', 'own', undefined]);
  });

  it('keeps them under the same step runner', () => {
    expect(resolved({ actor: 'reviewer', runner: 'copilot' })).toEqual(['copilot', 'actor-model', 'high']);
  });

  it('uses the default runner with the step\'s own settings when neither key is there', () => {
    expect(resolved({})).toEqual(['opencode', undefined, undefined]);
    expect(resolved({ model: 'own', effort: 'max' })).toEqual(['opencode', 'own', 'max']);
  });

  it('flags an unknown actor, and guesses no runner for it', () => {
    expect(resolveStep({ actor: 'ghost' }, CONFIG)).toEqual({ unknownActor: 'ghost' });
    expect(resolveStep({ actor: 'ghost', runner: 'claude' }, CONFIG)).toEqual({ runner: 'claude', unknownActor: 'ghost' });
    // An own key only: every object has a `toString`.
    expect(resolveStep({ actor: 'toString' }, CONFIG)).toEqual({ unknownActor: 'toString' });
  });

  it('without a config says only what the step says', () => {
    expect(resolveStep({ actor: 'reviewer' }, null)).toEqual({});
    expect(resolveStep({}, null)).toEqual({});
    expect(resolveStep({ runner: 'claude', model: 'm' }, null)).toEqual({ runner: 'claude', model: 'm' });
  });
});

describe('resolvedRunners', () => {
  const steps = [
    { kind: 'agent', id: 'a', actor: 'reviewer' },
    { kind: 'loop', id: 'l', until: 'b', steps: [{ kind: 'agent', id: 'b' }, { kind: 'agent', id: 'c', runner: 'copilot' }] },
  ] as unknown as Step[];

  it('lists each resolved runner once, through containers', () => {
    expect(resolvedRunners(steps, CONFIG)).toEqual({ runners: ['copilot', 'opencode'], complete: true });
  });

  it('says so when a runner cannot be told', () => {
    expect(resolvedRunners(steps, null)).toEqual({ runners: ['copilot'], complete: false });
  });
});
