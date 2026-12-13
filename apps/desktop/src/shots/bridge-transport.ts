/** Transport over the screenshot bridge; the connection never ends, so onExit is never fired. */
import type { Transport } from '../agent/transport.ts';
import type { ShotsBridge } from './bridge.ts';

export class BridgeTransport implements Transport {
  private readonly bridge: ShotsBridge;
  private lineCb: ((line: string) => void) | undefined;
  private killed = false;

  constructor(bridge: ShotsBridge) {
    this.bridge = bridge;
  }

  async start(): Promise<void> {
    this.killed = false;
  }

  send(line: string): void {
    this.bridge.send(line);
  }

  onLine(cb: (line: string) => void): void {
    this.lineCb = cb;
    // Subscribed only now, so lines the bridge buffered have somewhere to go.
    this.bridge.onLines(lines => {
      for (const line of lines) {
        if (this.killed) return;
        this.lineCb?.(line);
      }
    });
  }

  onExit(_cb: (code: number | null) => void): void {}

  kill(): void {
    this.killed = true;
  }
}
