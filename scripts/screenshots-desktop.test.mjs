/** The pure parts of the desktop screenshot harness (scripts/screenshots/). */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createAgentBridge, HARNESS_ID_BASE } from './screenshots/agent-bridge.mjs';
import { resolveShotsAsset, SHOTS_ORIGIN } from './screenshots/shots-assets.mjs';
import { handleFsOp } from './screenshots/shots-fs.mjs';

function bridged() {
  const toAgent = [];
  const toPage = [];
  const bridge = createAgentBridge({ writeToAgent: line => toAgent.push(line), deliverToPage: line => toPage.push(line) });
  return { bridge, toAgent, toPage };
}

/** Sends the page's `hello` through and answers it, which releases harness requests. */
function greet({ bridge, toAgent, toPage }) {
  bridge.fromPage('{"id":1,"method":"hello","params":{}}');
  bridge.fromAgent('{"id":1,"result":{"protocolVersion":1}}');
  toAgent.length = 0;
  toPage.length = 0;
}

/** A temp dir of its own for one test, removed when it ends. */
function tempDir(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'whiphand-shots-test-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function write(file, contents) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, contents);
}

test('a page request reaches the agent unchanged, and its response reaches the page', () => {
  const { bridge, toAgent, toPage } = bridged();
  // Spacing and key order that re-serializing would lose.
  const request = '{ "method":"listRuns", "id":7, "params":{} }';
  const response = '{ "id":7, "result":[] }';
  bridge.fromPage(request);
  bridge.fromAgent(response);
  bridge.fromAgent('not json');
  assert.deepEqual(toAgent, [request]);
  assert.deepEqual(toPage, [response, 'not json']);
});

test('a page request with an id in the harness range throws', () => {
  const { bridge, toAgent } = bridged();
  assert.throws(() => bridge.fromPage(JSON.stringify({ id: HARNESS_ID_BASE, method: 'hello' })), /harness/);
  assert.deepEqual(toAgent, []);
});

test('a harness request waits for the page\'s hello response, then is written with a harness id', async () => {
  const { bridge, toAgent } = bridged();
  const first = bridge.request('startRun', { workdir: 'w' });
  const second = bridge.request('listRuns');
  bridge.fromPage('{"id":1,"method":"hello","params":{}}');
  assert.equal(toAgent.length, 1, 'only the page\'s hello so far');
  bridge.fromAgent('{"id":1,"result":{}}');
  const written = toAgent.slice(1).map(line => JSON.parse(line));
  assert.deepEqual(written.map(m => m.method), ['startRun', 'listRuns']);
  assert.deepEqual(written[0].params, { workdir: 'w' });
  assert.ok(written.every(m => m.id >= HARNESS_ID_BASE));
  for (const { id } of written) bridge.fromAgent(JSON.stringify({ id, result: null }));
  await Promise.all([first, second]);
});

test('a harness response settles its request and is not delivered to the page', async () => {
  const setup = bridged();
  greet(setup);
  const { bridge, toAgent, toPage } = setup;
  const ok = bridge.request('getAppState');
  const bad = bridge.request('startRun');
  const [okId, badId] = toAgent.map(line => JSON.parse(line).id);
  const rejected = assert.rejects(bad, /no such workflow/);
  bridge.fromAgent(JSON.stringify({ id: badId, error: { message: 'no such workflow' } }));
  bridge.fromAgent(JSON.stringify({ id: okId, result: { theme: 'dark' } }));
  assert.deepEqual(await ok, { theme: 'dark' });
  await rejected;
  assert.deepEqual(toPage, []);
});

test('a notification reaches both the page and a pending waitFor', async () => {
  const { bridge, toPage } = bridged();
  const waited = bridge.waitFor(m => m.method === 'manualRequest');
  const other = '{"method":"whiphandEvent","params":{}}';
  const wanted = '{"method":"manualRequest","params":{"jobId":"j"}}';
  bridge.fromAgent(other);
  bridge.fromAgent(wanted);
  assert.deepEqual(await waited, { method: 'manualRequest', params: { jobId: 'j' } });
  assert.deepEqual(toPage, [other, wanted]);
});

