import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  fireEvent, render, screen, waitFor, within,
} from '@testing-library/react';
import { WorkflowsPage } from './WorkflowsPage.tsx';
import { NewRunForm } from '../components/NewRunForm.tsx';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import { hasInjectedStyle } from '../test/badge-style.ts';
import { answerValidation } from '../test/validation.ts';

const FEATURE_WORKFLOW = {
  name: 'feature',
  path: '/ws/.whiphand/workflows/feature.yaml',
  source: 'project' as const,
  workflow: {
    name: 'feature',
    inputs: { feature: { required: true, prompt: 'What are we building?' } },
    steps: [
      { id: 'plan', kind: 'agent', runner: 'claude', mode: 'interactive', writes: false, prompt: 'p', output: 'plan.md' },
      { id: 'execute', kind: 'agent', runner: 'claude', mode: 'headless', writes: true, prompt: 'p', output: 'execute-report.md' },
      {
        id: 'review', kind: 'agent', runner: 'claude', mode: 'headless', writes: false, verdict: true, prompt: 'p', output: 'review.md',
      },
    ],
  },
};

// respond() resolves the FIRST not-yet-answered request matching `method` —
// WorkflowsPage's setup-workspace flow triggers a second listWorkflows call to
// refresh the list after initWorkspace succeeds, so a naive "first match by
// method name" helper would resolve the *first* listWorkflows call twice
// instead of answering the second one. Track which sent indices have already
// been resolved and skip them.
function respondFactory() {
  const answered = new Set<number>();
  return async function respond(transport: MockTransport, method: string, result: unknown) {
    const index = await waitFor(() => {
      const i = transport.sent.findIndex((line, idx) => {
        if (answered.has(idx)) return false;
        return (JSON.parse(line) as { method: string }).method === method;
      });
      if (i === -1) throw new Error(`${method} not sent yet`);
      return i;
    });
    answered.add(index);
    const req = transport.sentRequest(index);
    transport.emitLine({ id: req.id, result });
  };
}

function renderWorkflowsPage(editRequest: { name: string; source: 'project' | 'workspace' | 'global' } | null = null) {
  const transport = new MockTransport();
  answerValidation(transport);
  const client = new AgentClient(transport);
  const onRunWorkflow = vi.fn();
  const onOpenDraft = vi.fn();
  const onEditRequestHandled = vi.fn();
  render(
    <AgentClientProvider client={client}>
      <WorkflowsPage
        onRunWorkflow={onRunWorkflow}
        onOpenDraft={onOpenDraft}
        editRequest={editRequest}
        onEditRequestHandled={onEditRequestHandled}
      />
    </AgentClientProvider>,
  );
  return { transport, client, onRunWorkflow, onOpenDraft, onEditRequestHandled };
}

