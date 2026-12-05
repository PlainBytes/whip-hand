import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { RunsPage } from './RunsPage.tsx';
import { DOUBLE_CLICK_MS } from '../lib/use-click-or-double-click.ts';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import { CapabilitiesProvider, type AppCapabilities } from '../capabilities.tsx';
import { hasInjectedStyle } from '../test/badge-style.ts';
import { EMPTY_APP_STATE } from '../test/app-state.ts';

function renderRunsPage(onSelectRun = vi.fn(), onNewRun = vi.fn(), capabilities?: AppCapabilities) {
  const transport = new MockTransport();
  const client = new AgentClient(transport);
  const page = (
    <AgentClientProvider client={client}>
      <RunsPage onSelectRun={onSelectRun} onNewRun={onNewRun} />
    </AgentClientProvider>
  );
  render(capabilities ? <CapabilitiesProvider value={capabilities}>{page}</CapabilitiesProvider> : page);
  return { transport, client, onSelectRun, onNewRun };
}

describe('RunsPage', () => {
  beforeEach(() => {
    useAppStore.setState({ workspacePath: '/ws', runs: [], jobs: {} });
  });

  afterEach(() => {
    vi.useRealTimers();
    useAppStore.setState({ workspacePath: null, runs: [] });
  });

  async function respondListRuns(transport: MockTransport, result: unknown) {
    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'listRuns') throw new Error('listRuns not sent yet');
      return parsed;
    });
    transport.emitLine({ id: req.id, result });
  }

  it('renders scripted listRuns rows including an interrupted and an unknown row', async () => {
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z' },
      { runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'interrupted', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z' },
      { runId: 'r3', runDir: '/ws/.whiphand/runs/r3', status: 'unknown' },
    ]);

    expect(await screen.findByText('r1')).toBeInTheDocument();
    expect(screen.getByText('r2')).toBeInTheDocument();
    expect(screen.getByText('r3')).toBeInTheDocument();
    expect(screen.getByText('running')).toBeInTheDocument();
    expect(screen.getByText('interrupted')).toBeInTheDocument();
    expect(screen.getByText('unknown')).toBeInTheDocument();
  });

  it('shows a named run by its name, with the id still on screen beside it', async () => {
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      {
        runId: '20260101-000000-aaaa', runDir: '/ws/.whiphand/runs/20260101-000000-aaaa',
        status: 'succeeded', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z',
        name: 'OAuth support',
      },
      {
        runId: '20260101-010000-bbbb', runDir: '/ws/.whiphand/runs/20260101-010000-bbbb',
        status: 'succeeded', workflow: 'demo', startedAt: '2026-01-01T01:00:00Z',
      },
    ]);

    expect(await screen.findByText('OAuth support')).toBeInTheDocument();
    // The id is what --resume and rename-run take, so it must stay readable.
    expect(screen.getByText('20260101-000000-aaaa')).toBeInTheDocument();
    // An unnamed run is exactly as it was before names existed.
    expect(screen.getByText('20260101-010000-bbbb')).toBeInTheDocument();
    expect(screen.getByText('Run')).toBeInTheDocument();
  });

  it("a named run's row actions and delete dialog say the name, not the id", async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [{
      runId: '20260101-000000-aaaa', runDir: '/ws/.whiphand/runs/20260101-000000-aaaa',
      status: 'succeeded', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z',
      name: 'OAuth support',
    }]);

    expect(await screen.findByLabelText('Lock OAuth support')).toBeInTheDocument();
    fireEvent.click(screen.getByLabelText('Delete OAuth support'));
    expect(await screen.findByText('Delete OAuth support?')).toBeInTheDocument();
  });

  it('styles the row Delete subtle red and the confirm Delete filled red', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
    ]);

    const rowDelete = await screen.findByRole('button', { name: 'Delete r1' });
    expect(hasInjectedStyle(rowDelete, 'color', 'var(--colorPaletteRedForeground1)')).toBe(true);
    expect(hasInjectedStyle(rowDelete, 'background-color', 'var(--colorPaletteRedBackground3)')).toBe(false);

    fireEvent.click(rowDelete);
    const confirm = within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' });
    expect(hasInjectedStyle(confirm, 'background-color', 'var(--colorPaletteRedBackground3)')).toBe(true);
  });

  it('renders lock and delete as icon-only buttons, and lock has no pressed state', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo', locked: true },
    ]);

    const lock = await screen.findByRole('button', { name: 'Unlock r1' });
    const del = screen.getByRole('button', { name: 'Delete r1' });
    for (const button of [lock, del]) expect(button.textContent).toBe('');
    expect(lock).not.toHaveAttribute('aria-pressed');
  });

  it('shows a run blocked on the human as waiting, not merely running', async () => {
    // The run row comes off disk, where it just says 'running'; only the live
    // job knows anyone is waiting, so the two are bridged by runId.
    useAppStore.setState({
      jobs: {
        j1: {
          jobId: 'j1', runId: 'r1', workdir: '/ws', finished: false, stepOrder: [], steps: {}, currentExecution: {}, events: [], logTail: [], logRows: [], activityTail: [], hasNarrated: false,
          ptyActive: true, ptyDataBuffer: [], ptyDataBaseIndex: 0, ptyDataTrimmed: false, ptyExited: false,
          awaiting: { stepId: 'plan', reason: 'permission' },
        },
      },
    });
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z' },
      { runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'running', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z' },
    ]);

    expect(await screen.findByText('waiting on you')).toBeInTheDocument();
    expect(screen.getByText('running')).toBeInTheDocument();
  });

  it('reports a run inside a stages step by stage, from the manifest', async () => {
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      {
        runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'failed', workflow: 'staged', startedAt: '2026-01-01T00:00:00Z',
        steps: [{
          id: 'build', kind: 'stages', status: 'failed', total: 7, attempt: 3, exhausted: true,
          currentStage: { id: '03-c', title: 'Add API routes', index: 3 },
        }],
      },
      {
        runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'succeeded', workflow: 'staged', startedAt: '2026-01-01T00:00:00Z',
        steps: [{
          id: 'build', kind: 'stages', status: 'done', total: 7, completed: 7,
          currentStage: { id: '07-g', title: 'Docs', index: 7 },
        }],
      },
    ]);

    expect(await screen.findByTestId('run-stage-progress-r1')).toHaveTextContent('· stage 3/7');
    // A stages step that finished is no longer where the run is.
    expect(screen.queryByTestId('run-stage-progress-r2')).not.toBeInTheDocument();
  });

  it('reports a live run\'s stage from its job, ahead of the slower manifest poll', async () => {
    useAppStore.setState({
      jobs: {
        j1: {
          jobId: 'j1', runId: 'r1', workdir: '/ws', finished: false, stepOrder: [], steps: {}, currentExecution: {}, events: [], logTail: [], logRows: [], activityTail: [], hasNarrated: false,
          ptyActive: false, ptyDataBuffer: [], ptyDataBaseIndex: 0, ptyDataTrimmed: false, ptyExited: false,
          stageProgress: { stagesId: 'build', index: 4, total: 7, title: 'Wire UI', attempt: 1 },
        },
      },
    });
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [{
      runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running', workflow: 'staged', startedAt: '2026-01-01T00:00:00Z',
      steps: [{
        id: 'build', kind: 'stages', status: 'running', total: 7, attempt: 1,
        currentStage: { id: '03-c', title: 'Add API routes', index: 3 },
      }],
    }]);

    const cell = await screen.findByTestId('run-stage-progress-r1');
    expect(cell).toHaveTextContent('· stage 4/7');
    expect(cell.parentElement).toHaveTextContent('running · stage 4/7');
  });

  it('does not mark a row waiting for a job blocked in another workspace', async () => {
    // Run ids are a timestamp plus two random bytes, so two workspaces can
    // mint the same one within a second — the job's workdir is what decides.
    useAppStore.setState({
      jobs: {
        j1: {
          jobId: 'j1', runId: 'r1', workdir: '/elsewhere', finished: false, stepOrder: [], steps: {},
          currentExecution: {}, events: [], logTail: [], logRows: [], activityTail: [], hasNarrated: false, ptyActive: true, ptyDataBuffer: [],
          ptyDataBaseIndex: 0, ptyDataTrimmed: false, ptyExited: false,
          awaiting: { stepId: 'plan', reason: 'permission' },
        },
      },
    });
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z' },
    ]);

    expect(await screen.findByText('running')).toBeInTheDocument();
    expect(screen.queryByText('waiting')).not.toBeInTheDocument();
  });

  it('hides interrupted rows once the "show interrupted" switch is toggled off', async () => {
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
      { runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'interrupted', workflow: 'demo' },
    ]);

    expect(await screen.findByText('r2')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('switch', { name: 'Show interrupted' }));

    expect(screen.queryByText('r2')).not.toBeInTheDocument();
    expect(screen.getByText('r1')).toBeInTheDocument();
  });

  it('an interrupted run with no endedAt shows a bounded duration, not one that grows', async () => {
    const { transport } = renderRunsPage();

    // A run abandoned before core could repair it: no endedAt, but heartbeatAt
    // records the last sign of life 30s after it started.
    await respondListRuns(transport, [
      {
        runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'interrupted', workflow: 'demo',
        startedAt: '2026-01-01T00:00:00Z', heartbeatAt: '2026-01-01T00:00:30Z',
        updatedAt: '2026-01-01T00:00:30Z',
      },
    ]);

    expect(await screen.findByText('30s')).toBeInTheDocument();
  });

  it('hides dryRun rows by default and shows them once the "show dry runs" switch is toggled on', async () => {
    const { transport } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
      { runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'succeeded', workflow: 'demo', dryRun: true },
    ]);

    await screen.findByText('r1');
    expect(screen.queryByText('r2')).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole('switch', { name: 'Show dry runs' }));

    expect(await screen.findByText('r2')).toBeInTheDocument();
  });

  it('puts the filter switches and New run in the page header, not the body', () => {
    renderRunsPage();

    const header = screen.getByTestId('page-header');
    expect(within(header).getByText('Runs')).toBeInTheDocument();
    expect(within(header).getByRole('switch', { name: 'Show dry runs' })).not.toBeChecked();
    expect(within(header).getByRole('switch', { name: 'Show interrupted' })).toBeChecked();
    expect(within(header).getByRole('button', { name: 'New run' })).toBeInTheDocument();
  });

  it('shows only the title in the header when no workspace is selected', () => {
    useAppStore.setState({ workspacePath: null });
    renderRunsPage();

    const header = screen.getByTestId('page-header');
    expect(within(header).getByText('Runs')).toBeInTheDocument();
    expect(screen.queryByRole('switch')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'New run' })).not.toBeInTheDocument();
  });

  it('calls onSelectRun un-pinned with the runId when a row is clicked', async () => {
    const { transport, onSelectRun } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
    ]);

    fireEvent.click(await screen.findByText('r1'));
    // Held back briefly, so a double click can claim it.
    await waitFor(() => expect(onSelectRun).toHaveBeenCalledWith('r1', false));
    expect(onSelectRun).toHaveBeenCalledTimes(1);
  });

  it('opens a pinned tab, and only that, when a row is double-clicked', async () => {
    const { transport, onSelectRun } = renderRunsPage();

    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
    ]);

    const row = await screen.findByText('r1');
    fireEvent.click(row);
    fireEvent.click(row);
    fireEvent.doubleClick(row);
    expect(onSelectRun).toHaveBeenCalledExactlyOnceWith('r1', true);
    await new Promise(resolve => setTimeout(resolve, DOUBLE_CLICK_MS + 50));
    expect(onSelectRun).toHaveBeenCalledTimes(1);
  });

  it('shows a lock glyph for a locked run in the Locked column, with a Locked tooltip', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo', locked: true },
    ]);
    const glyph = await screen.findByRole('img', { name: 'locked' });
    const row = glyph.closest('[role="row"]') as HTMLElement;
    expect(glyph.closest('[role="gridcell"]')).toBe(within(row).getAllByRole('gridcell')[3]);
    const trigger = glyph.parentElement as HTMLElement;
    fireEvent.mouseEnter(trigger);
    // Other description tooltips (New run) stay mounted, so find this one by its id.
    await waitFor(() => {
      const id = trigger.getAttribute('aria-describedby');
      expect(id && document.getElementById(id)).toHaveTextContent('Locked');
    });
  });

  it('labels New run with the overridden chord', async () => {
    useAppStore.setState({ appState: { ...EMPTY_APP_STATE, keybindings: { 'tabs.newRun': 'Ctrl+Shift+KeyJ' } } });
    try {
      renderRunsPage();
      const button = screen.getByRole('button', { name: 'New run' });
      fireEvent.mouseEnter(button);
      await waitFor(() => {
        const id = button.getAttribute('aria-describedby');
        expect(id && document.getElementById(id)).toHaveTextContent('New run (Ctrl+Shift+J)');
      });
    } finally {
      useAppStore.setState({ appState: null });
    }
  });

  it('lock toggle sends setRunLocked without following the row link, and re-polls on success', async () => {
    const { transport, onSelectRun } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo', locked: false },
    ]);

    fireEvent.click(await screen.findByRole('button', { name: 'Lock r1' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'setRunLocked') throw new Error('setRunLocked not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({ workdir: '/ws', runId: 'r1', locked: true });
    expect(onSelectRun).not.toHaveBeenCalled();

    transport.emitLine({ id: req.id, result: { locked: true } });
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo', locked: true },
    ]);
    expect(await screen.findByRole('img', { name: 'locked' })).toBeInTheDocument();
  });

  it('delete asks for confirmation, then sends deleteRun and re-polls on success', async () => {
    const { transport, onSelectRun } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
    ]);

    fireEvent.click(await screen.findByRole('button', { name: 'Delete r1' }));
    expect(onSelectRun).not.toHaveBeenCalled();
    expect(transport.sent.some(line => (JSON.parse(line) as { method: string }).method === 'deleteRun')).toBe(false);

    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'deleteRun') throw new Error('deleteRun not sent yet');
      return parsed;
    });
    expect(req.params).toEqual({ workdir: '/ws', runId: 'r1' });

    transport.emitLine({ id: req.id, result: { deleted: true } });
    await respondListRuns(transport, []);
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('shows why a delete was refused and keeps the dialog open', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running', workflow: 'demo' },
    ]);

    fireEvent.click(await screen.findByRole('button', { name: 'Delete r1' }));
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'deleteRun') throw new Error('deleteRun not sent yet');
      return parsed;
    });
    transport.emitLine({ id: req.id, result: { deleted: false, reason: 'running' } });

    expect(await screen.findByText(/this run is still running/i)).toBeInTheDocument();
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('a rejected deleteRun shows the error in the dialog instead of escaping unhandled', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
    ]);

    fireEvent.click(await screen.findByRole('button', { name: 'Delete r1' }));
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }));

    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'deleteRun') throw new Error('deleteRun not sent yet');
      return parsed;
    });
    transport.emitLine({ id: req.id, error: { code: -32000, message: 'EACCES: permission denied' } });

    expect(await screen.findByText(/EACCES: permission denied/)).toBeInTheDocument();
    const dialog = screen.getByRole('dialog');
    // Busy cleared: the user can retry or walk away.
    expect(within(dialog).getByRole('button', { name: 'Delete' })).toBeEnabled();
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toBeEnabled();
  });

  it('delete cannot be dismissed while deleteRun is in flight', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo' },
    ]);

    fireEvent.click(await screen.findByRole('button', { name: 'Delete r1' }));
    fireEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }));
    await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'deleteRun') throw new Error('deleteRun not sent yet');
    });

    expect(within(screen.getByRole('dialog')).getByRole('button', { name: 'Cancel' })).toBeDisabled();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('offers no cross-workspace switch: Runs is this workspace only', async () => {
    const { transport } = renderRunsPage();
    await respondListRuns(transport, []);
    expect(screen.queryByRole('switch', { name: /all workspaces/i })).not.toBeInTheDocument();
  });

  it('asks for a new draft when the toolbar button is clicked, and opens no dialog', async () => {
    const { transport, onNewRun } = renderRunsPage();
    await respondListRuns(transport, []);

    fireEvent.click(screen.getByRole('button', { name: 'New run' }));
    expect(onNewRun).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  describe('worktree runs', () => {
    const WORKTREE_RUN = {
      runId: 'wt1', runDir: '/ws/.whiphand/runs/wt1', status: 'succeeded', workflow: 'demo',
      worktree: { path: '.whiphand/worktrees/wt1', branch: 'whiphand/wt1' },
    };
    const PLAIN_RUN = { runId: 'plain1', runDir: '/ws/.whiphand/runs/plain1', status: 'succeeded', workflow: 'demo' };

    afterEach(() => {
      useAppStore.setState({ appState: null });
    });

    it('marks a worktree run in the Worktree column, naming its branch and path on hover, and a plain run with none', async () => {
      const { transport } = renderRunsPage();
      await respondListRuns(transport, [WORKTREE_RUN, PLAIN_RUN]);

      await screen.findByText('wt1');
      const glyphs = screen.getAllByLabelText('worktree');
      expect(glyphs).toHaveLength(1);
      expect(glyphs[0].closest('[role="gridcell"]')).toBe(
        within(screen.getByText('wt1').closest('[role="row"]') as HTMLElement).getAllByRole('gridcell')[2],
      );
      fireEvent.mouseEnter(glyphs[0].parentElement as HTMLElement);
      expect(await screen.findByText('Worktree on branch whiphand/wt1')).toBeInTheDocument();
      expect(screen.getByText('.whiphand/worktrees/wt1')).toBeInTheDocument();
    });

    it('names a run\'s work directory under its workflow', async () => {
      const { transport } = renderRunsPage();
      await respondListRuns(transport, [{ ...PLAIN_RUN, subdir: 'api' }, { ...WORKTREE_RUN }]);

      expect(await screen.findByTestId('run-subdir-plain1')).toHaveTextContent('api');
      expect(screen.queryByTestId('run-subdir-wt1')).not.toBeInTheDocument();
    });

    it('keeps glyphs out of the Run cell so names line up', async () => {
      const { transport } = renderRunsPage();
      await respondListRuns(transport, [{ ...WORKTREE_RUN, locked: true }]);

      const row = (await screen.findByText('wt1')).closest('[role="row"]') as HTMLElement;
      // Cells: workflow, run, worktree, locked, ...
      const nameCell = within(row).getAllByRole('gridcell')[1];
      expect(nameCell).toHaveTextContent('wt1');
      expect(nameCell.querySelector('svg')).toBeNull();
    });

    it('disables every open button without the capability, with a desktop-only tooltip, and keeps the glyph', async () => {
      const onSelectRun = vi.fn();
      const { transport } = renderRunsPage(onSelectRun);
      await respondListRuns(transport, [WORKTREE_RUN, PLAIN_RUN]);

      await screen.findByText('wt1');
      expect(screen.getByLabelText('worktree')).toBeInTheDocument();
      const buttons = screen.getAllByRole('button', { name: /Open (worktree|repository) in/ });
      expect(buttons).toHaveLength(2);
      for (const button of buttons) expect(button).toHaveAttribute('aria-disabled', 'true');

      fireEvent.mouseEnter(buttons[0]);
      expect(await screen.findAllByText(/only available in the desktop app/)).not.toHaveLength(0);
      fireEvent.click(buttons[0]);
      fireEvent.click(buttons[1]);
      expect(onSelectRun).not.toHaveBeenCalled();
    });

    it('opens the worktree or the repository per row, without opening the run', async () => {
      const openInEditor = vi.fn().mockResolvedValue(undefined);
      useAppStore.setState({ appState: { editor: { kind: 'cursor' } } as never });
      const onSelectRun = vi.fn();
      const { transport } = renderRunsPage(
        onSelectRun, vi.fn(), { host: 'desktop', localFiles: true, openInEditor },
      );
      await respondListRuns(transport, [WORKTREE_RUN, PLAIN_RUN]);

      const worktreeButtons = await screen.findAllByRole('button', { name: 'Open worktree in Cursor' });
      expect(worktreeButtons).toHaveLength(1);
      fireEvent.click(worktreeButtons[0]);
      await waitFor(() => expect(openInEditor).toHaveBeenCalledWith(
        '/ws', '.whiphand/worktrees/wt1', { kind: 'cursor' },
      ));

      const repoButtons = screen.getAllByRole('button', { name: 'Open repository in Cursor' });
      expect(repoButtons).toHaveLength(1);
      fireEvent.click(repoButtons[0]);
      await waitFor(() => expect(openInEditor).toHaveBeenCalledWith('/ws', '', { kind: 'cursor' }));
      expect(onSelectRun).not.toHaveBeenCalled();
    });

    it('shows the launcher error above the grid', async () => {
      const openInEditor = vi.fn().mockRejectedValue(new Error('Folder no longer exists: /ws'));
      const { transport } = renderRunsPage(
        vi.fn(), vi.fn(), { host: 'desktop', localFiles: true, openInEditor },
      );
      await respondListRuns(transport, [WORKTREE_RUN]);

      fireEvent.click(await screen.findByRole('button', { name: 'Open worktree in Visual Studio Code' }));

      expect(await screen.findByTestId('runs-open-error')).toHaveTextContent('Folder no longer exists');
      expect(screen.getByText('wt1')).toBeInTheDocument();
    });
  });
});

