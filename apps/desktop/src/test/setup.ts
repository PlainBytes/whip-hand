import { afterEach, beforeEach } from 'vitest';
import { cleanup, configure } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { format } from 'node:util';

// findBy*/waitFor give up after 1000 ms by default, which a full-suite run on a
// busy machine can exceed (a lazy page's first import, say). Kept under the
// 5000 ms test timeout so a real miss still reports what it was looking for.
configure({ asyncUtilTimeout: 4000 });

// Any console.warn / console.error a test did not ask for fails that test:
// React's act(), key and prop warnings land there and would otherwise scroll
// past unread. Setup wraps both methods once, for the whole file; the wrapper
// still prints (to the original method) and records the call, beforeEach
// empties the record, and the first afterEach below fails the test with what
// was logged.
//
// A test that expects a warning or error opts out by installing its own spy
// with a stub, e.g.
//   vi.spyOn(console, 'error').mockImplementation(() => {});
// That spy wraps the setup's wrapper and its stub never calls through, so the
// logged calls never reach the record. mockRestore()/vi.restoreAllMocks() put
// the setup's wrapper back. A spy without mockImplementation calls through
// and still fails the test, on purpose.
type ConsoleLevel = 'warn' | 'error';
const unexpectedConsoleCalls: { level: ConsoleLevel; args: unknown[] }[] = [];
for (const level of ['warn', 'error'] as const) {
  const original = console[level].bind(console);
  console[level] = (...args: unknown[]) => {
    unexpectedConsoleCalls.push({ level, args });
    original(...args);
  };
}
beforeEach(() => {
  unexpectedConsoleCalls.length = 0;
});
function failOnUnexpectedConsoleCalls(): void {
  if (unexpectedConsoleCalls.length === 0) return;
  const logged = unexpectedConsoleCalls.map(({ level, args }) => `console.${level}: ${format(...args)}`).join('\n');
  unexpectedConsoleCalls.length = 0;
  throw new Error(
    'Test logged unexpected console output. If it is expected, spy on it in the test: ' +
      `vi.spyOn(console, 'error').mockImplementation(() => {}).\n${logged}`,
  );
}

// Node 25 ships its own global localStorage/sessionStorage, and without
// `--localstorage-file` they're stubs with no methods. Vitest's jsdom
// environment leaves Node's getters in place, so they shadow jsdom's working
// storage. Put jsdom's back.
const { jsdom } = globalThis as unknown as { jsdom?: { window: Window } };
for (const name of ['localStorage', 'sessionStorage'] as const) {
  const storage = jsdom?.window[name];
  if (storage && typeof globalThis[name]?.clear !== 'function') {
    Object.defineProperty(globalThis, name, { configurable: true, enumerable: true, get: () => storage });
  }
}

// We don't run with vitest's `globals: true`, so @testing-library/react's
// auto-cleanup (which only self-registers when it detects a global test
// framework) never kicks in — do it explicitly, or DOM from one test leaks
// into the next within the same file.
//
// localStorage gets the same treatment: use-file-tree.ts persists the
// "show hidden files" preference there, and a test that toggles it would
// otherwise leak that value into whichever test runs next in the same file.
// Guarded so an environment without a working localStorage (or one that
// throws, e.g. storage disabled) can't break the suite.
//
// The console check runs last, after cleanup(): unmounting can itself log
// (an act() warning from an effect cleanup, say), and that belongs to this test.
afterEach(() => {
  cleanup();
  try {
    globalThis.localStorage?.clear();
  } catch {
    // no-op: no usable localStorage in this environment
  }
  failOnUnexpectedConsoleCalls();
});

// jsdom doesn't implement ResizeObserver; @fluentui/react-message-bar (and
// other Fluent v9 components) need one just to mount. The stub never fires on
// its own — jsdom has no layout to resize — but remembers who observes what,
// so a test can call triggerResize(element) to stand in for the browser.
const resizeObservers = new Set<ResizeObserverStub>();
class ResizeObserverStub {
  private targets = new Set<Element>();
  constructor(private callback: ResizeObserverCallback) {
    resizeObservers.add(this);
  }
  observe(target: Element): void {
    this.targets.add(target);
  }
  unobserve(target: Element): void {
    this.targets.delete(target);
  }
  disconnect(): void {
    this.targets.clear();
    resizeObservers.delete(this);
  }
  fire(target: Element): void {
    if (this.targets.has(target)) {
      this.callback([{ target, contentRect: target.getBoundingClientRect() } as ResizeObserverEntry], this as unknown as ResizeObserver);
    }
  }
}
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- test polyfill, not worth typing precisely
(globalThis as any).ResizeObserver ??= ResizeObserverStub;

/** Run the callbacks of every ResizeObserver watching `element`. */
export function triggerResize(element: Element): void {
  for (const observer of [...resizeObservers]) observer.fire(element);
}

// jsdom lays nothing out, so every offsetHeight is 0 — and a windowed list
// (lib/use-virtual-rows.ts) measures its scroll container and its rows that
// way. With no viewport it renders almost nothing; with zero-height rows its
// binary search for the first visible row lands anywhere. So scroll
// containers marked data-virtual-scroller get a very tall box, and the rows
// it measures (data-index) a fixed height: every list a test builds renders
// whole, as it did before it was windowed. A test of the windowing itself
// shrinks the viewport with setVirtualViewportHeight(). The scroller's
// client box is faked too: virtual-core 3.19 sizes the viewport from
// clientWidth/clientHeight, where 3.17 read the offset box.
export const VIRTUAL_ROW_HEIGHT = 20;
const VIRTUAL_VIEWPORT = { offsetHeight: 200_000, offsetWidth: 1200 };
export function setVirtualViewportHeight(height: number): void {
  VIRTUAL_VIEWPORT.offsetHeight = height;
}
afterEach(() => {
  VIRTUAL_VIEWPORT.offsetHeight = 200_000;
});
for (const prop of ['offsetHeight', 'offsetWidth'] as const) {
  const native = Object.getOwnPropertyDescriptor(HTMLElement.prototype, prop);
  Object.defineProperty(HTMLElement.prototype, prop, {
    configurable: true,
    get(this: HTMLElement) {
      if (this.hasAttribute('data-virtual-scroller')) return VIRTUAL_VIEWPORT[prop];
      if (prop === 'offsetHeight' && this.hasAttribute('data-index')) return VIRTUAL_ROW_HEIGHT;
      return native?.get?.call(this) ?? 0;
    },
  });
}
for (const [prop, viewportProp] of [['clientHeight', 'offsetHeight'], ['clientWidth', 'offsetWidth']] as const) {
  const native = Object.getOwnPropertyDescriptor(Element.prototype, prop);
  Object.defineProperty(Element.prototype, prop, {
    configurable: true,
    get(this: Element) {
      if (this.hasAttribute('data-virtual-scroller')) return VIRTUAL_VIEWPORT[viewportProp];
      return native?.get?.call(this) ?? 0;
    },
  });
}