describe('WorkflowsPage', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [] });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [] });
  });

  it('offers workspace setup when the workspace has no workflows', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', []);
    fireEvent.click(await screen.findByRole('button', { name: /set up this workspace/i }));
    fireEvent.click(await screen.findByRole('button', { name: 'Set up' }));
    await respond(transport, 'initWorkspace', { created: ['.whiphand/config.yaml', '.whiphand/workflows/feature.yaml'] });
    // page refreshes the list afterwards — answer the SECOND listWorkflows request
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(await screen.findByText('feature')).toBeInTheDocument();
  });

  it('hides the set-up CTA once setup on the defaults lists workspace-scope workflows', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', []);
    fireEvent.click(await screen.findByRole('button', { name: /set up this workspace/i }));
    fireEvent.click(await screen.findByRole('button', { name: 'Set up' }));
    await respond(transport, 'initWorkspace', { created: ['workflows/feature.yaml'] });
    await respond(transport, 'listWorkflows', [{ ...FEATURE_WORKFLOW, source: 'workspace' }]);
    expect(await screen.findByText('feature')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /set up this workspace/i })).not.toBeInTheDocument();
  });

  it('sends the chosen storage and workflows from the set-up dialog', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', []);
    fireEvent.click(await screen.findByRole('button', { name: /set up this workspace/i }));
    // Defaults to the user folder, recommended against long paths.
    expect(await screen.findByRole('radio', { name: /my user folder/i })).toBeChecked();
    fireEvent.click(screen.getByRole('radio', { name: /this repo/i }));
    fireEvent.click(screen.getByRole('radio', { name: /use global workflows/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Set up' }));
    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'initWorkspace') throw new Error('initWorkspace not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({ workdir: '/ws', storage: 'local', workflows: 'global' });
  });

  it('sends nothing when the set-up dialog is cancelled', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', []);
    fireEvent.click(await screen.findByRole('button', { name: /set up this workspace/i }));
    fireEvent.click(await screen.findByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Set up' })).not.toBeInTheDocument());
    expect(transport.sent.some(l => (JSON.parse(l) as { method: string }).method === 'initWorkspace')).toBe(false);
  });

  it('badges workspace-scope workflows', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [
      FEATURE_WORKFLOW,
      { ...FEATURE_WORKFLOW, name: 'mine', source: 'workspace' },
    ]);
    expect(await screen.findByText('workspace')).toBeInTheDocument();
  });

  it.each([
    ['project', ['workspace', 'global'], 'workspace'],
    ['project', ['global'], 'global'],
    ['workspace', ['global'], 'global'],
  ])('deleting a %s workflow says it uncovers the %s one', async (source, lower, expected) => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [
      { ...FEATURE_WORKFLOW, source },
      ...(lower as string[]).map(s => ({ ...FEATURE_WORKFLOW, source: s })),
    ]);
    fireEvent.click((await screen.findAllByRole('button', { name: /delete/i }))[0]);
    expect(await screen.findByText(new RegExp(`The ${expected} 'feature' workflow will be used`))).toBeInTheDocument();
  });

  it('creates a workflow through the New workflow dialog', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    fireEvent.change(await screen.findByLabelText(/name/i), { target: { value: 'review-pr' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'createWorkflow') throw new Error('createWorkflow not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({ workdir: '/ws', name: 'review-pr' });
  });

  it("shows each workflow's steps on its card without any interaction", async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(await screen.findByText('feature')).toBeInTheDocument();
    for (const stepId of ['plan', 'execute', 'review']) {
      expect(screen.getByText(stepId)).toBeInTheDocument();
    }
  });

  it('Run on a card asks to start that workflow', async () => {
    const respond = respondFactory();
    const { transport, onRunWorkflow } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /^run$/i }));
    expect(onRunWorkflow).toHaveBeenCalledWith('feature', 'project');
  });

  it('shows a shadowed global/project pair as two cards and routes Run to the right scope', async () => {
    const respond = respondFactory();
    const GLOBAL_FEATURE = {
      ...FEATURE_WORKFLOW,
      path: '/home/user/.config/whiphand/workflows/feature.yaml',
      source: 'global' as const,
      shadowed: true as const,
    };
    const { transport, onRunWorkflow } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, GLOBAL_FEATURE]);

    expect(await screen.findByText('global')).toBeInTheDocument();
    expect(screen.getByText(/overridden by this project/i)).toBeInTheDocument();
    const runButtons = screen.getAllByRole('button', { name: /^run$/i });
    expect(runButtons).toHaveLength(2);

    fireEvent.click(runButtons[0]);
    expect(onRunWorkflow).toHaveBeenLastCalledWith('feature', 'project');
    fireEvent.click(runButtons[1]);
    expect(onRunWorkflow).toHaveBeenLastCalledWith('feature', 'global');
  });

  it('creating a global workflow sends scope: global', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    fireEvent.change(await screen.findByLabelText(/name/i), { target: { value: 'shared-thing' } });
    fireEvent.click(screen.getByRole('radio', { name: /global/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Create' }));
    const req = await lastRequest(transport, 'createWorkflow');
    expect(req.params).toEqual({ workdir: '/ws', name: 'shared-thing', scope: 'global' });
  });

  it('New workflow flags an invalid or taken name and disables Create, but only warns across scopes', async () => {
    const respond = respondFactory();
    const GLOBAL_OTHER = {
      ...FEATURE_WORKFLOW, name: 'other-flow', source: 'global' as const,
      path: '/home/user/.config/whiphand/workflows/other-flow.yaml',
    };
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, GLOBAL_OTHER]);
    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    const nameField = await screen.findByLabelText(/name/i);
    const createButton = () => within(screen.getByRole('dialog')).getByRole('button', { name: 'Create' });

    // Empty is not yet an error, just not submittable.
    expect(screen.queryByText(/use lowercase letters/i)).not.toBeInTheDocument();
    expect(createButton()).toBeDisabled();

    fireEvent.change(nameField, { target: { value: 'Bad Name!' } });
    expect(await screen.findByText(/use lowercase letters, digits, - and _/i)).toBeInTheDocument();
    expect(createButton()).toBeDisabled();

    fireEvent.change(nameField, { target: { value: 'feature' } });
    expect(await screen.findByText('A workflow named feature already exists')).toBeInTheDocument();
    expect(createButton()).toBeDisabled();

    // Switching scope re-asks the question: no global 'feature' exists.
    fireEvent.click(screen.getByRole('radio', { name: /global/i }));
    expect(await screen.findByText('Hidden in this workspace by the project workflow feature')).toBeInTheDocument();
    expect(createButton()).toBeEnabled();

    fireEvent.click(screen.getByRole('radio', { name: /this workspace/i }));
    fireEvent.change(nameField, { target: { value: 'other-flow' } });
    expect(await screen.findByText('Will override the global workflow other-flow in this workspace')).toBeInTheDocument();
    expect(createButton()).toBeEnabled();
    expect(sentMethods(transport)).not.toContain('createWorkflow');
  });

  it('New workflow cannot be dismissed while createWorkflow is in flight, and shows an RPC error', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    fireEvent.change(await screen.findByLabelText(/name/i), { target: { value: 'review-pr' } });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Create' }));
    const req = await lastRequest(transport, 'createWorkflow');

    expect(within(screen.getByRole('dialog')).getByRole('button', { name: /cancel/i })).toBeDisabled();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(screen.getByRole('dialog')).toBeInTheDocument();

    transport.emitLine({ id: req.id, error: { code: -32000, message: "workflow 'review-pr' already exists" } });
    expect(await screen.findByText(/already exists/i)).toBeInTheDocument();
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('New workflow is unmounted while closed, so reopening starts from a clean form', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    fireEvent.change(await screen.findByLabelText(/name/i), { target: { value: 'half-typed' } });
    fireEvent.click(screen.getByRole('radio', { name: /global/i }));
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: /cancel/i }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());

    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    expect(await screen.findByLabelText(/name/i)).toHaveValue('');
    expect(await screen.findByRole('radio', { name: /this workspace/i })).toBeChecked();
  });

  it('a successful create closes the dialog and reloads the list', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(screen.getByRole('button', { name: /new workflow/i }));
    fireEvent.change(await screen.findByLabelText(/name/i), { target: { value: 'review-pr' } });
    fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Create' }));

    await respond(transport, 'createWorkflow', { path: '/ws/.whiphand/workflows/review-pr.yaml' });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('an uninitialized workspace still shows a global workflow next to the setup CTA', async () => {
    const respond = respondFactory();
    const GLOBAL_ONLY = { ...FEATURE_WORKFLOW, source: 'global' as const };
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [GLOBAL_ONLY]);
    expect(await screen.findByRole('button', { name: /set up this workspace/i })).toBeInTheDocument();
    expect(screen.getByText('feature')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /^run$/i })).toBeInTheDocument();
  });
});

