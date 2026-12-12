import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { CORPUS_HOST, addEntry, corpusEnv, scrubHostname, scrubTempDir } from './run-store-corpus.mjs';

// The corpus generator runs an old CLI on the caller's machine and keeps what
// it writes, so nothing of the caller's may reach the run or the kept files:
// the environment is an allowlist, and the hostname in `pidScope` is replaced.

const HOME_VARS = {
  HOME: '/h',
  USERPROFILE: '/h',
  APPDATA: '/h',
  XDG_CONFIG_HOME: '/h',
  WHIPHAND_CONFIG_HOME: '/h',
  NO_COLOR: '1',
};

test('corpusEnv on Linux passes only PATH and the temp home', () => {
  const env = corpusEnv('/h', {
    PATH: '/usr/bin', USER: 'someone', HOSTNAME: 'box', OPENAI_API_KEY: 'sk', HOME: '/home/someone',
  }, 'linux');
  assert.deepEqual(env, { PATH: '/usr/bin', ...HOME_VARS });
});

test('corpusEnv on Windows also passes what a process needs to start, in any case', () => {
  const env = corpusEnv('/h', {
    Path: 'C:\\bin',
    SYSTEMROOT: 'C:\\Windows',
    ComSpec: 'C:\\Windows\\cmd.exe',
    pathext: '.EXE',
    TEMP: 'C:\\t',
    TMP: 'C:\\t',
    USERNAME: 'someone',
    COMPUTERNAME: 'BOX',
    ANTHROPIC_API_KEY: 'sk',
    ProgramFiles: 'C:\\Program Files',
  }, 'win32');
  assert.deepEqual(env, {
    Path: 'C:\\bin',
    SYSTEMROOT: 'C:\\Windows',
    ComSpec: 'C:\\Windows\\cmd.exe',
    pathext: '.EXE',
    TEMP: 'C:\\t',
    TMP: 'C:\\t',
    ...HOME_VARS,
  });
});

