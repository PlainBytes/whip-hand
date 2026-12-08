import { afterEach, describe, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { restrictionOverrideLines, RestrictionOverridesInfoButton } from './RestrictionOverridesInfoButton.tsx';
import type { RestrictionOverride, RunRestrictionOverrides } from '../shared/protocol.gen.ts';

afterEach(cleanup);

describe('restrictionOverrideLines', () => {
  const cases: [string, RestrictionOverride, string][] = [
    ['all', { mode: 'all' }, 'All'],
    ['inherit', { mode: 'inherit' }, 'Inherit from workflow'],
    ['allow with names', { mode: 'allow', names: ['a', 'b'] }, 'Only: a, b'],
    ['allow with no names', { mode: 'allow', names: [] }, 'Only: none'],
    ['deny', { mode: 'deny', names: ['a', 'b'] }, 'All except: a, b'],
  ];

  it.each(cases)('formats %s', (_, value, setting) => {
    expect(restrictionOverrideLines({ workflow: { mcp: value } })).toEqual([`Workflow · MCP servers: ${setting}`]);
  });

  it('lists the workflow first, then steps in the order given', () => {
    expect(restrictionOverrideLines({
      steps: { review: { plugins: { mode: 'all' } }, build: { mcp: { mode: 'inherit' } } },
      workflow: { plugins: { mode: 'all' }, mcp: { mode: 'all' } },
    })).toEqual([
      'Workflow · MCP servers: All',
      'Workflow · Plugins: All',
      'Step review · Plugins: All',
      'Step build · MCP servers: Inherit from workflow',
    ]);
  });

  it('has no lines when nothing is set', () => {
    expect(restrictionOverrideLines({})).toEqual([]);
    expect(restrictionOverrideLines({ workflow: {}, steps: { build: {} } })).toEqual([]);
  });
});

describe('RestrictionOverridesInfoButton', () => {
  const overrides: RunRestrictionOverrides = {
    workflow: { mcp: { mode: 'allow', names: ['github'] } },
    steps: { build: { plugins: { mode: 'deny', names: ['lint'] } } },
  };

  it('lists one line per target and kind in its popover', async () => {
    render(<RestrictionOverridesInfoButton overrides={overrides} />);
    fireEvent.click(screen.getByRole('button', { name: 'Overridden MCP servers and plugins' }));
    const lines = await screen.findAllByTestId('run-restriction-overrides-line');
    expect(lines.map(line => line.textContent)).toEqual([
      'Workflow · MCP servers: Only: github',
      'Step build · Plugins: All except: lint',
    ]);
  });

  it('renders nothing without a set value', () => {
    render(<RestrictionOverridesInfoButton overrides={{}} />);
    expect(screen.queryByTestId('run-restriction-overrides')).not.toBeInTheDocument();
  });
});