describe('WorkflowsPage - restoring built-in workflows', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [] });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [] });
  });

  it('offers the action when the workspace already has workflows', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(await screen.findByText('feature')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /restore built-in workflows/i })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /set up this workspace/i })).not.toBeInTheDocument();
  });

  it('opens on the project scope when the workspace keeps project workflows', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /restore built-in workflows/i }));
    const req = await lastRequest(transport, 'listShippedWorkflows');
    expect(req.params).toEqual({ workdir: '/ws', scope: 'project' });
  });

  it('opens on the workspace scope when the workflows live in the user folder', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [{ ...FEATURE_WORKFLOW, source: 'workspace' }]);
    fireEvent.click(await screen.findByRole('button', { name: /restore built-in workflows/i }));
    const req = await lastRequest(transport, 'listShippedWorkflows');
    expect(req.params).toEqual({ workdir: '/ws', scope: 'workspace' });
  });

  it('a missing-only restore closes the dialog and reloads the list', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /restore built-in workflows/i }));
    await respond(transport, 'listShippedWorkflows', {
      workflows: [
        { name: 'feature', description: 'd', status: 'stock' },
        { name: 'bugfix', description: 'd', status: 'missing' },
      ],
    });
    fireEvent.click(await within(screen.getByRole('dialog')).findByRole('button', { name: 'Restore' }));
    const req = await lastRequest(transport, 'restoreWorkflows');
    expect(req.params).toEqual({ workdir: '/ws', scope: 'project', names: ['bugfix'], replace: [] });
    await respond(transport, 'restoreWorkflows', { results: [{ name: 'bugfix', outcome: 'added' }] });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, { ...FEATURE_WORKFLOW, name: 'bugfix' }]);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(await screen.findByText('bugfix')).toBeInTheDocument();
  });
});


async function lastRequest(transport: MockTransport, method: string) {
  return waitFor(() => {
    const parsed = transport.sentRequest(transport.sent.length - 1);
    if (parsed.method !== method) throw new Error(`${method} not sent yet`);
    return parsed;
  });
}

