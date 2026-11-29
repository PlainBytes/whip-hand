import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { App } from './App.tsx';
import { AgentClient } from './agent/client.ts';
import { MockTransport } from './agent/transport.ts';
import { AgentClientProvider } from './agent/agent-context.tsx';
import { useAppStore, type JobState } from './state/store.ts';
import { FakeFileSystem } from './files/fake-fs.ts';
import { FileSystemProvider } from './files/fs-context.tsx';
import type { NotificationClicks } from './lib/notifier.ts';
import { EMPTY_APP_STATE } from './test/app-state.ts';

// The real banner renders nothing under vitest (it only runs in production
// builds), so this marker stands in to make its position in the layout
// observable.
vi.mock('./components/UpdateBanner.tsx', () => ({
  UpdateBanner: () => <div data-testid="update-banner-marker" />,
}));

// The real page mounts a terminal, which jsdom can't host; the tab wiring only needs to know it was shown.
vi.mock('./pages/RunDetailPage.tsx', () => ({
  RunDetailPage: ({ runId }: { runId?: string }) => <div>run-detail-{runId}</div>,
}));

// A FileSystemProvider is always present: the Files tab throws without one,
// and an unused FakeFileSystem costs the other tests nothing.
function renderApp(fs: FakeFileSystem = new FakeFileSystem(), notificationClicks?: NotificationClicks) {
  const transport = new MockTransport();
  const client = new AgentClient(transport);
  render(
    <AgentClientProvider client={client}>
      <FileSystemProvider fs={fs}>
        <App notificationClicks={notificationClicks} />
      </FileSystemProvider>
    </AgentClientProvider>,
  );
  return { transport, client };
}

// NewRunPage.test.tsx's respond() helper, copied here: waits for `method` to
// have been sent (App fires several startup requests whose relative order
// isn't guaranteed) and resolves it with `result`.
async function respond(transport: MockTransport, method: string, result: unknown) {
  const req = await waitFor(() => {
    const index = transport.sent.findIndex(line => (JSON.parse(line) as { method: string }).method === method);
    if (index === -1) throw new Error(`${method} not sent yet`);
    return transport.sentRequest(index);
  });
  transport.emitLine({ id: req.id, result });
}

