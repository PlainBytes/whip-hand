import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { RunTabStrip } from './RunTabStrip.tsx';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore, type JobState } from '../state/store.ts';
import { settlePendingWorkspaceSwitch } from '../lib/workspace-switch.ts';
import { isPreview, type RunTab } from '../lib/run-tabs.ts';
import { EMPTY_APP_STATE } from '../test/app-state.ts';

const tab = (runId: string, extra: Partial<RunTab> = {}): RunTab => (
  { kind: 'run', key: runId, workdir: '/ws/a', runId, preview: false, ...extra }
);

function renderStrip() {
  const transport = new MockTransport();
  render(
    <AgentClientProvider client={new AgentClient(transport)}>
      <RunTabStrip />
    </AgentClientProvider>,
  );
  return { transport };
}

/** Everything the strip asked the agent for; the client's own `hello` handshake is not its doing. */
const sentMethods = (transport: MockTransport): string[] =>
  transport.sent.map(line => (JSON.parse(line) as { method: string }).method).filter(method => method !== 'hello');

async function touchRequest(transport: MockTransport) {
  return waitFor(() => {
    const index = transport.sent.findIndex(line => (JSON.parse(line) as { method: string }).method === 'touchRecentWorkspace');
    if (index === -1) throw new Error('touchRecentWorkspace not sent yet');
    return transport.sentRequest(index);
  });
}

function job(jobId: string, extra: Partial<JobState> = {}): JobState {
  return {
    jobId, finished: false, stepOrder: [], steps: {}, currentExecution: {}, events: [], logTail: [], logRows: [],
    activityTail: [], hasNarrated: false, ptyActive: true, ptyDataBuffer: [], ptyDataBaseIndex: 0,
    ptyDataTrimmed: false, ptyExited: false, ...extra,
  };
}

function seed(tabs: RunTab[], activeTabKey: string | null): void {
  useAppStore.setState({ workspacePath: '/ws/a', workspaceIdentityKey: null, tabs, activeTabKey, jobs: {}, runs: [] });
}