/** Writes `text` as a run.json, scrubs it and returns what is left. */
function scrub(text, host, platform) {
  const dir = mkdtempSync(path.join(tmpdir(), 'whiphand-corpus-test-'));
  try {
    const file = path.join(dir, 'run.json');
    writeFileSync(file, text);
    scrubHostname(file, host, platform);
    return readFileSync(file, 'utf8');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('scrubHostname replaces the host in pidScope only', () => {
  const text = '{\n  "workflow": "box",\n  "pidScope": "linux:box:pid:[4026531836]",\n  "note": "box"\n}\n';
  assert.equal(
    scrub(text, 'box', 'linux'),
    `{\n  "workflow": "box",\n  "pidScope": "linux:${CORPUS_HOST}:pid:[4026531836]",\n  "note": "box"\n}\n`,
  );
  assert.equal(
    scrub('{"pidScope": "darwin:box"}', 'box', 'darwin'),
    `{"pidScope": "darwin:${CORPUS_HOST}"}`,
  );
});

test('scrubHostname ignores case on Windows only', () => {
  assert.equal(
    scrub('{"pidScope": "win32:MyBox"}', 'mybox', 'win32'),
    `{"pidScope": "win32:${CORPUS_HOST}"}`,
  );
  assert.equal(scrub('{"pidScope": "linux:MyBox"}', 'mybox', 'linux'), '{"pidScope": "linux:MyBox"}');
});

test('scrubHostname leaves another host, or a longer name, alone', () => {
  for (const text of [
    '{"pidScope": "linux:other:pid:[1]"}',
    '{"pidScope": "linux:boxer:pid:[1]"}',
    '{"workflow": "box"}',
  ]) {
    assert.equal(scrub(text, 'box', 'linux'), text);
  }
});

// The run happens in a random private temp folder; the kept files name the
// fixed one, so a regenerated fixture differs only where the run did.

const ACTUAL = '/tmp/whiphand-corpus-abc123';
const FIXED = '/tmp/whiphand-corpus';

test('scrubTempDir moves the folder and every path under it to the fixed folder', () => {
  const text = '{"workdir": "/tmp/whiphand-corpus-abc123/ws",\n'
    + '"WHIPHAND_BIN":"/tmp/whiphand-corpus-abc123/target/debug/whiphand",\n'
    + '"root":"/tmp/whiphand-corpus-abc123"}\n'
    + 'wrote artifact /tmp/whiphand-corpus-abc123/ws/x.log (86B)\n';
  assert.equal(
    scrubTempDir(text, ACTUAL, FIXED),
    '{"workdir": "/tmp/whiphand-corpus/ws",\n'
    + '"WHIPHAND_BIN":"/tmp/whiphand-corpus/target/debug/whiphand",\n'
    + '"root":"/tmp/whiphand-corpus"}\n'
    + 'wrote artifact /tmp/whiphand-corpus/ws/x.log (86B)\n',
  );
});

test('scrubTempDir maps the real path of a symlinked temp dir to its own fixed form', () => {
  const real = '/private/var/folders/xy/T/whiphand-corpus-abc123';
  const link = '/var/folders/xy/T/whiphand-corpus-abc123';
  const pairs = [
    [real, '/private/var/folders/xy/T/whiphand-corpus'],
    [link, '/var/folders/xy/T/whiphand-corpus'],
  ];
  const text = `"${real}/ws" "${link}/ws"`;
  assert.equal(
    pairs.reduce((t, [a, f]) => scrubTempDir(t, a, f), text),
    '"/private/var/folders/xy/T/whiphand-corpus/ws" "/var/folders/xy/T/whiphand-corpus/ws"',
  );
});

test('scrubTempDir leaves a longer name or another folder alone', () => {
  for (const text of [
    '/tmp/whiphand-corpus-abc123x/ws',
    '/tmp/whiphand-corpus-abc123.old',
    '/tmp/whiphand-corpus-abc124/ws',
    '/tmp/whiphand-corpus/ws',
  ]) {
    assert.equal(scrubTempDir(text, ACTUAL, FIXED), text);
  }
});

test('scrubTempDir treats the folder path literally, not as a pattern', () => {
  assert.equal(scrubTempDir('/t/a.b+c/ws /t/aXb+c/ws', '/t/a.b+c', '/t/f'), '/t/f/ws /t/aXb+c/ws');
});

// Adding a release's run resolves the pending run-store change it ships, so
// the release-time step is the one generator command.

const run = (dir, manifestVersion, release, extra = {}) => ({
  dir, tag: `v${release}`, commit: 'c', release, manifestVersion, runId: `r-${dir}`, ...extra,
});
const INDEX = {
  runs: [run('v3-0.1.4', 3, '0.1.4'), run('v5-0.21.0', 5, '0.21.0', { readerSchema: 'aaaa' })],
};
const PENDING = { readerSchema: 'bbbb', manifestVersion: 5, note: 'steps record x' };

test('addEntry sorts by manifest version, then release, and keeps the fields already there', () => {
  const { index, resolved, kept } = addEntry(INDEX, run('v4-0.1.5', 4, '0.1.5'));
  assert.deepEqual(index.runs.map(r => r.dir), ['v3-0.1.4', 'v4-0.1.5', 'v5-0.21.0']);
  assert.equal(index.runs[2].readerSchema, 'aaaa');
  assert.equal(index.runs[1].readerSchema, undefined);
  assert.equal(resolved, null);
  assert.equal(kept, null);
  assert.equal('pending' in index, false);
});

test('addEntry replaces the entry for the same folder', () => {
  const again = run('v3-0.1.4', 3, '0.1.4', { runId: 'new' });
  const { index } = addEntry(INDEX, again);
  assert.deepEqual(index.runs.map(r => r.runId), ['new', 'r-v5-0.21.0']);
});

test('addEntry moves the pending reader schema onto the release that ships it', () => {
  const before = { ...INDEX, pending: PENDING };
  const { index, resolved, kept } = addEntry(before, run('v5-0.22.0', 5, '0.22.0'));
  assert.equal('pending' in index, false);
  assert.equal(index.runs.at(-1).dir, 'v5-0.22.0');
  assert.equal(index.runs.at(-1).readerSchema, 'bbbb');
  assert.equal(index.runs.at(-2).readerSchema, 'aaaa');
  assert.deepEqual(resolved, PENDING);
  assert.equal(kept, null);
  assert.deepEqual(before.pending, PENDING, 'the input is not modified');
  assert.equal(before.runs.length, 2);
});

test('addEntry resolves a pending manifest version bump with its first run', () => {
  const pending = { readerSchema: 'cccc', manifestVersion: 6, note: 'version 6' };
  const { index, resolved } = addEntry({ ...INDEX, pending }, run('v6-0.30.0', 6, '0.30.0'));
  assert.equal('pending' in index, false);
  assert.equal(index.runs.at(-1).readerSchema, 'cccc');
  assert.deepEqual(resolved, pending);
});

test('addEntry keeps pending for a run of another version, or an older release', () => {
  for (const entry of [run('v4-0.1.5', 4, '0.1.5'), run('v5-0.3.5', 5, '0.3.5')]) {
    const { index, resolved, kept } = addEntry({ ...INDEX, pending: PENDING }, entry);
    assert.deepEqual(index.pending, PENDING, entry.dir);
    assert.equal(resolved, null, entry.dir);
    assert.deepEqual(kept, PENDING, entry.dir);
    assert.equal(index.runs.find(r => r.dir === entry.dir).readerSchema, undefined, entry.dir);
  }
});
