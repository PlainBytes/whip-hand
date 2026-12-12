import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { validateUpdaterJson } from './package/updater-json.mjs';

// The check release.yml's publish job runs on the draft's final latest.json.
// The good fixture has the shape tauri-action (action-v1.0.0) writes: api.github.com
// asset urls, each platform under `{os}-{arch}` and `{os}-{arch}-{installer}`.

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const script = path.join(root, 'scripts/package/updater-json.mjs');

const repo = 'PlainBytes/whip-hand';
const tag = 'v0.22.0';
const assets = [
  { id: 101, name: 'Whiphand_0.22.0_amd64.AppImage' },
  { id: 102, name: 'Whiphand_0.22.0_amd64.AppImage.sig' },
  { id: 103, name: 'Whiphand_0.22.0_amd64.deb' },
  { id: 104, name: 'Whiphand_0.22.0_amd64.deb.sig' },
  { id: 201, name: 'Whiphand_0.22.0_x64-setup.exe' },
  { id: 202, name: 'Whiphand_0.22.0_x64-setup.exe.sig' },
  { id: 301, name: 'Whiphand_0.22.0_aarch64.dmg' },
  { id: 302, name: 'Whiphand_aarch64.app.tar.gz' },
  { id: 303, name: 'Whiphand_aarch64.app.tar.gz.sig' },
  { id: 400, name: 'latest.json' },
];
const api = id => `https://api.github.com/repos/${repo}/releases/assets/${id}`;
const entry = id => ({ signature: `minisign-signature-${id}`, url: api(id) });

function goodManifest() {
  return {
    version: '0.22.0',
    notes: '',
    pub_date: '2026-12-12T11:01:45.382Z',
    platforms: {
      'linux-x86_64': entry(101),
      'linux-x86_64-appimage': entry(101),
      'linux-x86_64-deb': entry(103),
      'windows-x86_64': entry(201),
      'windows-x86_64-nsis': entry(201),
      'darwin-aarch64': entry(302),
      'darwin-aarch64-app': entry(302),
    },
  };
}

const check = (manifest, options = {}) => validateUpdaterJson(manifest, { tag, repo, assets, ...options });

test('a latest.json with every platform, signed, pointing at this release passes', () => {
  assert.deepEqual(check(goodManifest()), []);
});

test('only the installer-suffixed keys are enough for a platform', () => {
  const manifest = goodManifest();
  delete manifest.platforms['linux-x86_64'];
  delete manifest.platforms['windows-x86_64'];
  delete manifest.platforms['darwin-aarch64'];
  assert.deepEqual(check(manifest), []);
});

test('browser download urls of this tag and an existing asset pass', () => {
  const manifest = goodManifest();
  manifest.platforms['darwin-aarch64'].url = `https://github.com/${repo}/releases/download/${tag}/Whiphand_aarch64.app.tar.gz`;
  assert.deepEqual(check(manifest), []);
});

test('a missing platform fails', () => {
  const manifest = goodManifest();
  delete manifest.platforms['darwin-aarch64'];
  delete manifest.platforms['darwin-aarch64-app'];
  assert.deepEqual(check(manifest), ['platforms has no darwin-aarch64 entry (nor a darwin-aarch64-<installer> one)']);
});

test('the wrong version fails', () => {
  const manifest = goodManifest();
  manifest.version = '0.21.0';
  assert.deepEqual(check(manifest), ['version is "0.21.0", expected "0.22.0" (the tag v0.22.0)']);
});

test('an empty or missing signature fails', () => {
  const manifest = goodManifest();
  manifest.platforms['windows-x86_64'].signature = '  ';
  delete manifest.platforms['darwin-aarch64-app'].signature;
  assert.deepEqual(check(manifest), [
    'platforms["windows-x86_64"].signature is empty',
    'platforms["darwin-aarch64-app"].signature is empty',
  ]);
});

test('a url to another tag fails', () => {
  const manifest = goodManifest();
  manifest.platforms['linux-x86_64'].url = `https://github.com/${repo}/releases/download/v0.21.0/Whiphand_0.22.0_amd64.AppImage`;
  assert.deepEqual(check(manifest), [
    `platforms["linux-x86_64"].url: https://github.com/${repo}/releases/download/v0.21.0/Whiphand_0.22.0_amd64.AppImage points at v0.21.0, not v0.22.0`,
  ]);
});

