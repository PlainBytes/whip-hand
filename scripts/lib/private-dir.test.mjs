import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { claimableProblem, claimPrivateDir } from './private-dir.mjs';

const stat = ({ link = false, dir = true, uid = 1000, mode = 0o700 } = {}) => ({
  isSymbolicLink: () => link,
  isDirectory: () => dir,
  uid,
  mode,
});
const posix = { platform: 'linux', uid: 1000 };

test('claimableProblem accepts a private directory we own', () => {
  assert.equal(claimableProblem(stat(), posix), null);
});

test('claimableProblem refuses symlinks, non-directories, foreign owners and open modes', () => {
  assert.match(claimableProblem(stat({ link: true }), posix), /symbolic link/);
  assert.match(claimableProblem(stat({ dir: false }), posix), /not a directory/);
  assert.match(claimableProblem(stat({ uid: 0 }), posix), /another user/);
  assert.ok(claimableProblem(stat({ mode: 0o750 }), posix));
  assert.ok(claimableProblem(stat({ mode: 0o707 }), posix));
});

test('claimableProblem ignores uid and mode on win32', () => {
  const win = { platform: 'win32', uid: undefined };
  assert.equal(claimableProblem(stat({ uid: 0, mode: 0o777 }), win), null);
  assert.ok(claimableProblem(stat({ link: true }), win));
  assert.ok(claimableProblem(stat({ dir: false }), win));
});

function withTemp(fn) {
  const base = fs.mkdtempSync(path.join(os.tmpdir(), 'private-dir-test-'));
  try {
    return fn(base);
  } finally {
    fs.rmSync(base, { recursive: true, force: true });
  }
}

test('a new claim creates the directory and its pid file; release removes it', () => {
  withTemp(base => {
    const dir = path.join(base, 'demo');
    const release = claimPrivateDir(dir);
    assert.ok(fs.statSync(dir).isDirectory());
    assert.equal(fs.readFileSync(path.join(dir, 'pid'), 'utf8'), String(process.pid));
    release();
    assert.equal(fs.existsSync(dir), false);
  });
});

test('a second claim while the owner is alive fails and leaves the directory', () => {
  withTemp(base => {
    const dir = path.join(base, 'demo');
    claimPrivateDir(dir);
    assert.throws(() => claimPrivateDir(dir, { isAlive: () => true }), /another process/);
    assert.equal(fs.readFileSync(path.join(dir, 'pid'), 'utf8'), String(process.pid));
  });
});

test('a stale directory is taken over', () => {
  withTemp(base => {
    const dir = path.join(base, 'demo');
    claimPrivateDir(dir);
    fs.writeFileSync(path.join(dir, 'leftover'), 'x');
    const release = claimPrivateDir(dir, { isAlive: () => false });
    assert.equal(fs.existsSync(path.join(dir, 'leftover')), false);
    assert.ok(fs.existsSync(path.join(dir, 'pid')));
    release();
  });
});

test('a directory without a pid file is taken over', () => {
  withTemp(base => {
    const dir = path.join(base, 'demo');
    claimPrivateDir(dir);
    fs.rmSync(path.join(dir, 'pid'));
    const release = claimPrivateDir(dir, { isAlive: () => true });
    assert.ok(fs.existsSync(path.join(dir, 'pid')));
    release();
  });
});

test('a regular file at the path is refused and left untouched', () => {
  withTemp(base => {
    const file = path.join(base, 'demo');
    fs.writeFileSync(file, 'keep');
    assert.throws(() => claimPrivateDir(file, { isAlive: () => false }), /not a directory/);
    assert.equal(fs.readFileSync(file, 'utf8'), 'keep');
  });
});
