import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Rolldown } from 'vite';
import { failOnWarn } from './vite-fail-on-warn.ts';

type Hook = () => void;

function closeBundle(fow: ReturnType<typeof failOnWarn>): void {
  const hook = fow.plugin.closeBundle as Hook | { handler: Hook };
  (typeof hook === 'function' ? hook : hook.handler).call({});
}

describe('failOnWarn', () => {
  afterEach(() => vi.restoreAllMocks());

  it('applies to builds only', () => {
    expect(failOnWarn().plugin.apply).toBe('build');
  });

  it('does not fail a build that logged no warnings', () => {
    const fow = failOnWarn();
    vi.spyOn(console, 'log').mockImplementation(() => {});
    fow.customLogger.info('just info');
    expect(() => closeBundle(fow)).not.toThrow();
  });

  it('fails the build after a logger warning, naming it', () => {
    const fow = failOnWarn();
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    fow.customLogger.warn('(!) Some chunks are larger than 1600 kB after minification.');
    expect(() => closeBundle(fow)).toThrow(/Some chunks are larger than 1600 kB/);
  });

  it('counts warnOnce too', () => {
    const fow = failOnWarn();
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    fow.customLogger.warnOnce('warned once');
    expect(() => closeBundle(fow)).toThrow(/warned once/);
  });

  it('fails the build after an onwarn warning, and still forwards it to the default handler', () => {
    const fow = failOnWarn();
    const defaultHandler = vi.fn();
    const warning = { code: 'INEFFECTIVE_DYNAMIC_IMPORT', message: 'x.ts is dynamically imported' };
    fow.onwarn(warning as Rolldown.RolldownLog, defaultHandler);
    expect(defaultHandler).toHaveBeenCalledWith(warning);
    expect(() => closeBundle(fow)).toThrow(/\[INEFFECTIVE_DYNAMIC_IMPORT\] x\.ts is dynamically imported/);
  });

  it('records an onwarn warning once when the default handler logs it through the same logger', () => {
    const fow = failOnWarn();
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    fow.onwarn(
      { code: 'SOME_CODE', message: 'printed by vite' } as Rolldown.RolldownLog,
      () => fow.customLogger.warn('printed by vite'),
    );
    expect(() => closeBundle(fow)).toThrow(/produced 1 warning/);
  });
});
