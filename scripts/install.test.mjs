import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnRunner } from './lib/exec.mjs';

// scripts/install/install.sh against a release served from here. Shell
// functions stand in for `uname`, `sysctl` and the checksum tools, so every
// case runs the same on both CI legs (Git's sh on Windows).

const script = path.join(path.dirname(fileURLToPath(import.meta.url)), 'install/install.sh');
const BINARY = '#!/bin/sh\necho 1.2.3\n';
const ASSETS = ['whiphand-linux-x86_64', 'whiphand-linux-aarch64', 'whiphand-macos-aarch64'];

const sha256 = text => createHash('sha256').update(text).digest('hex');

/** Serves `files` (url path → body) on 127.0.0.1; 404 for anything else. */
async function serve(files) {
  const server = http.createServer((req, res) => {
    const body = files[req.url];
    res.writeHead(body === undefined ? 404 : 200);
    res.end(body);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  return { base: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}

/** A release at `prefix` with `assets`, each a copy of BINARY, and their SHA256SUMS. */
function release(prefix, { assets = ASSETS, sums } = {}) {
  const files = Object.fromEntries(assets.map(asset => [`${prefix}/${asset}`, BINARY]));
  files[`${prefix}/SHA256SUMS`] = sums ?? assets.map(asset => `${sha256(BINARY)}  ${asset}\n`).join('');
  return files;
}

/**
 * Runs install.sh as a machine whose `uname -s`/`-m` say `os`/`arch`;
 * `sysctl` is what `sysctl -n sysctl.proc_translated` prints (null: no such
 * value, as on an Intel Mac), `noSha256sum` hides sha256sum and stubs shasum
 * over it. Resolves `{ status, output, dir }`.
 */
async function install(base, { os: osName = 'Linux', arch = 'x86_64', sysctl, noSha256sum = false, env = {} } = {}) {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'whiphand-install-'));
  const dir = path.join(scratch, 'bin');
  // Functions, not stubs on PATH: Git's sh.exe puts its own /usr/bin first.
  const stubs = [`uname() { case "$1" in -s) echo ${osName} ;; -m) echo ${arch} ;; esac; }`];
  if (sysctl !== undefined) {
    stubs.push(sysctl === null
      ? 'sysctl() { echo "sysctl: unknown oid" >&2; return 1; }'
      : `sysctl() { [ "$*" = "-n sysctl.proc_translated" ] && echo ${sysctl}; }`);
  }
  if (noSha256sum) {
    stubs.push(
      'sha256sum() { return 127; }',
      'shasum() { [ "$1 $2" = "-a 256" ] || return 2; shift 2; echo "used shasum" >&2; command sha256sum "$@"; }',
    );
  }
  const child = spawnRunner(['sh', '-c', `${stubs.join('\n')}\n. "$0"`, script.split(path.sep).join('/')], {
    env: {
      ...process.env,
      WHIPHAND_RELEASES_URL: base,
      WHIPHAND_INSTALL_DIR: dir.split(path.sep).join('/'),
      ...env,
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let output = '';
  child.stdout.on('data', chunk => { output += chunk; });
  child.stderr.on('data', chunk => { output += chunk; });
  const status = await new Promise(resolve => child.on('close', resolve));
  return { status, output, dir, cleanup: () => fs.rmSync(scratch, { recursive: true, force: true }) };
}

const INSTALLS = [
  { name: 'Linux x86_64', machine: { os: 'Linux', arch: 'x86_64' }, asset: 'whiphand-linux-x86_64' },
  { name: 'Linux amd64', machine: { os: 'Linux', arch: 'amd64' }, asset: 'whiphand-linux-x86_64' },
  { name: 'Linux aarch64', machine: { os: 'Linux', arch: 'aarch64' }, asset: 'whiphand-linux-aarch64' },
  { name: 'Linux arm64', machine: { os: 'Linux', arch: 'arm64' }, asset: 'whiphand-linux-aarch64' },
  { name: 'Apple silicon', machine: { os: 'Darwin', arch: 'arm64' }, asset: 'whiphand-macos-aarch64' },
  { name: 'Apple silicon under Rosetta', machine: { os: 'Darwin', arch: 'x86_64', sysctl: 1 }, asset: 'whiphand-macos-aarch64' },
  {
    name: 'a machine with shasum and no sha256sum',
    machine: { os: 'Darwin', arch: 'arm64', noSha256sum: true },
    asset: 'whiphand-macos-aarch64',
    shasum: true,
  },
];

for (const { name, machine, asset, shasum = false } of INSTALLS) {
  test(`install.sh installs ${asset} on ${name}`, async () => {
    // Only this machine's asset is served, so fetching any other one fails.
    const server = await serve(release('/latest/download', { assets: [asset] }));
    const run = await install(server.base, machine);
    try {
      assert.equal(run.status, 0, run.output);
      assert.match(run.output, new RegExp(`downloading .*/${asset}\\n`));
      assert.equal(fs.readFileSync(path.join(run.dir, 'whiphand'), 'utf8'), BINARY);
      assert.match(run.output, /installed .*whiphand \(1\.2\.3\)/);
      assert.equal(/used shasum/.test(run.output), shasum, run.output);
    } finally {
      run.cleanup();
      server.close();
    }
  });
}

test('install.sh installs the release WHIPHAND_VERSION names', async () => {
  const server = await serve(release('/download/v1.2.3'));
  const run = await install(server.base, { env: { WHIPHAND_VERSION: '1.2.3' } });
  try {
    assert.equal(run.status, 0, run.output);
    assert.ok(fs.existsSync(path.join(run.dir, 'whiphand')));
  } finally {
    run.cleanup();
    server.close();
  }
});

test('install.sh installs nothing when the checksum does not match', async () => {
  for (const noSha256sum of [false, true]) {
    const server = await serve(release('/latest/download', { sums: `${sha256('something else')}  whiphand-linux-x86_64\n` }));
    const run = await install(server.base, { noSha256sum });
    try {
      assert.notEqual(run.status, 0);
      assert.match(run.output, /checksum mismatch/);
      assert.ok(!fs.existsSync(path.join(run.dir, 'whiphand')));
    } finally {
      run.cleanup();
      server.close();
    }
  }
});

test('install.sh says the release has no build for this machine when the asset is missing', async () => {
  // An older release, from before the arm64 builds.
  const server = await serve(release('/download/v0.20.0', { assets: ['whiphand-linux-x86_64'] }));
  const run = await install(server.base, { arch: 'aarch64', env: { WHIPHAND_VERSION: '0.20.0' } });
  try {
    assert.notEqual(run.status, 0);
    assert.match(run.output, /v0\.20\.0 has no build for linux\/aarch64/);
    assert.ok(!fs.existsSync(path.join(run.dir, 'whiphand')));
  } finally {
    run.cleanup();
    server.close();
  }
});

const REFUSED = [
  { os: 'Darwin', arch: 'x86_64', sysctl: 0, why: /macOS build needs Apple silicon.*CONTRIBUTING\.md/ },
  { os: 'Darwin', arch: 'x86_64', sysctl: null, why: /macOS build needs Apple silicon.*CONTRIBUTING\.md/ },
  { os: 'FreeBSD', arch: 'amd64', why: /no Whiphand build for FreeBSD;.*CONTRIBUTING\.md/ },
  { os: 'Linux', arch: 'armv7l', why: /no Whiphand build for Linux on armv7l/ },
  { os: 'Linux', arch: 'i686', why: /no Whiphand build for Linux on i686/ },
  { os: 'MINGW64_NT-10.0-26100', arch: 'x86_64', why: /Windows .*install\.ps1/ },
  { os: 'MSYS_NT-10.0-26100', arch: 'x86_64', why: /Windows .*install\.ps1/ },
  { os: 'CYGWIN_NT-10.0-26100', arch: 'x86_64', why: /Windows .*install\.ps1/ },
];

test('install.sh refuses a machine there is no build for', async () => {
  const server = await serve(release('/latest/download'));
  try {
    for (const { why, ...machine } of REFUSED) {
      const run = await install(server.base, machine);
      try {
        assert.notEqual(run.status, 0, `${machine.os} ${machine.arch}: ${run.output}`);
        assert.match(run.output, why);
        assert.doesNotMatch(run.output, /downloading/);
        assert.ok(!fs.existsSync(path.join(run.dir, 'whiphand')));
      } finally {
        run.cleanup();
      }
    }
  } finally {
    server.close();
  }
});