describe('RunTabStrip', () => {
  beforeEach(() => seed([], null));
  afterEach(() => {
    settlePendingWorkspaceSwitch(false);
    useAppStore.setState({ tabs: [], activeTabKey: null, drafts: {}, jobs: {}, filesDirty: false, workspacePath: null });
  });

  it('always starts with the Runs tab, which has no close button', () => {
    seed([tab('r1')], 'r1');
    renderStrip();
    const tabs = screen.getAllByRole('tab');
    expect(tabs).toHaveLength(2);
    expect(tabs[0]).toHaveTextContent(/^Runs/);
    expect(tabs[1]).toHaveTextContent('r1');
    expect(within(tabs[0]!).queryByRole('button')).not.toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /r1/ })).toHaveAttribute('aria-selected', 'true');
  });

  it('selects the Runs tab when activeTabKey is null', () => {
    seed([tab('r1')], null);
    renderStrip();
    expect(screen.getByRole('tab', { name: 'Runs' })).toHaveAttribute('aria-selected', 'true');
  });

  it('labels a tab by run name, then runId, and a job without a run "(starting…)"', () => {
    seed([tab('r1'), tab('r2'), { kind: 'run', key: 'j1', workdir: '/ws/a', jobId: 'j1', preview: false }], 'r1');
    useAppStore.setState({ jobs: { j1: job('j1') }, runs: [{ runId: 'r1', runDir: '/x', status: 'running', name: 'Nice name' }] });
    renderStrip();
    expect(screen.getByText('Nice name')).toBeInTheDocument();
    expect(screen.getByText('r2')).toBeInTheDocument();
    expect(screen.getByText('(starting…)')).toBeInTheDocument();
  });

  it('shows the live status of the run beside its title', () => {
    seed([tab('r1', { jobId: 'j1' })], 'r1');
    useAppStore.setState({ jobs: { j1: job('j1', { runId: 'r1', pendingManual: {} as never }) } });
    renderStrip();
    // Waiting is an amber square; a finished, clean run shows no mark.
    expect(document.querySelector('.pb-status.is-wait')).not.toBeNull();
    act(() => useAppStore.setState({ jobs: { j1: job('j1', { runId: 'r1', finished: true }) } }));
    expect(document.querySelector('.pb-status')).toBeNull();
  });

  it('sets only the preview tab\'s title in regular weight, never italic', () => {
    seed([tab('r1', { preview: true }), tab('r2')], 'r1');
    renderStrip();
    expect(screen.getByTestId('run-tab-title-r1').style.fontWeight).toBe('400');
    expect(screen.getByTestId('run-tab-title-r2').style.fontWeight).not.toBe('400');
    expect(screen.getByTestId('run-tab-title-r1')).not.toHaveStyle({ fontStyle: 'italic' });
  });

  it('pins a preview tab when it is double-clicked', () => {
    seed([tab('r1', { preview: true })], 'r1');
    renderStrip();
    fireEvent.doubleClick(screen.getByRole('tab', { name: /r1/ }));
    expect(isPreview(useAppStore.getState().tabs[0]!)).toBe(false);
    expect(screen.getByTestId('run-tab-title-r1').style.fontWeight).not.toBe('400');
  });

  it('closes a tab from its button without selecting it, and activates the neighbour', () => {
    seed([tab('r1'), tab('r2')], 'r1');
    renderStrip();
    fireEvent.click(screen.getByRole('button', { name: 'Close r1' }));
    expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r2']);
    expect(useAppStore.getState().activeTabKey).toBe('r2');
  });

  it('falls back to the Runs tab when the last tab closes', () => {
    seed([tab('r1')], 'r1');
    renderStrip();
    fireEvent.click(screen.getByRole('button', { name: 'Close r1' }));
    expect(useAppStore.getState()).toMatchObject({ tabs: [], activeTabKey: null });
  });

  it('never touches the run when its tab closes', () => {
    seed([tab('r1', { jobId: 'j1' })], 'r1');
    useAppStore.setState({ jobs: { j1: job('j1', { runId: 'r1' }) } });
    const { transport } = renderStrip();
    fireEvent.click(screen.getByRole('button', { name: 'Close r1' }));
    expect(sentMethods(transport)).toEqual([]);
    expect(useAppStore.getState().jobs.j1!.finished).toBe(false);
  });

  it('activates a tab of the open workspace without any workspace switch', () => {
    seed([tab('r1'), tab('r2')], 'r1');
    const { transport } = renderStrip();
    fireEvent.click(screen.getByRole('tab', { name: /r2/ }));
    expect(useAppStore.getState().activeTabKey).toBe('r2');
    expect(sentMethods(transport)).toEqual([]);
  });

  it('goes back to the Runs tab when it is clicked', () => {
    seed([tab('r1')], 'r1');
    renderStrip();
    fireEvent.click(screen.getByRole('tab', { name: 'Runs' }));
    expect(useAppStore.getState().activeTabKey).toBeNull();
  });

  it('switches workspace through openWorkspace before activating a tab from another one', async () => {
    seed([tab('r1'), tab('r2', { workdir: '/ws/b' })], 'r1');
    const { transport } = renderStrip();
    fireEvent.click(screen.getByRole('tab', { name: /r2/ }));

    const req = await touchRequest(transport);
    expect(req).toMatchObject({ method: 'touchRecentWorkspace', params: { path: '/ws/b' } });
    transport.emitLine({ id: req.id, result: { recentWorkspaces: [{ path: '/ws/b', lastOpenedAt: 'now' }] } });

    await waitFor(() => expect(useAppStore.getState().activeTabKey).toBe('r2'));
    expect(useAppStore.getState().workspacePath).toBe('/ws/b');
    expect(useAppStore.getState().tabs).toHaveLength(2);
  });

  it('leaves the workspace and the active tab alone when the unsaved-edits guard is refused', async () => {
    seed([tab('r1'), tab('r2', { workdir: '/ws/b' })], 'r1');
    useAppStore.setState({ filesDirty: true });
    const { transport } = renderStrip();
    fireEvent.click(screen.getByRole('tab', { name: /r2/ }));

    await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBe('/ws/b'));
    act(() => settlePendingWorkspaceSwitch(false));

    await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBeNull());
    expect(useAppStore.getState().activeTabKey).toBe('r1');
    expect(useAppStore.getState().workspacePath).toBe('/ws/a');
    expect(sentMethods(transport)).toEqual([]);
  });

  it('leaves the active tab alone when the other workspace cannot be opened', async () => {
    seed([tab('r1'), tab('r2', { workdir: '/ws/gone' })], 'r1');
    const { transport } = renderStrip();
    fireEvent.click(screen.getByRole('tab', { name: /r2/ }));
    const req = await touchRequest(transport);
    transport.emitLine({ id: req.id, error: { code: -32000, message: 'ENOENT' } });
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(useAppStore.getState().activeTabKey).toBe('r1');
  });

  it('re-keys a just-started tab once its job learns a runId', async () => {
    seed([{ kind: 'run', key: 'j1', workdir: '/ws/a', jobId: 'j1', preview: false }], 'j1');
    useAppStore.setState({ jobs: { j1: job('j1') } });
    renderStrip();
    act(() => useAppStore.setState({ jobs: { j1: job('j1', { runId: 'r9' }) } }));
    await waitFor(() => expect(useAppStore.getState().tabs[0]).toMatchObject({ key: 'r9', jobId: 'j1', runId: 'r9' }));
    expect(useAppStore.getState().activeTabKey).toBe('r9');
  });

  it('shows the Runs list rather than a tab of another workspace after closing the active one', async () => {
    seed([tab('r1'), tab('r2', { workdir: '/ws/b' })], 'r1');
    const { transport } = renderStrip();
    fireEvent.click(screen.getByRole('button', { name: 'Close r1' }));
    expect(useAppStore.getState().activeTabKey).toBeNull();
    const req = await touchRequest(transport);
    expect(req).toMatchObject({ method: 'touchRecentWorkspace', params: { path: '/ws/b' } });
  });

  describe('middle-click, shortcuts and overflow', () => {
    const press = (init: KeyboardEventInit, target: Element = document.body) => fireEvent.keyDown(target, init);
    const NEXT = { key: 'PageDown', code: 'PageDown', ctrlKey: true };
    const PREV = { key: 'PageUp', code: 'PageUp', ctrlKey: true };
    const ALT = (code: string, key: string) => ({ key, code, ctrlKey: true, altKey: true });

    it('closes a run tab on middle-click, and ignores other buttons', () => {
      seed([tab('r1'), tab('r2')], 'r1');
      renderStrip();
      fireEvent(screen.getByRole('tab', { name: /r2/ }), new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 2 }));
      expect(useAppStore.getState().tabs).toHaveLength(2);
      fireEvent(screen.getByRole('tab', { name: /r2/ }), new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 }));
      expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r1']);
    });

    it('asks before middle-click closes a draft with content', async () => {
      const id = useAppStore.getState().createDraft({ workdir: '/ws/a' });
      useAppStore.getState().openDraftTab(id);
      useAppStore.getState().updateDraft(id, { name: 'work' });
      renderStrip();
      fireEvent(screen.getByRole('tab', { name: /work/ }), new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 }));
      expect(await screen.findByRole('dialog')).toBeInTheDocument();
      expect(useAppStore.getState().drafts[id]).toBeDefined();
    });

    it('cycles through the Runs tab and every tab, wrapping at both ends', () => {
      seed([tab('r1'), tab('r2')], null);
      renderStrip();
      const active = () => useAppStore.getState().activeTabKey;
      press(NEXT); expect(active()).toBe('r1');
      press(NEXT); expect(active()).toBe('r2');
      press(NEXT); expect(active()).toBeNull();
      press(PREV); expect(active()).toBe('r2');
      press(PREV); expect(active()).toBe('r1');
      press(PREV); expect(active()).toBeNull();
      press(PREV); expect(active()).toBe('r2');
    });

    describe('Ctrl+Tab and Ctrl+Shift+Tab', () => {
      const CTRL_TAB = { key: 'Tab', code: 'Tab', ctrlKey: true };
      const CTRL_SHIFT_TAB = { key: 'Tab', code: 'Tab', ctrlKey: true, shiftKey: true };
      const active = () => useAppStore.getState().activeTabKey;
      const mixed = () => seed([tab('r1'), tab('r2', { workdir: '/ws/b' }), tab('r3')], null);

      it('cycles only this workspace\'s tabs and never switches workspace', () => {
        mixed();
        const { transport } = renderStrip();
        press(CTRL_TAB); expect(active()).toBe('r1');
        press(CTRL_TAB); expect(active()).toBe('r3');
        press(CTRL_TAB); expect(active()).toBeNull();
        press(CTRL_TAB); expect(active()).toBe('r1');
        expect(useAppStore.getState().workspacePath).toBe('/ws/a');
        expect(sentMethods(transport)).toEqual([]);
      });

      it('switches tabs from the xterm helper textarea, while the other shortcuts stay dead there', () => {
        mixed();
        renderStrip();
        const host = document.createElement('div');
        host.className = 'xterm';
        const helper = document.createElement('textarea');
        helper.className = 'xterm-helper-textarea';
        host.appendChild(helper);
        document.body.appendChild(host);
        press(CTRL_TAB, helper); expect(active()).toBe('r1');
        press(NEXT, helper); expect(active()).toBe('r1');
        press(PREV, helper); expect(active()).toBe('r1');
        press(ALT('KeyN', 'Dead'), helper); expect(active()).toBe('r1');
        // A plain textarea still blocks it.
        const plain = document.createElement('textarea');
        document.body.appendChild(plain);
        press(CTRL_TAB, plain); expect(active()).toBe('r1');
        host.remove();
        plain.remove();
      });

      it('cycles every workspace\'s tabs with Ctrl+Shift+Tab, through openWorkspace', async () => {
        mixed();
        const { transport } = renderStrip();
        press(CTRL_SHIFT_TAB); expect(active()).toBe('r1');
        press(CTRL_SHIFT_TAB);
        const req = await touchRequest(transport);
        expect(req).toMatchObject({ params: { path: '/ws/b' } });
        transport.emitLine({ id: req.id, result: { recentWorkspaces: [{ path: '/ws/b', lastOpenedAt: 'now' }] } });
        await waitFor(() => expect(active()).toBe('r2'));
        expect(useAppStore.getState().workspacePath).toBe('/ws/b');
      });

      it('wraps from the last tab of all workspaces back to the Runs list', () => {
        seed([tab('r1'), tab('r2')], 'r2');
        renderStrip();
        press(CTRL_SHIFT_TAB); expect(active()).toBeNull();
      });

      it('keeps the active tab and workspace when openWorkspace refuses on Ctrl+Shift+Tab', async () => {
        seed([tab('r1'), tab('r2', { workdir: '/ws/b' })], 'r1');
        useAppStore.setState({ filesDirty: true });
        renderStrip();
        press(CTRL_SHIFT_TAB);
        await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBe('/ws/b'));
        act(() => settlePendingWorkspaceSwitch(false));
        await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBeNull());
        expect(active()).toBe('r1');
        expect(useAppStore.getState().workspacePath).toBe('/ws/a');
      });

      it('stays on the Runs list with no tabs in this workspace', () => {
        seed([tab('r2', { workdir: '/ws/b' })], null);
        renderStrip();
        press(CTRL_TAB); expect(active()).toBeNull();
      });

      it('does nothing while a dialog is open', async () => {
        const id = useAppStore.getState().createDraft({ workdir: '/ws/a' });
        useAppStore.getState().openDraftTab(id);
        useAppStore.getState().updateDraft(id, { name: 'work' });
        renderStrip();
        fireEvent.click(screen.getByRole('button', { name: 'Close work' }));
        expect(await screen.findByRole('dialog')).toBeInTheDocument();
        press(CTRL_TAB);
        press(CTRL_SHIFT_TAB);
        expect(active()).toBe(id);
      });

      it('ignores plain Tab, Shift+Tab and Ctrl+Alt+Tab', () => {
        seed([tab('r1')], null);
        renderStrip();
        press({ key: 'Tab', code: 'Tab' });
        press({ key: 'Tab', code: 'Tab', shiftKey: true });
        press({ key: 'Tab', code: 'Tab', ctrlKey: true, altKey: true });
        expect(active()).toBeNull();
      });
    });

    it('closes the active tab with Ctrl+Alt+W, and ignores it on the Runs tab', () => {
      seed([tab('r1'), tab('r2')], 'r1');
      renderStrip();
      press(ALT('KeyW', '∑'));
      expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r2']);
      act(() => useAppStore.getState().activateTab(null));
      press(ALT('KeyW', '∑'));
      expect(useAppStore.getState().tabs).toHaveLength(1);
    });

    describe('with keybinding overrides in app-state', () => {
      const override = { 'tabs.close': 'Mod+Shift+KeyW', 'tabs.newRun': null };
      afterEach(() => useAppStore.setState({ appState: null }));

      it('closes on the new chord, not the old one, and leaves an unbound chord unswallowed', () => {
        seed([tab('r1'), tab('r2')], 'r1');
        useAppStore.setState({ appState: { ...EMPTY_APP_STATE, keybindings: override } });
        renderStrip();
        press(ALT('KeyW', '∑'));
        expect(useAppStore.getState().tabs).toHaveLength(2);
        press({ key: 'W', code: 'KeyW', ctrlKey: true, shiftKey: true });
        expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r2']);
        const unbound = new KeyboardEvent('keydown', { ...ALT('KeyN', 'Dead'), bubbles: true, cancelable: true });
        document.body.dispatchEvent(unbound);
        expect(unbound.defaultPrevented).toBe(false);
        expect(useAppStore.getState().tabs.map(t => t.kind)).toEqual(['run']);
      });

      it('rebinds live when the store changes, without a remount', () => {
        seed([tab('r1'), tab('r2')], 'r1');
        useAppStore.setState({ appState: { ...EMPTY_APP_STATE } });
        renderStrip();
        act(() => useAppStore.getState().patchAppState({ keybindings: override }));
        press(ALT('KeyW', '∑'));
        expect(useAppStore.getState().tabs).toHaveLength(2);
        press({ key: 'W', code: 'KeyW', ctrlKey: true, shiftKey: true });
        expect(useAppStore.getState().tabs).toHaveLength(1);
      });
    });

    it('opens a draft with Ctrl+Alt+N and shows the Runs list with Ctrl+Alt+1', () => {
      seed([tab('r1')], 'r1');
      renderStrip();
      press(ALT('KeyN', 'Dead'));
      const state = useAppStore.getState();
      expect(state.tabs.map(t => t.kind)).toEqual(['run', 'draft']);
      expect(state.activeTabKey).toBe(state.tabs[1]!.key);
      press(ALT('Digit1', '¡'));
      expect(useAppStore.getState().activeTabKey).toBeNull();
    });

    describe('go-to-tab, close-others, reopen and keep-preview', () => {
      const DIGIT = (n: number) => ALT(`Digit${n}`, String(n));
      const active = () => useAppStore.getState().activeTabKey;
      const fire = (init: KeyboardEventInit) => {
        const event = new KeyboardEvent('keydown', { ...init, bubbles: true, cancelable: true });
        document.body.dispatchEvent(event);
        return event;
      };

      it('Mod+Alt+3 activates the second tab after the Runs list; Mod+Alt+9 does nothing and is not swallowed', () => {
        seed([tab('r1'), tab('r2'), tab('r3')], null);
        renderStrip();
        expect(fire(DIGIT(3)).defaultPrevented).toBe(true);
        expect(active()).toBe('r2');
        expect(fire(DIGIT(9)).defaultPrevented).toBe(false);
        expect(active()).toBe('r2');
      });

      it('go-to on another workspace\'s tab switches workspace, and honours the unsaved-edits guard', async () => {
        seed([tab('r1'), tab('r2', { workdir: '/ws/b' })], 'r1');
        useAppStore.setState({ filesDirty: true });
        renderStrip();
        press(DIGIT(3));
        await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBe('/ws/b'));
        act(() => settlePendingWorkspaceSwitch(false));
        await waitFor(() => expect(useAppStore.getState().pendingWorkspaceSwitch).toBeNull());
        expect(active()).toBe('r1');
        expect(useAppStore.getState().workspacePath).toBe('/ws/a');
      });

      it('go-to switches workspace when allowed', async () => {
        useAppStore.setState({ filesDirty: false });
        seed([tab('r1'), tab('r2', { workdir: '/ws/b' })], 'r1');
        const { transport } = renderStrip();
        press(DIGIT(3));
        const req = await touchRequest(transport);
        transport.emitLine({ id: req.id, result: { recentWorkspaces: [{ path: '/ws/b', lastOpenedAt: 'now' }] } });
        await waitFor(() => expect(active()).toBe('r2'));
        expect(useAppStore.getState().workspacePath).toBe('/ws/b');
      });

      it('close-others keeps the active tab and other workspaces\' tabs; it is unbound by default', () => {
        seed([tab('r1'), tab('r2'), tab('r3'), tab('r4', { workdir: '/ws/b' })], 'r2');
        useAppStore.setState({ appState: { ...EMPTY_APP_STATE, keybindings: { 'tabs.closeOthers': 'Mod+Alt+KeyO' } } });
        renderStrip();
        press(ALT('KeyO', 'ø'));
        expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r2', 'r4']);
        expect(active()).toBe('r2');
        useAppStore.setState({ appState: null });
      });

      it('close-others does not touch draft tabs', () => {
        const id = useAppStore.getState().createDraft({ workdir: '/ws/a' });
        useAppStore.getState().openDraftTab(id);
        useAppStore.setState({ tabs: [tab('r1'), ...useAppStore.getState().tabs], activeTabKey: 'r1' });
        useAppStore.setState({ appState: { ...EMPTY_APP_STATE, keybindings: { 'tabs.closeOthers': 'Mod+Alt+KeyO' } } });
        renderStrip();
        const event = fire(ALT('KeyO', 'ø'));
        expect(event.defaultPrevented).toBe(false);
        expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r1', id]);
        useAppStore.setState({ appState: null });
      });

      it('reopens the last closed tab pinned and active, and does nothing once the stack is empty', () => {
        seed([tab('r1'), tab('r2')], 'r1');
        useAppStore.setState({ closedTabs: [], runs: [{ runId: 'r2', runDir: '/x', status: 'finished' }] as never });
        renderStrip();
        fireEvent.click(screen.getByRole('button', { name: 'Close r2' }));
        expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r1']);
        const REOPEN = { key: 'T', code: 'KeyT', ctrlKey: true, altKey: true, shiftKey: true };
        let first: KeyboardEvent | undefined;
        act(() => { first = fire(REOPEN); });
        expect(first!.defaultPrevented).toBe(true);
        const state = useAppStore.getState();
        expect(state.tabs.map(t => t.key)).toEqual(['r1', 'r2']);
        expect(state.activeTabKey).toBe('r2');
        expect(isPreview(state.tabs[1]!)).toBe(false);
        expect(fire(REOPEN).defaultPrevented).toBe(false);
        expect(useAppStore.getState().tabs).toHaveLength(2);
      });

      it('skips a closed run that no longer exists', () => {
        seed([tab('r1'), tab('r2'), tab('r3')], 'r1');
        useAppStore.setState({ closedTabs: [], runs: [{ runId: 'r2', runDir: '/x', status: 'finished' }] as never });
        act(() => { useAppStore.getState().closeTab('r2'); useAppStore.getState().closeTab('r3'); });
        renderStrip();
        press({ key: 'T', code: 'KeyT', ctrlKey: true, altKey: true, shiftKey: true });
        expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r1', 'r2']);
        expect(useAppStore.getState().closedTabs).toEqual([]);
      });

      it('does not make a closed draft reopenable', () => {
        const id = useAppStore.getState().createDraft({ workdir: '/ws/a' });
        useAppStore.getState().openDraftTab(id);
        useAppStore.setState({ closedTabs: [] });
        renderStrip();
        fireEvent.click(screen.getByRole('button', { name: 'Close New run' }));
        expect(useAppStore.getState().closedTabs).toEqual([]);
      });

      it('keep-preview pins the active preview tab, and does nothing on a pinned tab or the Runs list', () => {
        seed([tab('r1', { preview: true }), tab('r2')], 'r1');
        useAppStore.setState({ appState: { ...EMPTY_APP_STATE, keybindings: { 'tabs.keepPreview': 'Mod+Alt+KeyP' } } });
        renderStrip();
        act(() => useAppStore.getState().activateTab('r2'));
        expect(fire(ALT('KeyP', 'π')).defaultPrevented).toBe(false);
        act(() => useAppStore.getState().activateTab(null));
        expect(fire(ALT('KeyP', 'π')).defaultPrevented).toBe(false);
        act(() => useAppStore.getState().activateTab('r1'));
        expect(fire(ALT('KeyP', 'π')).defaultPrevented).toBe(true);
        expect(isPreview(useAppStore.getState().tabs[0]!)).toBe(false);
        useAppStore.setState({ appState: null });
      });
    });

    it('leaves the shortcuts alone while a dialog is open or a terminal-like field has focus', async () => {
      const id = useAppStore.getState().createDraft({ workdir: '/ws/a' });
      useAppStore.getState().openDraftTab(id);
      useAppStore.getState().updateDraft(id, { name: 'work' });
      seed([tab('r1')], 'r1');
      useAppStore.setState({ tabs: [tab('r1'), { kind: 'draft', key: id, preview: false } as never] });
      renderStrip();
      press(NEXT, document.body);
      expect(useAppStore.getState().activeTabKey).toBe(id);

      // xterm focuses a hidden textarea, which is a typing target.
      const textarea = document.createElement('textarea');
      document.body.appendChild(textarea);
      press(NEXT, textarea);
      expect(useAppStore.getState().activeTabKey).toBe(id);
      textarea.remove();

      fireEvent.click(screen.getByRole('button', { name: 'Close work' }));
      expect(await screen.findByRole('dialog')).toBeInTheDocument();
      press(PREV);
      press(ALT('KeyN', 'Dead'));
      expect(useAppStore.getState().activeTabKey).toBe(id);
      expect(useAppStore.getState().tabs).toHaveLength(2);
    });

    it('lists every tab in the overflow menu and activates the picked one', async () => {
      seed([tab('r1'), tab('r2'), tab('r3')], 'r1');
      renderStrip();
      fireEvent.click(screen.getByRole('button', { name: /All tabs/ }));
      const items = await screen.findAllByRole('menuitem');
      expect(items.map(item => item.textContent)).toEqual(['Runs', 'r1', 'r2', 'r3']);
      fireEvent.click(items[3]!);
      await waitFor(() => expect(useAppStore.getState().activeTabKey).toBe('r3'));
    });

    it('gives each tab a tooltip with its title, state and workspace', async () => {
      seed([tab('r1', { jobId: 'j1' })], 'r1');
      useAppStore.setState({ jobs: { j1: job('j1', { runId: 'r1', pendingManual: { kind: 'x' } as never }) } });
      renderStrip();
      fireEvent.mouseEnter(screen.getByRole('tab', { name: /r1/ }));
      expect(await screen.findByText(/^r1 — .* · a \(Ctrl\+Alt\+2\)$/)).toBeInTheDocument();
    });
  });

  describe('draft tabs', () => {
    function seedDraft(init: Parameters<ReturnType<typeof useAppStore.getState>['createDraft']>[0] = { workdir: '/ws/a' }): string {
      const id = useAppStore.getState().createDraft(init);
      useAppStore.getState().openDraftTab(id);
      return id;
    }

    it('shows "New run" with a pencil glyph for a blank draft', () => {
      const id = seedDraft();
      renderStrip();
      expect(screen.getByTestId(`run-tab-title-${id}`)).toHaveTextContent('New run');
      expect(screen.getByTestId(`draft-tab-glyph-${id}`)).toBeInTheDocument();
      expect(screen.getByRole('tab', { name: /New run/ })).toHaveAttribute('aria-selected', 'true');
    });

    it('is titled by the selected workflow, and the typed run name wins', () => {
      const id = seedDraft();
      renderStrip();
      act(() => useAppStore.getState().updateDraft(id, { workflowRef: 'global:ship' }));
      expect(screen.getByTestId(`run-tab-title-${id}`)).toHaveTextContent('ship');
      act(() => useAppStore.getState().updateDraft(id, { name: 'My run' }));
      expect(screen.getByTestId(`run-tab-title-${id}`)).toHaveTextContent('My run');
    });

    it('is never set in the preview weight', () => {
      const id = seedDraft();
      renderStrip();
      expect(screen.getByTestId(`run-tab-title-${id}`).style.fontWeight).not.toBe('400');
    });

    it('closes an untouched draft at once, deleting it', () => {
      const id = seedDraft();
      renderStrip();
      fireEvent.click(screen.getByRole('button', { name: 'Close New run' }));
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      expect(useAppStore.getState()).toMatchObject({ tabs: [], activeTabKey: null });
      expect(useAppStore.getState().drafts[id]).toBeUndefined();
    });

    it('asks before closing a draft with content, and keeps it on Keep editing', async () => {
      const id = seedDraft();
      useAppStore.getState().updateDraft(id, { name: 'work' });
      renderStrip();
      fireEvent.click(screen.getByRole('button', { name: 'Close work' }));
      expect(await screen.findByRole('dialog')).toBeInTheDocument();
      expect(useAppStore.getState().drafts[id]).toBeDefined();
      fireEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
      await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
      expect(useAppStore.getState().tabs).toHaveLength(1);

      fireEvent.click(screen.getByRole('button', { name: 'Close work' }));
      fireEvent.click(await screen.findByRole('button', { name: 'Discard changes' }));
      expect(useAppStore.getState().drafts[id]).toBeUndefined();
      expect(useAppStore.getState().tabs).toEqual([]);
    });

    it('switches workspace through openWorkspace before activating a draft from another one', async () => {
      const id = seedDraft({ workdir: '/ws/b' });
      act(() => useAppStore.getState().activateTab(null));
      const { transport } = renderStrip();
      fireEvent.click(screen.getByRole('tab', { name: /New run/ }));

      const req = await touchRequest(transport);
      expect(req).toMatchObject({ method: 'touchRecentWorkspace', params: { path: '/ws/b' } });
      transport.emitLine({ id: req.id, result: { recentWorkspaces: [{ path: '/ws/b', lastOpenedAt: 'now' }] } });
      await waitFor(() => expect(useAppStore.getState().activeTabKey).toBe(id));
      expect(useAppStore.getState().workspacePath).toBe('/ws/b');
    });
  });
});

