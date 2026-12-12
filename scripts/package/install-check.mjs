#!/usr/bin/env node
/**
 * Installs the just-built dist/whiphand the way a user would, with
 * scripts/install/install.sh, and runs what it installed. The binary is served
 * on 127.0.0.1 under this machine's release asset name (assetName() in
 * targets.mjs), with a SHA256SUMS for it, as the latest release; install.sh
 * runs with the real `uname`, so it checks that the script picks the asset
 * this machine's build is released as. CI runs it on the native Unix legs of
 * .github/workflows/cli.yml, after `npm run package:cli`.
 */
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { runSync, spawnRunner } from '../lib/exec.mjs';
import { distDir, repoRoot } from './common.mjs';
import { assetName, rustArch } from './targets.mjs';

const script = path.join(repoRoot, 'scripts/install/install.sh');

/** Serves `files` (url path → Buffer) on 127.0.0.1; 404 for anything else. */
async function serve(files) {
  const server = http.createServer((req, res) => {
    const body = files[req.url];
    res.writeHead(body === undefined ? 404 : 200);
    res.end(body);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  return { base: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}

/** Runs install.sh (asynchronously: the server answers from this process); resolves its exit status. */
async function runInstall(env) {
  const child = spawnRunner(['sh', script], { env: { ...process.env, ...env }, stdio: 'inherit' });
  return new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('close', resolve);
  });
}

const system = { linux: 'linux', darwin: 'macos' }[process.platform];
const arch = rustArch();
if (!system || !arch) {
  process.stderr.write(`install-check: install.sh does not install on ${process.platform}/${process.arch}\n`);
  process.exit(1);
}

const built = path.join(distDir, 'whiphand');
if (!fs.existsSync(built)) {
  process.stderr.write(`install-check: no ${path.relative(repoRoot, built)}; run npm run package:cli first\n`);
  process.exit(1);
}
const binary = fs.readFileSync(built);
const asset = assetName(system, arch);
const sums = `${createHash('sha256').update(binary).digest('hex')}  ${asset}\n`;

const server = await serve({ [`/latest/download/${asset}`]: binary, '/latest/download/SHA256SUMS': sums });
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'whiphand-install-check-'));
try {
  process.stdout.write(`install-check: install.sh with ${asset} served from ${server.base}\n`);
  const dir = path.join(scratch, 'bin');
  const status = await runInstall({ WHIPHAND_RELEASES_URL: server.base, WHIPHAND_INSTALL_DIR: dir });
  if (status !== 0) throw new Error(`install.sh exited with status ${status}`);

  const installed = path.join(dir, 'whiphand');
  if (!fs.readFileSync(installed).equals(binary)) throw new Error(`${installed} is not ${built}`);
  const want = runSync([built, '--version'], { stdio: ['ignore', 'pipe', 'inherit'], check: true }).stdout.trim();
  const got = runSync([installed, '--version'], { stdio: ['ignore', 'pipe', 'inherit'], check: true }).stdout.trim();
  if (got !== want) throw new Error(`installed whiphand --version says ${got}, the built one ${want}`);
  process.stdout.write(`  ✔ installed ${asset}: ${got}\n`);
} finally {
  server.close();
  fs.rmSync(scratch, { recursive: true, force: true });
}
