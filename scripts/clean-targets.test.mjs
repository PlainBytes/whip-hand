import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { tmpdir } from 'node:os';
import { MAX_TARGET_BYTES, clearOversizedTargets, targetDirs } from './package/clean-targets.mjs';

// Every deletion here happens inside a temporary folder, with a limit of a few
// bytes standing in for the real 10 GB.

function scratch() {
  return fs.mkdtempSync(path.join(tmpdir(), 'whiphand-clean-targets-'));
}

function fill(file, size) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, Buffer.alloc(size));
}

// A junction needs no privilege on Windows; the type is ignored elsewhere.
function linkDir(target, link) {
  fs.symlinkSync(target, link, 'junction');
}

test('the limit is 10 GB', () => {
  assert.equal(MAX_TARGET_BYTES, 10_000_000_000);
});

test('targetDirs names the two Rust target folders of a checkout', () => {
  const root = path.resolve(tmpdir(), 'checkout');

  assert.deepEqual(targetDirs(root), [
    path.join(root, 'target'),
    path.join(root, 'apps', 'desktop', 'src-tauri', 'target'),
  ]);
});

test('clearOversizedTargets deletes a folder over the limit and reports its size', () => {
  const root = scratch();
  try {
    const dir = path.join(root, 'target');
    fill(path.join(dir, 'artifact'), 11);

    assert.deepEqual(clearOversizedTargets({ dirs: [dir], maxBytes: 10 }), [{ dir, bytes: 11 }]);
    assert.equal(fs.existsSync(dir), false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('clearOversizedTargets keeps a folder of exactly the limit', () => {
  const root = scratch();
  try {
    const dir = path.join(root, 'target');
    fill(path.join(dir, 'artifact'), 10);

    assert.deepEqual(clearOversizedTargets({ dirs: [dir], maxBytes: 10 }), []);
    assert.equal(fs.existsSync(path.join(dir, 'artifact')), true);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('clearOversizedTargets counts files in nested folders', () => {
  const root = scratch();
  try {
    const dir = path.join(root, 'target');
    fill(path.join(dir, 'a'), 4);
    fill(path.join(dir, 'debug', 'b'), 4);
    fill(path.join(dir, 'debug', 'deps', 'c'), 4);

    assert.deepEqual(clearOversizedTargets({ dirs: [dir], maxBytes: 11 }), [{ dir, bytes: 12 }]);
    assert.equal(fs.existsSync(dir), false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('clearOversizedTargets judges each folder on its own size', () => {
  const root = scratch();
  try {
    const dirs = targetDirs(root);
    const [workspace, desktop] = dirs;
    // Only the second is over the limit.
    fill(path.join(workspace, 'artifact'), 8);
    fill(path.join(desktop, 'artifact'), 12);

    assert.deepEqual(clearOversizedTargets({ dirs, maxBytes: 10 }), [{ dir: desktop, bytes: 12 }]);
    assert.equal(fs.statSync(path.join(workspace, 'artifact')).size, 8);
    assert.equal(fs.existsSync(desktop), false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('clearOversizedTargets skips a missing folder', () => {
  const root = scratch();
  try {
    const missing = path.join(root, 'absent');

    assert.deepEqual(clearOversizedTargets({ dirs: [missing], maxBytes: 0 }), []);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('clearOversizedTargets never follows a symbolic link', () => {
  const root = scratch();
  try {
    const elsewhere = path.join(root, 'elsewhere');
    fill(path.join(elsewhere, 'artifact'), 100);

    const linked = path.join(root, 'linked-target');
    linkDir(elsewhere, linked);
    const dir = path.join(root, 'target');
    fill(path.join(dir, 'artifact'), 11);
    linkDir(elsewhere, path.join(dir, 'link'));

    assert.deepEqual(clearOversizedTargets({ dirs: [linked, dir], maxBytes: 10 }), [{ dir, bytes: 11 }]);
    assert.equal(fs.lstatSync(linked).isSymbolicLink(), true);
    assert.equal(fs.existsSync(path.join(elsewhere, 'artifact')), true);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
