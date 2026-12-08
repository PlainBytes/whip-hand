import { describe, expect, it, vi } from 'vitest';
import { useState } from 'react';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { countRestrictionOverrides, pruneOverrides, RestrictionOverridesEditor, toOverride } from './RestrictionOverridesEditor.tsx';
import type { Workflow } from '../shared/types.ts';
import type { RunRestrictionOverrides } from '../shared/protocol.gen.ts';

const agent = (id: string, extra: object = {}) =>
  ({ id, kind: 'agent', runner: 'claude', mode: 'headless', writes: false, prompt: 'p', output: `${id}.md`, ...extra });

const WORKFLOW = {
  name: 'w',
  mcp: { allow: ['gh', 'db'], servers: { own: { command: 'x' } } },
  plugins: { deny: ['noisy'] },
  steps: [
    agent('plan'),
    { id: 'test', kind: 'command', run: 'true' },
    { id: 'gate', kind: 'manual', title: 't', instructions: 'i' },
    { id: 'fix', kind: 'loop', until: 'review', steps: [agent('review', { mcp: { deny: [] } })] },
    { id: 'build', kind: 'stages', items: '*.md', steps: [agent('execute', { mcp: { deny: ['db'] }, plugins: { allow: ['a'] } })] },
  ],
} as unknown as Workflow;

function renderEditor(initial?: RunRestrictionOverrides) {
  const onChange = vi.fn();
  function Host() {
    const [value, setValue] = useState(initial);
    return (
      <RestrictionOverridesEditor
        workflow={WORKFLOW}
        value={value}
        onChange={next => { onChange(next); setValue(next); }}
        mcp={{ names: ['gh', 'db'], complete: true }}
        plugins={{ names: ['noisy', 'a'], complete: true }}
      />
    );
  }
  render(<Host />);
  return onChange;
}

const toggle = (target: string, kind: string) =>
  fireEvent.click(screen.getByTestId(`restriction-override-${target}-${kind}-switch`));
const picker = (target: string, kind: string) => screen.getByTestId(`restriction-override-${target}-${kind}-picker`);

describe('toOverride', () => {
  it('maps the workflow picker', () => {
    expect(toOverride(undefined, false)).toEqual({ mode: 'all' });
    expect(toOverride({}, false)).toEqual({ mode: 'all' });
    expect(toOverride({ allow: ['a'] }, false)).toEqual({ mode: 'allow', names: ['a'] });
    expect(toOverride({ allow: [] }, false)).toEqual({ mode: 'allow', names: [] });
    expect(toOverride({ deny: ['a'] }, false)).toEqual({ mode: 'deny', names: ['a'] });
    expect(toOverride({ deny: [] }, false)).toEqual({ mode: 'deny', names: [] });
  });

  it('maps a step picker', () => {
    expect(toOverride(undefined, true)).toEqual({ mode: 'inherit' });
    expect(toOverride({}, true)).toEqual({ mode: 'inherit' });
    expect(toOverride({ deny: [] }, true)).toEqual({ mode: 'all' });
    expect(toOverride({ allow: ['a'] }, true)).toEqual({ mode: 'allow', names: ['a'] });
    expect(toOverride({ deny: ['a'] }, true)).toEqual({ mode: 'deny', names: ['a'] });
  });
});

describe('pruneOverrides', () => {
  it('drops steps the workflow has no agent step for', () => {
    const off = { mcp: { mode: 'all' as const } };
    expect(pruneOverrides({ steps: { plan: off, test: off, gone: off } }, WORKFLOW)).toEqual({ steps: { plan: off } });
    expect(pruneOverrides({ steps: { gone: off } }, WORKFLOW)).toBeUndefined();
  });
});

describe('countRestrictionOverrides', () => {
  const all = { mode: 'all' as const };

  it('counts nothing for undefined', () => {
    expect(countRestrictionOverrides(undefined)).toBe(0);
  });

  it('counts one per kind set per target', () => {
    expect(countRestrictionOverrides({ workflow: { mcp: all } })).toBe(1);
    expect(countRestrictionOverrides({ workflow: { mcp: all }, steps: { plan: { plugins: all } } })).toBe(2);
    expect(countRestrictionOverrides({ steps: { plan: { mcp: all, plugins: all } } })).toBe(2);
  });
});

describe('RestrictionOverridesEditor', () => {
  it('has a row for the workflow and each agent step, nested ones included, and no other', () => {
    renderEditor();
    const rows = within(screen.getByTestId('restriction-overrides')).getAllByRole('group');
    expect(rows.map(row => row.getAttribute('aria-label')))
      .toEqual(['Workflow (steps without their own setting)', 'plan', 'review', 'execute']);
  });

  it("summarizes each row's current setting", () => {
    renderEditor();
    const row = (name: string) => screen.getByRole('group', { name });
    expect(row('Workflow (steps without their own setting)')).toHaveTextContent('MCP servers: Only: gh, db');
    expect(row('Workflow (steps without their own setting)')).toHaveTextContent('Plugins: All except: noisy');
    expect(row('plan')).toHaveTextContent('MCP servers: Inherit from workflow');
    expect(row('review')).toHaveTextContent('MCP servers: All');
    expect(row('execute')).toHaveTextContent('MCP servers: All except: db');
    expect(row('execute')).toHaveTextContent('Plugins: Only: a');
  });

  it('seeds the picker with the current setting, and removes the override when switched off', () => {
    const onChange = renderEditor();
    toggle('workflow', 'mcp');
    expect(onChange).toHaveBeenLastCalledWith({ workflow: { mcp: { mode: 'allow', names: ['gh', 'db'] } } });
    expect(within(picker('workflow', 'mcp')).getByRole('combobox')).toHaveTextContent('Only these');
    expect(within(picker('workflow', 'mcp')).getByRole('checkbox', { name: 'gh' })).toBeChecked();
    // The workflow's own server is offered too; the workflow itself cannot inherit.
    expect(within(picker('workflow', 'mcp')).getByRole('checkbox', { name: 'own' })).not.toBeChecked();

    toggle('step-execute', 'plugins');
    expect(onChange).toHaveBeenLastCalledWith({
      workflow: { mcp: { mode: 'allow', names: ['gh', 'db'] } },
      steps: { execute: { plugins: { mode: 'allow', names: ['a'] } } },
    });

    toggle('workflow', 'mcp');
    toggle('step-execute', 'plugins');
    expect(onChange).toHaveBeenLastCalledWith(undefined);
    expect(screen.queryByTestId('restriction-override-workflow-mcp-picker')).toBeNull();
  });

  it('keeps the name list open for "All except these" on a step before a name is picked', async () => {
    const onChange = renderEditor();
    toggle('step-plan', 'mcp');
    expect(onChange).toHaveBeenLastCalledWith({ steps: { plan: { mcp: { mode: 'inherit' } } } });
    fireEvent.click(within(picker('step-plan', 'mcp')).getByRole('combobox'));
    fireEvent.click(await screen.findByRole('option', { name: 'All except these' }));
    expect(onChange).toHaveBeenLastCalledWith({ steps: { plan: { mcp: { mode: 'all' } } } });
    fireEvent.click(within(picker('step-plan', 'mcp')).getByRole('checkbox', { name: 'db' }));
    expect(onChange).toHaveBeenLastCalledWith({ steps: { plan: { mcp: { mode: 'deny', names: ['db'] } } } });
  });
});
