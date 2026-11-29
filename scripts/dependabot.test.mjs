import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parse } from 'yaml';

// Until this test existed, .github/dependabot.yml only covered GitHub Actions:
// the npm and cargo lockfiles never got update PRs and nobody noticed. This
// guard fails when a tracked lockfile has no matching Dependabot entry (a new
// workspace, another crate excluded from the root workspace), when an entry
// points at a lockfile that is gone, and when the agreed policy drifts
// (weekly, no held-back majors, Tauri grouped first).

const repoRoot = fileURLToPath(new URL('..', import.meta.url));
const config = parse(readFileSync(new URL('../.github/dependabot.yml', import.meta.url), 'utf8'));
const updates = config.updates ?? [];

const ECOSYSTEM_BY_LOCKFILE = { 'package-lock.json': 'npm', 'Cargo.lock': 'cargo' };

// git prints '/'-separated paths on every platform, so stay in path.posix.
const lockfiles = execFileSync('git', ['ls-files'], { cwd: repoRoot, encoding: 'utf8' })
  .split('\n')
  .map((line) => line.trim())
  .filter((file) => Object.hasOwn(ECOSYSTEM_BY_LOCKFILE, path.posix.basename(file)))
  .map((file) => {
    const dir = path.posix.dirname(file);
    return {
      file,
      ecosystem: ECOSYSTEM_BY_LOCKFILE[path.posix.basename(file)],
      directory: dir === '.' ? '/' : `/${dir}`,
    };
  });

const findEntry = (ecosystem, directory) =>
  updates.find((u) => u['package-ecosystem'] === ecosystem && u.directory === directory);

test('every tracked lockfile has a Dependabot entry', () => {
  assert.ok(lockfiles.length > 0, 'git ls-files found no package-lock.json or Cargo.lock');
  for (const { file, ecosystem, directory } of lockfiles) {
    assert.ok(
      findEntry(ecosystem, directory),
      `${file} has no Dependabot entry (package-ecosystem: ${ecosystem}, directory: ${directory})`,
    );
  }
});

test('no npm or cargo entry points at a missing lockfile, and github-actions is covered', () => {
  for (const u of updates) {
    const ecosystem = u['package-ecosystem'];
    if (ecosystem !== 'npm' && ecosystem !== 'cargo') continue;
    assert.ok(
      lockfiles.some((l) => l.ecosystem === ecosystem && l.directory === u.directory),
      `Dependabot ${ecosystem} entry for ${u.directory} has no tracked lockfile there`,
    );
  }
  assert.ok(findEntry('github-actions', '/'), 'no github-actions entry for directory /');
});

test('policy: version 2, weekly schedule, no ignored updates', () => {
  assert.equal(config.version, 2);
  for (const u of updates) {
    const label = `${u['package-ecosystem']} ${u.directory}`;
    assert.equal(u.schedule?.interval, 'weekly', `${label} is not on a weekly schedule`);
    assert.ok(!Object.hasOwn(u, 'ignore'), `${label} has an ignore key; majors must not be held back`);
  }
});

test('tauri is the first group for npm / and cargo /apps/desktop/src-tauri', () => {
  const cases = [
    ['npm', '/', ['@tauri-apps/*']],
    ['cargo', '/apps/desktop/src-tauri', ['tauri', 'tauri-*']],
  ];
  for (const [ecosystem, directory, patterns] of cases) {
    const label = `${ecosystem} ${directory}`;
    const entry = findEntry(ecosystem, directory);
    assert.ok(entry, `no Dependabot entry for ${label}`);
    const groups = entry.groups ?? {};
    assert.equal(Object.keys(groups)[0], 'tauri', `${label}: tauri must be the first group`);
    assert.deepEqual(groups.tauri.patterns, patterns, `${label}: tauri group patterns`);
    assert.ok(!Object.hasOwn(groups.tauri, 'update-types'), `${label}: tauri group must take every update type`);
  }
});

test('every *-minor-patch group catches all minor and patch updates', () => {
  let seen = 0;
  for (const u of updates) {
    for (const [name, group] of Object.entries(u.groups ?? {})) {
      if (!name.endsWith('-minor-patch')) continue;
      seen += 1;
      const label = `${u['package-ecosystem']} ${u.directory} group ${name}`;
      assert.deepEqual(group.patterns, ['*'], `${label}: patterns`);
      assert.deepEqual(group['update-types'], ['minor', 'patch'], `${label}: update-types`);
    }
  }
  assert.ok(seen > 0, 'no *-minor-patch groups found');
});
