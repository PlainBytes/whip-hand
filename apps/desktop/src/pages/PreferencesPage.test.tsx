import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { PreferencesPage } from './PreferencesPage.tsx';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import { EMPTY_APP_STATE } from '../test/app-state.ts';
import type { Actor, WorkspaceConfig } from '../shared/types.ts';

const DEFAULT_CONFIG: WorkspaceConfig = {
  defaults: { runner: 'claude' }, on_findings: 'report',
  loop: { max_iterations: 3 }, artifacts_dir: '.whiphand/runs', runs: { max_retained: null, auto_name: false, max_attachment_mb: 25 },
};
const DEFAULT_OVERRIDE_MAX_RETAINED = 10;

function renderPreferences() {
  const transport = new MockTransport();
  const client = new AgentClient(transport);
  render(
    <AgentClientProvider client={client}>
      <PreferencesPage />
    </AgentClientProvider>,
  );
  return { transport };
}

/**
 * Finds the `occurrence`-th (0-based) request for `method`, counting only that
 * method. Deliberately NOT a raw index into transport.sent: this page mounts
 * children that issue their own unrelated requests, and an absolute index made
 * these helpers answer the wrong configGet the moment one was added.
 */
async function waitForNth(transport: MockTransport, method: string, occurrence: number) {
  return waitFor(() => {
    let seen = 0;
    for (let i = 0; i < transport.sent.length; i++) {
      if ((JSON.parse(transport.sent[i]!) as { method: string }).method !== method) continue;
      if (seen === occurrence) return transport.sentRequest(i);
      seen += 1;
    }
    throw new Error(`${method} #${occurrence} not sent yet`);
  });
}

async function respondToGlobalConfigGet(transport: MockTransport, config = DEFAULT_CONFIG) {
  const req = await waitForNth(transport, 'configGet', 0);
  transport.emitLine({
    id: req.id,
    result: { config, global: { config: {}, path: '/home/u/.config/whiphand/config.yaml', exists: false } },
  });
  return req;
}

/**
 * Answers the *second* configGet — the one the page fires against the open
 * workspace to find out whether that workspace has a retention override of
 * its own before pruning it. `project` is the raw project layer.
 */
async function respondToWorkspaceConfigGet(
  transport: MockTransport, project: Record<string, unknown>,
) {
  const req = await waitForNth(transport, 'configGet', 1);
  transport.emitLine({
    id: req.id,
    result: {
      config: DEFAULT_CONFIG,
      global: { config: {}, path: '/g/config.yaml', exists: false },
      project: { config: project, path: '/ws/.whiphand/config.yaml', exists: true },
    },
  });
  return req;
}

async function waitForRequest(transport: MockTransport, method: string) {
  return waitFor(() => {
    const parsed = transport.sentRequest(transport.sent.length - 1);
    if (parsed.method !== method) throw new Error(`${method} not sent yet`);
    return parsed;
  });
}

afterEach(() => {
  useAppStore.setState({ workspacePath: null, appState: null, restoreDone: false, config: null });
});

