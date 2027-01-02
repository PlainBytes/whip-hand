import { describe, expect, it } from 'vitest';
import { lastActionText, progressActionText } from './log-rows.ts';

describe('lastActionText', () => {
  const call = (target?: string) => ({ kind: 'tool' as const, tool: 'Bash', target });

  it('keeps a target of 120 units whole', () => {
    expect(lastActionText(call('x'.repeat(120)))).toBe(`Bash ${'x'.repeat(120)}`);
  });

  it('cuts a target of 121 units to 119 and an ellipsis', () => {
    expect(lastActionText(call('x'.repeat(121)))).toBe(`Bash ${'x'.repeat(119)}…`);
  });

  it('turns a surrogate pair split by the cut into U+FFFD', () => {
    const target = `${'x'.repeat(118)}😀y`;
    expect(lastActionText(call(target))).toBe(`Bash ${'x'.repeat(118)}\uFFFD…`);
    expect(progressActionText(call(target))).toBe(`Bash ${target}`);
  });

  it('is just the tool name without a target', () => {
    expect(lastActionText(call())).toBe('Bash');
  });
});
