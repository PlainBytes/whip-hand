import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { TerminalPanel, type TerminalPanelHandle } from './TerminalPanel.tsx';
import { AgentClient } from '../agent/client.ts';
import { MockTransport } from '../agent/transport.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { useAppStore, type JobState } from '../state/store.ts';
import { encodeToBase64 } from '../lib/base64.ts';
import { createTerminal, type TerminalHandle } from './xterm-runtime.ts';
import { EMPTY_APP_STATE } from '../test/app-state.ts';

/** A full JobState with sane defaults, for tests that need to seed the store's job shape directly (e.g. an already-trimmed ptyDataBuffer) rather than build it up through reducer calls. */
function baseJob(jobId: string, overrides: Partial<JobState> = {}): JobState {
  return {
    jobId,
    finished: false,
    stepOrder: [],
    steps: {},
    currentExecution: {},
    events: [],
    logTail: [], logRows: [], activityTail: [], hasNarrated: false,
    ptyActive: true,
    ptyDataBuffer: [],
    ptyDataBaseIndex: 0,
    ptyDataTrimmed: false,
    ptyExited: false,
    ...overrides,
  };
}

vi.mock('./xterm-runtime.ts', () => ({
  createTerminal: vi.fn(),
  terminalTheme: vi.fn((dark: boolean) => ({ background: dark ? 'dark' : 'light' })),
  TERMINAL_BACKGROUND: 'var(--surface-sunken)',
}));

/**
 * Fake xterm Terminal/FitAddon: TerminalPanel talks to xterm-runtime.ts only
 * through the shape asserted here, so this stands in for the whole library —
 * jsdom can't do the real canvas rendering xterm needs (see xterm-runtime.ts).
 */
function makeFakeHandle() {
  let dataCb: ((data: string) => void) | undefined;
  let keyCb: ((event: KeyboardEvent) => boolean) | undefined;
  let cols = 80;
  let rows = 24;
  const term = {
    get cols() { return cols; },
    get rows() { return rows; },
    options: {} as { disableStdin?: boolean; windowsPty?: { backend: 'conpty'; buildNumber: number }; theme?: unknown },
    open: vi.fn(),
    onData: vi.fn((cb: (data: string) => void) => {
      dataCb = cb;
      return { dispose: vi.fn() };
    }),
    attachCustomKeyEventHandler: vi.fn((cb: (event: KeyboardEvent) => boolean) => {
      keyCb = cb;
    }),
    resize: vi.fn((c: number, r: number) => {
      cols = c;
      rows = r;
    }),
    write: vi.fn(),
    focus: vi.fn(),
    dispose: vi.fn(),
  };
  const fitAddon = {
    fit: vi.fn(() => {
      cols = 100;
      rows = 30;
    }),
  };
  return {
    term,
    fitAddon,
    emitData: (data: string) => dataCb?.(data),
    /** Fires a synthetic key event through the registered custom handler; returns what xterm would see (false = xterm skips it). */
    emitKey: (type: 'keydown' | 'keypress' | 'keyup', init: KeyboardEventInit) =>
      keyCb!(new KeyboardEvent(type, { key: 'Enter', ...init })),
  };
}

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  callback: ResizeObserverCallback;
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    FakeResizeObserver.instances.push(this);
  }
}

function renderPanel(jobId: string, onResize = vi.fn()) {
  const transport = new MockTransport();
  const client = new AgentClient(transport);
  const result = render(
    <AgentClientProvider client={client}>
      <TerminalPanel jobId={jobId} onResize={onResize} />
    </AgentClientProvider>,
  );
  // jsdom reports every element as 0x0, which is exactly the shape the panel
  // now treats as "hidden". Give the container a realistic box so the resize
  // tests exercise the visible path; the hidden case sets it back to zero.
  const container = result.getByTestId('terminal-container');
  Object.defineProperty(container, 'clientWidth', { value: 800, configurable: true });
  Object.defineProperty(container, 'clientHeight', { value: 600, configurable: true });
  return { transport, client, onResize, unmount: result.unmount, container };
}

function renderSized(jobId: string, props: { sizing: 'fit' | 'follow'; cols?: number; rows?: number }, onResize = vi.fn()) {
  const transport = new MockTransport();
  const client = new AgentClient(transport);
  const tree = (p: typeof props) => (
    <AgentClientProvider client={client}>
      <TerminalPanel jobId={jobId} onResize={onResize} {...p} />
    </AgentClientProvider>
  );
  const result = render(tree(props));
  const container = result.getByTestId('terminal-container');
  Object.defineProperty(container, 'clientWidth', { value: 800, configurable: true });
  Object.defineProperty(container, 'clientHeight', { value: 600, configurable: true });
  return { transport, onResize, rerender: (p: typeof props) => result.rerender(tree(p)), container };
}