/**
 * The editor's own behaviour (collapse, disable, insert, rename, save
 * round-trip...) is exercised in workflow-editor/WorkflowEditor.test.tsx —
 * this only proves the page delegates to it correctly: Edit opens it seeded
 * with the right entry, Cancel and a successful save both return to the list.
 */
describe('WorkflowsPage - delegating to the editor', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [] });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [] });
  });

  it('Edit opens the workflow editor, seeded with the entry\'s steps', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));

    expect(await screen.findByText(/edit workflow: feature/i)).toBeInTheDocument();
    for (const stepId of ['plan', 'execute', 'review']) {
      expect(screen.getByTestId(`step-card-${stepId}`)).toBeInTheDocument();
    }
  });

  it('Cancel returns to the list without sending anything', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    await screen.findByText(/edit workflow: feature/i);

    fireEvent.click(screen.getByRole('button', { name: /cancel/i }));
    expect(await screen.findByRole('button', { name: /new workflow/i })).toBeInTheDocument();
    expect(transport.sent.some(line => (JSON.parse(line) as { method: string }).method === 'updateWorkflow')).toBe(false);
  });

  it('a successful save returns to the list and reloads it', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    await screen.findByText(/edit workflow: feature/i);

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    expect(req.params).toMatchObject({ workdir: '/ws', name: 'feature' });

    await respond(transport, 'updateWorkflow', { path: '/ws/.whiphand/workflows/feature.yaml' });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(await screen.findByRole('button', { name: /new workflow/i })).toBeInTheDocument();
  });

  it('editing a global entry requires confirmation, and sends scope: global once confirmed', async () => {
    const respond = respondFactory();
    const GLOBAL_FEATURE = { ...FEATURE_WORKFLOW, source: 'global' as const, path: '/home/user/.config/whiphand/workflows/feature.yaml' };
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [GLOBAL_FEATURE]);
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    await screen.findByText(/edit workflow: feature/i);

    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    expect(await screen.findByText(/every workspace on this machine reads it/i)).toBeInTheDocument();
    expect(transport.sent.some(line => (JSON.parse(line) as { method: string }).method === 'updateWorkflow')).toBe(false);

    fireEvent.click(screen.getByRole('button', { name: /save anyway/i }));
    const req = await lastRequest(transport, 'updateWorkflow');
    expect(req.params).toMatchObject({ workdir: '/ws', name: 'feature', scope: 'global' });
  });
});

/** The Fluent Dialog surface — used to scope a query to the confirm dialog's own "Delete"/"Clone" button, since the triggering lane button shares the same accessible name. */
function dialog(): HTMLElement {
  return screen.getByRole('dialog');
}

/** Clicks a lane's visible Delete button. With one lane on screen there is exactly one. */
async function clickLaneDelete(): Promise<void> {
  fireEvent.click(await screen.findByRole('button', { name: /^delete$/i }));
}

function sentMethods(transport: MockTransport): string[] {
  return transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
}

