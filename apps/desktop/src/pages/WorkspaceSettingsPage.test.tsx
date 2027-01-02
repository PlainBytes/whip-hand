import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { WorkspaceSettingsPage } from './WorkspaceSettingsPage.tsx';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import type { Actor, WorkspaceConfig } from '../shared/types.ts';

const RESOLVED: WorkspaceConfig = {
  defaults: { runner: 'claude' },
  on_findings: 'report',
  loop: { max_iterations: 3 },
  artifacts_dir: '.whiphand/runs',
  runs: { max_retained: null, auto_name: false, max_attachment_mb: 25 },
};

function scriptedConfig(overrides: { project?: Record<string, unknown>; global?: Record<string, unknown>; config?: typeof RESOLVED } = {}) {
  return {
    config: overrides.config ?? RESOLVED,
    global: { config: overrides.global ?? {}, path: '/g/config.yaml', exists: (overrides.global ?? null) !== null },
    project: { config: overrides.project ?? {}, path: '/ws/.whiphand/config.yaml', exists: true },
  };
}

const SCRIPTED_CONFIG = scriptedConfig();

/** A doctor row for something whiphand can actually drive. */
const runnerRow = (id: string) => ({
  id, label: id, group: 'harness' as const, runner: true, optional: false, installed: true, version: '1.0.0',
});
/** A doctor row for anything else: a support tool. */
const toolRow = (id: string, group: 'harness' | 'support' = 'support') => ({
  id, label: id, group, runner: false, optional: true, installed: true, version: '1.0.0',
});

// A page that re-fetches configGet after a successful configSet sends two
// requests for the same method in one test — track which sent indices are
// already answered so `respond` resolves the *next* unanswered one, not the
// same one twice.
const answeredIndices = new WeakMap<MockTransport, Set<number>>();

async function respond(transport: MockTransport, method: string, result: unknown) {
  const answered = answeredIndices.get(transport) ?? new Set<number>();
  answeredIndices.set(transport, answered);
  const { index, req } = await waitFor(() => {
    const i = transport.sent.findIndex((line, idx) => {
      if (answered.has(idx)) return false;
      const sent = JSON.parse(line) as { method: string; params?: { workdir?: string } };
      // configGet without a workdir asks for the inherited actors; see respondInherited.
      if (sent.method === 'configGet' && !sent.params?.workdir) return false;
      return sent.method === method;
    });
    if (i === -1) throw new Error(`${method} not sent yet`);
    return { index: i, req: transport.sentRequest(i) };
  });
  answered.add(index);
  transport.emitLine({ id: req.id, result });
  return req;
}

function renderWorkspaceSettingsPage() {
  const transport = new MockTransport();
  const client = new AgentClient(transport);
  render(
    <AgentClientProvider client={client}>
      <WorkspaceSettingsPage />
    </AgentClientProvider>,
  );
  return { transport, client };
}