describe('App', () => {
  afterEach(() => {
    useAppStore.setState({
      appState: null, restoreDone: false, page: 'runs', workspacePath: null, filesDirty: false,
    });
  });

  it('renders every page in one navigation landmark', () => {
    renderApp();
    const nav = screen.getByRole('navigation', { name: 'Main' });
    for (const label of ['Runs', 'Workflows', 'Files', 'Doctor', 'Settings']) {
      expect(within(nav).getByRole('button', { name: label })).toBeInTheDocument();
    }
  });

  it('marks the current page with aria-current', async () => {
    renderApp();
    useAppStore.setState({ workspacePath: '/ws' });
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Runs' })).toHaveAttribute('aria-current', 'page'));
    expect(screen.getByRole('button', { name: 'Doctor' })).not.toHaveAttribute('aria-current');
  });

  it('disables the workspace group, and never marks it current, with no workspace open', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', EMPTY_APP_STATE);
    await waitFor(() => expect(useAppStore.getState().restoreDone).toBe(true));

    for (const label of ['Runs', 'Workflows', 'Files', 'Settings']) {
      expect(screen.getByRole('button', { name: label })).toBeDisabled();
    }
    for (const label of ['Activity', 'Doctor', 'Preferences']) {
      expect(screen.getByRole('button', { name: label })).toBeEnabled();
    }
    // page is 'runs', but a gated page must not paint as the current one.
    expect(screen.getByRole('button', { name: 'Runs' })).not.toHaveAttribute('aria-current');
    // WelcomePage is lazy-loaded (PageContent.tsx).
    expect(await screen.findByText('Welcome to Whiphand')).toBeInTheDocument();
  });

  it('shows the agent-down banner before the transport connects', () => {
    renderApp();
    expect(screen.getByText(/whiphand agent/i)).toBeInTheDocument();
  });

  it('renders the update banner inside the height:100% layout column', () => {
    renderApp();
    const marker = screen.getByTestId('update-banner-marker');
    // The sidebar/main row's parent is the column itself, so the banner and
    // the row must share it. A banner outside the column stacks its own
    // height on top of the column's full 100% and pushes Preferences past
    // the window edge.
    const row = screen.getByRole('navigation', { name: 'Main' }).parentElement as HTMLElement;
    expect(marker.parentElement).toBe(row.parentElement);
  });

  it('renders Doctor placeholder rows from a scripted MockTransport doctor response', async () => {
    const { transport } = renderApp();

    // AgentClientProvider fires connect() on mount; once the mock transport
    // "starts" the client is connected without needing a hello response.
    fireEvent.click(screen.getByRole('button', { name: 'Doctor' }));

    // Searched by method, not taken from the end of the list: the app shell
    // issues its own requests on connect (startup restore, job attach), so
    // "the most recent request" is not reliably the one this click caused.
    const doctorReq = await waitFor(() => {
      const index = transport.sent.findIndex(
        line => (JSON.parse(line) as { method: string }).method === 'doctor');
      if (index === -1) throw new Error('doctor request not sent yet');
      return transport.sentRequest(index);
    });

    transport.emitLine({
      id: doctorReq.id,
      result: [
        {
          id: 'claude', label: 'Claude Code', group: 'harness',
          runner: true, optional: false, installed: true, version: '1.2.3',
        },
        {
          id: 'opencode', label: 'opencode', group: 'harness',
          runner: true, optional: true, installed: false,
        },
      ],
    });

    const claudeCard = await screen.findByTestId('doctor-card-claude');
    const opencodeCard = screen.getByTestId('doctor-card-opencode');
    expect(claudeCard).toHaveTextContent('claude');
    expect(claudeCard).toHaveTextContent('1.2.3');
    expect(claudeCard).toHaveTextContent('Installed');
    expect(opencodeCard).toHaveTextContent('Not found');
  });

  it('restores the last workspace and page from getAppState on connect', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', {
      schemaVersion: 1,
      recentWorkspaces: [{ path: '/ws-a', lastOpenedAt: '2026-01-01T00:00:00Z' }],
      window: null,
      lastPage: 'workflows',
      theme: 'system',
      workspaces: {},
    });
    await waitFor(() => expect(useAppStore.getState().workspacePath).toBe('/ws-a'));
    expect(useAppStore.getState().page).toBe('workflows');
    // the sidebar switcher names the workspace, and shows its path underneath
    const switcher = await screen.findByRole('button', { name: /ws-a/ });
    expect(within(switcher).getByText('ws-a')).toBeInTheDocument();
    expect(within(switcher).getByText('/ws-a')).toBeInTheDocument();
  });

  it('falls back to Runs when a persisted lastPage names the removed New Run tab', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', {
      schemaVersion: 1,
      recentWorkspaces: [{ path: '/ws-a', lastOpenedAt: '2026-01-01T00:00:00Z' }],
      window: null,
      lastPage: 'new-run',
      theme: 'system',
      workspaces: {},
    });
    await waitFor(() => expect(useAppStore.getState().workspacePath).toBe('/ws-a'));
    expect(useAppStore.getState().page).toBe('runs');
  });

  it('offers recent workspaces in the sidebar switcher and switches via touchRecentWorkspace', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', {
      schemaVersion: 1,
      recentWorkspaces: [
        { path: '/ws-a', lastOpenedAt: '2' },
        { path: '/ws-b', lastOpenedAt: '1' },
      ],
      window: null, lastPage: null, theme: 'system', workspaces: {},
    });
    await waitFor(() => expect(useAppStore.getState().workspacePath).toBe('/ws-a'));

    fireEvent.click(screen.getByRole('button', { name: /ws-a/ }));
    fireEvent.click(await screen.findByRole('menuitem', { name: /ws-b/ }));
    await respond(transport, 'touchRecentWorkspace', {
      recentWorkspaces: [
        { path: '/ws-b', lastOpenedAt: '3' },
        { path: '/ws-a', lastOpenedAt: '2' },
      ],
    });
    await waitFor(() => expect(useAppStore.getState().workspacePath).toBe('/ws-b'));
  });

  it('shows Preferences (not WelcomePage) with no workspace open', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', EMPTY_APP_STATE);
    await waitFor(() => expect(useAppStore.getState().restoreDone).toBe(true));

    fireEvent.click(screen.getByRole('button', { name: 'Preferences' }));

    expect(await screen.findByLabelText('Theme')).toBeInTheDocument();
    expect(screen.queryByText('Welcome to Whiphand')).not.toBeInTheDocument();
  });

  it('restores a persisted "settings" page to the workspace settings page', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', {
      ...EMPTY_APP_STATE,
      recentWorkspaces: [{ path: '/ws-a', lastOpenedAt: '1' }],
      lastPage: 'settings',
    });
    await waitFor(() => expect(useAppStore.getState().page).toBe('workspace-settings'));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Settings' })).toHaveAttribute('aria-current', 'page'));
  });

  it('persists the selected page via setUiState', async () => {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', EMPTY_APP_STATE);
    useAppStore.setState({ workspacePath: '/ws' });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Workflows' })).toBeEnabled());

    fireEvent.click(screen.getByRole('button', { name: 'Workflows' }));
    await waitFor(() => {
      const found = transport.sent
        .map(line => JSON.parse(line) as { method: string; params?: unknown })
        .find(r => r.method === 'setUiState' && (r.params as { lastPage?: string }).lastPage === 'workflows');
      expect(found).toBeTruthy();
    });
  });
});