describe('WorkflowsPage - deleting a workflow', () => {
  const GLOBAL_FEATURE = {
    ...FEATURE_WORKFLOW,
    path: '/home/user/.config/whiphand/workflows/feature.yaml',
    source: 'global' as const,
  };

  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [] });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [] });
  });

  it('styles the lane Delete subtle red and the confirm Delete filled red', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);

    const laneDelete = await screen.findByRole('button', { name: /^delete$/i });
    expect(hasInjectedStyle(laneDelete, 'color', 'var(--colorPaletteRedForeground1)')).toBe(true);
    expect(hasInjectedStyle(laneDelete, 'background-color', 'var(--colorPaletteRedBackground3)')).toBe(false);

    fireEvent.click(laneDelete);
    await screen.findByText("Delete workflow 'feature'?");
    const confirm = within(screen.getByRole('dialog')).getByRole('button', { name: /^delete$/i });
    expect(hasInjectedStyle(confirm, 'background-color', 'var(--colorPaletteRedBackground3)')).toBe(true);
  });

  it('card Delete confirms, sends deleteWorkflow without a scope for a project workflow, and reloads the list', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await clickLaneDelete();

    expect(await screen.findByText("Delete workflow 'feature'?")).toBeInTheDocument();
    expect(screen.getByText(/this deletes its file\. this cannot be undone\. past runs keep their own copy\./i))
      .toBeInTheDocument();
    expect(screen.queryByText(/will be used in this workspace instead/i)).not.toBeInTheDocument();

    fireEvent.click(within(dialog()).getByRole('button', { name: /^delete$/i }));
    const req = await lastRequest(transport, 'deleteWorkflow');
    expect(req.params).toEqual({ workdir: '/ws', name: 'feature' });

    await respond(transport, 'deleteWorkflow', { deleted: true });
    await respond(transport, 'listWorkflows', []);
    await waitFor(() => expect(screen.queryByText("Delete workflow 'feature'?")).not.toBeInTheDocument());
    expect(screen.queryByRole('button', { name: /^delete$/i })).not.toBeInTheDocument();
  });

  it('a global workflow gets the every-workspace wording and sends scope: global', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [GLOBAL_FEATURE]);
    await clickLaneDelete();

    expect(await screen.findByText(/every workspace on this machine loses it/i)).toBeInTheDocument();
    fireEvent.click(within(dialog()).getByRole('button', { name: /^delete$/i }));
    const req = await lastRequest(transport, 'deleteWorkflow');
    expect(req.params).toEqual({ workdir: '/ws', name: 'feature', scope: 'global' });
  });

  it('deleting a project workflow that overrides a global one says the global one takes over', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, { ...GLOBAL_FEATURE, shadowed: true as const }]);
    const [projectDelete, globalDelete] = await screen.findAllByRole('button', { name: /^delete$/i });

    fireEvent.click(projectDelete);
    expect(await screen.findByText("The global 'feature' workflow will be used in this workspace instead."))
      .toBeInTheDocument();
    fireEvent.click(within(dialog()).getByRole('button', { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByText("Delete workflow 'feature'?")).not.toBeInTheDocument());

    fireEvent.click(globalDelete);
    expect(await screen.findByText(/every workspace on this machine loses it/i)).toBeInTheDocument();
    expect(screen.queryByText(/will be used in this workspace instead/i)).not.toBeInTheDocument();
  });

  it('Cancel closes the dialog without sending anything', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await clickLaneDelete();
    await screen.findByText("Delete workflow 'feature'?");

    fireEvent.click(within(dialog()).getByRole('button', { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByText("Delete workflow 'feature'?")).not.toBeInTheDocument());
    expect(sentMethods(transport)).not.toContain('deleteWorkflow');
  });

  it('an RPC error keeps the dialog open and shows the message', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await clickLaneDelete();
    fireEvent.click(within(dialog()).getByRole('button', { name: /^delete$/i }));

    const req = await lastRequest(transport, 'deleteWorkflow');
    transport.emitLine({ id: req.id, error: { message: 'EACCES: permission denied' } });
    expect(await screen.findByText(/permission denied/i)).toBeInTheDocument();
    expect(screen.getByText("Delete workflow 'feature'?")).toBeInTheDocument();
    expect(within(dialog()).getByRole('button', { name: /^delete$/i })).toBeEnabled();
    expect(sentMethods(transport).filter(m => m === 'listWorkflows')).toHaveLength(1);
  });

  it('a file that was already gone ({ deleted: false }) still closes the dialog and reloads', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await clickLaneDelete();
    fireEvent.click(within(dialog()).getByRole('button', { name: /^delete$/i }));

    await respond(transport, 'deleteWorkflow', { deleted: false });
    await respond(transport, 'listWorkflows', []);
    await waitFor(() => expect(screen.queryByText("Delete workflow 'feature'?")).not.toBeInTheDocument());
  });

  it('editor Delete, once confirmed, sends deleteWorkflow and returns to the card grid', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    await screen.findByText(/edit workflow: feature/i);

    fireEvent.click(screen.getByRole('button', { name: 'Delete feature' }));
    fireEvent.click(await screen.findByRole('button', { name: /^delete$/i }));
    const req = await lastRequest(transport, 'deleteWorkflow');
    expect(req.params).toEqual({ workdir: '/ws', name: 'feature' });

    await respond(transport, 'deleteWorkflow', { deleted: true });
    await respond(transport, 'listWorkflows', []);
    expect(await screen.findByRole('button', { name: /new workflow/i })).toBeInTheDocument();
    expect(screen.queryByText(/edit workflow: feature/i)).not.toBeInTheDocument();
  });
});

