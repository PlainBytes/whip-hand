#!/usr/bin/env node
/**
 * Installs the just-built dist/whiphand the way a user would, with
 * scripts/install/install.sh, and runs what it installed. The binary is served
 * on 127.0.0.1 under this machine's release asset name (assetName() in
 * targets.mjs), with a SHA256SUMS for it, as the latest release; install.sh
 * runs with the real `uname`, so it checks that the script picks the asset
 * this machine's build is released as. CI runs it on the native Unix legs of
 * .github/workflows/cli.yml, after `npm run package:cli`.
 *
 * Then the installed copy updates itself: the server adds a newer release
 * (`/latest` redirecting to `/tag/v<patch + 1>`) and `whiphand update --check`
 * must report it. `whiphand update` checks that the downloaded binary answers
 * `--version` with the release's version, which a copy of this build can't,
 * so the update runs three times: a wrong SHA256SUMS digest (refused, file
 * untouched); this build itself as the release (checksum passes, the copy
 * runs and answers the old version, refused, file untouched; on macOS that
 * also shows the copied ad-hoc signature still runs); and a stand-in script
 * that answers the new version (installed: a new file at the install path
 * that answers `--version`).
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

/**
 * Serves `files` (url path → body, or `{ redirect: url }` for a 302) on
 * 127.0.0.1; 404 for anything else. `files` is read per request, so a caller
 * can change what is served between runs.
 */
async function serve(files) {
  const server = http.createServer((req, res) => {
    const body = files[req.url];
    if (body?.redirect !== undefined) {
      res.writeHead(302, { location: body.redirect });
      res.end();
      return;
    }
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

/**
 * Runs `argv` without blocking this process (the server must answer), stdout
 * and stderr piped (so the daily notice stays off); resolves { status, stdout, stderr }.
 */
async function capture(argv, env) {
  const child = spawnRunner(argv, { env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
  let stdout = '';
  let stderr = '';
  child.stdout.on('data', chunk => (stdout += chunk));
  child.stderr.on('data', chunk => (stderr += chunk));
  return new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('close', status => resolve({ status, stdout: stdout.trim(), stderr: stderr.trim() }));
  });
}

const sha256 = body => createHash('sha256').update(body).digest('hex');

/** Fails with `what`, and the run's output, unless `ok`. */
function expect(ok, what, run) {
  if (!ok) throw new Error(`${what}\n  status ${run.status}\n  stdout: ${run.stdout}\n  stderr: ${run.stderr}`);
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
const sums = `${sha256(binary)}  ${asset}\n`;

const files = { [`/latest/download/${asset}`]: binary, '/latest/download/SHA256SUMS': sums };
const server = await serve(files);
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

  await checkUpdate(installed, want, scratch);
} finally {
  server.close();
  fs.rmSync(scratch, { recursive: true, force: true });
}

/**
 * `whiphand update --check`, then `whiphand update` three times (see the top
 * of this file), on the copy install.sh put at `installed`, whose --version
 * is `current`.
 */
async function checkUpdate(installed, current, scratch) {
  const parts = /^(\d+)\.(\d+)\.(\d+)$/.exec(current);
  if (!parts) throw new Error(`whiphand --version says ${current}, not a plain x.y.z version`);
  const next = `${parts[1]}.${parts[2]}.${Number(parts[3]) + 1}`;
  const env = {
    WHIPHAND_RELEASES_URL: server.base,
    WHIPHAND_CONFIG_HOME: path.join(scratch, 'config'),
    // The server is on 127.0.0.1: a developer's proxy must not take it.
    HTTP_PROXY: '', HTTPS_PROXY: '', ALL_PROXY: '', http_proxy: '', https_proxy: '', all_proxy: '',
    NO_PROXY: '127.0.0.1', no_proxy: '127.0.0.1',
  };
  const alone = (run, why) => {
    const left = fs.readdirSync(path.dirname(installed));
    expect(left.length === 1 && left[0] === path.basename(installed), `${why}, yet it left ${left.join(', ')} beside ${installed}`, run);
  };
  const release = (body, digest = sha256(body)) => {
    files['/latest'] = { redirect: `${server.base}/tag/v${next}` };
    files[`/download/v${next}/${asset}`] = body;
    files[`/download/v${next}/SHA256SUMS`] = `${digest}  ${asset}\n`;
  };
  // The inode and the bytes, read through one open file.
  const snapshot = () => {
    const fd = fs.openSync(installed, 'r');
    try {
      return { ino: fs.fstatSync(fd).ino, bytes: fs.readFileSync(fd) };
    } finally {
      fs.closeSync(fd);
    }
  };
  const untouched = (before, run, why) => {
    const after = snapshot();
    expect(after.ino === before.ino && after.bytes.equals(binary), `${why}, yet ${installed} changed`, run);
    alone(run, why);
  };

  release(binary);
  const check = await capture([installed, 'update', '--check'], env);
  expect(check.status === 0 && check.stdout.includes(`a newer release ${next} is available (this is ${current})`),
    `whiphand update --check did not report ${next}`, check);
  process.stdout.write(`  ✔ update --check: ${check.stdout}\n`);

  let before = snapshot();
  release(binary, sha256('not the binary'));
  const mismatch = await capture([installed, 'update'], env);
  expect(mismatch.status === 1 && mismatch.stderr.includes(`checksum mismatch for ${asset}`),
    'whiphand update took a download that does not match SHA256SUMS', mismatch);
  untouched(before, mismatch, 'the checksum did not match');
  process.stdout.write('  ✔ update refuses a download that does not match SHA256SUMS\n');

  // This build as v<next>: it passes the checksum, runs, and answers
  // `current`, which update must refuse.
  release(binary);
  const stale = await capture([installed, 'update'], env);
  expect(stale.status === 1 && stale.stderr.includes(`answered --version with "${current}"`),
    `whiphand update did not refuse a download that answers --version with ${current}`, stale);
  untouched(before, stale, 'the download answered the old version');
  process.stdout.write(`  ✔ update ran the downloaded copy, which answered ${current}, and refused it\n`);

  // A stand-in that answers v<next>: update swaps it in.
  const standIn = Buffer.from(`#!/bin/sh\necho ${next}\n`);
  release(standIn);
  before = snapshot();
  const updated = await capture([installed, 'update'], env);
  expect(updated.status === 0 && updated.stdout.includes(`updated whiphand ${current} -> ${next}`),
    'whiphand update did not install the newer release', updated);
  const after = snapshot();
  expect(after.ino !== before.ino && after.bytes.equals(standIn),
    `whiphand update said it updated, but ${installed} is not the new release in a new file`, updated);
  alone(updated, 'whiphand update replaced the binary');
  const got = runSync([installed, '--version'], { stdio: ['ignore', 'pipe', 'inherit'], check: true }).stdout.trim();
  if (got !== next) throw new Error(`after the update whiphand --version says ${got}, not ${next}`);
  process.stdout.write(`  ✔ ${updated.stdout}; --version: ${got}\n`);
}