describe('RunTabStrip on a narrow screen', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    seed([], null);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    settlePendingWorkspaceSwitch(false);
    useAppStore.setState({ tabs: [], activeTabKey: null, drafts: {}, jobs: {}, filesDirty: false, workspacePath: null });
  });

  it('is one row with a menu button for the active tab and an open-tab count, not a tab list', () => {
    seed([tab('r1'), tab('r2')], 'r2');
    useAppStore.setState({ jobs: { j: job('j', { runId: 'r2' }) } });
    renderStrip();
    expect(screen.queryByRole('tablist')).toBeNull();
    const strip = screen.getByTestId('run-tab-strip-narrow');
    expect(within(strip).getByRole('button', { name: /r2/ })).toBeInTheDocument();
    expect(within(strip).getByLabelText('2 open tabs')).toBeInTheDocument();
  });

  it('reads Runs when the list is showing', () => {
    renderStrip();
    expect(within(screen.getByTestId('run-tab-strip-narrow')).getByRole('button', { name: 'Runs' })).toBeInTheDocument();
  });

  it('lists every open tab, drafts included, and picking one activates it', async () => {
    seed([tab('r1'), { kind: 'draft', key: 'd1' } as never], null);
    renderStrip();
    fireEvent.click(screen.getByRole('button', { name: 'Runs' }));
    expect(await screen.findByRole('menuitem', { name: 'All runs' })).toBeInTheDocument();
    expect(screen.getByRole('menuitem', { name: /^r1/ })).toBeInTheDocument();
    expect(screen.getByRole('menuitem', { name: /^New run/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('menuitem', { name: /^r1/ }));
    await waitFor(() => expect(useAppStore.getState().activeTabKey).toBe('r1'));
  });

  it('closes a tab from the menu', async () => {
    seed([tab('r1'), tab('r2')], 'r1');
    renderStrip();
    fireEvent.click(screen.getByRole('button', { name: /r1/ }));
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Close r1' }));
    expect(useAppStore.getState().tabs.map(t => t.key)).toEqual(['r2']);
  });

  it('shows the runs list from the "All runs" entry', async () => {
    seed([tab('r1')], 'r1');
    renderStrip();
    fireEvent.click(screen.getByRole('button', { name: /r1/ }));
    fireEvent.click(await screen.findByRole('menuitem', { name: 'All runs' }));
    expect(useAppStore.getState().activeTabKey).toBeNull();
  });
});