describe('App sidebar collapse', () => {
  afterEach(() => {
    useAppStore.setState({ appState: null, restoreDone: false, page: 'runs', workspacePath: null });
  });

  function uiStateRequests(transport: MockTransport) {
    return transport.sent
      .map(line => JSON.parse(line) as { method: string; params?: Record<string, unknown> })
      .filter(r => r.method === 'setUiState' && 'sidebarCollapsed' in (r.params ?? {}))
      .map(r => r.params?.sidebarCollapsed);
  }

  async function renderLoaded(sidebarCollapsed?: boolean) {
    const { transport } = renderApp();
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', { ...EMPTY_APP_STATE, sidebarCollapsed });
    return transport;
  }

  it('toggles from the button and saves each choice', async () => {
    const transport = await renderLoaded();
    fireEvent.click(await screen.findByRole('button', { name: 'Collapse sidebar' }));
    expect(await screen.findByRole('button', { name: 'Expand sidebar' })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: 'Expand sidebar' }));
    expect(await screen.findByRole('button', { name: 'Collapse sidebar' })).toBeInTheDocument();
    expect(uiStateRequests(transport)).toEqual([true, false]);
  });

  it('toggles on Ctrl+B and Meta+B', async () => {
    const transport = await renderLoaded();
    await screen.findByRole('button', { name: 'Collapse sidebar' });
    fireEvent.keyDown(window, { key: 'b', code: 'KeyB', ctrlKey: true });
    await screen.findByRole('button', { name: 'Expand sidebar' });
    fireEvent.keyDown(window, { key: 'b', code: 'KeyB', metaKey: true });
    await screen.findByRole('button', { name: 'Collapse sidebar' });
    expect(uiStateRequests(transport)).toEqual([true, false]);
  });

  it('leaves the sidebar alone when Ctrl+B is pressed in an input', async () => {
    const transport = await renderLoaded();
    await screen.findByRole('button', { name: 'Collapse sidebar' });
    const input = document.createElement('input');
    document.body.appendChild(input);
    try {
      fireEvent.keyDown(input, { key: 'b', code: 'KeyB', ctrlKey: true });
    } finally {
      input.remove();
    }
    expect(screen.getByRole('button', { name: 'Collapse sidebar' })).toBeInTheDocument();
    expect(uiStateRequests(transport)).toEqual([]);
  });

  it('starts as the rail when sidebarCollapsed is saved', async () => {
    await renderLoaded(true);
    expect(await screen.findByRole('button', { name: 'Expand sidebar' })).toBeInTheDocument();
  });
});