describe('PreferencesPage', () => {
  it('saves the theme via setUiState with no workspace open', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('combobox', { name: /theme/i }));
    fireEvent.click(await screen.findByRole('option', { name: 'Dark' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'setUiState') throw new Error('setUiState not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({ theme: 'dark' });
    expect(useAppStore.getState().appState?.theme).toBe('dark');
  });

  it('shows Visual Studio Code by default and saves a preset editor via setUiState', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    const dropdown = await screen.findByRole('combobox', { name: /editor/i });
    expect(dropdown).toHaveValue('Visual Studio Code');
    fireEvent.click(dropdown);
    fireEvent.click(await screen.findByRole('option', { name: 'Zed' }));

    const req = await waitForRequest(transport, 'setUiState');
    expect(req.params).toEqual({ editor: { kind: 'zed' } });
    expect(useAppStore.getState().appState?.editor).toEqual({ kind: 'zed' });
  });

  it('reveals the command input for a custom editor and sends it on blur or Enter', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    expect(screen.queryByRole('textbox', { name: /editor command/i })).toBeNull();
    fireEvent.click(await screen.findByRole('combobox', { name: /editor/i }));
    fireEvent.click(await screen.findByRole('option', { name: 'Custom command…' }));
    const input = await screen.findByRole('textbox', { name: /editor command/i });
    const sentSetUiState = () => transport.sent
      .filter(line => (JSON.parse(line) as { method: string }).method === 'setUiState');

    fireEvent.change(input, { target: { value: '/opt/bin/subl' } });
    fireEvent.blur(input);
    const req = await waitForRequest(transport, 'setUiState');
    expect(req.params).toEqual({ editor: { kind: 'custom', command: '/opt/bin/subl' } });

    fireEvent.change(input, { target: { value: 'code-oss' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() => expect(sentSetUiState()).toHaveLength(2));
    expect(transport.sentRequest(transport.sent.length - 1).params)
      .toEqual({ editor: { kind: 'custom', command: 'code-oss' } });
  });

  it('never sends a blank custom command', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('combobox', { name: /editor/i }));
    fireEvent.click(await screen.findByRole('option', { name: 'Custom command…' }));
    const input = await screen.findByRole('textbox', { name: /editor command/i });

    fireEvent.change(input, { target: { value: '   ' } });
    fireEvent.blur(input);
    fireEvent.keyDown(input, { key: 'Enter' });
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods).not.toContain('setUiState');
    expect(useAppStore.getState().appState?.editor).toEqual({ kind: 'vscode' });
  });

  it('seeds the command input from a stored custom editor', async () => {
    useAppStore.setState({
      workspacePath: null, restoreDone: true,
      appState: { ...EMPTY_APP_STATE, editor: { kind: 'custom', command: 'subl' } },
    });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    expect(await screen.findByRole('textbox', { name: /editor command/i })).toHaveValue('subl');
    expect(screen.getByRole('combobox', { name: /editor/i })).toHaveValue('Custom command…');
  });

  it('saves the ongoing-runs preference via setUiState', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('checkbox', { name: /show ongoing runs in the sidebar/i }));

    const req = await waitForRequest(transport, 'setUiState');
    expect(req.params).toEqual({ showOngoingRuns: false });
    expect(useAppStore.getState().appState?.showOngoingRuns).toBe(false);
  });

  it('fetches only the global config layer, with no workdir, even with no workspace open', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();

    const req = await respondToGlobalConfigGet(transport);
    expect(req.params).toEqual({});
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods).not.toContain('listWorkflows');
    expect(methods).not.toContain('listRuns');
  });

  it('the retention checkbox and spin button read the global runs.max_retained', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport, { ...DEFAULT_CONFIG, runs: { max_retained: 7, auto_name: false, max_attachment_mb: 25 } });

    expect(await screen.findByRole('checkbox', { name: /limit runs kept/i })).toBeChecked();
    expect(screen.getByRole('spinbutton', { name: /maximum runs kept per workspace/i })).toHaveValue('7');
  });

  it('changing the spin button writes configSet with scope global', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport, { ...DEFAULT_CONFIG, runs: { max_retained: 7, auto_name: false, max_attachment_mb: 25 } });

    const spin = await screen.findByRole('spinbutton', { name: /maximum runs kept per workspace/i });
    fireEvent.change(spin, { target: { value: '5' } });
    fireEvent.blur(spin);

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({
      config: { ...DEFAULT_CONFIG, runs: { max_retained: 5, auto_name: false, max_attachment_mb: 25 } },
      scope: 'global',
    });
  });

  it('unchecking the limit writes null via configSet with scope global', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport, { ...DEFAULT_CONFIG, runs: { max_retained: 7, auto_name: false, max_attachment_mb: 25 } });

    fireEvent.click(await screen.findByRole('checkbox', { name: /limit runs kept/i }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'configSet') throw new Error('configSet not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({
      config: { ...DEFAULT_CONFIG, runs: { max_retained: null, auto_name: false, max_attachment_mb: 25 } },
      scope: 'global',
    });
  });

  it('prunes the open workspace when its project layer has no override of its own', async () => {
    useAppStore.setState({ workspacePath: '/ws', appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('checkbox', { name: /limit runs kept/i }));

    const setReq = await waitForRequest(transport, 'configSet');
    transport.emitLine({ id: setReq.id, result: { ok: true } });

    // The project layer is read from the agent, not from the store.
    await respondToWorkspaceConfigGet(transport, {});

    const pruneReq = await waitForRequest(transport, 'pruneRuns');
    expect(pruneReq.params).toEqual({ workdir: '/ws', max: DEFAULT_OVERRIDE_MAX_RETAINED });
  });

  it('does not prune the open workspace when its project layer sets its own override', async () => {
    useAppStore.setState({ workspacePath: '/ws', appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('checkbox', { name: /limit runs kept/i }));

    const setReq = await waitForRequest(transport, 'configSet');
    transport.emitLine({ id: setReq.id, result: { ok: true } });
    await respondToWorkspaceConfigGet(transport, { runs: { max_retained: 10 } });

    await waitFor(() => {
      expect(screen.getByRole('spinbutton', { name: /maximum runs kept per workspace/i })).toHaveValue(
        String(DEFAULT_OVERRIDE_MAX_RETAINED),
      );
    });
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods).not.toContain('pruneRuns');
  });

  it('does not prune a workspace that explicitly keeps everything, even with no store config', async () => {
    // The regression this guards: `state.config` is populated only by
    // WorkspaceSettingsPage and cleared on every workspace switch, so from
    // this page it is normally null. Inferring "inherits the global cap" from
    // that null made lowering the global limit delete the run history of a
    // workspace that had explicitly set `runs.max_retained: null` to keep it.
    useAppStore.setState({
      workspacePath: '/ws', appState: EMPTY_APP_STATE, restoreDone: true, config: null,
    });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('checkbox', { name: /limit runs kept/i }));

    const setReq = await waitForRequest(transport, 'configSet');
    transport.emitLine({ id: setReq.id, result: { ok: true } });
    await respondToWorkspaceConfigGet(transport, { runs: { max_retained: null } });

    await waitFor(() => {
      expect(screen.getByRole('spinbutton', { name: /maximum runs kept per workspace/i })).toHaveValue(
        String(DEFAULT_OVERRIDE_MAX_RETAINED),
      );
    });
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods).not.toContain('pruneRuns');
  });

  it('does not prune when the project layer lookup itself fails', async () => {
    // Pruning is irreversible, so an unanswerable "does this workspace opt
    // out?" has to mean "leave it alone", not "assume it doesn't".
    useAppStore.setState({ workspacePath: '/ws', appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('checkbox', { name: /limit runs kept/i }));

    const setReq = await waitForRequest(transport, 'configSet');
    transport.emitLine({ id: setReq.id, result: { ok: true } });

    const getReq = await waitFor(() => {
      const index = transport.sent.findIndex((line, i) =>
        i > 0 && (JSON.parse(line) as { method: string }).method === 'configGet');
      if (index === -1) throw new Error('workspace configGet not sent yet');
      return transport.sentRequest(index);
    });
    transport.emitLine({ id: getReq.id, error: { code: -32000, message: 'boom' } });

    await waitFor(() => {
      expect(screen.getByRole('spinbutton', { name: /maximum runs kept per workspace/i })).toHaveValue(
        String(DEFAULT_OVERRIDE_MAX_RETAINED),
      );
    });
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods).not.toContain('pruneRuns');
  });
});

