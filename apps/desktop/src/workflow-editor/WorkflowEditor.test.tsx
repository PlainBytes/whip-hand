import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { WorkflowEditor } from './WorkflowEditor.tsx';
import { convertStep } from './StepRail.tsx';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import type { AgentStep, Step, Workflow } from '../shared/types.ts';
import type { DoctorResult, ListModelsResult, ValidateWorkflowResult } from '../shared/protocol.gen.ts';
import { hasInjectedStyle } from '../test/badge-style.ts';
import { answerValidation, type Validator } from '../test/validation.ts';

function flattenSteps(steps: Step[]): Step[] {
  return steps.flatMap(s => ('steps' in s ? [s, ...flattenSteps(s.steps)] : [s]));
}

/** Mirrors feature-development.yaml's nesting: human-review wraps do-review wraps execute/review, then sign-off. */
const NESTED_WORKFLOW: Workflow = {
  name: 'feature-development',
  steps: [
    { id: 'sync-base', kind: 'command', run: 'git pull', output: 'sync-base.log' },
    { id: 'branch', kind: 'command', run: 'git checkout -b x', output: 'branch.log' },
    { id: 'plan', kind: 'agent', runner: 'claude', mode: 'interactive', writes: false, prompt: 'plan it', output: 'plan.md' },
    {
      id: 'human-review', kind: 'loop', until: 'sign-off', max_iterations: 5,
      steps: [
        {
          id: 'do-review', kind: 'loop', until: 'review', max_iterations: 10,
          steps: [
            { id: 'execute', kind: 'agent', runner: 'claude', mode: 'headless', writes: true, prompt: 'implement', inputs: ['plan'], output: 'execute-report.md' },
            { id: 'review', kind: 'agent', runner: 'claude', mode: 'headless', writes: false, verdict: true, prompt: 'review it', inputs: ['plan', 'execute'], output: 'review.md' },
          ],
        },
        { id: 'sign-off', kind: 'approval', title: 'Ship it?', instructions: 'Look.', verdict: true, capture: 'review', show_diff: true, output: 'feedback.md', inputs: ['review'] },
      ],
    },
    { id: 'stage', kind: 'command', run: 'git add -A', output: 'stage.log' },
    { id: 'commit-message', kind: 'agent', runner: 'claude', model: 'haiku', mode: 'headless', writes: false, prompt: 'write it', inputs: ['plan', 'review', 'sign-off'], output: 'commit-message.md' },
    { id: 'commit', kind: 'command', run: 'git commit', output: 'commit.log' },
  ],
};

// Most mount requests here are never answered and the clients are not disposed.
// At the default 30 s, a loaded run of this file outlives their timers, and the
// console.error from each one fails whichever test is running by then.
const NEVER_TIMES_OUT_MS = 60 * 60_000;

function renderEditor(
  workflow: Workflow,
  overrides: Partial<{ name: string; source: 'project' | 'global'; validator: Validator }> = {},
) {
  const transport = new MockTransport();
  answerValidation(transport, overrides.validator);
  const client = new AgentClient(transport, { requestTimeoutMs: NEVER_TIMES_OUT_MS });
  const onSaved = vi.fn();
  const onCancel = vi.fn();
  const onDeleted = vi.fn();
  render(
    <AgentClientProvider client={client}>
      <WorkflowEditor
        workflow={workflow}
        name={overrides.name ?? workflow.name}
        source={overrides.source ?? 'project'}
        workdir="/ws"
        uncovers={null}
        onSaved={onSaved}
        onCancel={onCancel}
        onDeleted={onDeleted}
      />
    </AgentClientProvider>,
  );
  return { transport, client, onSaved, onCancel, onDeleted };
}

async function lastRequest(transport: MockTransport, method: string) {
  return waitFor(() => {
    const parsed = transport.sentRequest(transport.sent.length - 1);
    if (parsed.method !== method) throw new Error(`${method} not sent yet`);
    return parsed;
  });
}

describe('WorkflowEditor: density and collapse', () => {
  it('opens with every card collapsed — every step id visible, no prompt fields yet', () => {
    renderEditor(NESTED_WORKFLOW);
    for (const id of ['sync-base', 'branch', 'plan', 'human-review', 'do-review', 'execute', 'review', 'sign-off', 'stage', 'commit-message', 'commit']) {
      expect(screen.getByTestId(`step-card-${id}`)).toBeInTheDocument();
    }
    expect(screen.queryByLabelText('Prompt')).not.toBeInTheDocument();
    expect(screen.queryByDisplayValue('implement')).not.toBeInTheDocument();
  });

  it('the workflow settings card is present and collapsed by default too', () => {
    renderEditor(NESTED_WORKFLOW);
    expect(screen.getByTestId('workflow-settings-card')).toBeInTheDocument();
    expect(screen.queryByLabelText(/description/i)).not.toBeInTheDocument();
  });

  it('expanding a card shows its prompt and rail; collapsing hides them again', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-execute'));
    // Required fields carry Fluent's own "*" marker on the label text —
    // matched with a prefix regex rather than the bare word.
    expect(screen.getByLabelText(/^Prompt/)).toHaveValue('implement');
    expect(screen.getByLabelText(/^Runner/)).toHaveTextContent('claude');

    fireEvent.click(screen.getByTestId('step-collapse-execute'));
    expect(screen.queryByLabelText(/^Prompt/)).not.toBeInTheDocument();
  });

  it('folding human-review hides its four descendants but keeps its own row', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('body-fold-human-review'));
    for (const id of ['do-review', 'execute', 'review', 'sign-off']) {
      expect(screen.queryByTestId(`step-card-${id}`)).not.toBeInTheDocument();
    }
    expect(screen.getByTestId('step-card-human-review')).toBeInTheDocument();
    expect(screen.getByTestId('step-card-sync-base')).toBeInTheDocument();
    expect(screen.getByTestId('step-card-commit')).toBeInTheDocument();
  });

  it('a loop card\'s own collapse hides its three fields without folding its body', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-human-review'));
    expect(screen.getByLabelText('Repeat until')).toBeInTheDocument();
    expect(screen.getByTestId('step-card-do-review')).toBeInTheDocument();
  });
});

describe('WorkflowEditor: density', () => {
  // jsdom lays out nothing, so this cannot measure pixels the way a real
  // screenshot would — see the technical spec's own note that this is a weak
  // test and still worth having. What it can check: every card really is
  // collapsed to its one-line summary at once (the row-count half of the
  // budget), and nothing caps the prose column, so it takes whatever width
  // the rail leaves (the other half).
  it('every card of an eleven-step, three-deep workflow is on screen at once, collapsed', () => {
    renderEditor(NESTED_WORKFLOW);
    const cards = screen.getAllByTestId(/^step-card-/);
    expect(cards).toHaveLength(11);
    expect(screen.queryByLabelText('Prompt')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Command')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Instructions')).not.toBeInTheDocument();
  });

  it('the prose column has no max width — the prompt takes all the width the rail leaves', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-execute'));
    const card = screen.getByTestId('step-card-execute');
    const capped: HTMLElement[] = [];
    for (let el = screen.getByLabelText(/^Prompt/).parentElement; el && el !== card; el = el.parentElement) {
      if (el.style.maxWidth) capped.push(el);
    }
    expect(capped).toEqual([]);
  });
});

describe('WorkflowEditor: the step rail', () => {
  // The rail is a grid that goes to two columns on a wide card, which jsdom
  // cannot show. What it can show is the wiring that makes it work: every
  // field is its own grid cell. A wrapper <div> around a kind's fields would
  // make them one tall cell, and the two columns would come out lopsided.
  it.each([
    ['agent', 'execute', ['Actor', 'Runner', 'Model', 'Mode', 'Effort', 'Writes', 'Allow commits', 'Allowed paths', 'MCP servers mode', 'Plugins mode']],
    ['command', 'sync-base', ['Working directory', 'Successful exit codes', 'Timeout (ms)']],
    ['approval', 'sign-off', ['Title', 'Capture', 'Show the diff', 'Default without a human']],
  ])('every field of a %s step is a direct child of the rail', (_kind, id, kindFields) => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId(`step-collapse-${id}`));
    const rail = screen.getByTestId(`step-rail-${id}`);
    const fields = [...kindFields, 'Verdict', 'Output filename', 'Reads from'];

    const cells = fields.map(label => {
      // A few fields carry Fluent's own "*" required marker on the label
      // text — matched with an optional-suffix regex rather than the bare
      // word (anchored at both ends, so e.g. "Mode" cannot match "Model").
      const escaped = label.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const control = within(rail).getAllByLabelText(new RegExp(`^${escaped}\\*?$`))[0];
      return Array.from(rail.children).find(child => child.contains(control));
    });
    expect(cells.every(Boolean)).toBe(true);
    expect(new Set(cells).size).toBe(fields.length);
    expect(rail.children).toHaveLength(fields.length);
  });
});

describe('WorkflowEditor: what ends a loop, and the reads/writes chips', () => {
  it('badges the step a loop\'s until: names as "ends loop"', () => {
    renderEditor(NESTED_WORKFLOW);
    expect(within(screen.getByTestId('step-card-review')).getByText('ends loop')).toBeInTheDocument();
    expect(within(screen.getByTestId('step-card-sign-off')).getByText('ends loop')).toBeInTheDocument();
    expect(within(screen.getByTestId('step-card-execute')).queryByText('ends loop')).not.toBeInTheDocument();
  });

  it('clicking commit-message\'s reads: chip highlights plan, review and sign-off as sources', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('reads-chip-commit-message'));
    expect(screen.getByTestId('step-summary-plan')).toHaveAttribute('data-highlight', 'source');
    expect(screen.getByTestId('step-summary-review')).toHaveAttribute('data-highlight', 'source');
    expect(screen.getByTestId('step-summary-sign-off')).toHaveAttribute('data-highlight', 'source');
    expect(screen.getByTestId('step-summary-execute')).not.toHaveAttribute('data-highlight', 'source');
  });

  it('clicking a chip a second time clears the highlight', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('reads-chip-commit-message'));
    fireEvent.click(screen.getByTestId('reads-chip-commit-message'));
    expect(screen.getByTestId('step-summary-plan')).not.toHaveAttribute('data-highlight', 'source');
  });
});

