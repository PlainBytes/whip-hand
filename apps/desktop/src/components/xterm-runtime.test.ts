import { beforeEach, describe, expect, it, vi } from 'vitest';

const terminalOptions: Array<Record<string, unknown>> = [];
const loadedAddons: unknown[] = [];

vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    unicode = { activeVersion: '6' };
    constructor(options: Record<string, unknown>) {
      terminalOptions.push(options);
    }
    loadAddon(addon: unknown) {
      loadedAddons.push(addon);
    }
  },
}));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class FitAddon {} }));
vi.mock('@xterm/addon-unicode11', () => ({ Unicode11Addon: class Unicode11Addon {} }));
vi.mock('@xterm/xterm/css/xterm.css', () => ({}));

import { FitAddon } from '@xterm/addon-fit';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import { ansi, tokens } from '@plainbytes/ui/tokens';
import { createTerminal, terminalTheme } from './xterm-runtime.ts';

describe('createTerminal', () => {
  beforeEach(() => {
    terminalOptions.length = 0;
    loadedAddons.length = 0;
  });

  it('does not convert EOL: the pty already owns line discipline', () => {
    createTerminal({ cols: 80, rows: 24 });
    expect(terminalOptions[0]).not.toHaveProperty('convertEol');
  });

  it('allows the proposed API the unicode addon needs', () => {
    createTerminal({});
    expect(terminalOptions[0]?.allowProposedApi).toBe(true);
  });

  it('passes the initial size through', () => {
    createTerminal({ cols: 100, rows: 30 });
    expect(terminalOptions[0]).toMatchObject({ cols: 100, rows: 30 });
  });

  it('loads the fit and unicode11 addons and activates Unicode 11 widths', () => {
    const { term, fitAddon } = createTerminal({});
    expect(fitAddon).toBeInstanceOf(FitAddon);
    expect(loadedAddons.some((a) => a instanceof FitAddon)).toBe(true);
    expect(loadedAddons.some((a) => a instanceof Unicode11Addon)).toBe(true);
    expect(term.unicode.activeVersion).toBe('11');
  });

  it('uses the light terminal theme unless told the app is dark', () => {
    createTerminal({});
    createTerminal({ dark: true });
    expect(terminalOptions[0]?.theme).toEqual(terminalTheme(false));
    expect(terminalOptions[1]?.theme).toEqual(terminalTheme(true));
  });

  it('uses the bundled JetBrains Mono', () => {
    createTerminal({});
    expect(terminalOptions[0]?.fontFamily).toMatch(/^"JetBrains Mono"/);
  });
});

describe('terminalTheme', () => {
  it.each([['light', false], ['dark', true]] as const)('maps the PlainBytes %s ANSI palette', (mode, dark) => {
    const theme = terminalTheme(dark);
    expect(theme.background).toBe(tokens.color['surface-sunken'][mode]);
    expect(theme.foreground).toBe(tokens.color.ink[mode]);
    expect(theme.black).toBe(ansi[mode][0]);
    expect(theme.red).toBe(ansi[mode][1]);
    expect(theme.brightBlack).toBe(ansi[mode][8]);
    expect(theme.brightWhite).toBe(ansi[mode][15]);
  });
});