describe('RunsPage on a narrow screen', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    useAppStore.setState({ workspacePath: '/ws', runs: [], jobs: {} });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    useAppStore.setState({ workspacePath: null, runs: [] });
  });

  it('renders cards instead of a grid, and a tap opens the run like a single click', async () => {
    const transport = new MockTransport();
    const onSelectRun = vi.fn();
    render(
      <AgentClientProvider client={new AgentClient(transport)}>
        <RunsPage onSelectRun={onSelectRun} onNewRun={vi.fn()} />
      </AgentClientProvider>,
    );
    const req = await waitFor(() => {
      const parsed = transport.sentRequest(transport.sent.length - 1);
      if (parsed.method !== 'listRuns') throw new Error('listRuns not sent yet');
      return parsed;
    });
    transport.emitLine({ id: req.id, result: [
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running', workflow: 'demo', startedAt: '2026-01-01T00:00:00Z', name: 'First' },
      { runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'failed', workflow: 'other-flow', startedAt: '2026-01-01T00:00:00Z' },
    ] });

    const card = await screen.findByRole('button', { name: 'First, running' });
    expect(screen.queryByRole('grid')).toBeNull();
    expect(card).toHaveTextContent('demo');
    expect(screen.getByRole('button', { name: 'r2, failed' })).toHaveTextContent('other-flow');
    fireEvent.click(card);
    expect(onSelectRun).toHaveBeenCalledWith('r1', false);
  });
});