/**
 * Leaving the Files tab unmounts FilesPage, so its own in-page dirty guard
 * can never see this exit — the flag has to be readable from App. See the
 * spec's "selecting another file, switching tabs, or closing with unsaved
 * edits raises a Fluent dialog".
 */
describe('App unsaved-edits guard on tab switch', () => {
  afterEach(() => {
    useAppStore.setState({
      appState: null, restoreDone: false, page: 'runs', workspacePath: null, filesDirty: false,
      pendingWorkspaceSwitch: null,
    });
  });

  async function openFilesWithUnsavedEdits() {
    const fs = new FakeFileSystem();
    fs.setFile('/ws/README.md', '# Readme');
    const { transport } = renderApp(fs);
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', EMPTY_APP_STATE);
    useAppStore.setState({ workspacePath: '/ws' });
    await waitFor(() => expect(screen.getByRole('button', { name: 'Files' })).toBeEnabled());

    fireEvent.click(screen.getByRole('button', { name: 'Files' }));
    fireEvent.click(await screen.findByText('README.md'));
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'unsaved work' } });
    await waitFor(() => expect(useAppStore.getState().filesDirty).toBe(true));
    return { transport };
  }

  it('warns instead of switching away, and stays on Files when told to keep editing', async () => {
    await openFilesWithUnsavedEdits();

    fireEvent.click(screen.getByRole('button', { name: 'Runs' }));
    expect(await screen.findByText(/unsaved changes/i)).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: /keep editing/i }));
    expect(useAppStore.getState().page).toBe('files');
    expect(screen.getByRole('textbox')).toHaveValue('unsaved work');
  });

  it('guards a workspace switch too, not just a page switch', async () => {
    const { transport } = await openFilesWithUnsavedEdits();
    useAppStore.setState({
      appState: {
        ...EMPTY_APP_STATE,
        recentWorkspaces: [{ path: '/ws', lastOpenedAt: '2' }, { path: '/ws-b', lastOpenedAt: '1' }],
      },
    });

    // The name and path are separate blocks, so the accessible name has a space between them.
    fireEvent.click(screen.getByRole('button', { name: 'ws /ws' }));
    fireEvent.click(await screen.findByRole('menuitem', { name: /ws-b/ }));

    expect(await screen.findByText(/unsaved changes/i)).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /keep editing/i }));

    await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBeNull());
    expect(useAppStore.getState().workspacePath).toBe('/ws');
    // The guard ran before the agent was ever asked to switch.
    expect(transport.sent.map(l => (JSON.parse(l) as { method: string }).method))
      .not.toContain('touchRecentWorkspace');
  });

  it('completes the switch and clears the flag when discard is confirmed', async () => {
    await openFilesWithUnsavedEdits();

    fireEvent.click(screen.getByRole('button', { name: 'Runs' }));
    fireEvent.click(await screen.findByRole('button', { name: /discard/i }));

    await waitFor(() => expect(useAppStore.getState().page).toBe('runs'));
    expect(useAppStore.getState().filesDirty).toBe(false);
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  });

  describe('run tabs', () => {
    afterEach(() => useAppStore.setState({ tabs: [], activeTabKey: null, jobs: {} }));

    const liveJob = (runId: string): JobState => ({
      jobId: `job-${runId}`, workdir: '/ws', runId, runName: `Run ${runId}`, finished: false,
      stepOrder: [], steps: {}, currentExecution: {}, events: [], logTail: [], logRows: [], activityTail: [],
      hasNarrated: false, ptyActive: true, ptyDataBuffer: [], ptyDataBaseIndex: 0, ptyDataTrimmed: false, ptyExited: false,
    });

    it('opens a sidebar Ongoing runs row in a preview tab on the Runs page', async () => {
      renderApp();
      useAppStore.setState({
        appState: EMPTY_APP_STATE, restoreDone: true, page: 'workflows', workspacePath: '/ws',
        jobs: { 'job-r1': liveJob('r1') },
      });

      fireEvent.click(await screen.findByRole('button', { name: /Run r1/ }));

      await waitFor(() => expect(useAppStore.getState().page).toBe('runs'));
      expect(useAppStore.getState()).toMatchObject({
        activeTabKey: 'r1', tabs: [{ key: 'r1', workdir: '/ws', preview: true }],
      });
    });

    describe('notification clicks', () => {
      async function renderWithClicks() {
        let click: (jobId: string) => void = () => {};
        const unsubscribe = vi.fn();
        const clicks: NotificationClicks = onClick => {
          click = onClick;
          return unsubscribe;
        };
        const view = renderApp(new FakeFileSystem(), clicks);
        useAppStore.setState({
          appState: EMPTY_APP_STATE, restoreDone: true, page: 'workflows', workspacePath: '/ws',
          jobs: { 'job-r1': liveJob('r1'), 'job-r2': liveJob('r2') },
        });
        // The store write lands outside act; once the sidebar lists the runs, App has re-rendered with it.
        await screen.findByRole('button', { name: /Run r2/ });
        return { ...view, click: (jobId: string) => act(() => click(jobId)), unsubscribe };
      }

      it('opens the Runs page on the clicked run, and unsubscribes on unmount', async () => {
        const { click, unsubscribe } = await renderWithClicks();
        click('job-r2');
        await waitFor(() => expect(useAppStore.getState().page).toBe('runs'));
        expect(useAppStore.getState()).toMatchObject({ activeTabKey: 'r2', tabs: [{ key: 'r2' }] });
        expect(unsubscribe).not.toHaveBeenCalled();
        cleanup();
        expect(unsubscribe).toHaveBeenCalled();
      });

      it('activates an already open tab without adding a second one', async () => {
        const { click } = await renderWithClicks();
        useAppStore.setState({
          tabs: [
            { kind: 'run', key: 'r1', workdir: '/ws', runId: 'r1', preview: false },
            { kind: 'run', key: 'r2', workdir: '/ws', runId: 'r2', preview: false },
          ],
          activeTabKey: 'r2',
        });
        click('job-r1');
        await waitFor(() => expect(useAppStore.getState().activeTabKey).toBe('r1'));
        expect(useAppStore.getState().tabs).toHaveLength(2);
      });

      it('ignores a click for an unknown job', async () => {
        const { click } = await renderWithClicks();
        click('job-nope');
        await new Promise(resolve => setTimeout(resolve, 20));
        expect(useAppStore.getState()).toMatchObject({ page: 'workflows', tabs: [], activeTabKey: null });
      });
    });

    it('keeps every tab and shows the Runs list after a workspace switch by another route', () => {
      renderApp();
      useAppStore.setState({
        workspacePath: '/ws', tabs: [{ kind: 'run', key: 'r1', workdir: '/ws', runId: 'r1', preview: false }],
        activeTabKey: 'r1',
      });
      act(() => useAppStore.getState().setWorkspacePath('/ws-b'));
      expect(useAppStore.getState().activeTabKey).toBeNull();
      expect(useAppStore.getState().tabs).toHaveLength(1);
    });
  });

  describe('workspace and page shortcuts', () => {
    const rec = (path: string, pinned?: boolean) => ({ path, lastOpenedAt: '2026-01-01T00:00:00Z', ...(pinned ? { pinned } : {}) });
    const press = (init: KeyboardEventInit) => fireEvent.keyDown(document.body, init);
    const touched = (transport: MockTransport) => transport.sent
      .map(line => JSON.parse(line) as { method: string; params?: { path?: string } })
      .filter(m => m.method === 'touchRecentWorkspace').map(m => m.params?.path);

    it('Mod+Alt+P opens the previous workspace', async () => {
      const { transport } = renderApp();
      act(() => useAppStore.setState({
        workspacePath: '/a',
        appState: { ...EMPTY_APP_STATE, recentWorkspaces: [rec('/a'), rec('/b'), rec('/c')] },
      }));
      press({ code: 'KeyP', ctrlKey: true, altKey: true });
      await waitFor(() => expect(touched(transport)).toEqual(['/b']));
    });

    it('does not swallow Mod+Alt+P when there is no other workspace', () => {
      renderApp();
      act(() => useAppStore.setState({
        workspacePath: '/a', appState: { ...EMPTY_APP_STATE, recentWorkspaces: [rec('/a')] },
      }));
      expect(press({ code: 'KeyP', ctrlKey: true, altKey: true, cancelable: true })).toBe(true);
    });

    it('raises the unsaved-changes dialog from a workspace shortcut', async () => {
      await openFilesWithUnsavedEdits();
      act(() => useAppStore.setState({
        appState: { ...EMPTY_APP_STATE, recentWorkspaces: [rec('/ws'), rec('/b')] },
      }));
      press({ code: 'KeyP', ctrlKey: true, altKey: true });
      await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBe('/b'));
    });

    it('Mod+, opens Preferences with no workspace; page.runs does nothing without one', async () => {
      renderApp();
      act(() => useAppStore.setState({ workspacePath: null, page: 'activity' }));
      press({ code: 'Comma', ctrlKey: true });
      await waitFor(() => expect(useAppStore.getState().page).toBe('preferences'));
    });

    it('keeps the Files guard for a page shortcut', async () => {
      await openFilesWithUnsavedEdits();
      press({ code: 'Comma', ctrlKey: true });
      expect(await screen.findByRole('dialog')).toBeInTheDocument();
      expect(useAppStore.getState().page).toBe('files');
    });

    it('page.runs does nothing with no workspace; pinned-2 opens the second pinned workspace', async () => {
      const { transport } = renderApp();
      const keybindings = { 'page.runs': 'Mod+Alt+KeyR', 'workspace.pinned2': 'Mod+Alt+KeyY' };
      act(() => useAppStore.setState({
        workspacePath: null, page: 'activity', appState: { ...EMPTY_APP_STATE, keybindings },
      }));
      press({ code: 'KeyR', ctrlKey: true, altKey: true });
      expect(useAppStore.getState().page).toBe('activity');
      act(() => useAppStore.setState({
        appState: {
          ...EMPTY_APP_STATE, keybindings,
          recentWorkspaces: [rec('/o'), rec('/x', true), rec('/m'), rec('/y', true)],
        },
      }));
      press({ code: 'KeyY', ctrlKey: true, altKey: true });
      await waitFor(() => expect(touched(transport)).toEqual(['/y']));
    });
  });
});

