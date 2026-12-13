/**
 * Drives the screenshot build of the desktop app (apps/desktop/vite.shots.config.ts)
 * in Chromium against a real agent, without a port: the agent talks over stdio,
 * its lines cross to and from the page through Playwright bindings, and the
 * built files are served by request routing.
 *
 * `withDemoWorkspace` builds the bundle, claims the fixed demo root as a private
 * directory and makes the demo workspace plus a pristine copy of it.
 * `startDesktopSession` then gives one page on a fresh, isolated agent over a
 * restored copy. `settled` waits for a page to stop moving.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { runSync, spawnRunner } from '../lib/exec.mjs';
import { discard, terminate } from '../lib/child.mjs';
import { claimPrivateDir } from '../lib/private-dir.mjs';
import { repoRoot } from '../package/common.mjs';
import { isolatedEnv, tempDir } from '../bench/agent-session.mjs';
import { createDemoWorkspace } from './demo-workspace.mjs';
import { createAgentBridge } from './agent-bridge.mjs';
import { resolveShotsAsset, SHOTS_ORIGIN } from './shots-assets.mjs';
import { handleFsOp } from './shots-fs.mjs';

export const SHOTS_ROOT = path.join(repoRoot, 'apps/desktop/dist-shots');
export const exe = name => path.join(repoRoot, 'target/release', `${name}${process.platform === 'win32' ? '.exe' : ''}`);
/** Fixed, so the workspace path the sidebar shows is the same on every regeneration. */
export const DEMO_ROOT = path.join(os.tmpdir(), 'whiphand-demo');

/**
 * Builds the screenshot bundle, then runs `fn({ workspace, pristine })` with the
 * demo workspace made under the claimed DEMO_ROOT; everything is removed
 * afterwards. `label` prefixes the progress lines.
 */
export async function withDemoWorkspace({ log, label }, fn) {
  for (const binary of ['whiphand', 'whiphand-agent']) {
    if (!fs.existsSync(exe(binary))) throw new Error(`${path.relative(repoRoot, exe(binary))} is missing — run \`npm run build:parity\` first`);
  }
  log(`${label}: building the screenshot bundle`);
  runSync(['npm', 'run', 'build:shots', '-w', 'desktop'], { cwd: repoRoot, stdio: ['ignore', 'ignore', 'inherit'], check: true });

  const root = DEMO_ROOT;
  // DEMO_ROOT is one fixed path for every checkout. Claiming it creates it
  // exclusively and privately, and holds it (pid inside) against a second
  // capture; a path we can't trust is refused rather than followed.
  const release = claimPrivateDir(root);
  try {
    log(`${label}: making the demo workspace`);
    const stateDir = path.join(root, 'cli-state');
    const workspace = createDemoWorkspace(path.join(root, 'shop'), {
      cli: exe('whiphand'),
      env: isolatedEnv(stateDir, { TZ: 'UTC' }),
    });
    const pristine = path.join(root, 'pristine');
    fs.cpSync(workspace, pristine, { recursive: true });
    return await fn({ workspace, pristine });
  } finally {
    discard(root);
    release();
  }
}

/** The app-state the agent reads at startup: this workspace as the most recent one, on `lastPage`. */
export function seedAppState(file, workspace, { theme = 'light', lastPage = 'runs' } = {}) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const state = {
    schemaVersion: 1,
    recentWorkspaces: [{ path: workspace, lastOpenedAt: '2026-01-01T00:00:00.000Z' }],
    window: null,
    lastPage,
    theme,
    workspaces: {},
    runsRetention: { maxPerWorkspace: 0 },
    showOngoingRuns: true,
    sidebarCollapsed: false,
    editor: { kind: 'vscode' },
    keybindings: {},
    runDrafts: [],
    runTabs: { tabs: [], active: null },
  };
  fs.writeFileSync(file, `${JSON.stringify(state, null, 2)}\n`);
}

/**
 * The agent on its stdio, one protocol line at a time. `exited` resolves when
 * it is gone, and `failure` describes why, for an error message.
 */