describe('WorkflowsPage - cloning a workflow', () => {
  const GLOBAL_FEATURE = {
    ...FEATURE_WORKFLOW,
    path: '/home/user/.config/whiphand/workflows/feature.yaml',
    source: 'global' as const,
  };

  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [] });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [] });
  });

  /** Clicks Clone on one specific lane — several tests here render two lanes, each with its own Clone button. */
  async function openClone(laneTestId = 'workflow-lane-project-feature'): Promise<void> {
    const lane = await screen.findByTestId(laneTestId);
    fireEvent.click(within(lane).getByRole('button', { name: /^clone$/i }));
    await screen.findByText('Clone workflow');
  }

  it('opens pre-filled with <name>-copy', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await openClone();

    expect(await screen.findByLabelText(/name/i)).toHaveValue('feature-copy');
    expect(screen.getByText('Clones into: This workspace')).toBeInTheDocument();
  });

  it('opens pre-filled with <name>-copy-2 when <name>-copy is already taken', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    const TAKEN_COPY = { ...FEATURE_WORKFLOW, name: 'feature-copy', path: '/ws/.whiphand/workflows/feature-copy.yaml' };
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, TAKEN_COPY]);
    await openClone();

    expect(await screen.findByLabelText(/name/i)).toHaveValue('feature-copy-2');
  });

  it('an invalid name, or one already used in the same scope, shows an error and disables Clone', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await openClone();
    const nameField = await screen.findByLabelText(/name/i);
    const cloneButton = () => within(dialog()).getByRole('button', { name: /^clone$/i });

    fireEvent.change(nameField, { target: { value: 'Bad Name!' } });
    expect(await screen.findByText(/use lowercase letters, digits, - and _/i)).toBeInTheDocument();
    expect(cloneButton()).toBeDisabled();

    fireEvent.change(nameField, { target: { value: 'feature' } });
    expect(await screen.findByText('A workflow named feature already exists')).toBeInTheDocument();
    expect(cloneButton()).toBeDisabled();
  });

  it('a name used only in the other scope shows a warning and keeps Clone enabled', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    const GLOBAL_OTHER = { ...GLOBAL_FEATURE, name: 'other-flow', path: '/home/user/.config/whiphand/workflows/other-flow.yaml' };
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, GLOBAL_OTHER]);
    await openClone();
    const nameField = await screen.findByLabelText(/name/i);

    fireEvent.change(nameField, { target: { value: 'other-flow' } });
    expect(await screen.findByText('Will override the global workflow other-flow in this workspace')).toBeInTheDocument();
    expect(within(dialog()).getByRole('button', { name: /^clone$/i })).toBeEnabled();
  });

  it('confirming a project clone sends cloneWorkflow without a scope, then reloads and closes', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await openClone();

    fireEvent.click(within(dialog()).getByRole('button', { name: /^clone$/i }));
    const req = await lastRequest(transport, 'cloneWorkflow');
    expect(req.params).toEqual({ workdir: '/ws', name: 'feature', newName: 'feature-copy' });

    await respond(transport, 'cloneWorkflow', { path: '/ws/.whiphand/workflows/feature-copy.yaml' });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await waitFor(() => expect(screen.queryByText('Clone workflow')).not.toBeInTheDocument());
  });

  it('confirming a global clone sends scope: global', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [GLOBAL_FEATURE]);
    await openClone('workflow-lane-global-feature');

    fireEvent.click(within(dialog()).getByRole('button', { name: /^clone$/i }));
    const req = await lastRequest(transport, 'cloneWorkflow');
    expect(req.params).toEqual({
      workdir: '/ws', name: 'feature', newName: 'feature-copy', scope: 'global',
    });
  });

  it('an RPC error keeps the dialog open and shows the message', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await openClone();

    fireEvent.click(within(dialog()).getByRole('button', { name: /^clone$/i }));
    const req = await lastRequest(transport, 'cloneWorkflow');
    transport.emitLine({ id: req.id, error: { message: "workflow 'feature-copy' already exists" } });
    expect(await screen.findByText(/already exists/i)).toBeInTheDocument();
    expect(screen.getByText('Clone workflow')).toBeInTheDocument();
  });

  it('Cancel sends nothing', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    await openClone();

    fireEvent.click(within(dialog()).getByRole('button', { name: /^cancel$/i }));
    await waitFor(() => expect(screen.queryByText('Clone workflow')).not.toBeInTheDocument());
    expect(sentMethods(transport)).not.toContain('cloneWorkflow');
  });
});

const AUTHOR_WORKFLOW = {
  name: 'author-workflow',
  path: '/ws/.whiphand/workflows/author-workflow.yaml',
  source: 'project' as const,
  workflow: {
    name: 'author-workflow',
    inputs: {
      goal: { required: true, multiline: true, prompt: 'What should the workflow do?' },
      name: { required: true, multiline: false, prompt: 'Workflow name to save as' },
      scope: { required: false, default: 'project', multiline: false, prompt: 'Where to save it' },
    },
    steps: [
      {
        id: 'design', kind: 'agent', runner: 'claude', mode: 'interactive', writes: false,
        inputs: ['attachments'], prompt: 'p', output: 'design.md',
      },
      { id: 'save', kind: 'command', run: 'whiphand new-workflow', output: 'save.log' },
    ],
  },
};