describe('PreferencesPage keyboard shortcuts', () => {
  afterEach(() => useAppStore.setState({ appState: null }));

  it('lists the shortcut actions with no workspace open', () => {
    useAppStore.setState({ appState: { ...EMPTY_APP_STATE }, workspacePath: null });
    renderPreferences();
    fireEvent.click(screen.getByRole('tab', { name: 'Shortcuts' }));
    expect(screen.getByRole('region', { name: 'Keyboard shortcuts' })).toBeTruthy();
    expect(screen.getByText('Close tab')).toBeTruthy();
  });
});

describe('PreferencesPage tabs', () => {
  it('selects the Settings tab by default', () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    renderPreferences();

    const tabs = screen.getAllByRole('tab');
    expect(tabs).toHaveLength(2);
    expect(tabs[0]).toHaveAccessibleName('Settings');
    expect(tabs[1]).toHaveAccessibleName('Shortcuts');
    expect(screen.getByRole('tab', { name: 'Settings' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('tabpanel', { name: 'Settings' })).toBeTruthy();
    expect(screen.getByRole('combobox', { name: /theme/i })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Keyboard shortcuts' })).toBeNull();
  });

  it('switches between the two panels', () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    renderPreferences();

    fireEvent.click(screen.getByRole('tab', { name: 'Shortcuts' }));
    expect(screen.getByRole('tabpanel', { name: 'Shortcuts' })).toBeTruthy();
    expect(screen.getByRole('region', { name: 'Keyboard shortcuts' })).toBeTruthy();
    expect(screen.queryByRole('combobox', { name: /theme/i })).toBeNull();

    fireEvent.click(screen.getByRole('tab', { name: 'Settings' }));
    expect(screen.getByRole('combobox', { name: /theme/i })).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Keyboard shortcuts' })).toBeNull();
  });

  it('keeps the fetched global config across tab switches', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport, { ...DEFAULT_CONFIG, runs: { max_retained: 7, auto_name: false, max_attachment_mb: 25 } });
    await screen.findByRole('spinbutton', { name: /maximum runs kept per workspace/i });

    fireEvent.click(screen.getByRole('tab', { name: 'Shortcuts' }));
    fireEvent.click(screen.getByRole('tab', { name: 'Settings' }));

    expect(screen.getByRole('spinbutton', { name: /maximum runs kept per workspace/i })).toHaveValue('7');
    const methods = transport.sent.map(line => (JSON.parse(line) as { method: string }).method);
    expect(methods.filter(method => method === 'configGet')).toHaveLength(1);
  });
});