describe('App at narrow widths', () => {
  const originalMatchMedia = window.matchMedia;
  afterEach(() => {
    vi.stubGlobal('matchMedia', originalMatchMedia);
    useAppStore.setState({
      appState: null, restoreDone: false, page: 'runs', workspacePath: null, filesDirty: false,
      pendingWorkspaceSwitch: null, jobs: {},
    });
  });

  function narrowApp(fs?: FakeFileSystem) {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    return renderApp(fs);
  }

  function sidebarRequests(transport: MockTransport) {
    return transport.sent
      .map(line => JSON.parse(line) as { method: string; params?: Record<string, unknown> })
      .filter(r => r.method === 'setUiState' && 'sidebarCollapsed' in (r.params ?? {}));
  }

  it('has no nav until Open navigation is pressed, then shows the expanded sidebar', async () => {
    narrowApp();
    useAppStore.setState({ workspacePath: '/ws' });
    expect(screen.queryByRole('navigation')).not.toBeInTheDocument();
    expect(screen.getByTestId('mobile-top-bar')).toHaveTextContent('Runs');

    fireEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    const nav = await screen.findByRole('navigation', { name: 'Main' });
    expect(within(nav).getByRole('button', { name: 'Doctor' })).toBeInTheDocument();
    expect(within(nav).queryByRole('button', { name: /sidebar/i })).not.toBeInTheDocument();
  });

  it('navigates and closes the drawer when a page is chosen', async () => {
    narrowApp();
    useAppStore.setState({ workspacePath: '/ws' });
    fireEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    fireEvent.click(await within(await screen.findByRole('navigation')).findByRole('button', { name: 'Doctor' }));
    await waitFor(() => expect(useAppStore.getState().page).toBe('doctor'));
    await waitFor(() => expect(screen.queryByRole('navigation')).not.toBeInTheDocument());
    expect(screen.getByTestId('mobile-top-bar')).toHaveTextContent('Doctor');
  });

  it('opens and closes on Ctrl+B without touching sidebarCollapsed', async () => {
    const { transport } = narrowApp();
    fireEvent.keyDown(window, { key: 'b', code: 'KeyB', ctrlKey: true });
    await screen.findByRole('navigation', { name: 'Main' });
    fireEvent.keyDown(window, { key: 'b', code: 'KeyB', ctrlKey: true });
    await waitFor(() => expect(screen.queryByRole('navigation')).not.toBeInTheDocument());
    expect(sidebarRequests(transport)).toEqual([]);
    expect(useAppStore.getState().appState?.sidebarCollapsed).toBeUndefined();
  });

  it('closes the drawer before the unsaved-changes dialog opens, never both', async () => {
    const fs = new FakeFileSystem();
    fs.setFile('/ws/README.md', '# Readme');
    const { transport } = narrowApp(fs);
    await respond(transport, 'hello', { version: '0.0.0', protocolVersion: 1 });
    await respond(transport, 'getAppState', EMPTY_APP_STATE);
    useAppStore.setState({ workspacePath: '/ws', page: 'files' });
    fireEvent.click(await screen.findByText('README.md'));
    fireEvent.click(await screen.findByRole('button', { name: /^edit$/i }));
    fireEvent.change(screen.getByRole('textbox'), { target: { value: 'unsaved work' } });
    await waitFor(() => expect(useAppStore.getState().filesDirty).toBe(true));

    // Record every commit in which both Modalizers are present. `hidden: true`
    // throughout: in jsdom tabster never activates the drawer's Modalizer (it
    // keys off focus machinery jsdom doesn't drive), so its 250ms aria-hidden
    // sweep stamps the open drawer itself. With a file open that sweep is
    // already armed, and on slow CI it lands before the click below — the
    // same artifact RunDetailPage.test.tsx documents for a dialog from a Menu.
    // A presence check that ignored a hidden nav would also pass vacuously.
    let both = false;
    const watcher = new MutationObserver(() => {
      if (document.querySelector('nav') && document.body.textContent?.match(/unsaved changes/i)) both = true;
    });
    watcher.observe(document.body, { childList: true, subtree: true, characterData: true });

    fireEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    const nav = await screen.findByRole('navigation', { hidden: true });
    fireEvent.click(within(nav).getByRole('button', { name: 'Runs', hidden: true }));

    expect(await screen.findByText(/unsaved changes/i)).toBeInTheDocument();
    expect(screen.queryByRole('navigation', { hidden: true })).not.toBeInTheDocument();
    watcher.disconnect();
    expect(both).toBe(false);
    expect(useAppStore.getState().page).toBe('files');
  });
  it('closes the drawer before the workspace quick-switch opens, never both', async () => {
    narrowApp();
    useAppStore.setState({ workspacePath: '/ws' });
    fireEvent.click(screen.getByRole('button', { name: 'Open navigation' }));
    await screen.findByRole('navigation', { name: 'Main' });

    let both = false;
    const watcher = new MutationObserver(() => {
      // DOM presence, not role: tabster may aria-hide the drawer (see above).
      if (document.querySelector('nav') && screen.queryByLabelText('Filter workspaces')) both = true;
    });
    watcher.observe(document.body, { childList: true, subtree: true, characterData: true });

    fireEvent.keyDown(window, { key: 'k', code: 'KeyK', ctrlKey: true });
    expect(await screen.findByLabelText('Filter workspaces')).toBeInTheDocument();
    expect(screen.queryByRole('navigation', { hidden: true })).not.toBeInTheDocument();
    watcher.disconnect();
    expect(both).toBe(false);
  });
});
