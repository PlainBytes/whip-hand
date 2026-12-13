import { describe, expect, it } from 'vitest';
import { windowBridge, type ShotsBridge, type ShotsWindow } from './bridge.ts';
import { BridgeTransport } from './bridge-transport.ts';

function fakeBridge() {
  const sent: string[] = [];
  let callback: ((lines: string[]) => void) | undefined;
  const bridge: ShotsBridge = {
    send: line => { sent.push(line); },
    onLines: cb => { callback = cb; },
    fs: async () => undefined,
  };
  return { bridge, sent, receive: (lines: string[]) => callback?.(lines) };
}

function connected() {
  const fake = fakeBridge();
  const transport = new BridgeTransport(fake.bridge);
  const lines: string[] = [];
  transport.onLine(line => { lines.push(line); });
  return { ...fake, transport, lines };
}

describe('BridgeTransport', () => {
  it('forwards sent lines to the bridge in order', async () => {
    const { transport, sent } = connected();
    await transport.start();
    transport.send('a');
    transport.send('b');
    expect(sent).toEqual(['a', 'b']);
  });

  it('delivers received batches one line at a time, in order', async () => {
    const { transport, receive, lines } = connected();
    await transport.start();
    receive(['1', '2']);
    receive(['3']);
    expect(lines).toEqual(['1', '2', '3']);
  });

  it('drops lines received after kill()', async () => {
    const { transport, receive, lines } = connected();
    await transport.start();
    transport.kill();
    receive(['late']);
    expect(lines).toEqual([]);
  });

  it('resumes delivery when started again after kill()', async () => {
    const { transport, receive, lines } = connected();
    await transport.start();
    transport.kill();
    receive(['dropped']);
    await transport.start();
    receive(['back']);
    expect(lines).toEqual(['back']);
  });
});

describe('windowBridge', () => {
  it('buffers lines until onLines registers, then delivers them in order', () => {
    const bridge = windowBridge();
    const host = window as unknown as ShotsWindow;
    host.__whiphandShotsReceive(['1', '2']);
    host.__whiphandShotsReceive(['3']);

    const lines: string[] = [];
    bridge.onLines(batch => { lines.push(...batch); });
    expect(lines).toEqual(['1', '2', '3']);

    host.__whiphandShotsReceive(['4']);
    expect(lines).toEqual(['1', '2', '3', '4']);
  });
});
