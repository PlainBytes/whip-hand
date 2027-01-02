/**
 * Actors as the Preferences and Settings pages edit them. The rules are
 * whiphand-core's (config.rs): the name pattern, and which actors it ships.
 */
import type { Actor } from '../shared/types.ts';
import type { ConfigKey, PartialConfig } from '../shared/core-types.ts';

/** The actors core's default config defines: they can be changed, never removed. */
export const BUILT_IN_ACTORS = ['planner', 'executor', 'reviewer', 'summarizer'];

/** Why `name` cannot be given to a new actor, or null when it can. */
export function actorNameProblem(name: string, actors: Record<string, Actor>): string | null {
  if (name === '') return 'Enter a name for the actor.';
  if (!/^[A-Za-z0-9_-]+$/.test(name)) return 'Use only letters, numbers, "-" and "_".';
  // Own keys only: `toString` is a legal actor name.
  if (Object.hasOwn(actors, name)) return `An actor named '${name}' already exists.`;
  return null;
}

export function withoutActor(actors: Record<string, Actor>, name: string): Record<string, Actor> {
  const { [name]: _removed, ...rest } = actors;
  return rest;
}

/** The key of every leaf `layer` sets, for pinning them through a configSet. */
export function layerKeys(layer: PartialConfig): ConfigKey[] {
  const leaves: [ConfigKey, unknown][] = [
    ['defaults.runner', layer.defaults?.runner],
    ['on_findings', layer.on_findings],
    ['loop.max_iterations', layer.loop?.max_iterations],
    ['artifacts_dir', layer.artifacts_dir],
    ['runs.max_retained', layer.runs?.max_retained],
    ['runs.auto_name', layer.runs?.auto_name],
    ['runs.max_attachment_mb', layer.runs?.max_attachment_mb],
  ];
  return [
    ...leaves.filter(([, value]) => value !== undefined).map(([key]) => key),
    ...Object.keys(layer.actors ?? {}).map((name): ConfigKey => `actors.${name}`),
  ];
}