describe('WorkflowEditor: disabling a step', () => {
  it('disabling a step dims its card and badges it, without a click needed to see it changed', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-plan')).getByLabelText('Disable'));
    expect(within(screen.getByTestId('step-card-plan')).getByText('disabled')).toBeInTheDocument();
  });

  it('the disable control on a loop\'s until step is unavailable, with a tooltip naming the loop', () => {
    renderEditor(NESTED_WORKFLOW);
    const control = within(screen.getByTestId('step-card-sign-off')).getByLabelText('Disable');
    expect(control).toBeDisabled();
  });

  it('stays unavailable even after the loop itself is disabled — unconditional, not gated on the loop\'s own state', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-human-review')).getByLabelText('Disable'));
    const control = within(screen.getByTestId('step-card-sign-off')).getByLabelText('Disable');
    expect(control).toBeDisabled();
  });

  it('disabling human-review dims its four descendants; their own toggles stay live', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-human-review')).getByLabelText('Disable'));
    for (const id of ['do-review', 'execute', 'review', 'sign-off']) {
      expect(within(screen.getByTestId(`step-card-${id}`)).getByText('disabled')).toBeInTheDocument();
    }
    // A body step's own toggle can still be flipped — 'execute' is not itself
    // named enabled:false, so re-enabling the loop restores exactly this.
    const executeToggle = within(screen.getByTestId('step-card-execute')).getByLabelText('Disable');
    expect(executeToggle).not.toBeDisabled();
  });

  it('disabling plan puts a persistent note on every reader\'s card, not on plan itself, without needing to expand anything', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-plan')).getByLabelText('Disable'));
    // execute, review and commit-message all read plan directly.
    for (const id of ['execute', 'review', 'commit-message']) {
      expect(within(screen.getByTestId(`step-card-${id}`)).getByText(/reads plan, which is disabled/i))
        .toBeInTheDocument();
    }
    expect(within(screen.getByTestId('step-card-plan')).queryByText(/which is disabled/i)).not.toBeInTheDocument();
  });
});

describe('WorkflowEditor: insert below and rename', () => {
  it('insert below on a leaf card adds a sibling right after it', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-plan')).getByLabelText('Insert step below'));
    const cards = screen.getAllByTestId(/^step-card-/);
    const planIndex = cards.findIndex(c => c.dataset.testid === 'step-card-plan');
    expect(cards[planIndex + 1].dataset.testid).toBe('step-card-step-12');
  });

  it('insert below on a loop card adds the new step as its first body child', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-human-review')).getByLabelText('Insert step below'));
    const cards = screen.getAllByTestId(/^step-card-/);
    const loopIndex = cards.findIndex(c => c.dataset.testid === 'step-card-human-review');
    expect(cards[loopIndex + 1].dataset.testid).toBe('step-card-step-12');
    expect(cards[loopIndex + 2].dataset.testid).toBe('step-card-do-review');
  });

  it('renames a step id on blur, and rewrites every inputs: entry naming it', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    const idField = screen.getByLabelText('Step ID');
    fireEvent.change(idField, { target: { value: 'planning' } });
    fireEvent.blur(idField);

    expect(screen.getByTestId('step-card-planning')).toBeInTheDocument();
    fireEvent.click(screen.getByTestId('step-collapse-execute'));
    expect(within(screen.getByTestId('step-card-execute')).getByTestId('reads-chip-execute')).toHaveTextContent('planning');

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect(wf.steps.some(s => s.id === 'planning')).toBe(true);
  });

  it('the Allow commits switch saves allow_commits: true on an agent step', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    const toggle = within(screen.getByTestId('step-rail-plan')).getByLabelText('Allow commits');
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);
    expect(toggle).toBeChecked();

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const plan = (req.params as { workflow: Workflow }).workflow.steps.find(s => s.id === 'plan') as AgentStep;
    expect(plan.allow_commits).toBe(true);
  });

  it('switching Allow commits off drops the key rather than saving allow_commits: false', async () => {
    const workflow: Workflow = {
      ...NESTED_WORKFLOW,
      steps: NESTED_WORKFLOW.steps.map(s => (s.id === 'plan' ? { ...s, allow_commits: true } as Step : s)),
    };
    const { transport } = renderEditor(workflow);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    const toggle = within(screen.getByTestId('step-rail-plan')).getByLabelText('Allow commits');
    expect(toggle).toBeChecked();
    fireEvent.click(toggle);

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const plan = (req.params as { workflow: Workflow }).workflow.steps.find(s => s.id === 'plan') as AgentStep;
    expect(plan.allow_commits).toBeUndefined();
  });

  it('refuses a rename that collides with an existing id', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    const idField = screen.getByLabelText('Step ID');
    fireEvent.change(idField, { target: { value: 'execute' } });
    fireEvent.blur(idField);
    expect(screen.getByText(/already a step/i)).toBeInTheDocument();
    expect(screen.getByTestId('step-card-plan')).toBeInTheDocument();
  });

  it('removing a card with a pending Step ID error clears it — Save is not stuck blocked forever', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-stage'));
    const idField = screen.getByLabelText('Step ID');
    fireEvent.change(idField, { target: { value: 'commit' } });
    fireEvent.blur(idField);
    expect(screen.getByText(/already a step/i)).toBeInTheDocument();

    fireEvent.click(within(screen.getByTestId('step-card-stage')).getByLabelText('Remove step'));
    expect(screen.queryByTestId('step-card-stage')).not.toBeInTheDocument();
    expect(screen.queryByText(/already a step/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    await lastRequest(transport, 'updateWorkflow');
  });

  it('renders Remove step in subtle red', () => {
    renderEditor(NESTED_WORKFLOW);
    const buttons = screen.getAllByLabelText('Remove step');
    for (const b of buttons) {
      expect(hasInjectedStyle(b, 'color', 'var(--colorPaletteRedForeground1)')).toBe(true);
    }
  });

  it('collapsing a card with a pending Step ID error clears it, instead of leaving Save stuck', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-stage'));
    const idField = screen.getByLabelText('Step ID');
    fireEvent.change(idField, { target: { value: '' } });
    fireEvent.blur(idField);
    expect(screen.getByText(/an id is required/i)).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('step-collapse-stage'));
    expect(screen.queryByText(/an id is required/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    await lastRequest(transport, 'updateWorkflow');
  });
});

describe('WorkflowEditor: the attachments ref', () => {
  it('offers attachments in Reads from, ahead of the earlier step ids, and saves it', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Reads from' }));

    // A multiselect Fluent Dropdown renders a menu of checkboxes, not a listbox of options.
    const options = await screen.findAllByRole('menuitemcheckbox');
    expect(options.map(o => o.textContent)).toEqual([
      'attachments — files attached to the run', 'sync-base', 'branch',
    ]);

    fireEvent.click(options[0]);
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect((wf.steps.find(s => s.id === 'plan') as { inputs?: string[] }).inputs).toEqual(['attachments']);
  });

  it('refuses attachments as a step id, as core does', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    const idField = screen.getByLabelText('Step ID');
    fireEvent.change(idField, { target: { value: 'attachments' } });
    fireEvent.blur(idField);
    expect(screen.getByText(/reserved for the files attached to a run/i)).toBeInTheDocument();
    expect(screen.getByTestId('step-card-plan')).toBeInTheDocument();
  });
});

describe('WorkflowEditor: the capture three-way control', () => {
  it('reads review from the file, and can round-trip back to review through note', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-sign-off'));
    expect(screen.getByRole('combobox', { name: 'Capture' })).toHaveTextContent('Review');

    fireEvent.click(screen.getByRole('combobox', { name: 'Capture' }));
    fireEvent.click(await screen.findByRole('option', { name: 'Note' }));
    fireEvent.click(screen.getByRole('combobox', { name: 'Capture' }));
    fireEvent.click(await screen.findByRole('option', { name: 'Review' }));

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    const loop = wf.steps.find(s => s.id === 'human-review') as { steps: Array<{ id: string; capture?: string }> };
    expect(loop.steps.find(s => s.id === 'sign-off')?.capture).toBe('review');
  });

  it('picking a capture on a step with no output fills in a default rather than arming a save-time error', async () => {
    const bare: Workflow = {
      name: 'w',
      steps: [{ id: 'ask', kind: 'manual', title: 't', instructions: 'i' }],
    };
    const { transport } = renderEditor(bare);
    fireEvent.click(screen.getByTestId('step-collapse-ask'));
    fireEvent.click(screen.getByRole('combobox', { name: 'Capture' }));
    fireEvent.click(await screen.findByRole('option', { name: 'Note' }));

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect((wf.steps[0] as { output?: string }).output).toBe('ask.md');
  });
});

