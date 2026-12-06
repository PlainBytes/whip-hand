import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { Unicode11Addon } from '@xterm/addon-unicode11';
import '@xterm/xterm/css/xterm.css';
import { ansi, tokens } from '@plainbytes/ui/tokens';

/**
 * Thin factory around `@xterm/xterm` + its addons, kept in its own
 * module so TerminalPanel.tsx never imports xterm directly: jsdom can't do
 * real canvas rendering, so TerminalPanel's tests mock this module boundary
 * (`vi.mock('./xterm-runtime.ts')`) instead of fighting xterm's DOM/canvas
 * requirements. xterm-runtime.test.ts covers this module's own wiring (the
 * options and addons that make xterm agree with a real pty's output), with
 * colours from the PlainBytes ANSI palette for the current theme.
 *
 * Fidelity to a real pty (ConPTY especially) rests on two choices: no
 * `convertEol` (the pty's own line discipline already maps LF; forcing CR LF
 * breaks LF-as-"down, same column"), and the Unicode 11 width table, which
 * matches ConPTY and Claude for glyphs like ⏺, spinner frames and emoji.
 */
export interface TerminalHandle {
  term: Terminal;
  fitAddon: FitAddon;
  /** Settles once the terminal has its final font; refit then. */
  fontReady?: Promise<void>;
}

/**
 * The terminal's ground: the PlainBytes `surface-sunken`, the panel code and
 * logs sit on (apps.md, "Code, diffs and terminals"), for the wrapper divs.
 */
export const TERMINAL_BACKGROUND = 'var(--surface-sunken)';

const ANSI_KEYS = [
  'black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white',
  'brightBlack', 'brightRed', 'brightGreen', 'brightYellow',
  'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite',
] as const;

/** xterm's theme for the app's light or dark mode: the 16 `ansi-*` tokens on `surface-sunken`. */
export function terminalTheme(dark: boolean): Record<string, string> {
  const mode = dark ? 'dark' : 'light';
  const theme: Record<string, string> = {
    background: tokens.color['surface-sunken'][mode],
    foreground: tokens.color.ink[mode],
    cursor: tokens.color.ink[mode],
    cursorAccent: tokens.color['surface-sunken'][mode],
    selectionBackground: tokens.color['indigo-tint'][mode],
  };
  ANSI_KEYS.forEach((key, i) => { theme[key] = ansi[mode][i]!; });
  return theme;
}

/** xterm draws on a canvas, so it needs the font stack itself, not var(--font-mono). */
const FALLBACK_MONO = 'ui-monospace, Menlo, Consolas, monospace';
const TERMINAL_FONT = `"JetBrains Mono", ${FALLBACK_MONO}`;
const FONT_SIZE = 13;

/**
 * xterm measures its cells once, from the font it has when it opens. If the
 * bundled JetBrains Mono hasn't loaded yet, start on the fallback and switch
 * once it has: changing fontFamily makes xterm measure again. Resolves when
 * the terminal is on its final font, so the caller can refit.
 */
function settleFont(term: Terminal): Promise<void> {
  const fonts = typeof document !== 'undefined' ? document.fonts : undefined;
  const spec = `${FONT_SIZE}px "JetBrains Mono"`;
  if (!fonts || fonts.check(spec)) return Promise.resolve();
  term.options.fontFamily = FALLBACK_MONO;
  return fonts.load(spec).then(
    () => { term.options.fontFamily = TERMINAL_FONT; },
    () => { term.options.fontFamily = TERMINAL_FONT; },
  );
}

export function createTerminal(initial: { cols?: number; rows?: number; dark?: boolean }): TerminalHandle {
  const term = new Terminal({
    cols: initial.cols,
    rows: initial.rows,
    fontFamily: TERMINAL_FONT,
    fontSize: FONT_SIZE,
    theme: terminalTheme(initial.dark ?? false),
    // Required by the Unicode11 addon's `term.unicode` API.
    allowProposedApi: true,
  });
  const fitAddon = new FitAddon();
  term.loadAddon(fitAddon);
  term.loadAddon(new Unicode11Addon());
  term.unicode.activeVersion = '11';
  return { term, fitAddon, fontReady: settleFont(term) };
}