describe('PreferencesPage on a narrow screen', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('saves the theme via the same setUiState as at wide width', async () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    await respondToGlobalConfigGet(transport);

    fireEvent.click(await screen.findByRole('combobox', { name: /theme/i }));
    fireEvent.click(await screen.findByRole('option', { name: 'Dark' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'setUiState') throw new Error('setUiState not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({ theme: 'dark' });
  });
});

const ACTORS: Record<string, Actor> = {
  planner: { runner: 'claude', model: 'opus' },
  executor: { runner: 'claude', model: 'sonnet', effort: 'medium' },
  reviewer: { runner: 'claude', model: 'opus', effort: 'high' },
  summarizer: { runner: 'claude', model: 'haiku', effort: 'low' },
};

describe('PreferencesPage actors', () => {
  const sentFor = (transport: MockTransport, method: string) => transport.sent
    .map((_line, i) => transport.sentRequest(i))
    .filter(req => req.method === method);

  const answer = (file: Record<string, Actor> = {}, config: Partial<WorkspaceConfig> = {}) => ({
    config: { ...DEFAULT_CONFIG, ...config, actors: { ...ACTORS, ...file } },
    global: { config: Object.keys(file).length > 0 ? { actors: file } : {}, path: '/g/config.yaml', exists: true },
  });

  async function mount(file: Record<string, Actor> = {}) {
    useAppStore.setState({
      workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true, modelCatalog: null,
      doctorResult: ['claude', 'codex'].map(id => ({
        id, label: id, group: 'harness' as const, runner: true, optional: false, installed: true, version: '1',
      })),
    });
    const { transport } = renderPreferences();
    const load = await waitForNth(transport, 'configGet', 0);
    transport.emitLine({ id: load.id, result: answer(file) });
    await screen.findByRole('group', { name: 'reviewer' });
    return transport;
  }

  /** Answers the n-th configSet and the configGet that follows it. */
  async function saved(transport: MockTransport, n: number, file: Record<string, Actor>) {
    const set = await waitForNth(transport, 'configSet', n);
    const gets = sentFor(transport, 'configGet').length;
    transport.emitLine({ id: set.id, result: { ok: true } });
    const get = await waitForNth(transport, 'configGet', gets);
    transport.emitLine({ id: get.id, result: answer(file) });
    return set;
  }

  async function pick(name: string, option: string) {
    fireEvent.click(screen.getByRole('combobox', { name }));
    fireEvent.click(await screen.findByRole('option', { name: option }));
  }

  afterEach(() => useAppStore.setState({ doctorResult: null, modelCatalog: null }));

  it('lists the built-in and custom actors with no workspace open, every control named for its actor', async () => {
    await mount({ scout: { runner: 'codex' } });

    for (const name of ['planner', 'executor', 'reviewer', 'summarizer', 'scout']) {
      expect(screen.getByRole('combobox', { name: `Runner for ${name}` })).toBeInTheDocument();
      expect(screen.getByRole('combobox', { name: `Model for ${name}` })).toBeInTheDocument();
      expect(screen.getByRole('combobox', { name: `Effort for ${name}` })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: `Refresh list of models for ${name}` })).toBeInTheDocument();
    }
    expect(screen.getByRole('button', { name: 'Remove scout' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /reset to default/i })).toBeNull();
  });

  it('changing the runner clears model and effort in the same global configSet', async () => {
    const transport = await mount();

    await pick('Runner for reviewer', 'codex');

    const req = await waitForNth(transport, 'configSet', 0);
    expect(req.params).toMatchObject({ scope: 'global', explicitKeys: [] });
    expect((req.params as { config: WorkspaceConfig }).config.actors).toEqual({ reviewer: { runner: 'codex' } });
  });

  it('saves a typed model on Enter or blur, not on each keystroke', async () => {
    const transport = await mount();
    const model = screen.getByRole('combobox', { name: 'Model for reviewer' });

    fireEvent.change(model, { target: { value: 'fab' } });
    fireEvent.change(model, { target: { value: 'fable' } });
    expect(sentFor(transport, 'configSet')).toHaveLength(0);
    fireEvent.keyDown(model, { key: 'Enter' });
    const first = await saved(transport, 0, { reviewer: { runner: 'claude', model: 'fable', effort: 'high' } });
    expect(first.params).toMatchObject({ config: { actors: { reviewer: { model: 'fable', effort: 'high' } } } });
    fireEvent.blur(model);

    fireEvent.change(model, { target: { value: '' } });
    fireEvent.blur(model);
    const second = await waitForNth(transport, 'configSet', 1);
    expect((second.params as { config: WorkspaceConfig }).config.actors!.reviewer)
      .toEqual({ runner: 'claude', effort: 'high' });
    expect(sentFor(transport, 'configSet')).toHaveLength(2);
  });

  it('pins every other key the global file sets, so a save changes none of them', async () => {
    useAppStore.setState({ workspacePath: null, appState: EMPTY_APP_STATE, restoreDone: true });
    const { transport } = renderPreferences();
    const load = await waitForNth(transport, 'configGet', 0);
    const result = answer({ planner: ACTORS.planner! });
    transport.emitLine({
      id: load.id,
      result: { ...result, global: { ...result.global, config: { ...result.global.config, defaults: { runner: 'claude' } } } },
    });
    await screen.findByRole('group', { name: 'reviewer' });

    await pick('Effort for reviewer', 'max');

    const req = await waitForNth(transport, 'configSet', 0);
    expect(req.params).toMatchObject({ explicitKeys: ['defaults.runner', 'actors.planner'] });
  });

  it('adds a custom actor with the default runner, and removes it', async () => {
    const transport = await mount();
    fireEvent.change(screen.getByRole('textbox', { name: 'New actor name' }), { target: { value: 'scout' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add actor' }));

    const added = await saved(transport, 0, { scout: { runner: 'claude' } });
    expect((added.params as { config: WorkspaceConfig }).config.actors).toEqual({ scout: { runner: 'claude' } });

    fireEvent.click(await screen.findByRole('button', { name: 'Remove scout' }));
    const removed = await waitForNth(transport, 'configSet', 1);
    expect((removed.params as { config: WorkspaceConfig }).config.actors).toEqual({});
  });

  it('resets a built-in actor the global file changes by leaving it out', async () => {
    const transport = await mount({ reviewer: { runner: 'codex' } });

    fireEvent.click(screen.getByRole('button', { name: 'Reset to default: reviewer' }));
    const req = await saved(transport, 0, {});

    expect((req.params as { config: WorkspaceConfig }).config.actors).toEqual({});
    await waitFor(() => expect(screen.getByRole('combobox', { name: 'Runner for reviewer' })).toHaveValue('claude'));
    expect(screen.queryByRole('button', { name: /reset to default/i })).toBeNull();
  });

  it.each([
    ['', 'Enter a name for the actor.'],
    ['reviewer', "An actor named 'reviewer' already exists."],
    ['two words', 'Use only letters, numbers, "-" and "_".'],
  ])('does not add an actor named "%s"', async (name, message) => {
    const transport = await mount();

    fireEvent.change(screen.getByRole('textbox', { name: 'New actor name' }), { target: { value: name } });
    fireEvent.click(screen.getByRole('button', { name: 'Add actor' }));

    expect(screen.getByText(message)).toBeInTheDocument();
    expect(sentFor(transport, 'configSet')).toHaveLength(0);
  });

  it.each(['actor first', 'retention first'])('keeps two quick changes, %s', async order => {
    const transport = await mount();
    const changeActor = () => pick('Effort for reviewer', 'max');
    const changeRetention = () => fireEvent.click(screen.getByRole('checkbox', { name: /limit runs kept/i }));
    const changed = { reviewer: { ...ACTORS.reviewer!, effort: 'max' as const } };

    if (order === 'actor first') {
      await changeActor();
      changeRetention();
    } else {
      changeRetention();
      await changeActor();
    }
    // Both show at once, and only one request is in flight.
    expect(screen.getByRole('combobox', { name: 'Effort for reviewer' })).toHaveValue('max');
    expect(screen.getByRole('checkbox', { name: /limit runs kept/i })).toBeChecked();
    await waitForNth(transport, 'configSet', 0);
    expect(sentFor(transport, 'configSet')).toHaveLength(1);

    if (order === 'actor first') {
      await saved(transport, 0, changed);
      const second = (await waitForNth(transport, 'configSet', 1)).params as { config: WorkspaceConfig };
      expect(second.config.runs.max_retained).toBe(DEFAULT_OVERRIDE_MAX_RETAINED);
      // No `actors` at all: the agent keeps the file's.
      expect(second.config).not.toHaveProperty('actors');
    } else {
      const first = await waitForNth(transport, 'configSet', 0);
      transport.emitLine({ id: first.id, result: { ok: true } });
      const second = (await waitForNth(transport, 'configSet', 1)).params as { config: WorkspaceConfig };
      expect(second.config.runs.max_retained).toBe(DEFAULT_OVERRIDE_MAX_RETAINED);
      expect(second.config.actors).toEqual(changed);
    }
  });

  it('shows a failed actor save and drops the change', async () => {
    const transport = await mount();

    await pick('Effort for reviewer', 'max');
    const req = await waitForNth(transport, 'configSet', 0);
    transport.emitLine({ id: req.id, error: { code: -32000, message: 'disk full' } });

    expect(await screen.findByText(/disk full/)).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Effort for reviewer' })).toHaveValue('high');
  });
});
