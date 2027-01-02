/**
 * Which runner, model and effort an agent step gets, by the engine's rules
 * (whiphand-core's engine/actors.rs). Every view that reads a workflow's runner
 * goes through here; a run's own records are already resolved.
 */
import { flattenSteps, isAgentStep } from '../shared/steps.ts';
import type { Actor, AgentStep, EffortLevel, Step, WorkspaceConfig } from '../shared/types.ts';

export interface ResolvedStep {
  /** Undefined when it cannot be told: no config to ask, or an actor the config lacks. */
  runner?: string;
  model?: string;
  effort?: EffortLevel;
  /** The actor whose settings apply: defined, and not overruled by another step runner. */
  actor?: Actor;
  /** The step names an actor the config does not define; the engine refuses to run it. */
  unknownActor?: string;
}

/** Blank is absent, as core's `optional_text` has it. */
function text(value: string | undefined): string | undefined {
  return value === undefined || value.trim() === '' ? undefined : value;
}

/** The named actor. Own keys only: `toString` is a legal actor name. */
export function findActor(config: WorkspaceConfig | null, name: string | undefined): Actor | undefined {
  const actors = config?.actors;
  return actors && name !== undefined && Object.hasOwn(actors, name) ? actors[name] : undefined;
}

/** `config` is the resolved workspace config, or null while it is unknown. */
export function resolveStep(
  step: Pick<AgentStep, 'actor' | 'runner' | 'model' | 'effort'>,
  config: WorkspaceConfig | null,
): ResolvedStep {
  const name = text(step.actor);
  let runner = text(step.runner);
  let model = text(step.model);
  let effort = step.effort;
  const named = findActor(config, name);
  // Another harness's model and effort mean nothing to this step's runner.
  const actor = named && (runner === undefined || runner === named.runner) ? named : undefined;
  if (actor) {
    runner = actor.runner;
    model ??= text(actor.model);
    effort ??= actor.effort;
  }
  const unknownActor = config !== null && name !== undefined && !named ? name : undefined;
  // No default for a step whose actor is missing or not yet known: it would be a guess.
  if (runner === undefined && (name === undefined || named)) runner = config?.defaults.runner;
  return {
    ...(runner === undefined ? {} : { runner }),
    ...(model === undefined ? {} : { model }),
    ...(effort === undefined ? {} : { effort }),
    ...(actor ? { actor } : {}),
    ...(unknownActor === undefined ? {} : { unknownActor }),
  };
}

/**
 * The runners of every agent step under `steps`, without duplicates. `complete`
 * is false when some step's runner cannot be told, so a catalog built from the
 * list is not grounds to call a name wrong.
 */
export function resolvedRunners(
  steps: Step[], config: WorkspaceConfig | null,
): { runners: string[]; complete: boolean } {
  const all = flattenSteps(steps).map(f => f.step).filter(isAgentStep).map(step => resolveStep(step, config).runner);
  const known = all.filter((runner): runner is string => runner !== undefined);
  return { runners: [...new Set(known)], complete: known.length === all.length };
}