function startAgent(env, onLine) {
  const child = spawnRunner([exe('whiphand-agent')], { stdio: ['pipe', 'pipe', 'pipe'], env });
  let buffer = '';
  let stderr = '';
  let spawnError;
  // Decoded by the stream, so a character split across two chunks survives.
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', chunk => {
    buffer += chunk;
    let newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, newline).trim();
      buffer = buffer.slice(newline + 1);
      if (line) onLine(line);
    }
  });
  child.stderr.on('data', chunk => { stderr = `${stderr}${chunk}`.slice(-32_000); });
  // A write after the agent died is reported by `exited`, not by a crash here.
  child.stdin.on('error', () => {});
  child.on('error', error => { spawnError = error; });
  const exited = new Promise(resolve => child.once('close', resolve));
  return {
    exited,
    failure: () => `${spawnError ? `${spawnError.message}; ` : ''}stderr: ${stderr}`,
    write: line => child.stdin.write(`${line}\n`),
    async stop() {
      child.stdin.end();
      let timer;
      const graceful = await Promise.race([
        exited.then(() => true),
        new Promise(resolve => { timer = setTimeout(resolve, 3_000, false); }),
      ]);
      clearTimeout(timer);
      if (!graceful) await terminate(child);
    },
  };
}

/**
 * A page of the screenshot build on a fresh agent over `workspace`, restored
 * from `pristine` at the same path its runs were made at (so their workdir
 * still matches). The page's clock is fixed at `now`.
 *
 * Returns `{ page, request, waitFor, stop }`: `request` and `waitFor` use the
 * page's own agent (see agent-bridge.mjs), and `stop` closes the page, ends the
 * agent and removes its state.
 */
export async function startDesktopSession({ browser, name, workspace, pristine, theme, viewport, now }) {
  const stateDir = tempDir(name);
  let agent;
  let context;
  let page;
  let stopped = false;

  // Agent lines go to the page in batches, one evaluate at a time, in order.
  // Nothing is delivered before the page has sent a line: only then is its
  // receiver certainly installed.
  let outbox = [];
  let pageReady = false;
  let delivering = false;
  async function deliver() {
    if (delivering || !pageReady) return;
    delivering = true;
    try {
      while (outbox.length > 0 && !stopped) {
        const batch = outbox;
        outbox = [];
        await page.evaluate(lines => window.__whiphandShotsReceive(lines), batch);
      }
    } catch (error) {
      if (!stopped) process.stderr.write(`${name}: could not deliver agent lines: ${error.message}\n`);
    } finally {
      delivering = false;
    }
  }

  const stop = async () => {
    stopped = true;
    await context?.close();
    await agent?.stop();
    discard(stateDir);
  };

  try {
    fs.rmSync(workspace, { recursive: true, force: true });
    fs.cpSync(pristine, workspace, { recursive: true });
    const env = isolatedEnv(stateDir, { TZ: 'UTC' });
    seedAppState(env.WHIPHAND_APP_STATE_FILE, workspace, { theme });

    const bridge = createAgentBridge({
      writeToAgent: line => agent.write(line),
      deliverToPage: line => {
        outbox.push(line);
        void deliver();
      },
    });
    agent = startAgent(env, line => bridge.fromAgent(line));

    context = await browser.newContext({
      viewport, deviceScaleFactor: 2, colorScheme: theme, timezoneId: 'UTC', locale: 'en-US',
    });
    await context.clock.setFixedTime(now);
    await context.route('**/*', route => {
      const url = route.request().url();
      if (!url.startsWith(`${SHOTS_ORIGIN}/`)) return route.abort();
      const asset = resolveShotsAsset(SHOTS_ROOT, url);
      return asset ? route.fulfill({ path: asset.file, contentType: asset.contentType }) : route.fulfill({ status: 404 });
    });
    await context.exposeBinding('__whiphandShotsSend', (_source, line) => {
      bridge.fromPage(line);
      pageReady = true;
      void deliver();
    });
    await context.exposeBinding('__whiphandShotsFs', (_source, op, target) => handleFsOp(workspace, op, target));
    page = await context.newPage();
    await page.goto(`${SHOTS_ORIGIN}/`);

    // A dead agent fails a wait at once, rather than after its timeout.
    const unlessAgentExits = promise => Promise.race([
      promise,
      agent.exited.then(() => { throw new Error(`the agent exited; ${agent.failure()}`); }),
    ]);
    return {
      page,
      request: (method, params, timeoutMs) => unlessAgentExits(bridge.request(method, params, timeoutMs)),
      waitFor: (predicate, timeoutMs) => unlessAgentExits(bridge.waitFor(predicate, timeoutMs)),
      stop,
    };
  } catch (error) {
    await stop();
    throw error;
  }
}

/** Waits for fonts and two frames, so the shot is of a settled page. */
export async function settled(page) {
  const { width, height } = page.viewportSize();
  // Off anything hoverable: a click leaves the pointer on its target, tooltip and all.
  await page.mouse.move(width - 2, height / 2);
  await page.evaluate(async () => {
    await document.fonts.ready;
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  await page.waitForTimeout(300);
}