describe('WorkflowEditor: a gate\'s default', () => {
  it('offers ask, and saves it as default: ask', async () => {
    const bare: Workflow = {
      name: 'w',
      steps: [{ id: 'verify', kind: 'approval', title: 't', instructions: 'i' }],
    };
    const { transport } = renderEditor(bare);
    fireEvent.click(screen.getByTestId('step-collapse-verify'));
    expect(screen.getByText(/ask: always wait for a human/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('combobox', { name: /^Default without a human/ }));
    fireEvent.click(await screen.findByRole('option', { name: 'ask' }));

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect((wf.steps[0] as { default?: string }).default).toBe('ask');
  });
});

describe('WorkflowEditor: save', () => {
  it('Save sends updateWorkflow with the current draft; Cancel discards without saving', async () => {
    const { transport, onCancel } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByRole('button', { name: /cancel/i }));
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'updateWorkflow')).toBe(false);
  });

  it('a global workflow confirms before sending the save', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW, { source: 'global' });
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(await screen.findByText(/every workspace on this machine reads it/i)).toBeInTheDocument();
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'updateWorkflow')).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: /save anyway/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    expect(req.params).toMatchObject({ workdir: '/ws', name: 'feature-development', scope: 'global' });
  });

  it('shows a server validation error and keeps the editor open', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    transport.emitLine({ id: req.id, error: { message: "invalid workflow:\n  - duplicate step id 'plan'" } });
    const bar = await screen.findByText(/duplicate step id/i);
    // The error bar lives in the scrolling body, not the fixed-height header.
    expect(screen.getByTestId('page-body')).toContainElement(bar);
    expect(screen.getByTestId('page-header')).not.toContainElement(bar);
    expect(screen.getByRole('button', { name: /^save$/i })).toBeInTheDocument();
  });
});

describe('WorkflowEditor: header actions', () => {
  it('Delete, Cancel and Save sit in the header with the title, in that order, and Delete is red', () => {
    renderEditor(NESTED_WORKFLOW);
    const title = screen.getByText(/Edit workflow:/);
    const del = screen.getByRole('button', { name: 'Delete feature-development' });
    const cancel = screen.getByRole('button', { name: /^cancel$/i });
    const save = screen.getByRole('button', { name: /^save$/i });
    const header = title.parentElement!.parentElement!;
    for (const b of [del, cancel, save]) expect(header).toContainElement(b);
    const order = Array.from(header.querySelectorAll('button')).filter(b => [del, cancel, save].includes(b));
    expect(order).toEqual([del, cancel, save]);
    expect(hasInjectedStyle(del, 'background-color', 'var(--colorPaletteRedBackground3)')).toBe(true);
  });
});

describe('WorkflowEditor: delete', () => {
  it('the header Delete opens the confirmation, and confirming deletes and hands back', async () => {
    const { transport, onDeleted } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByRole('button', { name: 'Delete feature-development' }));
    expect(await screen.findByText("Delete workflow 'feature-development'?")).toBeInTheDocument();
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'deleteWorkflow')).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: /^delete$/i }));
    const req = await lastRequest(transport, 'deleteWorkflow');
    expect(req.params).toEqual({ workdir: '/ws', name: 'feature-development' });
    transport.emitLine({ id: req.id, result: { deleted: true } });
    await waitFor(() => expect(onDeleted).toHaveBeenCalledTimes(1));
  });

  it('the header Delete is disabled while a save is in flight', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    const deleteButton = screen.getByRole('button', { name: 'Delete feature-development' });
    expect(deleteButton).toBeEnabled();

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    await waitFor(() => expect(deleteButton).toBeDisabled());

    transport.emitLine({ id: req.id, result: { path: '/ws/.whiphand/workflows/feature-development.yaml' } });
    await waitFor(() => expect(deleteButton).toBeEnabled());
  });
});

// --- what the agent's validator answers, recorded from whiphand-agent -------

type FieldProblem = ValidateWorkflowResult['fieldProblems'][number];

/** One field problem, worded as the Rust validator words it. */
function fieldProblem(stepId: string, field: string, phrase: string, message: string): FieldProblem {
  return { stepId, field, phrase, message };
}

/** A validator that reports whichever of `checks` apply to the draft. */
function reporting(...checks: Array<(steps: Step[]) => FieldProblem | null>): Validator {
  return draft => {
    const fieldProblems = checks.flatMap(check => check(flattenSteps(draft.steps)) ?? []);
    return { workflow: draft, problems: fieldProblems.map(p => p.message), fieldProblems };
  };
}

const field = (steps: Step[], id: string, key: string): unknown =>
  (steps.find(s => s.id === id) as unknown as Record<string, unknown> | undefined)?.[key];
const blank = (v: unknown): boolean => v === undefined || v === '';

const NEW_STEP_PROBLEMS = reporting(
  steps => (blank(field(steps, 'step-12', 'prompt')) ? fieldProblem('step-12', 'prompt', 'is required', "step 'step-12': Prompt is required") : null),
  steps => (blank(field(steps, 'step-12', 'output'))
    ? fieldProblem('step-12', 'output', 'is required', "step 'step-12': Output filename is required") : null),
);

describe('WorkflowEditor: save-time validation', () => {
  it('Add step, Kind command, type Command, Save: updateWorkflow is called and the payload has no output key', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByRole('button', { name: /add step/i }));
    const newCard = screen.getByTestId('step-card-step-12');
    fireEvent.click(within(newCard).getByRole('combobox', { name: 'Kind' }));
    fireEvent.click(await screen.findByRole('option', { name: 'command' }));
    fireEvent.change(within(newCard).getByLabelText(/^Command/), { target: { value: 'npm test' } });

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    const step = wf.steps.find(s => s.id === 'step-12') as unknown as Record<string, unknown>;
    expect('output' in step).toBe(false);
  });

  it('Save with a blank Prompt: no request is sent, the card expands, the field itself is flagged, and the problem list names it', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW, { validator: NEW_STEP_PROBLEMS });
    fireEvent.click(screen.getByRole('button', { name: /add step/i }));

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'updateWorkflow')).toBe(false);

    // The new agent step's card auto-expands to show the blank Prompt.
    const prompt = await screen.findByLabelText(/^Prompt/);
    expect(prompt).toBeInTheDocument();
    expect(prompt).toHaveAttribute('aria-invalid', 'true');
    const problem = screen.getByText(/step 'step-12': Prompt/);
    expect(screen.getByTestId('page-body')).toContainElement(problem);
    expect(screen.getByTestId('page-header')).not.toContainElement(problem);

    fireEvent.change(prompt, { target: { value: 'do it' } });
    fireEvent.change(screen.getByLabelText(/^Output filename/), { target: { value: 'step-12.md' } });
    await waitFor(() => expect(screen.queryByText(/step 'step-12': Prompt/)).not.toBeInTheDocument());
    expect(prompt).not.toHaveAttribute('aria-invalid', 'true');

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    await lastRequest(transport, 'updateWorkflow');
  });

  it('a blank Prompt and Output filename on the same step both show up as separate problem-list lines', async () => {
    renderEditor(NESTED_WORKFLOW, { validator: NEW_STEP_PROBLEMS });
    fireEvent.click(screen.getByRole('button', { name: /add step/i }));
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(await screen.findByText(/step 'step-12': Output filename is required/)).toBeInTheDocument();
    expect(screen.getByText(/step 'step-12': Prompt is required/)).toBeInTheDocument();
  });

  it('convertStep: an agent with output: \'\' converted to command has no output key', () => {
    const agent: AgentStep = {
      kind: 'agent', id: 'a', runner: 'claude', mode: 'headless', writes: false, prompt: 'p', output: '',
    };
    const command = convertStep(agent, 'command') as unknown as Record<string, unknown>;
    expect('output' in command).toBe(false);
  });

  it('convertStep: a non-blank output survives a kind switch', () => {
    const agent: AgentStep = {
      kind: 'agent', id: 'a', runner: 'claude', mode: 'headless', writes: false, prompt: 'p', output: 'out.md',
    };
    const command = convertStep(agent, 'command') as { output?: string };
    expect(command.output).toBe('out.md');
  });

  it('typing "src, docs" into Allowed paths keeps the comma while typing, and commits the parsed array', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-execute'));
    const field = screen.getByLabelText(/^Allowed paths/);
    fireEvent.change(field, { target: { value: 'src, docs' } });
    expect(field).toHaveValue('src, docs');

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    const execute = flattenSteps(wf.steps).find(s => s.id === 'execute') as { allow_paths?: string[] };
    expect(execute.allow_paths).toEqual(['src', 'docs']);
  });

  it('an exit-code token that is not an integer shows an inline error instead of silently dropping it', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-sync-base'));
    const field = screen.getByLabelText(/^Successful exit codes/);
    fireEvent.change(field, { target: { value: '0, abc' } });
    expect(screen.getByText(/whole numbers/i)).toBeInTheDocument();
    expect(field).toHaveValue('0, abc');
  });

  it('the Verdict switch is disabled on a loop\'s until target, and Repeat until lists only verdict steps', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-review'));
    const rail = screen.getByTestId('step-rail-review');
    expect(within(rail).getByLabelText(/^Verdict/)).toBeDisabled();

    fireEvent.click(screen.getByTestId('step-collapse-do-review'));
    fireEvent.click(within(screen.getByTestId('step-card-do-review')).getByRole('combobox', { name: 'Repeat until' }));
    const options = screen.getAllByRole('option').map(o => o.textContent);
    expect(options).toEqual(['review']); // 'execute' has no verdict, so it is not offered
  });

  it('Save reveals and badges a reader whose reference is broken, not just a problem-list line pointing nowhere', async () => {
    const refWorkflow: Workflow = {
      name: 'w',
      steps: [
        { id: 'a', kind: 'command', run: 'echo hi', output: 'a.log' },
        {
          id: 'b', kind: 'agent', runner: 'claude', mode: 'headless', writes: false,
          prompt: 'p', inputs: ['a'], output: 'b.md',
        },
      ],
    };
    const { transport } = renderEditor(refWorkflow, {
      validator: reporting(steps => (blank(field(steps, 'a', 'output'))
        ? fieldProblem(
          'b', 'inputs', "references step 'a', which produces no artifact",
          "step 'b' references step 'a', which produces no artifact",
        ) : null)),
    });
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    fireEvent.change(screen.getByLabelText(/^Output filename/), { target: { value: '' } });
    fireEvent.click(screen.getByTestId('step-collapse-a'));

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'updateWorkflow')).toBe(false);
    expect(
      await screen.findByText(/step 'b' references step 'a', which produces no artifact/),
    ).toBeInTheDocument();

    // The reference problem names 'b', not 'a' — Save must reveal and badge
    // b's card, and mark its Reads from field, not leave it collapsed with
    // only the problem-list line to go on.
    const readsFrom = within(screen.getByTestId('step-card-b')).getByRole('combobox', { name: 'Reads from' });
    expect(readsFrom).toHaveAttribute('aria-invalid', 'true');
    expect(within(screen.getByTestId('step-summary-b')).getByText(/1 problem/)).toBeInTheDocument();
  });

  it('Save reveals and badges a manual step whose capture has lost its output', async () => {
    const captureWorkflow: Workflow = {
      name: 'w',
      steps: [
        { id: 'a', kind: 'command', run: 'echo hi', output: 'a.log' },
        { id: 'm', kind: 'manual', title: 't', instructions: 'i', capture: 'note', output: 'm.md' },
      ],
    };
    const { transport } = renderEditor(captureWorkflow, {
      validator: reporting(steps => (blank(field(steps, 'm', 'output'))
        ? fieldProblem(
          'm', 'output', "capture 'note' needs an 'output' to write it to",
          "step 'm': capture 'note' needs an 'output' to write it to",
        ) : null)),
    });
    fireEvent.click(screen.getByTestId('step-collapse-m'));
    fireEvent.change(screen.getByLabelText(/^Output filename/), { target: { value: '' } });
    fireEvent.click(screen.getByTestId('step-collapse-m'));
    expect(screen.queryByLabelText(/^Output filename/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'updateWorkflow')).toBe(false);
    expect(
      await screen.findByText(/step 'm': capture 'note' needs an 'output' to write it to/),
    ).toBeInTheDocument();

    const output = within(screen.getByTestId('step-card-m')).getByLabelText(/^Output filename/);
    expect(output).toHaveAttribute('aria-invalid', 'true');
    expect(within(screen.getByTestId('step-summary-m')).getByText(/1 problem/)).toBeInTheDocument();
  });
});

