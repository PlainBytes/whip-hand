import { describe, expect, it, vi } from 'vitest';
import type { ShotsBridge } from './bridge.ts';
import { ShotsFileSystem } from './shots-fs.ts';

function fsOver(answer: unknown) {
  const fs = vi.fn<ShotsBridge['fs']>(async () => answer);
  const bridge: ShotsBridge = { send: () => {}, onLines: () => {}, fs };
  return { fs, fileSystem: new ShotsFileSystem(bridge) };
}

describe('ShotsFileSystem', () => {
  it('decodes the base64 readFile answer to bytes', async () => {
    const { fs, fileSystem } = fsOver('AAH/gA==');
    expect(await fileSystem.readFile('/w/a.bin')).toEqual(new Uint8Array([0, 1, 255, 128]));
    expect(fs).toHaveBeenCalledWith('readFile', '/w/a.bin');
  });

  it.each(['readDir', 'stat', 'exists'] as const)('passes %s through to the bridge', async op => {
    const answer = { op };
    const { fs, fileSystem } = fsOver(answer);
    expect(await fileSystem[op]('/w')).toBe(answer);
    expect(fs).toHaveBeenCalledWith(op, '/w');
  });

  it('rejects every write', async () => {
    const { fs, fileSystem } = fsOver(undefined);
    const message = 'read-only in screenshots';
    await expect(fileSystem.writeTextFile('/w/a', 'x')).rejects.toThrow(message);
    await expect(fileSystem.mkdir('/w/d')).rejects.toThrow(message);
    await expect(fileSystem.rename('/w/a', '/w/b')).rejects.toThrow(message);
    await expect(fileSystem.remove('/w/a')).rejects.toThrow(message);
    expect(fs).not.toHaveBeenCalled();
  });

  it('resolves watch and watchFile to unwatch functions', async () => {
    const { fileSystem } = fsOver(undefined);
    expect(await fileSystem.watch('/w', () => {})).toBeTypeOf('function');
    expect(await fileSystem.watchFile('/w/a', () => {})).toBeTypeOf('function');
  });
});
