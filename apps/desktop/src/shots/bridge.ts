/**
 * The page side of the screenshot bridge. Playwright exposes two functions on
 * `window` for page-to-Node traffic, and calls `__whiphandShotsReceive` for the
 * other direction. There is no network involved.
 */
export type ShotsFsOp = 'readDir' | 'readFile' | 'stat' | 'exists';

export interface ShotsBridge {
  /** Send one protocol line to the agent. */
  send(line: string): void;
  /** Register the handler for batches of agent lines. Last registration wins. */
  onLines(cb: (lines: string[]) => void): void;
  /** Run one read-only filesystem operation on the Node side. */
  fs(op: ShotsFsOp, path: string): Promise<unknown>;
}

export interface ShotsWindow {
  __whiphandShotsSend(line: string): unknown;
  __whiphandShotsFs(op: ShotsFsOp, path: string): Promise<unknown>;
  __whiphandShotsReceive(lines: string[]): void;
}

export function windowBridge(): ShotsBridge {
  const host = window as unknown as ShotsWindow;
  let callback: ((lines: string[]) => void) | undefined;
  // Lines that arrived before anyone was listening.
  let buffered: string[] = [];

  host.__whiphandShotsReceive = lines => {
    if (callback) callback(lines);
    else buffered.push(...lines);
  };

  return {
    send(line) {
      void host.__whiphandShotsSend(line);
    },
    onLines(cb) {
      callback = cb;
      if (buffered.length === 0) return;
      const pending = buffered;
      buffered = [];
      cb(pending);
    },
    fs: (op, path) => host.__whiphandShotsFs(op, path),
  };
}
