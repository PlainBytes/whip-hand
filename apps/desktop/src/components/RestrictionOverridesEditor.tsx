import { Switch, Text } from '@fluentui/react-components';
import { RestrictionPicker } from '../workflow-editor/RestrictionPicker.tsx';
import { flattenSteps, isAgentStep } from '../shared/steps.ts';
import type { Restriction, Workflow } from '../shared/types.ts';
import type {
  RestrictionOverride, RunRestrictionOverrides, TargetRestrictionOverride,
} from '../shared/protocol.gen.ts';

type Kind = 'mcp' | 'plugins';

const KIND_LABEL: Record<Kind, string> = { mcp: 'MCP servers', plugins: 'Plugins' };

export interface RestrictionOffer {
  names: string[];
  /** The list is complete enough to call an unmatched name wrong. */
  complete: boolean;
}

export interface RestrictionOverridesEditorProps {
  workflow: Workflow;
  value: RunRestrictionOverrides | undefined;
  /** `undefined` when nothing is overridden. */
  onChange: (next: RunRestrictionOverrides | undefined) => void;
  /** Catalog names; the workflow's own servers are added here. */
  mcp: RestrictionOffer;
  plugins: RestrictionOffer;
}

/** The picker's `Restriction` as a run override. `inheritable` is true for a step. */
export function toOverride(restriction: Restriction | undefined, inheritable: boolean): RestrictionOverride {
  if (restriction?.allow !== undefined) return { mode: 'allow', names: [...restriction.allow] };
  if (restriction?.deny !== undefined) {
    // On a step an empty deny list is how "All" is written.
    if (inheritable && restriction.deny.length === 0) return { mode: 'all' };
    return { mode: 'deny', names: [...restriction.deny] };
  }
  return { mode: inheritable ? 'inherit' : 'all' };
}

/** The reverse of {@link toOverride}: what the picker shows for a stored override. */
function toRestriction(override: RestrictionOverride, inheritable: boolean): Restriction | undefined {
  switch (override.mode) {
    case 'inherit': return undefined;
    case 'all': return inheritable ? { deny: [] } : {};
    case 'allow': return { allow: override.names ?? [] };
    case 'deny': return { deny: override.names ?? [] };
  }
}

function summary(restriction: Restriction | undefined, inheritable: boolean): string {
  if (restriction?.allow !== undefined) return `Only: ${restriction.allow.join(', ') || 'none'}`;
  if (restriction?.deny !== undefined) {
    return restriction.deny.length === 0 ? 'All' : `All except: ${restriction.deny.join(', ')}`;
  }
  return inheritable ? 'Inherit from workflow' : 'All';
}

function agentStepsOf(workflow: Workflow) {
  return flattenSteps(workflow.steps).map(f => f.step).filter(isAgentStep);
}

function assemble(
  workflow: TargetRestrictionOverride | undefined,
  steps: Array<[string, TargetRestrictionOverride]>,
): RunRestrictionOverrides | undefined {
  const next: RunRestrictionOverrides = {
    ...(workflow && Object.keys(workflow).length > 0 ? { workflow } : {}),
    ...(steps.length > 0 ? { steps: Object.fromEntries(steps) } : {}),
  };
  return Object.keys(next).length > 0 ? next : undefined;
}

/**
 * Drops overrides of steps the workflow no longer has as agent steps (it can be
 * edited after a draft is saved). They have no row to switch them off, and core
 * refuses the run over them.
 */
export function pruneOverrides(
  value: RunRestrictionOverrides | undefined, workflow: Workflow,
): RunRestrictionOverrides | undefined {
  if (value === undefined) return undefined;
  const ids = new Set(agentStepsOf(workflow).map(step => step.id));
  if (ids.size === 0) return undefined;
  return assemble(value.workflow, Object.entries(value.steps ?? {}).filter(([id]) => ids.has(id)));
}

