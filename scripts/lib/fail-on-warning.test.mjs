import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';

const preload = new URL('./fail-on-warning.mjs', import.meta.url).href;

function runWithPreload(code) {
  return spawnSync(process.execPath, ['--import', preload, '-e', code], { encoding: 'utf8' });
}

test('a process warning makes the run exit non-zero and names the warning', () => {
  const result = runWithPreload("process.emitWarning('probe', 'DeprecationWarning')");
  assert.equal(result.status, 1, `stderr: ${result.stderr}`);
  assert.match(result.stderr, /fail-on-warning: .*DeprecationWarning: probe/);
});

test('a script that emits no warning exits 0', () => {
  const result = runWithPreload("console.log('quiet')");
  assert.equal(result.status, 0, `stderr: ${result.stderr}`);
  assert.equal(result.stdout.trim(), 'quiet');
  assert.doesNotMatch(result.stderr, /fail-on-warning/);
});

test('an explicit non-zero exit code is left alone when there is no warning', () => {
  const result = runWithPreload('process.exitCode = 3');
  assert.equal(result.status, 3);
});