describe('WorkspaceSettingsPage', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', doctorResult: null, config: null });
  });

  afterEach(() => {
    useAppStore.setState({ workspacePath: null, doctorResult: null, config: null, appState: null, restoreDone: false });
    localStorage.clear();
  });

  it('remembers a dismissed rewrite warning across visits — it never changes, so it should not nag', async () => {
    const first = renderWorkspaceSettingsPage();
    await respond(first.transport, 'configGet', SCRIPTED_CONFIG);
    fireEvent.click(await screen.findByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByText(/Saving rewrites the config file/)).not.toBeInTheDocument();
    cleanup();

    const second = renderWorkspaceSettingsPage();
    await respond(second.transport, 'configGet', SCRIPTED_CONFIG);
    await screen.findByRole('button', { name: 'Save' });
    expect(screen.queryByText(/Saving rewrites the config file/)).not.toBeInTheDocument();
  });

  it('renders values from configGet and disables Save until an edit is made', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', [runnerRow('claude'), toolRow('git')]);

    expect(await screen.findByDisplayValue('.whiphand/runs')).toBeInTheDocument();
    expect(screen.getByRole('spinbutton')).toHaveValue('3');
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  });

  it('offers only real runners in the Runner dropdown, never support tools', async () => {
    // Doctor reports the whole machine now. Picking `git` here
    // would write a workflow that fails validateWorkflowRunners at start-up,
    // so the dropdown filters on `.runner` rather than listing every row.
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', [
      runnerRow('claude'),
      toolRow('git'),
    ]);

    const runner = await screen.findByRole('combobox', { name: /runner/i });
    fireEvent.click(runner);

    expect(await screen.findByRole('option', { name: 'claude' })).toBeInTheDocument();
    expect(screen.queryByRole('option', { name: 'git' })).not.toBeInTheDocument();
  });

  it('sends the edited config via configSet on Save, and re-disables Save after success', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', [runnerRow('claude')]);

    const artifactsDirInput = await screen.findByDisplayValue('.whiphand/runs');
    fireEvent.change(artifactsDirInput, { target: { value: '.whiphand/artifacts' } });

    expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    // The spinner swapped into the icon slot while the request is in flight
    // must not perturb the button's accessible name.
    expect(await screen.findByRole('button', { name: 'Saving…' })).toBeInTheDocument();

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({
      workdir: '/ws',
      config: {
        defaults: { runner: 'claude' },
        on_findings: 'report',
        loop: { max_iterations: 3 },
        artifacts_dir: '.whiphand/artifacts',
        runs: { max_retained: null, auto_name: false, max_attachment_mb: 25 },
      },
      // Nothing is pinned: the retention override checkbox is off, so the
      // written layer is a plain diff against the layer beneath.
      explicitKeys: [],
    });

    transport.emitLine({ id: req.id, result: { ok: true } });
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, artifacts_dir: '.whiphand/artifacts' },
      project: { artifacts_dir: '.whiphand/artifacts' },
    }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled());
  });

  it('shows a warning that comments in a hand-edited config file are not preserved', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', []);

    expect(await screen.findByText(/comments in a hand-edited config file are not preserved/i)).toBeInTheDocument();
  });

  it('checking the override writes a numeric max_retained on Save and prunes to it', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', []);

    fireEvent.click(await screen.findByRole('checkbox', { name: /override for this workspace/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toMatchObject({ config: { runs: { max_retained: 10 } } });
    transport.emitLine({ id: req.id, result: { ok: true } });
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 10, auto_name: false, max_attachment_mb: 25 } },
      project: { runs: { max_retained: 10 } },
    }));

    const pruneReq = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'pruneRuns') throw new Error('pruneRuns not sent yet');
      return parsed;
    });
    expect(pruneReq.params).toEqual({ workdir: '/ws', max: 10 });
  });

  it('pins the override via explicitKeys so it survives a value equal to the global cap', async () => {
    // The failure without this: diffConfigLayer drops a leaf equal to the
    // layer beneath, so nothing is written, the refetch reports no project
    // override, and the checkbox the user just ticked unticks itself — while
    // the workspace quietly keeps following the global cap it opted out of.
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 10, auto_name: false, max_attachment_mb: 25 } },
      global: { runs: { max_retained: 10 } },
    }));
    await respond(transport, 'doctor', []);

    const override = await screen.findByRole('checkbox', { name: /override for this workspace/i });
    expect(override).not.toBeChecked();
    fireEvent.click(override);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toMatchObject({
      config: { runs: { max_retained: 10 } },
      explicitKeys: ['runs.max_retained'],
    });
    transport.emitLine({ id: req.id, result: { ok: true } });

    // With the pin honored server-side the project layer now records it, so
    // the box stays ticked.
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 10, auto_name: false, max_attachment_mb: 25 } },
      global: { runs: { max_retained: 10 } },
      project: { runs: { max_retained: 10 } },
    }));
    await waitFor(() => {
      expect(screen.getByRole('checkbox', { name: /override for this workspace/i })).toBeChecked();
    });
  });

  it('unchecking the override falls back to what this workspace would inherit, and does not prune when that is "keep everything"', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 10, auto_name: false, max_attachment_mb: 25 } },
      project: { runs: { max_retained: 10 } },
    }));
    await respond(transport, 'doctor', []);

    fireEvent.click(await screen.findByRole('checkbox', { name: /override for this workspace/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toMatchObject({ config: { runs: { max_retained: null } } });
    transport.emitLine({ id: req.id, result: { ok: true } });
    await respond(transport, 'configGet', SCRIPTED_CONFIG);

    await waitFor(() => expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled());
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods).not.toContain('pruneRuns');
  });

  it('unchecking the override falls back to a global cap, not "keep everything", when global sets one', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 20, auto_name: false, max_attachment_mb: 25 } },
      global: { runs: { max_retained: 20 } },
      project: { runs: { max_retained: 20 } },
    }));
    await respond(transport, 'doctor', []);

    fireEvent.click(await screen.findByRole('checkbox', { name: /override for this workspace/i }));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    // Falls back to the global cap (20), not to null — a global admin cap
    // must still apply once this workspace stops overriding it.
    expect(req.params).toMatchObject({ config: { runs: { max_retained: 20 } } });
  });

  it('leaves the retention override unchecked when only the global layer sets a cap', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 5, auto_name: false, max_attachment_mb: 25 } },
      global: { runs: { max_retained: 5 } },
    }));
    await respond(transport, 'doctor', []);

    const checkbox = await screen.findByRole('checkbox', { name: /override for this workspace/i });
    expect(checkbox).not.toBeChecked();
    // The merged value (5) is not null, so nothing keyed off that value would
    // show the retention number field, but the correct state has no override
    // to edit either — only the (unrelated) max-iterations spinbutton exists.
    expect(screen.getAllByRole('spinbutton')).toHaveLength(1);
    expect(await screen.findAllByText(/inherited from global/i)).not.toHaveLength(0);
  });

  it('lets an overridden workspace explicitly keep everything against a global cap', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, runs: { max_retained: 5, auto_name: false, max_attachment_mb: 25 } },
      global: { runs: { max_retained: 5 } },
      project: { runs: { max_retained: 5 } },
    }));
    await respond(transport, 'doctor', []);

    expect(await screen.findByRole('checkbox', { name: /override for this workspace/i })).toBeChecked();
    fireEvent.click(screen.getByRole('checkbox', { name: /keep everything/i }));
    // Only the (unrelated) max-iterations spinbutton remains once "keep
    // everything" hides the retention cap's own number field.
    expect(screen.getAllByRole('spinbutton')).toHaveLength(1);

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toMatchObject({ config: { runs: { max_retained: null } } });
  });

  it('shows "Inherited from global" for a field the project layer does not override', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', []);

    expect(await screen.findAllByText(/inherited from global/i)).not.toHaveLength(0);
  });

  it('offers "Reset to inherited" for a field the project layer overrides, and it clears the override', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, artifacts_dir: '.whiphand/custom' },
      project: { artifacts_dir: '.whiphand/custom' },
      global: { artifacts_dir: '.whiphand/runs' },
    }));
    await respond(transport, 'doctor', []);

    expect(await screen.findByDisplayValue('.whiphand/custom')).toBeInTheDocument();
    fireEvent.click(screen.getByText(/reset to inherited/i));

    expect(screen.getByDisplayValue('.whiphand/runs')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
  });

  it('does not claim "Inherited from global" for a project artifacts_dir with no global value', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', scriptedConfig({
      config: { ...RESOLVED, artifacts_dir: '.whiphand/custom' },
      project: { artifacts_dir: '.whiphand/custom' },
    }));
    await respond(transport, 'doctor', []);

    expect(await screen.findByDisplayValue('.whiphand/custom')).toBeInTheDocument();
    expect(screen.getByText(/set for this workspace/i)).toBeInTheDocument();
  });

  it('typing 2.5 into Max fix-loop iterations is rejected — Save stays disabled', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', []);
    await screen.findByRole('spinbutton');

    fireEvent.change(screen.getByRole('spinbutton'), { target: { value: '2.5' } });

    // The input echoes what was typed, but a non-integer is never applied to
    // the form state — Save stays disabled, and no request is ever sent.
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  });

  it('a blank artifacts directory shows the field error and disables Save', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', []);
    const field = await screen.findByDisplayValue('.whiphand/runs');

    fireEvent.change(field, { target: { value: '' } });

    expect(await screen.findByText(/artifacts directory is required/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  });
});