// --- the harness catalog: Runner dropdown, Model combobox -----------------

function sentMethods(transport: MockTransport): string[] {
  return transport.sent.map(l => (JSON.parse(l) as { method: string }).method);
}

const runnerRow = (id: string): DoctorResult[number] => (
  { id, label: id, group: 'harness', runner: true, optional: false, installed: true }
);

const oneStepWorkflow = (step: Partial<AgentStep> & { id: string }): Workflow => ({
  name: 'w',
  steps: [{
    kind: 'agent', mode: 'headless', writes: false, prompt: 'p', output: `${step.id}.md`,
    runner: 'claude', ...step,
  } as AgentStep],
});

describe('WorkflowEditor: harness catalog prefetch', () => {
  afterEach(() => {
    useAppStore.setState({ doctorResult: null, modelCatalog: null });
  });

  it('a pre-filled store sends neither a doctor nor a listModels request', () => {
    useAppStore.setState({
      doctorResult: [runnerRow('claude')],
      modelCatalog: { claude: { source: 'live', models: [{ id: 'sonnet' }] } },
    });
    const { transport } = renderEditor(NESTED_WORKFLOW);
    expect(sentMethods(transport)).not.toContain('doctor');
    expect(sentMethods(transport)).not.toContain('listModels');
  });

  it('an empty store sends exactly one doctor and one listModels request on mount', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    await waitFor(() => {
      const methods = sentMethods(transport);
      expect(methods.filter(m => m === 'doctor')).toHaveLength(1);
      expect(methods.filter(m => m === 'listModels')).toHaveLength(1);
    });
  });
});

