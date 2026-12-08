/**
 * Icon button in the run header that opens a popover listing the MCP server and plugin
 * restrictions this run used instead of its workflow's. Read-only; it renders nothing
 * when the overrides set no value.
 */
import { Button, Popover, PopoverSurface, PopoverTrigger, Text, Tooltip } from '@fluentui/react-components';
import { PlugConnected20Regular } from '@fluentui/react-icons';
import type {
  RestrictionOverride, RunRestrictionOverrides, TargetRestrictionOverride,
} from '../shared/protocol.gen.ts';

const LABEL = 'Overridden MCP servers and plugins';

function settingLabel({ mode, names = [] }: RestrictionOverride): string {
  switch (mode) {
    case 'all': return 'All';
    case 'inherit': return 'Inherit from workflow';
    case 'allow': return `Only: ${names.length > 0 ? names.join(', ') : 'none'}`;
    case 'deny': return `All except: ${names.join(', ')}`;
  }
}

function targetLines(target: string, { mcp, plugins }: TargetRestrictionOverride): string[] {
  const lines: string[] = [];
  if (mcp) lines.push(`${target} · MCP servers: ${settingLabel(mcp)}`);
  if (plugins) lines.push(`${target} · Plugins: ${settingLabel(plugins)}`);
  return lines;
}

/** One line per overridden target and kind: the workflow first, then steps in the given order. */
export function restrictionOverrideLines(overrides: RunRestrictionOverrides): string[] {
  return [
    ...targetLines('Workflow', overrides.workflow ?? {}),
    ...Object.entries(overrides.steps ?? {}).flatMap(([id, target]) => targetLines(`Step ${id}`, target)),
  ];
}

export function RestrictionOverridesInfoButton({ overrides }: { overrides: RunRestrictionOverrides }) {
  const lines = restrictionOverrideLines(overrides);
  if (lines.length === 0) return null;
  return (
    <Popover positioning="below-end">
      <PopoverTrigger disableButtonEnhancement>
        <Tooltip content={LABEL} relationship="label">
          <Button
            data-testid="run-restriction-overrides"
            appearance="subtle"
            size="small"
            icon={<PlugConnected20Regular />}
          />
        </Tooltip>
      </PopoverTrigger>
      <PopoverSurface>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4, maxWidth: 420 }}>
          {lines.map(line => (
            <Text key={line} data-testid="run-restriction-overrides-line" style={{ overflowWrap: 'anywhere' }}>
              {line}
            </Text>
          ))}
        </div>
      </PopoverSurface>
    </Popover>
  );
}
