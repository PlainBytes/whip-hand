/** Read-only FileSystemPort over the screenshot bridge. */
import type { FileStat, FileSystemPort } from '../files/fs-port.ts';
import type { DirEntry } from '../files/tree-model.ts';
import { decodeBase64ToBytes } from '../lib/base64.ts';
import type { ShotsBridge } from './bridge.ts';

function readOnly(): Promise<never> {
  return Promise.reject(new Error('read-only in screenshots'));
}

export class ShotsFileSystem implements FileSystemPort {
  private readonly bridge: ShotsBridge;

  constructor(bridge: ShotsBridge) {
    this.bridge = bridge;
  }

  async ensureGranted(_root: string): Promise<void> {}

  async readDir(path: string): Promise<DirEntry[]> {
    return (await this.bridge.fs('readDir', path)) as DirEntry[];
  }

  async readFile(path: string): Promise<Uint8Array> {
    return decodeBase64ToBytes((await this.bridge.fs('readFile', path)) as string);
  }

  async stat(path: string): Promise<FileStat> {
    return (await this.bridge.fs('stat', path)) as FileStat;
  }

  async exists(path: string): Promise<boolean> {
    return (await this.bridge.fs('exists', path)) as boolean;
  }

  writeTextFile(_path: string, _contents: string): Promise<void> {
    return readOnly();
  }

  mkdir(_path: string): Promise<void> {
    return readOnly();
  }

  rename(_from: string, _to: string): Promise<void> {
    return readOnly();
  }

  remove(_path: string, _options?: { recursive?: boolean }): Promise<void> {
    return readOnly();
  }

  async watch(_path: string, _onChange: () => void): Promise<() => void> {
    return () => {};
  }

  async watchFile(_path: string, _onChange: () => void): Promise<() => void> {
    return () => {};
  }
}