test('a harness request times out with an error naming the method', async () => {
  const setup = bridged();
  // Once while still held for `hello`, once after being written.
  await assert.rejects(setup.bridge.request('listRuns', {}, 5), /listRuns timed out/);
  greet(setup);
  assert.deepEqual(setup.toAgent, []);
  await assert.rejects(setup.bridge.request('getAppState', {}, 5), /getAppState timed out/);
});

/** A dist dir with a `package.json` beside it, which no URL may reach. */
function distFixture(t) {
  const root = tempDir(t);
  const dist = path.join(root, 'dist');
  write(path.join(root, 'package.json'), '{}');
  write(path.join(dist, 'index.shots.html'), '<!doctype html>');
  write(path.join(dist, 'assets', 'main.js'), '');
  return dist;
}

test('resolveShotsAsset maps / to the screenshot entry as HTML', t => {
  const dist = distFixture(t);
  const asset = resolveShotsAsset(dist, `${SHOTS_ORIGIN}/`);
  assert.equal(asset.contentType, 'text/html');
  assert.equal(asset.file, fs.realpathSync(path.join(dist, 'index.shots.html')));
});

test('resolveShotsAsset maps a .js asset to a JavaScript content type', t => {
  const asset = resolveShotsAsset(distFixture(t), `${SHOTS_ORIGIN}/assets/main.js`);
  assert.match(asset.contentType, /javascript/);
  assert.equal(path.basename(asset.file), 'main.js');
});

test('resolveShotsAsset returns null for /../package.json', t => {
  assert.equal(resolveShotsAsset(distFixture(t), `${SHOTS_ORIGIN}/../package.json`), null);
});

test('resolveShotsAsset returns null for a percent-encoded traversal', t => {
  const dist = distFixture(t);
  for (const url of ['/%2e%2e%2fpackage.json', '/..%2Fpackage.json', '/assets/..%2F..%2Fpackage.json']) {
    assert.equal(resolveShotsAsset(dist, `${SHOTS_ORIGIN}${url}`), null, url);
  }
});

test('resolveShotsAsset returns null for a missing file', t => {
  assert.equal(resolveShotsAsset(distFixture(t), `${SHOTS_ORIGIN}/assets/absent.js`), null);
});

test('resolveShotsAsset returns null for another origin', t => {
  assert.equal(resolveShotsAsset(distFixture(t), 'https://example.invalid/assets/main.js'), null);
});

test('handleFsOp refuses a path outside the root', t => {
  const dir = tempDir(t);
  const root = path.join(dir, 'workspace');
  fs.mkdirSync(root);
  write(path.join(dir, 'secret.txt'), 'no');
  for (const target of [path.join(dir, 'secret.txt'), `${root}${path.sep}..${path.sep}secret.txt`, dir, `${root}-sibling`]) {
    for (const op of ['readDir', 'readFile', 'stat', 'exists']) {
      assert.throws(() => handleFsOp(root, op, target), /outside the workspace/, `${op} ${target}`);
    }
  }
});

test('handleFsOp lists a directory as entries and answers exists with a boolean', t => {
  const root = tempDir(t);
  write(path.join(root, 'src', 'a.txt'), '');
  assert.deepEqual(handleFsOp(root, 'readDir', root), [{ name: 'src', isDirectory: true }]);
  assert.equal(handleFsOp(root, 'exists', path.join(root, 'src', 'a.txt')), true);
  assert.equal(handleFsOp(root, 'exists', path.join(root, 'absent', 'b.txt')), false);
});

test('handleFsOp returns base64 for readFile', t => {
  const root = tempDir(t);
  const bytes = Buffer.from([0, 255, 10, 13]);
  write(path.join(root, 'blob.bin'), bytes);
  assert.equal(handleFsOp(root, 'readFile', path.join(root, 'blob.bin')), bytes.toString('base64'));
});

test('handleFsOp returns size, mtimeMs and isDirectory for stat', t => {
  const root = tempDir(t);
  const file = path.join(root, 'a.txt');
  write(file, 'four');
  assert.deepEqual(handleFsOp(root, 'stat', file), { size: 4, mtimeMs: fs.statSync(file).mtime.getTime(), isDirectory: false });
  assert.equal(handleFsOp(root, 'stat', root).isDirectory, true);
});