describe('WorkspaceSettingsPage on a narrow screen', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    useAppStore.setState({ workspacePath: '/ws', doctorResult: null, config: null });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    useAppStore.setState({ workspacePath: null, doctorResult: null, config: null, appState: null, restoreDone: false });
    localStorage.clear();
  });

  it('saves a field with the same configSet as at wide width', async () => {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', SCRIPTED_CONFIG);
    await respond(transport, 'doctor', [runnerRow('claude')]);

    fireEvent.change(await screen.findByDisplayValue('.whiphand/runs'), { target: { value: '.whiphand/artifacts' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({
      workdir: '/ws',
      config: {
        defaults: { runner: 'claude' },
        on_findings: 'report',
        loop: { max_iterations: 3 },
        artifacts_dir: '.whiphand/artifacts',
        runs: { max_retained: null, auto_name: false, max_attachment_mb: 25 },
      },
      explicitKeys: [],
    });
  });
});

describe('WorkspaceSettingsPage actors', () => {
  const GLOBAL_ACTORS: Record<string, Actor> = {
    planner: { runner: 'claude', model: 'opus' },
    reviewer: { runner: 'claude', model: 'opus', effort: 'high' },
  };

  beforeEach(() => useAppStore.setState({
    workspacePath: '/ws', config: null, modelCatalog: null,
    doctorResult: [runnerRow('claude'), runnerRow('codex')],
  }));
  afterEach(() => useAppStore.setState({
    workspacePath: null, doctorResult: null, modelCatalog: null, config: null,
  }));

  const workspaceAnswer = (project: Record<string, Actor>) => scriptedConfig({
    config: { ...RESOLVED, actors: { ...GLOBAL_ACTORS, ...project } },
    project: { actors: project },
  });

  async function mount(project: Record<string, Actor>) {
    const { transport } = renderWorkspaceSettingsPage();
    await respond(transport, 'configGet', workspaceAnswer(project));
    const inherited = await waitFor(() => {
      const found = transport.sent.map((_line, i) => transport.sentRequest(i))
        .find(req => req.method === 'configGet' && !(req.params as { workdir?: string }).workdir);
      if (!found) throw new Error('inherited configGet not sent yet');
      return found;
    });
    transport.emitLine({
      id: inherited.id,
      result: { config: { ...RESOLVED, actors: GLOBAL_ACTORS }, global: { config: {}, path: '/g', exists: false } },
    });
    await screen.findByRole('group', { name: 'reviewer' });
    return transport;
  }

  const group = (name: string) => within(screen.getByRole('group', { name }));

  async function save(transport: MockTransport) {
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    return waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed as typeof parsed & { params: { config: WorkspaceConfig; explicitKeys: string[] } };
    });
  }

  it('marks inherited, overridden and workspace-only actors', async () => {
    await mount({ reviewer: GLOBAL_ACTORS.reviewer!, scout: { runner: 'codex' } });

    expect(group('planner').getByText('Inherited from global')).toBeInTheDocument();
    // Equal to the global value, and still an override.
    expect(group('reviewer').getByRole('button', { name: 'Reset to inherited: reviewer' })).toBeInTheDocument();
    expect(group('scout').getByRole('button', { name: 'Remove scout' })).toBeInTheDocument();
    expect(group('scout').queryByRole('button', { name: /reset to inherited/i })).toBeNull();
  });

  it('sends each overridden actor in explicitKeys, and no inherited one', async () => {
    const transport = await mount({ reviewer: GLOBAL_ACTORS.reviewer! });
    fireEvent.change(screen.getByRole('textbox', { name: 'New actor name' }), { target: { value: 'scout' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add actor' }));

    const req = await save(transport);

    expect(req.params.explicitKeys).toEqual(['actors.reviewer', 'actors.scout']);
    expect(req.params.config.actors).toEqual({ reviewer: GLOBAL_ACTORS.reviewer, scout: { runner: 'claude' } });
  });

  it('turns an edited actor into an override, without saving before Save', async () => {
    const transport = await mount({});
    fireEvent.change(screen.getByRole('combobox', { name: 'Model for planner' }), { target: { value: 'fable' } });

    expect(group('planner').getByRole('button', { name: 'Reset to inherited: planner' })).toBeInTheDocument();
    expect(transport.sent.some(line => line.includes('configSet'))).toBe(false);
    const req = await save(transport);
    expect(req.params.config.actors).toEqual({ planner: { runner: 'claude', model: 'fable' } });
    expect(req.params.explicitKeys).toEqual(['actors.planner']);
  });

  it('"Reset to inherited" then Save drops the override', async () => {
    const transport = await mount({ reviewer: { runner: 'codex' } });

    fireEvent.click(screen.getByRole('button', { name: 'Reset to inherited: reviewer' }));
    expect(screen.getByRole('combobox', { name: 'Model for reviewer' })).toHaveValue('opus');
    const req = await save(transport);

    expect(req.params.config.actors).toEqual({});
    expect(req.params.explicitKeys).toEqual([]);
  });

  it('shows a failed save on the page', async () => {
    const transport = await mount({ reviewer: { runner: 'codex' } });
    fireEvent.click(screen.getByRole('button', { name: 'Reset to inherited: reviewer' }));
    const req = await save(transport);

    transport.emitLine({ id: req.id, error: { code: -32000, message: 'disk full' } });

    expect(await screen.findByText(/disk full/)).toBeInTheDocument();
  });
});
