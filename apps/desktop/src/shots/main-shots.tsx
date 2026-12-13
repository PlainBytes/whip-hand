/** Composition root of the screenshot-only build; the counterpart of main.tsx. */
import '../index.css';
import { createRoot } from 'react-dom/client';
import { App } from '../App.tsx';
import { AgentClient } from '../agent/client.ts';
import { AgentClientProvider } from '../agent/agent-context.tsx';
import { FileSystemProvider } from '../files/fs-context.tsx';
import { noopNotificationClicks, noopNotifier } from '../lib/notifier.ts';
import { OpenExternalProvider } from '../lib/open-external.tsx';
import { CapabilitiesProvider, DESKTOP_DEFAULT_CAPABILITIES } from '../capabilities.tsx';
import { windowBridge } from './bridge.ts';
import { BridgeTransport } from './bridge-transport.ts';
import { ShotsFileSystem } from './shots-fs.ts';

const rootEl = document.getElementById('root');
if (!rootEl) throw new Error('#root element not found');

// One bridge for both: each windowBridge() call takes over the receive global.
const bridge = windowBridge();
const client = new AgentClient(new BridgeTransport(bridge));
const fileSystem = new ShotsFileSystem(bridge);

createRoot(rootEl).render(
  <CapabilitiesProvider value={DESKTOP_DEFAULT_CAPABILITIES}>
    <AgentClientProvider client={client}>
      <FileSystemProvider fs={fileSystem}>
        <OpenExternalProvider open={() => {}}>
          <App notifier={noopNotifier} notificationClicks={noopNotificationClicks} />
        </OpenExternalProvider>
      </FileSystemProvider>
    </AgentClientProvider>
  </CapabilitiesProvider>,
);