test('a url to a missing asset fails, in either form', () => {
  const manifest = goodManifest();
  manifest.platforms['darwin-aarch64'].url = api(999);
  manifest.platforms['darwin-aarch64-app'].url = `https://github.com/${repo}/releases/download/${tag}/Whiphand_x64.app.tar.gz`;
  assert.deepEqual(check(manifest), [
    `platforms["darwin-aarch64"].url: ${api(999)} is not an asset of the v0.22.0 release`,
    `platforms["darwin-aarch64-app"].url: https://github.com/${repo}/releases/download/${tag}/Whiphand_x64.app.tar.gz names Whiphand_x64.app.tar.gz, which is not an asset of the v0.22.0 release`,
  ]);
});

test('a url of another repo or host fails', () => {
  const manifest = goodManifest();
  manifest.platforms['windows-x86_64'].url = 'https://api.github.com/repos/someone/else/releases/assets/201';
  manifest.platforms['windows-x86_64-nsis'].url = 'https://example.com/Whiphand_0.22.0_x64-setup.exe';
  const problems = check(manifest);
  assert.equal(problems.length, 2);
  assert.match(problems[0], /^platforms\["windows-x86_64"\]\.url: .* is not a release asset url of PlainBytes\/whip-hand$/);
  assert.match(problems[1], /^platforms\["windows-x86_64-nsis"\]\.url: .* is not a release asset url of PlainBytes\/whip-hand$/);
});

test('a url to the wrong kind of file fails', () => {
  const manifest = goodManifest();
  manifest.platforms['darwin-aarch64'] = entry(301); // the .dmg, not the updater archive
  manifest.platforms['linux-x86_64-appimage'] = entry(102); // the .sig
  assert.deepEqual(check(manifest), [
    'platforms["linux-x86_64-appimage"].url names Whiphand_0.22.0_amd64.AppImage.sig, expected a .AppImage file',
    'platforms["darwin-aarch64"].url names Whiphand_0.22.0_aarch64.dmg, expected a .app.tar.gz file',
  ]);
});

test('an asset id url cannot be checked without the asset list', () => {
  const problems = check(goodManifest(), { assets: null });
  assert.equal(problems.length, 7);
  assert.match(problems[0], /names an asset by id, and no asset list was given/);
});

test('a manifest that is not an object, or has no platforms, fails', () => {
  assert.deepEqual(check(null), ['latest.json is not a JSON object']);
  assert.deepEqual(check({ version: '0.22.0' }), ['platforms is missing or not an object']);
});

function runCli(manifest, extra = []) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'updater-json-'));
  try {
    fs.writeFileSync(path.join(dir, 'latest.json'), JSON.stringify(manifest));
    fs.writeFileSync(path.join(dir, 'assets.json'), JSON.stringify(assets));
    return spawnSync(process.execPath, [
      script, path.join(dir, 'latest.json'), '--tag', tag, '--repo', repo, '--assets', path.join(dir, 'assets.json'), ...extra,
    ], { encoding: 'utf8' });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

test('the command exits 0 on a good latest.json', () => {
  const result = runCli(goodManifest());
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /ok {4}latest\.json is version 0\.22\.0/);
});

test('the command exits non-zero and names each problem on a bad latest.json', () => {
  const manifest = goodManifest();
  manifest.version = '0.21.0';
  delete manifest.platforms['linux-x86_64'];
  delete manifest.platforms['linux-x86_64-appimage'];
  delete manifest.platforms['linux-x86_64-deb'];
  const result = runCli(manifest);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /FAIL {2}version is "0\.21\.0"/);
  assert.match(result.stderr, /FAIL {2}platforms has no linux-x86_64 entry/);
});

test('the command refuses to run without the asset list', () => {
  const result = spawnSync(process.execPath, [script, 'latest.json', '--tag', tag, '--repo', repo], { encoding: 'utf8' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /usage: updater-json\.mjs/);
});