describe('WorkflowEditor: the Runner dropdown', () => {
  afterEach(() => {
    useAppStore.setState({ doctorResult: null, modelCatalog: null });
  });

  it('offers doctor\'s runner rows, keeps an unknown current value, and warns about it', async () => {
    useAppStore.setState({
      doctorResult: [runnerRow('claude'), runnerRow('copilot')],
      modelCatalog: {},
    });
    renderEditor(oneStepWorkflow({ id: 'a', runner: 'claud' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));

    const runnerField = screen.getByRole('combobox', { name: /^Runner/ });
    expect(runnerField).toHaveTextContent('claud');
    expect(screen.getByText(/'claud' isn't a runner whiphand can drive/)).toBeInTheDocument();

    fireEvent.click(runnerField);
    const options = (await screen.findAllByRole('option')).map(o => o.textContent);
    expect(options).toEqual(expect.arrayContaining(['claude', 'copilot', 'claud']));
  });

  it('before doctor answers, only the step\'s own current runner is offered — nothing is lost, no warning', () => {
    renderEditor(oneStepWorkflow({ id: 'a', runner: 'claud' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(screen.queryByText(/isn't a runner whiphand can drive/)).not.toBeInTheDocument();
  });
});

describe('WorkflowEditor: the Model combobox', () => {
  afterEach(() => {
    useAppStore.setState({ doctorResult: null, modelCatalog: null });
  });

  it('warns for a value not in a live list, but not for a value matching a `resolves`', () => {
    useAppStore.setState({
      doctorResult: [runnerRow('claude')],
      modelCatalog: {
        claude: { source: 'live', models: [{ id: 'sonnet', label: 'Sonnet', resolves: 'claude-sonnet-5' }] },
      } satisfies ListModelsResult,
    });
    renderEditor(oneStepWorkflow({ id: 'a', model: 'opsu' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(screen.getByText(/'opsu' isn't in claude's model list/)).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText(/^Model/), { target: { value: 'claude-sonnet-5' } });
    expect(screen.queryByText(/isn't in claude's model list/)).not.toBeInTheDocument();

    fireEvent.change(screen.getByLabelText(/^Model/), { target: { value: 'sonnet' } });
    expect(screen.queryByText(/isn't in claude's model list/)).not.toBeInTheDocument();
  });

  it('never warns while the catalog has not answered yet, or once it reports unavailable', () => {
    renderEditor(oneStepWorkflow({ id: 'a', model: 'opsu' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(screen.queryByText(/isn't in claude's model list/)).not.toBeInTheDocument();

    act(() => {
      useAppStore.setState({ modelCatalog: { claude: { source: 'unavailable', models: [] } } });
    });
    expect(screen.queryByText(/isn't in claude's model list/)).not.toBeInTheDocument();
  });

  it('never warns for a runner absent from the catalog (no listModels capability)', () => {
    useAppStore.setState({ modelCatalog: {} });
    renderEditor(oneStepWorkflow({ id: 'a', model: 'anything-at-all' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(screen.queryByText(/isn't in claude's model list/)).not.toBeInTheDocument();
  });

  it('a fallback list still warns, and shows its note', () => {
    useAppStore.setState({
      modelCatalog: {
        claude: { source: 'fallback', models: [{ id: 'sonnet' }], note: "couldn't query claude; showing built-in aliases" },
      },
    });
    renderEditor(oneStepWorkflow({ id: 'a', model: 'opsu' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(screen.getByText(/'opsu' isn't in claude's model list/)).toBeInTheDocument();
    expect(screen.getByText(/couldn't query claude; showing built-in aliases/)).toBeInTheDocument();
  });

  it('picking "Default" blanks the field, and the blank is what gets saved', async () => {
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a', model: 'sonnet' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    const modelField = screen.getByRole('combobox', { name: /^Model/ });
    fireEvent.click(modelField);
    fireEvent.click(await screen.findByRole('option', { name: 'Default' }));
    expect(modelField).toHaveValue('');

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect((wf.steps[0] as AgentStep).model).toBeUndefined();
  });

  it('typed free text is committed as-is and survives a save round-trip', async () => {
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    fireEvent.change(screen.getByLabelText(/^Model/), { target: { value: 'my-custom-model' } });

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect((wf.steps[0] as AgentStep).model).toBe('my-custom-model');
  });

  it('switching runner keeps the model value; only the warning changes', async () => {
    useAppStore.setState({
      doctorResult: [runnerRow('claude'), runnerRow('copilot')],
      modelCatalog: {
        claude: { source: 'live', models: [{ id: 'sonnet' }] },
        copilot: { source: 'live', models: [{ id: 'gpt-5-mini' }] },
      },
    });
    renderEditor(oneStepWorkflow({ id: 'a', runner: 'claude', model: 'gpt-5-mini' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(screen.getByText(/'gpt-5-mini' isn't in claude's model list/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('combobox', { name: /^Runner/ }));
    fireEvent.click(await screen.findByRole('option', { name: 'copilot' }));

    expect(screen.getByRole('combobox', { name: /^Model/ })).toHaveValue('gpt-5-mini');
    expect(screen.queryByText(/isn't in claude's model list/)).not.toBeInTheDocument();
    expect(screen.queryByText(/isn't in copilot's model list/)).not.toBeInTheDocument();
  });

  it('a "Refresh list" action re-requests listModels with refresh: true', async () => {
    useAppStore.setState({ modelCatalog: { claude: { source: 'live', models: [] } } });
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    fireEvent.click(screen.getByRole('button', { name: 'Refresh list' }));

    const req = await lastRequest(transport, 'listModels');
    expect(req.params).toEqual({ refresh: true });
  });
});

describe('WorkflowEditor: a stages step', () => {
  const STAGED_WORKFLOW: Workflow = {
    name: 'staged',
    inputs: { plan_dir: { required: true } },
    steps: [
      { id: 'plan', kind: 'command', run: 'ls', output: 'plan.md' },
      {
        id: 'build', kind: 'stages', items: 'plans/*.md', max_retries: 2,
        steps: [
          { id: 'impl', kind: 'agent', runner: 'claude', mode: 'headless', writes: true, prompt: 'build', inputs: ['stage', 'plan'], output: 'impl.md' },
          { id: 'gate', kind: 'approval', title: 'Good?', instructions: 'Look.' },
        ],
      },
      { id: 'after', kind: 'agent', runner: 'claude', mode: 'headless', writes: false, prompt: 'wrap up', inputs: ['plan'], output: 'after.md' },
    ],
  };

  async function readsFromOptions(id: string): Promise<string[]> {
    fireEvent.click(screen.getByTestId(`step-collapse-${id}`));
    fireEvent.click(within(screen.getByTestId(`step-card-${id}`)).getByRole('combobox', { name: 'Reads from' }));
    const options = await screen.findAllByRole('menuitemcheckbox');
    return options.map(o => o.textContent ?? '');
  }

  it('a stages step edits its glob and retries, and holds a body', async () => {
    const { transport } = renderEditor(STAGED_WORKFLOW);
    // Its body is cards in the list, one level in, like a loop's.
    expect(screen.getByTestId('step-card-impl')).toBeInTheDocument();
    expect(screen.getByTestId('step-card-gate')).toBeInTheDocument();

    fireEvent.click(screen.getByTestId('step-collapse-build'));
    const card = screen.getByTestId('step-card-build');
    expect(within(card).getByLabelText(/^Stage files/)).toHaveValue('plans/*.md');
    expect(within(card).queryByLabelText('Repeat until')).not.toBeInTheDocument();
    fireEvent.change(within(card).getByLabelText(/^Stage files/), { target: { value: '{{ inputs.plan_dir }}/*.md' } });
    fireEvent.change(within(card).getByLabelText(/^Max retries/), { target: { value: '4' } });

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect(wf.steps[1]).toMatchObject({
      kind: 'stages', items: '{{ inputs.plan_dir }}/*.md', max_retries: 4,
      steps: [{ id: 'impl' }, { id: 'gate' }],
    });
  });

  it('Max retries takes 0 — no retries — keeps it in the field, and saves it', async () => {
    const { transport } = renderEditor(STAGED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-build'));
    const field = within(screen.getByTestId('step-card-build')).getByLabelText(/^Max retries/);
    fireEvent.change(field, { target: { value: '0' } });
    expect(field).toHaveValue('0');

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect(wf.steps[1]).toMatchObject({ kind: 'stages', max_retries: 0 });
  });

  it('Replan sets replan on a stages step, and saving keeps it', async () => {
    const { transport } = renderEditor(STAGED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-build'));
    const field = within(screen.getByTestId('step-card-build')).getByLabelText(/^Replan/);
    expect(field).toHaveValue('');
    fireEvent.change(field, { target: { value: 'plan' } });
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect(wf.steps[1]).toMatchObject({ kind: 'stages', replan: 'plan' });
  });

  it('clearing Replan drops the field on save', async () => {
    const withReplan: Workflow = {
      ...STAGED_WORKFLOW,
      steps: STAGED_WORKFLOW.steps.map(s => (s.id === 'build' ? { ...s, replan: 'plan' } : s)),
    };
    const { transport } = renderEditor(withReplan);
    fireEvent.click(screen.getByTestId('step-collapse-build'));
    const field = within(screen.getByTestId('step-card-build')).getByLabelText(/^Replan/);
    expect(field).toHaveValue('plan');
    fireEvent.change(field, { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect((wf.steps[1] as { replan?: string }).replan).toBeUndefined();
  });

  it('a blank Stage files is flagged on the field at Save', async () => {
    const { transport } = renderEditor(STAGED_WORKFLOW, {
      validator: reporting(steps => (blank(field(steps, 'build', 'items'))
        ? fieldProblem('build', 'items', 'is required', "step 'build': Stage files is required") : null)),
    });
    fireEvent.click(screen.getByTestId('step-collapse-build'));
    fireEvent.change(screen.getByLabelText(/^Stage files/), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'updateWorkflow')).toBe(false);
    await waitFor(() => expect(screen.getByLabelText(/^Stage files/)).toHaveAttribute('aria-invalid', 'true'));
  });

  it('folds its body, and insert below adds the new step as its first body child', () => {
    renderEditor(STAGED_WORKFLOW);
    fireEvent.click(screen.getByTestId('body-fold-build'));
    expect(screen.queryByTestId('step-card-impl')).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId('body-fold-build'));

    fireEvent.click(within(screen.getByTestId('step-card-build')).getByLabelText('Insert step below'));
    const ids = screen.getAllByTestId(/^step-card-/).map(c => c.dataset.testid);
    expect(ids).toEqual(['step-card-plan', 'step-card-build', 'step-card-step-6', 'step-card-impl', 'step-card-gate', 'step-card-after']);
  });

  it('moves a body step within the body', async () => {
    const { transport } = renderEditor(STAGED_WORKFLOW);
    fireEvent.click(within(screen.getByTestId('step-card-gate')).getByLabelText('Move up'));
    expect(within(screen.getByTestId('step-card-gate')).getByLabelText('Move up')).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect(wf.steps[1]).toMatchObject({ steps: [{ id: 'gate' }, { id: 'impl' }] });
  });

  it('inside a body, Reads from offers the stage file and earlier steps outside it', async () => {
    renderEditor(STAGED_WORKFLOW);
    expect(await readsFromOptions('gate')).toEqual([
      'attachments — files attached to the run', 'stage — the current stage file', 'plan', 'impl',
    ]);
  });

  it('outside a body, Reads from offers neither the stage file nor any body step', async () => {
    renderEditor(STAGED_WORKFLOW);
    expect(await readsFromOptions('after')).toEqual(['attachments — files attached to the run', 'plan']);
  });

  it('does not offer stages as a kind inside a stages body — it cannot nest', async () => {
    renderEditor(STAGED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-impl'));
    fireEvent.click(within(screen.getByTestId('step-card-impl')).getByRole('combobox', { name: 'Kind' }));
    const options = (await screen.findAllByRole('option')).map(o => o.textContent);
    expect(options).toEqual(['agent', 'command', 'manual', 'approval', 'loop']);
  });

  it('offers stages as a kind at the top level; picking it turns the card into a stages card', async () => {
    renderEditor(STAGED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-after'));
    fireEvent.click(within(screen.getByTestId('step-card-after')).getByRole('combobox', { name: 'Kind' }));
    fireEvent.click(await screen.findByRole('option', { name: 'stages' }));
    const card = screen.getByTestId('step-card-after');
    expect(within(card).getByLabelText(/^Stage files/)).toHaveValue('');
    expect(within(card).queryByLabelText(/^Prompt/)).not.toBeInTheDocument();
    expect(within(card).getByTestId('body-fold-after')).toBeInTheDocument();
  });

  it('converting a loop to stages keeps its body', () => {
    const stepA: AgentStep = { kind: 'agent', id: 'a', runner: 'claude', mode: 'headless', writes: false, prompt: 'p', output: 'a.md' };
    expect(convertStep({ kind: 'loop', id: 'x', until: 'a', steps: [stepA] }, 'stages'))
      .toMatchObject({ kind: 'stages', id: 'x', steps: [stepA] });
  });

  it('converting stages to a loop keeps its body, with until left for the author to pick', () => {
    const stepA: AgentStep = { kind: 'agent', id: 'a', runner: 'claude', mode: 'headless', writes: false, prompt: 'p', output: 'a.md' };
    const loop = convertStep({ kind: 'stages', id: 'x', items: 'p/*.md', max_retries: 3, steps: [stepA] }, 'loop');
    expect(loop).toEqual({ kind: 'loop', id: 'x', until: '', enabled: undefined, steps: [stepA] });
  });
});

describe('WorkflowEditor: step MCP and plugin pickers', () => {
  const MCP_CATALOG = {
    runners: {
      claude: { source: 'live' as const, servers: [{ name: 'github', origin: 'user' as const }, { name: 'pw', origin: 'user' as const }] },
      copilot: { source: 'live' as const, servers: [{ name: 'copilot-only', origin: 'user' as const }] },
    },
  };
  afterEach(() => {
    useAppStore.setState({ doctorResult: null, modelCatalog: null, mcpCatalog: null, pluginCatalog: null });
  });
  function seed(): void {
    useAppStore.setState({
      doctorResult: [runnerRow('claude'), runnerRow('copilot')],
      modelCatalog: {},
      mcpCatalog: MCP_CATALOG,
      pluginCatalog: { runners: { claude: { source: 'live', plugins: [] } } },
    });
  }
  async function savedStep(transport: MockTransport, id: string): Promise<AgentStep> {
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    return (req.params as { workflow: Workflow }).workflow.steps.find(s => s.id === id) as AgentStep;
  }
  function pick(testId: string, label: RegExp): void {
    fireEvent.click(within(screen.getByTestId(testId)).getByRole('combobox'));
    fireEvent.click(screen.getByRole('option', { name: label }));
  }

  it('Inherit writes no mcp key', async () => {
    seed();
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(within(screen.getByTestId('step-mcp-a')).getByRole('combobox')).toHaveTextContent('Inherit from workflow');
    expect(await savedStep(transport, 'a')).not.toHaveProperty('mcp');
  });

  it('All on a step writes mcp: { deny: [] } so it overrides the workflow, and reloads as All', async () => {
    seed();
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    pick('step-mcp-a', /^all$/i);
    expect((await savedStep(transport, 'a')).mcp).toEqual({ deny: [] });
  });

  it('a step with mcp: { deny: [] } shows All', () => {
    seed();
    renderEditor(oneStepWorkflow({ id: 'a', mcp: { deny: [] } }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(within(screen.getByTestId('step-mcp-a')).getByRole('combobox')).toHaveTextContent('All');
  });

  it('All except these on a step stays open with nothing listed, so a first name can be entered', async () => {
    seed();
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    pick('step-mcp-a', /all except these/i);
    const picker = within(screen.getByTestId('step-mcp-a'));
    expect(picker.getByRole('combobox')).toHaveTextContent('All except these');
    fireEvent.change(picker.getByLabelText(/Add MCP servers name/), { target: { value: 'pw' } });
    fireEvent.click(picker.getByRole('button', { name: /Add MCP servers entry/ }));
    expect((await savedStep(transport, 'a')).mcp).toEqual({ deny: ['pw'] });
  });

  it('removing the last excluded name keeps the list open; choosing All closes it', () => {
    seed();
    renderEditor(oneStepWorkflow({ id: 'a', mcp: { deny: ['pw'] } }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    const picker = within(screen.getByTestId('step-mcp-a'));
    fireEvent.click(picker.getByLabelText('pw'));
    expect(picker.getByRole('combobox')).toHaveTextContent('All except these');
    expect(picker.getByLabelText(/Add MCP servers name/)).toBeInTheDocument();
    pick('step-mcp-a', /^all$/i);
    expect(picker.getByRole('combobox')).toHaveTextContent(/^All$/);
    expect(picker.queryByLabelText(/Add MCP servers name/)).not.toBeInTheDocument();
  });

  it('Only these with nothing checked writes mcp: { allow: [] }', async () => {
    seed();
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    pick('step-mcp-a', /only these/i);
    expect((await savedStep(transport, 'a')).mcp).toEqual({ allow: [] });
  });

  it('setting a step back to Inherit removes the key', async () => {
    seed();
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a', mcp: { allow: ['github'] } }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    pick('step-mcp-a', /inherit/i);
    expect(await savedStep(transport, 'a')).not.toHaveProperty('mcp');
  });

  it('offers only the step\'s runner\'s servers, refilters on a runner switch, and keeps a name missing from the catalog with a warning', () => {
    seed();
    renderEditor(oneStepWorkflow({ id: 'a', runner: 'claude', mcp: { allow: ['gone'] } }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    const mcp = within(screen.getByTestId('step-mcp-a'));
    expect(mcp.getByLabelText('github')).toBeInTheDocument();
    expect(mcp.queryByLabelText('copilot-only')).not.toBeInTheDocument();
    expect(mcp.getByLabelText('gone')).toBeChecked();
    expect(mcp.getByText('not found')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('combobox', { name: /^Runner/ }));
    fireEvent.click(screen.getByRole('option', { name: 'copilot' }));
    const after = within(screen.getByTestId('step-mcp-a'));
    expect(after.queryByLabelText('github')).not.toBeInTheDocument();
    expect(after.getByLabelText('copilot-only')).toBeInTheDocument();
    expect(after.getByLabelText('gone')).toBeChecked();
  });

  it('a server the workflow defines is offered in step pickers', () => {
    seed();
    const wf = oneStepWorkflow({ id: 'a', mcp: { allow: [] } });
    renderEditor({ ...wf, mcp: { servers: { mine: { command: 'npx', args: ['x'] } } } });
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    expect(within(screen.getByTestId('step-mcp-a')).getByLabelText('mine')).toBeInTheDocument();
  });

  it('Only these → github on the workflow card saves mcp.allow', async () => {
    seed();
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a' }));
    fireEvent.click(screen.getByTestId('workflow-settings-collapse'));
    pick('workflow-mcp', /only these/i);
    fireEvent.click(within(screen.getByTestId('workflow-mcp')).getByLabelText('github'));
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    expect((req.params as { workflow: Workflow }).workflow.mcp).toEqual({ allow: ['github'] });
  });

  it('with no catalog (request rejected) the step picker is still usable as free text', async () => {
    useAppStore.setState({ doctorResult: [runnerRow('claude')], modelCatalog: {}, mcpCatalog: null, pluginCatalog: null });
    const { transport } = renderEditor(oneStepWorkflow({ id: 'a', mcp: { allow: [] } }));
    fireEvent.click(screen.getByTestId('step-collapse-a'));
    const mcp = within(screen.getByTestId('step-mcp-a'));
    fireEvent.change(mcp.getByLabelText(/Add MCP servers name/), { target: { value: 'github' } });
    fireEvent.click(mcp.getByRole('button', { name: /Add MCP servers entry/ }));
    expect(mcp.queryByText('not found')).not.toBeInTheDocument();
    expect((await savedStep(transport, 'a')).mcp).toEqual({ allow: ['github'] });
  });
});

describe('WorkflowEditor on a narrow screen', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('edits a step field and saves through the same updateWorkflow RPC', async () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    const { transport } = renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-plan'));
    const toggle = within(screen.getByTestId('step-rail-plan')).getByLabelText('Allow commits');
    fireEvent.click(toggle);

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const plan = (req.params as { workflow: Workflow }).workflow.steps.find(s => s.id === 'plan') as AgentStep;
    expect(plan.allow_commits).toBe(true);
    expect((req.params as { name: string }).name).toBe('feature-development');
  });
});

describe('WorkflowEditor: Edit with AI', () => {
  const SIMPLE: Workflow = {
    name: 'simple',
    steps: [{ id: 'plan', kind: 'agent', runner: 'claude', mode: 'headless', writes: false, prompt: 'p', output: 'plan.md' }],
  };

  function renderWithAI(workflow: Workflow) {
    const transport = new MockTransport();
    answerValidation(transport);
    const client = new AgentClient(transport, { requestTimeoutMs: NEVER_TIMES_OUT_MS });
    const onEditWithAI = vi.fn();
    const props = {
      name: 'simple', source: 'project' as const, workdir: '/ws', uncovers: null,
      onSaved: vi.fn(), onCancel: vi.fn(), onDeleted: vi.fn(), onEditWithAI,
    };
    const view = render(
      <AgentClientProvider client={client}>
        <WorkflowEditor workflow={workflow} {...props} />
      </AgentClientProvider>,
    );
    const rerenderWith = (next: Workflow) => view.rerender(
      <AgentClientProvider client={client}>
        <WorkflowEditor workflow={next} {...props} />
      </AgentClientProvider>,
    );
    return { onEditWithAI, rerenderWith };
  }

  it('has no button when the page offers no Edit with AI', () => {
    renderEditor(SIMPLE);
    expect(screen.queryByRole('button', { name: /edit with ai/i })).not.toBeInTheDocument();
  });

  it('is enabled on a saved workflow and hands it over on click', () => {
    const { onEditWithAI } = renderWithAI(SIMPLE);
    const button = screen.getByRole('button', { name: /edit with ai/i });
    expect(button).not.toHaveAttribute('aria-disabled', 'true');
    fireEvent.click(button);
    expect(onEditWithAI).toHaveBeenCalledTimes(1);
  });

  it('is disabled with "Save first" while the draft is dirty, and enabled again once saved', () => {
    const { onEditWithAI, rerenderWith } = renderWithAI(SIMPLE);
    fireEvent.click(screen.getByRole('button', { name: /add step/i }));
    const button = screen.getByRole('button', { name: /edit with ai/i });
    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(button).toHaveAccessibleDescription('Save first');
    fireEvent.click(button);
    expect(onEditWithAI).not.toHaveBeenCalled();

    // Saved: the file on disk now holds what the draft holds.
    rerenderWith({
      ...SIMPLE,
      steps: [...SIMPLE.steps, { kind: 'agent', id: 'step-2', actor: 'executor', mode: 'headless', writes: false, prompt: '' } as Step],
    });
    expect(screen.getByRole('button', { name: /edit with ai/i })).not.toHaveAttribute('aria-disabled', 'true');
  });
});

describe('WorkflowEditor: moving a step into and out of a container', () => {
  function cardIds(): string[] {
    return screen.getAllByTestId(/^step-card-/).map(c => c.dataset.testid!.replace(/^step-card-/, ''));
  }
  /** The indentation the editor gives the row wrapping this card. */
  function indentOf(id: string): string {
    return screen.getByTestId(`step-card-${id}`).parentElement!.style.marginLeft;
  }
  async function tooltipFor(button: HTMLElement): Promise<string> {
    fireEvent.pointerEnter(button);
    fireEvent.focus(button);
    return (await screen.findByRole('tooltip')).textContent ?? '';
  }

  /** A stages step directly below a loop: indenting it would nest stages inside a loop. */
  const LOOP_THEN_STAGES: Workflow = {
    name: 'loop-then-stages',
    steps: [
      {
        id: 'iterate', kind: 'loop', until: 'check',
        steps: [{ id: 'check', kind: 'agent', runner: 'claude', mode: 'headless', writes: false, verdict: true, prompt: 'ok?', output: 'check.md' }],
      },
      {
        id: 'build', kind: 'stages', items: 'plans/*.md',
        steps: [{ id: 'impl', kind: 'command', run: 'make', output: 'impl.log' }],
      },
    ],
  };

  it('a top-level step has no "Move out of container"; a loop body step does', () => {
    renderEditor(NESTED_WORKFLOW);
    expect(within(screen.getByTestId('step-card-plan')).queryByLabelText('Move out of container')).not.toBeInTheDocument();
    expect(within(screen.getByTestId('step-card-execute')).getByLabelText('Move out of container')).toBeInTheDocument();
  });

  it('"Move out of container" puts the step right after its loop, at the loop\'s depth', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    expect(indentOf('execute')).toBe(indentOf('review'));
    fireEvent.click(within(screen.getByTestId('step-card-execute')).getByLabelText('Move out of container'));
    expect(cardIds()).toEqual([
      'sync-base', 'branch', 'plan', 'human-review', 'do-review', 'review', 'execute', 'sign-off',
      'stage', 'commit-message', 'commit',
    ]);
    expect(indentOf('execute')).toBe(indentOf('do-review'));
    expect(indentOf('execute')).not.toBe(indentOf('review'));

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    const wf = (req.params as { workflow: Workflow }).workflow;
    expect(wf.steps[3]).toMatchObject({
      id: 'human-review',
      steps: [{ id: 'do-review', steps: [{ id: 'review' }] }, { id: 'execute' }, { id: 'sign-off' }],
    });
  });

  it('"Move into container above" appears only below a container, and makes the step its last body step', () => {
    renderEditor(NESTED_WORKFLOW);
    expect(within(screen.getByTestId('step-card-plan')).queryByLabelText('Move into container above')).not.toBeInTheDocument();
    expect(within(screen.getByTestId('step-card-commit')).queryByLabelText('Move into container above')).not.toBeInTheDocument();
    // sign-off sits right below do-review at the same level.
    expect(within(screen.getByTestId('step-card-sign-off')).getByLabelText('Move into container above')).toBeInTheDocument();

    fireEvent.click(within(screen.getByTestId('step-card-stage')).getByLabelText('Move into container above'));
    expect(cardIds()).toEqual([
      'sync-base', 'branch', 'plan', 'human-review', 'do-review', 'execute', 'review', 'sign-off',
      'stage', 'commit-message', 'commit',
    ]);
    expect(indentOf('stage')).toBe(indentOf('sign-off'));
    // commit-message now sits directly below human-review, so it gains the button.
    expect(within(screen.getByTestId('step-card-commit-message')).getByLabelText('Move into container above')).toBeInTheDocument();
  });

  it('moving into a folded container unfolds it, so the moved card stays rendered', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('body-fold-human-review'));
    expect(screen.queryByTestId('step-card-sign-off')).not.toBeInTheDocument();
    fireEvent.click(within(screen.getByTestId('step-card-stage')).getByLabelText('Move into container above'));
    expect(screen.getByTestId('step-card-stage')).toBeInTheDocument();
    expect(screen.getByTestId('step-card-sign-off')).toBeInTheDocument();
    expect(screen.getByTestId('body-fold-human-review')).toHaveAccessibleName("Hide human-review's body");
  });

  it('a loop\'s until: step cannot move out — disabled, the tooltip names the loop, a click does nothing', async () => {
    renderEditor(NESTED_WORKFLOW);
    const before = cardIds();
    const button = within(screen.getByTestId('step-card-sign-off')).getByLabelText('Move out of container');
    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(await tooltipFor(button)).toBe("'sign-off' ends loop 'human-review' — it cannot leave it");
    fireEvent.click(button);
    expect(cardIds()).toEqual(before);
  });

  it('a stages step directly below a loop cannot move into it — disabled, with the cannot-nest reason', async () => {
    renderEditor(LOOP_THEN_STAGES);
    const before = cardIds();
    const button = within(screen.getByTestId('step-card-build')).getByLabelText('Move into container above');
    expect(button).toHaveAttribute('aria-disabled', 'true');
    expect(await tooltipFor(button)).toBe("'build' is a stages step — it cannot run inside a loop");
    fireEvent.click(button);
    expect(cardIds()).toEqual(before);
  });

  it('an allowed move\'s tooltip is the action name', async () => {
    renderEditor(NESTED_WORKFLOW);
    const button = within(screen.getByTestId('step-card-execute')).getByLabelText('Move out of container');
    expect(button).not.toHaveAttribute('aria-disabled');
    expect(button).not.toBeDisabled();
    expect(await tooltipFor(button)).toBe('Move out of container');
  });

  it('keeps the moved card\'s expanded state across the move', () => {
    renderEditor(NESTED_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-execute'));
    expect(screen.getByTestId('step-collapse-execute')).toHaveAccessibleName('Collapse execute');
    fireEvent.click(within(screen.getByTestId('step-card-execute')).getByLabelText('Move out of container'));
    expect(screen.getByTestId('step-collapse-execute')).toHaveAccessibleName('Collapse execute');
    expect(within(screen.getByTestId('step-card-execute')).getByLabelText(/^Prompt/)).toBeInTheDocument();
    // And a collapsed card stays collapsed.
    fireEvent.click(within(screen.getByTestId('step-card-stage')).getByLabelText('Move into container above'));
    expect(screen.getByTestId('step-collapse-stage')).toHaveAccessibleName('Expand stage');
  });
});

describe('WorkflowEditor: drag and drop', () => {
  // The keyboard sensor scrolls the picked-up row into view; jsdom has no layout and no scrollIntoView.
  const hadScrollIntoView = 'scrollIntoView' in Element.prototype;
  beforeAll(() => {
    if (!hadScrollIntoView) Element.prototype.scrollIntoView = () => {};
  });
  afterAll(() => {
    if (!hadScrollIntoView) delete (Element.prototype as Partial<Element>).scrollIntoView;
  });

  /** a, then loop `fix` (until `check`, then `note`), then d. */
  const LOOP_WORKFLOW: Workflow = {
    name: 'drag',
    steps: [
      { id: 'a', kind: 'command', run: 'echo a', output: 'a.log' },
      {
        id: 'fix', kind: 'loop', until: 'check',
        steps: [
          { id: 'check', kind: 'agent', runner: 'claude', mode: 'headless', writes: false, verdict: true, prompt: 'ok?', output: 'check.md' },
          { id: 'note', kind: 'command', run: 'echo note', output: 'note.log' },
        ],
      },
      { id: 'd', kind: 'command', run: 'echo d', output: 'd.log' },
    ],
  };

  function cardIds(): string[] {
    return screen.getAllByTestId(/^step-card-/).map(c => c.dataset.testid!.replace(/^step-card-/, ''));
  }
  function indentOf(id: string): string {
    return screen.getByTestId(`step-card-${id}`).parentElement!.style.marginLeft;
  }
  /** The keyboard sensor starts listening for keys one tick after the pick-up. */
  async function tick(): Promise<void> {
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 0)); });
  }
  async function pickUp(id: string): Promise<HTMLElement> {
    const handle = screen.getByLabelText(`Drag to move ${id}`);
    handle.focus();
    fireEvent.keyDown(handle, { code: 'Space', key: ' ' });
    await tick();
    return handle;
  }
  async function key(code: string): Promise<void> {
    fireEvent.keyDown(document.activeElement ?? document.body, { code, key: code === 'Space' ? ' ' : code });
    await tick();
  }
  async function savedSteps(transport: MockTransport): Promise<Step[]> {
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    return (req.params as { workflow: Workflow }).workflow.steps;
  }

  it('every card has a drag handle labelled with its id', () => {
    renderEditor(NESTED_WORKFLOW);
    for (const id of cardIds()) {
      expect(within(screen.getByTestId(`step-card-${id}`)).getByLabelText(`Drag to move ${id}`)).toBeInTheDocument();
    }
  });

  it('pressing a header button or typing in a field does not start a drag', () => {
    renderEditor(LOOP_WORKFLOW);
    fireEvent.click(screen.getByTestId('step-collapse-check'));
    const prompt = within(screen.getByTestId('step-card-check')).getByLabelText(/^Prompt/);
    fireEvent.keyDown(prompt, { code: 'Space', key: ' ' });
    fireEvent.change(prompt, { target: { value: 'still ok?' } });
    expect(prompt).toHaveValue('still ok?');
    expect(screen.queryByTestId('drag-overlay')).not.toBeInTheDocument();
    // The header's buttons still click: Move up moves d above the loop.
    fireEvent.click(within(screen.getByTestId('step-card-d')).getByLabelText('Move up'));
    expect(cardIds()).toEqual(['a', 'd', 'fix', 'check', 'note']);
    expect(screen.queryByTestId('drag-overlay')).not.toBeInTheDocument();
  });

  it('keyboard: Space, ArrowDown past a loop header, ArrowRight, Space makes a top-level step the loop\'s first body step', async () => {
    const { transport } = renderEditor(LOOP_WORKFLOW);
    await pickUp('a');
    expect(screen.getByTestId('drag-overlay')).toHaveTextContent('a');
    await key('ArrowDown');
    await key('ArrowRight');
    const line = screen.getByTestId('drop-indicator');
    expect(line).toHaveAttribute('data-blocked', 'false');
    await key('Space');
    expect(screen.queryByTestId('drag-overlay')).not.toBeInTheDocument();
    expect(cardIds()).toEqual(['fix', 'a', 'check', 'note', 'd']);
    expect(indentOf('a')).toBe(indentOf('check'));
    expect((await savedSteps(transport))[0]).toMatchObject({ id: 'fix', steps: [{ id: 'a' }, { id: 'check' }, { id: 'note' }] });
  });

  it('keyboard: a loop body step, Space, ArrowLeft, Space becomes a top-level step right after the loop', async () => {
    const { transport } = renderEditor(LOOP_WORKFLOW);
    await pickUp('note');
    await key('ArrowLeft');
    await key('Space');
    expect(cardIds()).toEqual(['a', 'fix', 'check', 'note', 'd']);
    expect(indentOf('note')).toBe(indentOf('fix'));
    const steps = await savedSteps(transport);
    expect(steps.map(s => s.id)).toEqual(['a', 'fix', 'note', 'd']);
    expect(steps[1]).toMatchObject({ steps: [{ id: 'check' }] });
  });

  it('keyboard: a loop\'s until: step dragged out shows a blocked drop line with the reason, and the drop changes nothing', async () => {
    const { transport } = renderEditor(NESTED_WORKFLOW);
    await pickUp('sign-off');
    await key('ArrowLeft');
    const line = screen.getByTestId('drop-indicator');
    expect(line).toHaveAttribute('data-blocked', 'true');
    expect(line).toHaveTextContent("Cannot drop here: 'sign-off' ends loop 'human-review' — it cannot leave it");
    await key('Space');
    expect(screen.queryByTestId('drop-indicator')).not.toBeInTheDocument();
    expect(await savedSteps(transport)).toEqual(NESTED_WORKFLOW.steps);
  });

  it('an allowed drop line is not marked blocked and carries no reason', async () => {
    renderEditor(LOOP_WORKFLOW);
    await pickUp('d');
    await key('ArrowUp');
    const line = screen.getByTestId('drop-indicator');
    expect(line).toHaveAttribute('data-blocked', 'false');
    expect(line).not.toHaveTextContent(/cannot drop/i);
  });

  it('Escape during a keyboard drag leaves the draft unchanged', async () => {
    const { transport } = renderEditor(LOOP_WORKFLOW);
    await pickUp('a');
    await key('ArrowDown');
    await key('ArrowRight');
    await key('Escape');
    expect(screen.queryByTestId('drag-overlay')).not.toBeInTheDocument();
    expect(cardIds()).toEqual(['a', 'fix', 'check', 'note', 'd']);
    expect(await savedSteps(transport)).toEqual(LOOP_WORKFLOW.steps);
  });

  it('a dragged container\'s body rows are hidden during the drag and come back, moved with it, after the drop', async () => {
    const { transport } = renderEditor(LOOP_WORKFLOW);
    await pickUp('fix');
    expect(cardIds()).toEqual(['a', 'fix', 'd']);
    await key('ArrowDown');
    await key('Space');
    expect(cardIds()).toEqual(['a', 'd', 'fix', 'check', 'note']);
    expect(indentOf('check')).not.toBe(indentOf('fix'));
    const steps = await savedSteps(transport);
    expect(steps.map(s => s.id)).toEqual(['a', 'd', 'fix']);
    expect(steps[2]).toMatchObject({ steps: [{ id: 'check' }, { id: 'note' }] });
  });

  it('announces the pick-up and the drop for screen readers', async () => {
    renderEditor(LOOP_WORKFLOW);
    await pickUp('a');
    await waitFor(() => expect(document.body).toHaveTextContent("Picked up step 'a'."));
    await key('ArrowDown');
    await key('Space');
    await waitFor(() => expect(document.body).toHaveTextContent("Dropped 'a' into loop 'fix', position 1."));
  });

  it('announces a refused drop with its reason', async () => {
    renderEditor(NESTED_WORKFLOW);
    await pickUp('sign-off');
    await key('ArrowLeft');
    await key('Space');
    await waitFor(() => expect(document.body).toHaveTextContent(
      "'sign-off' was not moved: 'sign-off' ends loop 'human-review' — it cannot leave it",
    ));
  });
});

describe('WorkflowEditor: actors', () => {
  const CONFIG = {
    defaults: { runner: 'claude' },
    actors: {
      executor: { runner: 'claude', model: 'sonnet' },
      reviewer: { runner: 'copilot', model: 'actor-model', effort: 'high' },
    },
  };

  /** Renders the editor and answers its configGet, as the agent would. */
  async function renderWithActors(workflow: Workflow, fail = false) {
    const rendered = renderEditor(workflow);
    const request = await waitFor(() => {
      const index = sentMethods(rendered.transport).indexOf('configGet');
      if (index < 0) throw new Error('configGet not sent yet');
      return rendered.transport.sentRequest(index);
    });
    expect(request.params).toEqual({ workdir: '/ws' });
    await act(async () => {
      rendered.transport.emitLine(fail
        ? { id: request.id, error: { code: -32000, message: 'broken config.yaml' } }
        : { id: request.id, result: { config: CONFIG, global: { config: {}, path: '/g', exists: false } } });
    });
    return rendered;
  }

  const workflowOf = (step: Record<string, unknown>): Workflow => ({
    name: 'w',
    steps: [{ kind: 'agent', id: 'a', mode: 'headless', writes: false, prompt: 'p', output: 'a.md', ...step } as unknown as Step],
  });

  async function pick(label: RegExp, option: string | RegExp) {
    fireEvent.click(screen.getByRole('combobox', { name: label }));
    fireEvent.click(await screen.findByRole('option', { name: option }));
  }

  async function savedStep(transport: MockTransport): Promise<Record<string, unknown>> {
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const request = await lastRequest(transport, 'updateWorkflow');
    return (request.params as { workflow: { steps: Array<Record<string, unknown>> } }).workflow.steps[0];
  }

  const expand = () => fireEvent.click(screen.getByTestId('step-collapse-a'));

  it('picking an actor saves actor and no runner, model or effort', async () => {
    const { transport } = await renderWithActors(workflowOf({ runner: 'claude', model: 'opus', effort: 'low' }));
    expand();
    await pick(/^Actor/, 'reviewer');

    expect(screen.getByRole('combobox', { name: /^Runner/ })).toHaveTextContent('copilot (from actor)');
    expect(screen.getByRole('combobox', { name: /^Model/ })).toHaveAttribute('placeholder', 'actor-model (from actor)');
    expect(screen.getByRole('combobox', { name: /^Effort/ })).toHaveTextContent('high (from actor)');

    const step = await savedStep(transport);
    expect(step.actor).toBe('reviewer');
    for (const key of ['runner', 'model', 'effort']) expect(step).not.toHaveProperty(key);
  });

  it('keeps an override beside actor', async () => {
    const { transport } = await renderWithActors(workflowOf({ actor: 'reviewer' }));
    expand();
    await pick(/^Effort/, 'low');
    expect(await savedStep(transport)).toMatchObject({ actor: 'reviewer', effort: 'low' });
  });

  it('clearing an override returns to the inherited value', async () => {
    const { transport } = await renderWithActors(workflowOf({ actor: 'reviewer' }));
    expand();
    await pick(/^Effort/, 'low');
    await pick(/^Effort/, 'high (from actor)');
    fireEvent.change(screen.getByRole('combobox', { name: /^Model/ }), { target: { value: 'own' } });
    fireEvent.change(screen.getByRole('combobox', { name: /^Model/ }), { target: { value: '' } });

    expect(screen.getByRole('combobox', { name: /^Effort/ })).toHaveTextContent('high (from actor)');
    expect(screen.getByRole('combobox', { name: /^Model/ })).toHaveAttribute('placeholder', 'actor-model (from actor)');
    const step = await savedStep(transport);
    expect(step).not.toHaveProperty('effort');
    expect(step).not.toHaveProperty('model');
  });

  it('a runner can be set back to the default one when there is no actor', async () => {
    const { transport } = await renderWithActors(workflowOf({ runner: 'copilot' }));
    expand();
    await pick(/^Runner/, 'Default runner (claude)');
    expect(await savedStep(transport)).not.toHaveProperty('runner');
  });

  it('warns about an undefined actor, and saving keeps the name', async () => {
    const { transport } = await renderWithActors(workflowOf({ actor: 'ghost' }));
    expand();
    expect(screen.getByText("'ghost' isn't an actor this workspace's config defines")).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: /^Actor/ })).toHaveTextContent('ghost');
    expect((await savedStep(transport)).actor).toBe('ghost');
  });

  it('with configGet failing, a step with its own runner looks and saves as before', async () => {
    const own = { runner: 'claude', model: 'opus', effort: 'low' };
    const { transport } = await renderWithActors(workflowOf(own), true);
    expand();
    expect(screen.getByRole('combobox', { name: /^Runner/ })).toHaveTextContent('claude');
    expect(screen.getByRole('combobox', { name: /^Model/ })).toHaveValue('opus');
    expect(screen.getByRole('combobox', { name: /^Effort/ })).toHaveTextContent('low');
    expect(await savedStep(transport)).toEqual({ ...workflowOf(own).steps[0] });
  });

  it.each([
    ['an actor alone', { actor: 'reviewer' }],
    ['an actor with overrides', { actor: 'reviewer', runner: 'claude', model: 'm', effort: 'max' }],
    ['neither', {}],
    ['a runner', { runner: 'claude' }],
  ])('saving a step naming %s without changes writes the same keys', async (_name, keys) => {
    const workflow = workflowOf(keys);
    const { transport } = await renderWithActors(workflow);
    expand();
    expect(Object.keys(await savedStep(transport)).sort()).toEqual(Object.keys(workflow.steps[0]).sort());
  });

  it('a new step, and one converted to an agent step, start with the executor actor', () => {
    const converted = convertStep({ kind: 'command', id: 'c', run: 'x' }, 'agent');
    expect(converted).toMatchObject({ actor: 'executor' });
    expect(converted).not.toHaveProperty('runner');
  });

  it('adds a step that names the executor actor', async () => {
    const { transport } = await renderWithActors(workflowOf({ runner: 'claude' }));
    fireEvent.click(screen.getByRole('button', { name: /add step/i }));
    expect(screen.getByRole('combobox', { name: /^Actor/ })).toHaveTextContent('executor');
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const request = await lastRequest(transport, 'updateWorkflow');
    const added = (request.params as { workflow: { steps: Array<Record<string, unknown>> } }).workflow.steps[1];
    expect(added).toMatchObject({ actor: 'executor' });
    expect(added).not.toHaveProperty('runner');
  });
});
