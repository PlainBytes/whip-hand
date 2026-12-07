/**
 * The closed set of things whiphand can lose without stopping (invariant 7),
 * as whiphand-core's degradations.rs has it: a capability that degraded is
 * recorded in the run manifest, and the run views show a line for it.
 * Safety-relevant losses (the git write-guard on a `writes: false` step, say)
 * do not appear here as warnings; they fail the step.
 *
 * The same ids are the vocabulary doctor uses for machine-level facts.
 */
export const DEGRADATION_IDS = [
  /** The workspace is not a git repository, so the read-only tree assertion is off. */
  'git-guard',
  /** The step diff could not be produced. */
  'diff',
  /** The runner reports no await-state (a per-runner gap, not a per-OS one). */
  'await-state',
  /** The runner's hooks were dropped. */
  'hooks',
  /** Pruning an old run directory failed; the run itself is unaffected. */
  'retention',
  /** Workspace canonicalization failed; identity fell back to the lexical form. */
  'workspace-identity',
  /** No process guard in a non-packaged run: grandchildren may outlive a crash. */
  'process-containment',
  /** The tree could not be snapshotted as the run stopped, so a resume cannot diff against it. */
  'stopped-tree',
  /** doctor: no POSIX shell was found, so command steps refuse to run. */
  'posix-shell',
  /** doctor: `git` is a `.cmd` wrapper. */
  'git-wrapper',
  /** doctor: git refuses the workspace repository (dubious ownership). */
  'git-ownership',
  /** doctor: the remote token file's mode cannot be enforced on this OS. */
  'token-file-mode',
  /** doctor: the workspace path leaves too little headroom under the 260-character limit. */
  'long-path',
  /** run: the worktree could not start from the base's synced upstream. */
  'worktree-sync',
  /** An MCP or plugin restriction the step's runner cannot enforce. */
  'agent-restrictions',
  /** An interactive session's token usage could not be read; the step keeps its harvest's. */
  'usage',
  /** An agent step's context pack could not include the working diff; the pack says so and the step runs. */
  'context-pack',
  /** An agent step's `tools:` allowlist could not be applied; the step runs with the runner's default tools. */
  'tools',
  /** An agent step's `max_budget_usd` is not capped by its runner: checked after the step, or (no USD cost) not at all. */
  'budget',
  /** A run with a budget spawned something with no USD cost (copilot, an interactive session); it counts $0. Reported once per run. */
  'run-budget',
  /** An agent step's `fallback_model` has no flag on its runner; the step runs on its model alone. */
  'fallback-model',
] as const;

export type DegradationId = (typeof DEGRADATION_IDS)[number];

export const DEGRADATION_LABELS: Record<DegradationId, string> = {
  'git-guard': 'Read-only tree guard off (not a git repository)',
  diff: 'Step diff unavailable',
  'await-state': 'Await-state unavailable for this runner',
  hooks: 'Runner hooks dropped',
  retention: 'Old run directories could not be pruned',
  'workspace-identity': 'Workspace identity not canonicalized',
  'process-containment': 'Process containment unavailable',
  'stopped-tree': 'Stopped-tree snapshot unavailable',
  'posix-shell': 'No POSIX shell found',
  'git-wrapper': 'git is a .cmd wrapper',
  'git-ownership': 'git refuses this repository (dubious ownership)',
  'token-file-mode': 'Remote token file mode is not enforceable',
  'long-path': 'Workspace path leaves little headroom under 260 characters',
  'worktree-sync': 'Worktree started from the local base, not its upstream',
  'agent-restrictions': 'Agent restriction not enforceable for this runner',
  usage: 'Session usage unavailable',
  'context-pack': 'Context pack without the diff',
  tools: 'Built-in tool allowlist not enforced for this runner',
  budget: 'Step budget not enforced by this runner',
  'run-budget': 'Run budget counts some spawns as $0',
  'fallback-model': 'Fallback model not supported by this runner',
};

export function isDegradationId(value: string): value is DegradationId {
  return (DEGRADATION_IDS as readonly string[]).includes(value);
}

/** One rendered line: `<label> — <reason>`, with the step when it is step-scoped. */
export function degradationLine(d: { capability: string; reason: string; stepId?: string }): string {
  const label = isDegradationId(d.capability) ? DEGRADATION_LABELS[d.capability] : d.capability;
  return `${label}${d.stepId === undefined ? '' : ` [${d.stepId}]`} — ${d.reason}`;
}