describe('WorkflowsPage: AI entry points', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [], appState: null, drafts: {}, tabs: [], activeTabKey: null });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [], appState: null, drafts: {}, tabs: [], activeTabKey: null });
  });

  function methods(transport: MockTransport): string[] {
    return transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
  }

  it('Design with AI starts a run of author-workflow when it is there', async () => {
    const respond = respondFactory();
    const { transport, onRunWorkflow } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, AUTHOR_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /design with ai/i }));
    expect(onRunWorkflow).toHaveBeenCalledWith('author-workflow', 'project');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('opens New Run on author-workflow with its three inputs to fill', async () => {
    // What onRunWorkflow does in the app: a draft with the workflow preselected.
    useAppStore.setState({ workflows: [AUTHOR_WORKFLOW] as never });
    const { createDraft, openDraftTab } = useAppStore.getState();
    const draftId = createDraft({ workdir: '/ws', runAgain: { workflow: 'author-workflow', inputs: {} } });
    openDraftTab(draftId);
    const transport = new MockTransport();
    render(
      <AgentClientProvider client={new AgentClient(transport)}>
        <NewRunForm draftId={draftId} />
      </AgentClientProvider>,
    );
    expect(await screen.findByLabelText('What should the workflow do?', { exact: false })).toHaveValue('');
    expect(screen.getByLabelText('Workflow name to save as', { exact: false })).toHaveValue('');
    expect(screen.getByLabelText('Where to save it', { exact: false })).toHaveValue('project');
    // A fresh design has nothing to change, so no "what should change" prompt.
    expect(screen.getByLabelText('What should the workflow do?', { exact: false })).not.toHaveAttribute('placeholder');
  });

  it('offers to add author-workflow when no scope has it, then restores it and starts the run', async () => {
    const respond = respondFactory();
    const { transport, onRunWorkflow } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /design with ai/i }));
    const dialog = await screen.findByRole('dialog');
    expect(within(dialog).getByText(/add the author-workflow workflow/i)).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole('button', { name: /add and continue/i }));
    const req = await lastRequest(transport, 'restoreWorkflows');
    // The restore dialog's own default: project, since this workspace's workflows live there.
    expect(req.params).toEqual({ workdir: '/ws', scope: 'project', names: ['author-workflow'] });
    expect(onRunWorkflow).not.toHaveBeenCalled();
    await respond(transport, 'restoreWorkflows', { results: [{ name: 'author-workflow', outcome: 'added' }] });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, AUTHOR_WORKFLOW]);
    await waitFor(() => expect(onRunWorkflow).toHaveBeenCalledWith('author-workflow', 'project'));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('restores into the workspace folder when the workflows live there', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [{ ...FEATURE_WORKFLOW, source: 'workspace' }]);
    fireEvent.click(await screen.findByRole('button', { name: /design with ai/i }));
    fireEvent.click(await within(await screen.findByRole('dialog')).findByRole('button', { name: /add and continue/i }));
    const req = await lastRequest(transport, 'restoreWorkflows');
    expect(req.params).toEqual({ workdir: '/ws', scope: 'workspace', names: ['author-workflow'] });
  });

  it('declining the offer does nothing', async () => {
    const respond = respondFactory();
    const { transport, onRunWorkflow, onOpenDraft } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    fireEvent.click(await screen.findByRole('button', { name: /design with ai/i }));
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(methods(transport)).not.toContain('restoreWorkflows');
    expect(onRunWorkflow).not.toHaveBeenCalled();
    expect(onOpenDraft).not.toHaveBeenCalled();
    expect(Object.keys(useAppStore.getState().drafts)).toEqual([]);
  });

  it('Edit with AI leaves the editor for an author-workflow draft that attaches the saved file', async () => {
    const respond = respondFactory();
    const { transport, client, onOpenDraft } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, AUTHOR_WORKFLOW]);
    const featureLane = (await screen.findAllByRole('button', { name: /^edit$/i }))[0];
    fireEvent.click(featureLane);
    await screen.findByText(/edit workflow: feature/i);
    fireEvent.click(screen.getByRole('button', { name: /edit with ai/i }));

    // Left the editor, as Cancel does.
    expect(await screen.findByRole('button', { name: /new workflow/i })).toBeInTheDocument();
    expect(onOpenDraft).toHaveBeenCalledTimes(1);
    const draftId = onOpenDraft.mock.calls[0][0] as string;
    const draft = useAppStore.getState().drafts[draftId];
    expect(draft).toMatchObject({
      workdir: '/ws',
      workflowRef: 'author-workflow',
      values: { goal: '', name: 'feature', scope: 'project' },
      attachments: [{ key: 0, path: '/ws/.whiphand/workflows/feature.yaml' }],
    });

    // The draft as New Run shows it: goal left to fill, with its prompt, then Start.
    useAppStore.getState().openDraftTab(draftId);
    render(
      <AgentClientProvider client={client}>
        <NewRunForm draftId={draftId} />
      </AgentClientProvider>,
    );
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW, AUTHOR_WORKFLOW]);
    const goal = await screen.findByLabelText('What should the workflow do?', { exact: false });
    expect(goal).toHaveAttribute('placeholder', 'What should change?');
    expect(screen.getByLabelText('Workflow name to save as', { exact: false })).toHaveValue('feature');
    fireEvent.change(goal, { target: { value: 'Add a lint step' } });
    fireEvent.click(screen.getByRole('button', { name: 'Start' }));
    const start = await lastRequest(transport, 'startRun');
    expect(start.params).toMatchObject({
      workdir: '/ws',
      workflow: 'author-workflow',
      inputs: { goal: 'Add a lint step', name: 'feature', scope: 'project' },
      attachments: [{ path: '/ws/.whiphand/workflows/feature.yaml' }],
    });
  });

  it('Edit with AI on a workspace workflow fills scope: workspace and asks first when author-workflow is missing', async () => {
    const respond = respondFactory();
    const MINE = { ...FEATURE_WORKFLOW, name: 'mine', source: 'workspace' as const, path: '/home/u/.whiphand/ws/workflows/mine.yaml' };
    const { transport, onOpenDraft } = renderWorkflowsPage();
    await respond(transport, 'listWorkflows', [MINE]);
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    await screen.findByText(/edit workflow: mine/i);
    fireEvent.click(screen.getByRole('button', { name: /edit with ai/i }));
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: /add and continue/i }));
    await respond(transport, 'restoreWorkflows', { results: [{ name: 'author-workflow', outcome: 'added' }] });
    await respond(transport, 'listWorkflows', [MINE, { ...AUTHOR_WORKFLOW, source: 'workspace' }]);
    await waitFor(() => expect(onOpenDraft).toHaveBeenCalledTimes(1));
    const draft = useAppStore.getState().drafts[onOpenDraft.mock.calls[0][0] as string];
    expect(draft).toMatchObject({
      values: { name: 'mine', scope: 'workspace' },
      attachments: [{ path: '/home/u/.whiphand/ws/workflows/mine.yaml' }],
    });
  });

  it('opens a requested workflow in the editor once its own list has loaded', async () => {
    const respond = respondFactory();
    const { transport, onEditRequestHandled } = renderWorkflowsPage({ name: 'feature', source: 'project' });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(await screen.findByText(/edit workflow: feature/i)).toBeInTheDocument();
    expect(onEditRequestHandled).toHaveBeenCalledTimes(1);
  });

  it('opens nothing for a requested workflow that no longer exists', async () => {
    const respond = respondFactory();
    const { transport, onEditRequestHandled } = renderWorkflowsPage({ name: 'gone', source: 'project' });
    await respond(transport, 'listWorkflows', [FEATURE_WORKFLOW]);
    expect(await screen.findByRole('button', { name: /new workflow/i })).toBeInTheDocument();
    expect(screen.queryByText(/edit workflow/i)).not.toBeInTheDocument();
    expect(onEditRequestHandled).toHaveBeenCalledTimes(1);
  });
});

describe('WorkflowsPage: actors', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', workflows: [] });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, workflows: [] });
  });

  it('resolves a lane tile\'s actor against the workspace\'s config', async () => {
    const respond = respondFactory();
    const { transport } = renderWorkflowsPage();
    await respond(transport, 'configGet', {
      config: { defaults: { runner: 'claude' }, actors: { reviewer: { runner: 'copilot', model: 'actor-model' } } },
      global: { config: {}, path: '/g', exists: false },
    });
    await respond(transport, 'listWorkflows', [{
      name: 'w',
      path: '/ws/.whiphand/workflows/w.yaml',
      source: 'project',
      workflow: {
        name: 'w',
        steps: [{ id: 'a', kind: 'agent', actor: 'reviewer', mode: 'headless', writes: false, prompt: 'p', output: 'a.md' }],
      },
    }]);

    const tile = await screen.findByTestId('step-tile-a');
    await waitFor(() => expect(tile).toHaveTextContent('actor-model'));
    expect(tile).toHaveTextContent('reviewer');
  });
});