/** How many `whiphand run` flags the overrides add: one per kind set per target. */
export function countRestrictionOverrides(overrides: RunRestrictionOverrides | undefined): number {
  const targets = [overrides?.workflow, ...Object.values(overrides?.steps ?? {})];
  return targets.reduce(
    (total, target) => total + (target?.mcp ? 1 : 0) + (target?.plugins ? 1 : 0), 0,
  );
}

interface RowProps {
  /** `workflow` or `step-<id>`, for test ids. */
  target: string;
  label: string;
  inheritable: boolean;
  current: Record<Kind, Restriction | undefined>;
  override: TargetRestrictionOverride | undefined;
  offers: Record<Kind, RestrictionOffer>;
  onChange: (next: TargetRestrictionOverride) => void;
}

function Row({ target, label, inheritable, current, override, offers, onChange }: RowProps) {
  function set(kind: Kind, next: RestrictionOverride | undefined): void {
    const copy = { ...override };
    if (next === undefined) delete copy[kind]; else copy[kind] = next;
    onChange(copy);
  }

  return (
    <div role="group" aria-label={label} style={{ display: 'flex', flexDirection: 'column', gap: 6, minWidth: 0 }}>
      <Text weight="semibold">{label}</Text>
      {(['mcp', 'plugins'] as const).map(kind => {
        const chosen = override?.[kind];
        const testId = `restriction-override-${target}-${kind}`;
        return (
          <div key={kind} style={{ display: 'flex', flexDirection: 'column', gap: 4, paddingLeft: 8, minWidth: 0 }}>
            <Text size={200} style={{ color: 'var(--colorNeutralForeground3)', overflowWrap: 'anywhere' }}>
              {KIND_LABEL[kind]}: {summary(current[kind], inheritable)}
            </Text>
            <Switch
              data-testid={`${testId}-switch`}
              label="Override for this run"
              checked={chosen !== undefined}
              onChange={(_e, data) => set(kind, data.checked ? toOverride(current[kind], inheritable) : undefined)}
            />
            {chosen !== undefined && (
              <RestrictionPicker
                label={KIND_LABEL[kind]}
                testId={`${testId}-picker`}
                value={toRestriction(chosen, inheritable)}
                inheritable={inheritable}
                offered={offers[kind].names}
                complete={offers[kind].complete}
                onChange={next => set(kind, toOverride(next, inheritable))}
              />
            )}
          </div>
        );
      })}
    </div>
  );
}

/**
 * MCP and plugin restrictions for one run: what the workflow says for itself and
 * for each agent step, and a switch to replace either for this run only.
 */
export function RestrictionOverridesEditor({ workflow, value, onChange, mcp, plugins }: RestrictionOverridesEditorProps) {
  const steps = agentStepsOf(workflow);
  const ownServers = Object.keys(workflow.mcp?.servers ?? {}).filter(name => !mcp.names.includes(name));
  const offers = { mcp: { names: [...mcp.names, ...ownServers], complete: mcp.complete }, plugins };

  function setWorkflow(next: TargetRestrictionOverride): void {
    onChange(assemble(next, Object.entries(value?.steps ?? {})));
  }
  function setStep(id: string, next: TargetRestrictionOverride): void {
    const others = Object.entries(value?.steps ?? {}).filter(([other]) => other !== id);
    onChange(assemble(value?.workflow, Object.keys(next).length > 0 ? [...others, [id, next]] : others));
  }

  return (
    <div data-testid="restriction-overrides" style={{ display: 'flex', flexDirection: 'column', gap: 16, minWidth: 0 }}>
      <Row
        target="workflow"
        label="Workflow (steps without their own setting)"
        inheritable={false}
        current={{ mcp: workflow.mcp, plugins: workflow.plugins }}
        override={value?.workflow}
        offers={offers}
        onChange={setWorkflow}
      />
      {steps.map(step => (
        <Row
          key={step.id}
          target={`step-${step.id}`}
          label={step.id}
          inheritable
          current={{ mcp: step.mcp, plugins: step.plugins }}
          override={value?.steps?.[step.id]}
          offers={offers}
          onChange={next => setStep(step.id, next)}
        />
      ))}
    </div>
  );
}