describe('TerminalPanel', () => {
  let handle: ReturnType<typeof makeFakeHandle>;

  beforeEach(() => {
    handle = makeFakeHandle();
    // The fake only implements the slice of Terminal/FitAddon TerminalPanel
    // actually uses (see makeFakeHandle above) — not the full xterm.js
    // surface, hence the cast.
    vi.mocked(createTerminal).mockReturnValue(handle as unknown as TerminalHandle);
    FakeResizeObserver.instances = [];
    vi.stubGlobal('ResizeObserver', FakeResizeObserver);
    useAppStore.setState({ jobs: {}, agentWindowsPty: undefined });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
    useAppStore.setState({ jobs: {} });
  });

  it('sets, updates and clears term.options.windowsPty from the store', () => {
    const conpty = { backend: 'conpty', buildNumber: 26100 } as const;
    renderPanel('job-w');
    expect(handle.term.options.windowsPty).toBeUndefined();

    act(() => useAppStore.getState().setAgentWindowsPty(conpty));
    expect(handle.term.options.windowsPty).toEqual(conpty);

    act(() => useAppStore.getState().setAgentWindowsPty({ backend: 'conpty', buildNumber: 19045 }));
    expect(handle.term.options.windowsPty).toEqual({ backend: 'conpty', buildNumber: 19045 });

    act(() => useAppStore.getState().setAgentWindowsPty(undefined));
    expect(handle.term.options.windowsPty).toBeUndefined();
  });

  it('carries a hello windowsPty from the agent into the terminal option, and clears it on a later hello without one', async () => {
    const { transport } = renderPanel('job-w3');
    await act(async () => {}); // connect() fires the hello
    const send = (id: number, result: object) => act(async () => transport.emitLine({ id, result }));
    const req = transport.sentRequest(0);
    await send(req.id, { version: '0.1.0', protocolVersion: 1, windowsPty: { backend: 'conpty', buildNumber: 26100 } });
    expect(handle.term.options.windowsPty).toEqual({ backend: 'conpty', buildNumber: 26100 });
    act(() => useAppStore.getState().setAgentWindowsPty(undefined));
    expect(handle.term.options.windowsPty).toBeUndefined();
  });

  it('applies a windowsPty already in the store when the panel mounts', () => {
    const conpty = { backend: 'conpty', buildNumber: 26100 } as const;
    useAppStore.setState({ agentWindowsPty: conpty });
    renderPanel('job-w2');
    expect(handle.term.options.windowsPty).toEqual(conpty);
  });

  it('mounts the terminal into the container and disposes it on unmount', () => {
    const { unmount } = renderPanel('job-1');
    expect(handle.term.open).toHaveBeenCalledTimes(1);
    unmount();
    expect(handle.term.dispose).toHaveBeenCalledTimes(1);
  });

  // addon-fit sizes xterm from the computed (border-box) size of the element
  // xterm opens into, so any padding there makes the fit overflow the box.
  it('opens xterm into an unpadded container and keeps the padding on a frame around it', () => {
    const { container } = renderPanel('job-pad');
    expect(handle.term.open).toHaveBeenCalledWith(container);
    expect(container).toBe(screen.getByTestId('terminal-container'));
    expect(container.style.padding).toBe('');
    expect(container.style.paddingTop).toBe('');
    expect(container.style.paddingRight).toBe('');
    expect(container.style.paddingBottom).toBe('');
    expect(container.style.paddingLeft).toBe('');
    expect(container.style.height).toBe('100%');

    const frame = screen.getByTestId('terminal-frame');
    expect(container.parentElement).toBe(frame);
    expect(frame.style.padding).toBe('8px');
    expect(frame.style.boxSizing).toBe('border-box');
    expect(frame.style.height).toBe('100%');
    expect(frame.parentElement).toBe(screen.getByTestId('terminal-scroller'));
  });

  it('lets the frame grow with xterm in follow mode and keeps fit mode at the box width', () => {
    const { rerender } = renderSized('job-follow', { sizing: 'follow', cols: 200, rows: 40 });
    const scroller = screen.getByTestId('terminal-scroller');
    const frame = screen.getByTestId('terminal-frame');
    const container = screen.getByTestId('terminal-container');
    expect(scroller.style.overflowX).toBe('auto');
    expect(frame.style.width).toBe('max-content');
    expect(frame.style.minWidth).toBe('100%');
    expect(container.style.width).toBe('max-content');
    expect(container.style.padding).toBe('');

    rerender({ sizing: 'fit' });
    expect(scroller.style.overflowX).toBe('hidden');
    expect(frame.style.width).toBe('');
    expect(container.style.width).toBe('');
    expect(container.style.padding).toBe('');
  });

  it('focuses the terminal through its ref handle', () => {
    const ref = createRef<TerminalPanelHandle>();
    render(
      <AgentClientProvider client={new AgentClient(new MockTransport())}>
        <TerminalPanel ref={ref} jobId="job-1" onResize={vi.fn()} />
      </AgentClientProvider>,
    );
    ref.current?.focus();
    expect(handle.term.focus).toHaveBeenCalledTimes(1);
  });

  it('sends ptyInput with correctly base64-encoded (unicode-safe) data on term.onData', async () => {
    const { transport } = renderPanel('job-2');

    act(() => handle.emitData('héllo→🚀'));

    const sent = transport.sent.map(line => JSON.parse(line) as { method: string; params: unknown });
    const req = sent.find(r => r.method === 'ptyInput');
    expect(req?.params).toEqual({ jobId: 'job-2', data: encodeToBase64('héllo→🚀') });
  });

  describe('Shift+Enter inserts a newline instead of submitting', () => {
    const ptyInputs = (transport: MockTransport) =>
      transport.sent
        .map(line => JSON.parse(line) as { method: string; params: unknown })
        .filter(r => r.method === 'ptyInput');

    it('sends ESC CR once on keydown and tells xterm to skip the event', () => {
      const { transport } = renderPanel('job-nl');

      let result: boolean | undefined;
      act(() => {
        result = handle.emitKey('keydown', { shiftKey: true });
      });

      expect(result).toBe(false);
      expect(ptyInputs(transport)).toHaveLength(1);
      expect(ptyInputs(transport)[0].params).toEqual({ jobId: 'job-nl', data: encodeToBase64('\x1b\r') });
    });

    it('swallows keypress and keyup without sending anything, so xterm sends no CR of its own', () => {
      const { transport } = renderPanel('job-nl-up');

      expect(handle.emitKey('keypress', { shiftKey: true })).toBe(false);
      expect(handle.emitKey('keyup', { shiftKey: true })).toBe(false);

      expect(ptyInputs(transport)).toHaveLength(0);
    });

    it.each([
      ['plain Enter', {}],
      ['Alt+Enter', { altKey: true }],
      ['Alt+Shift+Enter', { altKey: true, shiftKey: true }],
      ['Ctrl+Shift+Enter', { ctrlKey: true, shiftKey: true }],
      ['Meta+Shift+Enter', { metaKey: true, shiftKey: true }],
      ['Shift+Enter during IME composition', { shiftKey: true, isComposing: true }],
      ['Shift+A', { key: 'A', shiftKey: true }],
    ])('leaves %s to xterm and sends nothing itself', (_name, init) => {
      const { transport } = renderPanel('job-nl-other');

      expect(handle.emitKey('keydown', init)).toBe(true);

      expect(ptyInputs(transport)).toHaveLength(0);
    });

    it('sends nothing once the PTY has exited (disableStdin), but still swallows the key', () => {
      useAppStore.getState().applyPtyStarted({ jobId: 'job-nl-exit', stepId: 'triage', cols: 80, rows: 24 });
      const { transport } = renderPanel('job-nl-exit');
      act(() => {
        useAppStore.getState().applyPtyExit({ jobId: 'job-nl-exit', exitCode: 0 });
      });
      expect(handle.term.options.disableStdin).toBe(true);

      expect(handle.emitKey('keydown', { shiftKey: true })).toBe(false);

      expect(ptyInputs(transport)).toHaveLength(0);
    });
  });

  describe('Ctrl+Tab passes through to the tab shortcuts', () => {
    const ptyInputs = (transport: MockTransport) =>
      transport.sent
        .map(line => JSON.parse(line) as { method: string; params: unknown })
        .filter(r => r.method === 'ptyInput');

    it.each([
      ['Ctrl+Tab', { ctrlKey: true }],
      ['Ctrl+Shift+Tab', { ctrlKey: true, shiftKey: true }],
    ])('tells xterm to skip %s on every event type and sends nothing to the pty', (_name, init) => {
      const { transport } = renderPanel('job-ctab');
      for (const type of ['keydown', 'keypress', 'keyup'] as const) {
        expect(handle.emitKey(type, { key: 'Tab', code: 'Tab', ...init })).toBe(false);
      }
      expect(ptyInputs(transport)).toHaveLength(0);
    });

    it.each([
      ['Tab', {}],
      ['Shift+Tab', { shiftKey: true }],
      ['Alt+Tab', { altKey: true }],
    ])('leaves %s to xterm', (_name, init) => {
      renderPanel('job-tab');
      expect(handle.emitKey('keydown', { key: 'Tab', code: 'Tab', ...init })).toBe(true);
    });
  });

  describe('with keybinding overrides in app-state', () => {
    afterEach(() => useAppStore.setState({ appState: null }));

    it('passes the new chord of an allowInTerminal action through, and the old one no longer', () => {
      useAppStore.setState({ appState: { ...EMPTY_APP_STATE, keybindings: { 'tabs.nextInWorkspace': 'Ctrl+KeyJ' } } });
      renderPanel('job-rebound');
      for (const type of ['keydown', 'keypress', 'keyup'] as const) {
        expect(handle.emitKey(type, { key: 'j', code: 'KeyJ', ctrlKey: true })).toBe(false);
      }
      expect(handle.emitKey('keydown', { key: 'Tab', code: 'Tab', ctrlKey: true })).toBe(true);
    });

    it('follows a rebind made after the terminal mounted', () => {
      useAppStore.setState({ appState: { ...EMPTY_APP_STATE } });
      renderPanel('job-live');
      expect(handle.emitKey('keydown', { key: 'j', code: 'KeyJ', ctrlKey: true })).toBe(true);
      act(() => useAppStore.getState().patchAppState({ keybindings: { 'tabs.nextInWorkspace': 'Ctrl+KeyJ' } }));
      expect(handle.emitKey('keydown', { key: 'j', code: 'KeyJ', ctrlKey: true })).toBe(false);
      expect(handle.emitKey('keydown', { key: 'Tab', code: 'Tab', ctrlKey: true })).toBe(true);
    });
  });

  it('replays buffered ptyData already in the store on mount, in order, decoded to bytes', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'job-3', stepId: 'triage', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyData({ jobId: 'job-3', data: encodeToBase64('hello ') });
    useAppStore.getState().applyPtyData({ jobId: 'job-3', data: encodeToBase64('world') });

    renderPanel('job-3');

    const writes = handle.term.write.mock.calls.map(call => Array.from(call[0] as Uint8Array));
    expect(writes[0]).toEqual(Array.from(new TextEncoder().encode('hello ')));
    expect(writes[1]).toEqual(Array.from(new TextEncoder().encode('world')));
  });

  describe('a large backlog', () => {
    // ~200k base64 chars each: two fit in a 256k replay slice's budget check.
    const chunkText = (n: number) => `${n}`.repeat(150_000);
    /** Everything written, as text, minus the empty writes that only carry a callback. */
    const decodedWrites = () => handle.term.write.mock.calls
      .filter(call => call[0] !== '')
      .map(call => (call[0] instanceof Uint8Array ? new TextDecoder().decode(call[0]) : String(call[0])));
    /** The continuation the pump parked on: the last write('') with a callback. */
    const continuation = () => {
      const call = handle.term.write.mock.calls.findLast(c => c[0] === '' && typeof c[1] === 'function');
      return call?.[1] as (() => void) | undefined;
    };

    /** Runs each slice's continuation as xterm would, until the pump is done. */
    function drain() {
      let ran = -1;
      for (;;) {
        const calls = handle.term.write.mock.calls;
        const index = calls.findLastIndex(c => c[0] === '' && typeof c[1] === 'function');
        if (index <= ran) return;
        ran = index;
        act(() => (calls[index][1] as () => void)());
      }
    }

    function seed(jobId: string, count: number) {
      useAppStore.getState().applyPtyStarted({ jobId, stepId: 's', cols: 80, rows: 24 });
      for (let n = 1; n <= count; n += 1) {
        useAppStore.getState().applyPtyData({ jobId, data: encodeToBase64(chunkText(n)) });
      }
    }

    it('replays in slices, each started from the previous slice\'s write callback', () => {
      seed('job-big', 4);
      renderPanel('job-big');

      expect(decodedWrites()).toEqual([chunkText(1), chunkText(2)]);
      act(() => continuation()!());
      expect(decodedWrites()).toEqual([chunkText(1), chunkText(2), chunkText(3), chunkText(4)]);
    });

    it('takes a trim that lands between slices: a marker, then only what is left', () => {
      seed('job-trim', 4);
      renderPanel('job-trim');
      const next = continuation()!;
      // Pushes the buffer past its ~2M-char budget, so chunks 3 and 4 — not
      // yet written — are trimmed away before the next slice runs.
      act(() => {
        for (let n = 5; n <= 13; n += 1) {
          useAppStore.getState().applyPtyData({ jobId: 'job-trim', data: encodeToBase64(chunkText(n)) });
        }
      });
      expect(decodedWrites()).toHaveLength(2); // still waiting on the slice callback
      act(() => next());
      drain();
      const written = decodedWrites();
      expect(written.slice(0, 2)).toEqual([chunkText(1), chunkText(2)]);
      expect(written).not.toContain(chunkText(3));
      expect(written).toContain('\x1b[2m[earlier output truncated]\x1b[0m\r\n');
      expect(written.at(-1)).toBe(chunkText(13));
      // Each surviving chunk exactly once, in order.
      const ids = written.filter(w => !w.includes('truncated')).map(w => Number(w.slice(0, w.length / 150_000)));
      expect(ids).toEqual([...new Set(ids)].sort((a, b) => a - b));
    });

    it('stops when the panel unmounts mid-replay', () => {
      seed('job-gone', 4);
      const { unmount } = renderPanel('job-gone');
      const next = continuation()!;
      unmount();
      next();
      expect(decodedWrites()).toEqual([chunkText(1), chunkText(2)]);
    });
  });

  it('writes newly arriving ptyData live, after already-replayed chunks', () => {
    renderPanel('job-4');
    useAppStore.getState().applyPtyStarted({ jobId: 'job-4', stepId: 'triage', cols: 80, rows: 24 });

    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-4', data: encodeToBase64('a') });
    });
    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-4', data: encodeToBase64('b') });
    });

    const writes = handle.term.write.mock.calls.map(call => Array.from(call[0] as Uint8Array));
    expect(writes[0]).toEqual(Array.from(new TextEncoder().encode('a')));
    expect(writes[1]).toEqual(Array.from(new TextEncoder().encode('b')));
  });

  it('replays the remaining buffer plus a truncation marker when mounting onto an already-trimmed session', () => {
    useAppStore.setState({
      jobs: {
        'job-trim-mount': baseJob('job-trim-mount', {
          ptyDataBuffer: [encodeToBase64('mid'), encodeToBase64('end')],
          ptyDataBaseIndex: 3, // chunks 0, 1, 2 were trimmed from the front before this panel ever mounted
          ptyDataTrimmed: true,
        }),
      },
    });

    renderPanel('job-trim-mount');

    const writes = handle.term.write.mock.calls;
    expect(writes).toHaveLength(3);
    expect(String(writes[0][0])).toMatch(/earlier output truncated/i);
    expect(Array.from(writes[1][0] as Uint8Array)).toEqual(Array.from(new TextEncoder().encode('mid')));
    expect(Array.from(writes[2][0] as Uint8Array)).toEqual(Array.from(new TextEncoder().encode('end')));
  });

  it('keeps live writes correct across a trim that happens while mounted — no duplicate write, no marker for an in-session trim', () => {
    renderPanel('job-10');
    useAppStore.getState().applyPtyStarted({ jobId: 'job-10', stepId: 'triage', cols: 80, rows: 24 });

    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-10', data: encodeToBase64('c0') });
    });
    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-10', data: encodeToBase64('c1') });
    });
    expect(handle.term.write).toHaveBeenCalledTimes(2);

    // Simulate the store trimming c0 out from under the still-mounted panel,
    // the way a real trim (store.ts's capPtyDataBuffer) would once the
    // buffer's total size exceeds its cap.
    act(() => {
      useAppStore.setState(state => ({
        jobs: {
          ...state.jobs,
          'job-10': { ...state.jobs['job-10'], ptyDataBuffer: [encodeToBase64('c1')], ptyDataBaseIndex: 1, ptyDataTrimmed: true },
        },
      }));
    });
    // No re-write of c1, and no truncation marker — this instance already
    // wrote c0/c1 to the terminal's own scrollback before the trim.
    expect(handle.term.write).toHaveBeenCalledTimes(2);

    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-10', data: encodeToBase64('c2') });
    });

    expect(handle.term.write).toHaveBeenCalledTimes(3);
    expect(Array.from(handle.term.write.mock.calls[2][0] as Uint8Array)).toEqual(Array.from(new TextEncoder().encode('c2')));
  });

  it('shows the truncated marker (and continues correctly) when a batched update trims chunks this panel never got a turn to write', () => {
    // Regression for: the transport can dispatch many lines
    // synchronously within one task, and React batches them
    // into a single render/effect pass — so a trim can jump straight past
    // chunks the panel never individually caught up on, not just chunks
    // trimmed before it ever mounted.
    renderPanel('job-11');
    useAppStore.getState().applyPtyStarted({ jobId: 'job-11', stepId: 'triage', cols: 80, rows: 24 });

    // Each chunk's raw text is 600,000 ASCII chars, which base64-encodes to
    // exactly 800,000 chars (600,000 is a multiple of 3, so no padding) —
    // against store.ts's 2,000,000-char (of base64 text) cap: two chunks fit
    // (1,600,000), a third pushes the total to 2,400,000 and trims 'a' back
    // out to 1,600,000, before this already-mounted panel ever wrote it.
    const rawChunk = (id: string) => id.repeat(600_000);
    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-11', data: encodeToBase64(rawChunk('a')) });
      useAppStore.getState().applyPtyData({ jobId: 'job-11', data: encodeToBase64(rawChunk('b')) });
      useAppStore.getState().applyPtyData({ jobId: 'job-11', data: encodeToBase64(rawChunk('c')) });
    });

    // Each 800k chunk is over a replay slice, so 'c' waits on the slice
    // callback after 'b' — the empty write that carries it.
    const writes = handle.term.write.mock.calls;
    expect(writes).toHaveLength(3); // marker + 'b' + the slice continuation — 'a' was trimmed before this panel wrote it
    expect(String(writes[0][0])).toMatch(/earlier output truncated/i);
    // Decode back to a string for comparison rather than a deep-equal over
    // 600,000-element byte arrays, which is needlessly slow for what's just a
    // content check.
    expect(new TextDecoder().decode(writes[1][0] as Uint8Array)).toBe(rawChunk('b'));
    expect(writes[2][0]).toBe('');
    act(() => (writes[2][1] as () => void)());
    expect(new TextDecoder().decode(writes[3][0] as Uint8Array)).toBe(rawChunk('c'));

    // A subsequent chunk continues normally, without repeating the marker.
    act(() => {
      useAppStore.getState().applyPtyData({ jobId: 'job-11', data: encodeToBase64('d') });
    });

    expect(handle.term.write).toHaveBeenCalledTimes(5);
    expect(Array.from(handle.term.write.mock.calls[4][0] as Uint8Array)).toEqual(Array.from(new TextEncoder().encode('d')));
  });

  it('goes read-only and writes an exit line when the store reports ptyExit', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'job-5', stepId: 'triage', cols: 80, rows: 24 });
    renderPanel('job-5');

    act(() => {
      useAppStore.getState().applyPtyExit({ jobId: 'job-5', exitCode: 0 });
    });

    // Said once, in the terminal's own voice, on the channel the session's
    // output arrived on — not also as a Fluent <Text> under the box.
    expect(handle.term.options.disableStdin).toBe(true);
    expect(handle.term.write).toHaveBeenCalled();
    const lastWrite = handle.term.write.mock.calls.at(-1)?.[0] as string;
    expect(String(lastWrite)).toMatch(/session ended/i);
    expect(screen.queryByText(/session ended/i)).not.toBeInTheDocument();
  });

  it('reports a nonzero exit code, which points at a session that died on its own', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'job-exit', stepId: 'plan', cols: 80, rows: 24 });
    renderPanel('job-exit');

    act(() => {
      useAppStore.getState().applyPtyExit({ jobId: 'job-exit', exitCode: 3, reason: 'exit' });
    });

    // The exit code goes into the buffer line; "read-only" is not prose to
    // assert on but a property of the terminal, so assert the property.
    expect(String(handle.term.write.mock.calls.at(-1)?.[0])).toMatch(/\(exit 3\)/);
    expect(handle.term.options.disableStdin).toBe(true);
  });

  it('says what happens next, not "exit 0", when whiphand closed the session itself', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'job-ended', stepId: 'plan', cols: 80, rows: 24 });
    renderPanel('job-ended');

    act(() => {
      useAppStore.getState().applyPtyExit({ jobId: 'job-ended', exitCode: 0, reason: 'ended' });
    });

    // A session whiphand closed on purpose always exits 0; reporting
    // that code would read like a crash, so the line reports no code at all.
    // What happens *next* is the step's business, not the terminal's: the page
    // says "generating artifact" for as long as the harvest runs.
    const lastWrite = String(handle.term.write.mock.calls.at(-1)?.[0]);
    expect(lastWrite).toMatch(/session ended/i);
    expect(lastWrite).not.toMatch(/exit/);
    expect(screen.queryByText(/exit 0/)).not.toBeInTheDocument();
  });

  it('sends an initial resize right after the first fit, then debounces subsequent container resizes ~100ms', () => {
    vi.useFakeTimers();
    const { onResize } = renderPanel('job-6');

    expect(onResize).toHaveBeenCalledTimes(1);
    expect(onResize).toHaveBeenCalledWith(100, 30);

    const observer = FakeResizeObserver.instances.at(-1);
    expect(observer).toBeDefined();

    // Two rapid-fire resize notifications should coalesce into a single debounced call.
    act(() => observer!.callback([], observer as unknown as ResizeObserver));
    act(() => observer!.callback([], observer as unknown as ResizeObserver));
    expect(onResize).toHaveBeenCalledTimes(1); // still just the initial call — debounce pending

    act(() => vi.advanceTimersByTime(99));
    expect(onResize).toHaveBeenCalledTimes(1);

    act(() => vi.advanceTimersByTime(1));
    expect(onResize).toHaveBeenCalledTimes(2);
    expect(onResize).toHaveBeenLastCalledWith(100, 30);
  });

  it('clears a pending debounced resize timer on unmount (no leaked timer fires after unmount)', () => {
    vi.useFakeTimers();
    const { unmount, onResize } = renderPanel('job-7');
    onResize.mockClear();

    const observer = FakeResizeObserver.instances.at(-1)!;
    act(() => observer.callback([], observer as unknown as ResizeObserver));
    unmount();

    act(() => vi.advanceTimersByTime(200));
    expect(onResize).not.toHaveBeenCalled();
    expect(observer.disconnect).toHaveBeenCalledTimes(1);
  });

  it('does not report a size while its container is hidden (zero-sized)', () => {
    vi.useFakeTimers();
    const { onResize, container } = renderPanel('job-fit');
    // The mount-time fit already reported once; watch only what a
    // display:none-shaped resize does after that.
    onResize.mockClear();
    handle.fitAddon.fit.mockClear();

    Object.defineProperty(container, 'clientWidth', { value: 0, configurable: true });
    Object.defineProperty(container, 'clientHeight', { value: 0, configurable: true });

    const observer = FakeResizeObserver.instances.at(-1)!;
    act(() => observer.callback([], observer as unknown as ResizeObserver));
    act(() => vi.advanceTimersByTime(200));

    expect(handle.fitAddon.fit).not.toHaveBeenCalled();
    expect(onResize).not.toHaveBeenCalled();
  });

  it('replays a scrollback snapshot applied WHILE mounted, without rewriting what it already drew', () => {
    // The mid-run attach race: the socket delivers live chunks into the store
    // first, then getJobScrollback answers with the earlier history. The panel
    // is already mounted and has already drawn the live chunks.
    const handle = makeFakeHandle();
    vi.mocked(createTerminal).mockReturnValue(handle as unknown as TerminalHandle);

    useAppStore.setState({
      jobs: {
        j1: baseJob('j1', {
          ptyStepId: 's1',
          ptyDataBuffer: [encodeToBase64('<<LIVE4>>'), encodeToBase64('<<LIVE5>>')],
          ptyDataBaseIndex: 3,
          ptyDataTrimmed: true,
        }),
      },
    });
    renderPanel('j1');

    const drawnFirst = handle.term.write.mock.calls.length;
    expect(drawnFirst).toBeGreaterThan(0);

    act(() => {
      useAppStore.getState().applyScrollbackSnapshot('j1', {
        pty: {
          stepId: 's1', cols: 80, rows: 24, baseIndex: 0, trimmed: false,
          chunks: [encodeToBase64('<<OLD1>>'), encodeToBase64('<<OLD2>>'), encodeToBase64('<<OLD3>>')],
          exited: false,
        },
        logs: { baseIndex: 0, trimmed: false, lines: [] },
      });
    });

    const decoded = handle.term.write.mock.calls
      .map(([arg]) => (typeof arg === 'string' ? arg : new TextDecoder().decode(arg as Uint8Array)))
      .join('');

    // Distinctive tokens, so the marker text cannot be miscounted as payload.
    // The live chunks were already on screen and must not be drawn twice.
    expect(decoded.split('<<LIVE4>>').length - 1).toBe(1);
    expect(decoded.split('<<LIVE5>>').length - 1).toBe(1);
    // The earlier history is not re-drawn either: the panel had already
    // advanced past those absolute positions, and the terminal has no way to
    // insert text above what is already rendered.
    expect(decoded).not.toContain('<<OLD1>>');
    // The panel's marker is driven by baseIndex, and the merge lowered it to 0,
    // so no further truncation notice is added on top of the one already shown.
    expect(decoded.match(/earlier output truncated/g)?.length ?? 0).toBeLessThanOrEqual(1);
  });
  describe('follow sizing (narrow screens)', () => {
    it('sizes xterm to the pty and never fits or reports, across mount, resizes and prop changes', () => {
      vi.useFakeTimers();
      const { onResize, rerender, transport } = renderSized('job-f1', { sizing: 'follow', cols: 120, rows: 40 });
      expect(handle.term.resize).toHaveBeenCalledWith(120, 40);

      act(() => {
        FakeResizeObserver.instances[0].callback([], FakeResizeObserver.instances[0] as unknown as ResizeObserver);
        vi.advanceTimersByTime(500);
      });
      rerender({ sizing: 'follow', cols: 132, rows: 50 });
      expect(handle.term.resize).toHaveBeenLastCalledWith(132, 50);
      act(() => {
        FakeResizeObserver.instances[0].callback([], FakeResizeObserver.instances[0] as unknown as ResizeObserver);
        vi.advanceTimersByTime(500);
      });

      expect(handle.fitAddon.fit).not.toHaveBeenCalled();
      expect(onResize).not.toHaveBeenCalled();
      expect(transport.sent.some(l => JSON.parse(l).method === 'ptyResize')).toBe(false);
    });

    it('keeps the default size, unreported, when the pty size is unknown', () => {
      const { onResize } = renderSized('job-f2', { sizing: 'follow' });
      expect(handle.term.resize).not.toHaveBeenCalled();
      expect(handle.fitAddon.fit).not.toHaveBeenCalled();
      expect(onResize).not.toHaveBeenCalled();
    });

    it('fit -> follow -> fit reports once, on the way back, on the same terminal', () => {
      const created = vi.mocked(createTerminal).mock.calls.length;
      const { onResize, rerender } = renderSized('job-f3', { sizing: 'fit', cols: 90, rows: 30 });
      expect(onResize).toHaveBeenCalledTimes(1);
      onResize.mockClear();

      rerender({ sizing: 'follow', cols: 90, rows: 30 });
      expect(handle.term.resize).toHaveBeenCalledWith(90, 30);
      expect(onResize).not.toHaveBeenCalled();

      handle.fitAddon.fit.mockClear();
      rerender({ sizing: 'fit', cols: 90, rows: 30 });
      expect(handle.fitAddon.fit).toHaveBeenCalledTimes(1);
      expect(onResize).toHaveBeenCalledTimes(1);
      expect(vi.mocked(createTerminal).mock.calls.length - created).toBe(1);
      expect(handle.term.dispose).not.toHaveBeenCalled();
    });

    it('still sends typed input and Shift+Enter', () => {
      const { transport } = renderSized('job-f4', { sizing: 'follow', cols: 80, rows: 24 });
      act(() => handle.emitData('ls'));
      act(() => { handle.emitKey('keydown', { shiftKey: true }); });
      const inputs = transport.sent.map(l => JSON.parse(l) as { method: string; params: { data: string } }).filter(r => r.method === 'ptyInput');
      expect(inputs.map(r => r.params.data)).toEqual([encodeToBase64('ls'), encodeToBase64('\x1b\r')]);
    });

    describe('a ptyResized notification', () => {
      /** The panel as RunDetailPage wires it: size from the store, fed by the agent's notifications. */
      function renderFromStore(jobId: string, sizing: 'fit' | 'follow') {
        const transport = new MockTransport();
        const client = new AgentClient(transport);
        const onResize = vi.fn();
        function Wired() {
          const job = useAppStore(state => state.jobs[jobId]);
          return <TerminalPanel jobId={jobId} onResize={onResize} cols={job?.ptyCols} rows={job?.ptyRows} sizing={sizing} />;
        }
        const result = render(<AgentClientProvider client={client}><Wired /></AgentClientProvider>);
        act(() => transport.emitLine({ method: 'ptyStarted', params: { jobId, stepId: 's1', cols: 80, rows: 24 } }));
        const container = result.getByTestId('terminal-container');
        Object.defineProperty(container, 'clientWidth', { value: 800, configurable: true });
        Object.defineProperty(container, 'clientHeight', { value: 600, configurable: true });
        return { transport, onResize };
      }

      it('resizes a follower to the new size, and it sends nothing back', () => {
        const { transport, onResize } = renderFromStore('job-r1', 'follow');
        expect([handle.term.cols, handle.term.rows]).toEqual([80, 24]);

        act(() => transport.emitLine({ method: 'ptyResized', params: { jobId: 'job-r1', cols: 160, rows: 45 } }));

        expect(handle.term.resize).toHaveBeenLastCalledWith(160, 45);
        expect(handle.term.cols).toBe(160);
        expect(handle.term.rows).toBe(45);
        expect(onResize).not.toHaveBeenCalled();
        expect(transport.sent.some(l => JSON.parse(l).method === 'ptyResize')).toBe(false);
      });

      it('leaves a fit panel alone: no resize, no fit, no report', () => {
        const { transport, onResize } = renderFromStore('job-r2', 'fit');
        const fits = handle.fitAddon.fit.mock.calls.length;
        const reports = onResize.mock.calls.length;
        handle.term.resize.mockClear();

        act(() => transport.emitLine({ method: 'ptyResized', params: { jobId: 'job-r2', cols: 160, rows: 45 } }));

        expect(useAppStore.getState().jobs['job-r2']).toMatchObject({ ptyCols: 160, ptyRows: 45 });
        expect(handle.term.resize).not.toHaveBeenCalled();
        expect(handle.fitAddon.fit.mock.calls.length).toBe(fits);
        expect(onResize.mock.calls.length).toBe(reports);
        expect(transport.sent.some(l => JSON.parse(l).method === 'ptyResize')).toBe(false);
      });
    });

    it('scrolls sideways inside the panel', () => {
      renderSized('job-f5', { sizing: 'follow', cols: 80, rows: 24 });
      expect(screen.getByTestId('terminal-scroller')).toHaveStyle({ overflowX: 'auto' });
    });
  });
});
