#!/usr/bin/env node
/**
 * Adds one release's run folder to the run-store corpus
 * (crates/whiphand-core/tests/fixtures/run-store/), which
 * crates/whiphand-core/tests/run_store_corpus.rs lists, shows and resumes
 * with today's engine.
 *
 *   node scripts/run-store-corpus.mjs v0.1.4
 *
 * The tag is unpacked with `git archive` into a temp folder (this checkout is
 * never touched) and its CLI made ready there: a release with the TypeScript
 * CLI (0.1.x to 0.3.x, `packages/cli`) gets `npm ci` and its `src/main.ts` is
 * run with this node; a release with the Rust CLI (0.4.0 on,
 * `crates/whiphand-cli`) is built with `cargo build -p whiphand-cli`, into a
 * target folder inside the temp folder. That CLI then runs a small
 * command-only workflow in a temp workspace, with an environment of its own
 * (PATH, a temp home and, on Windows, what processes need to start; nothing
 * else of yours): step `first` succeeds, step `second` fails until a file
 * named `go` exists in the workspace. The run folder it leaves is copied byte
 * for byte to `v<manifest version>-<release>/runs/<run id>/`, and the entry in
 * index.json records the tag, its commit and the manifest version. A `pending`
 * run-store change in index.json that this release ships is resolved: its
 * `readerSchema` moves onto the new entry and `pending` is removed.
 *
 * Run by hand, once per release; needs git and tar, plus npm (TypeScript CLI)
 * or cargo (Rust CLI). The build may use the network (`npm ci`; cargo only
 * when its registry cache lacks a crate). The workflow itself spawns no agent
 * and uses no network. The temp folder is a new private one,
 * `<os temp dir>/whiphand-corpus-<random>`; before anything is kept, its path
 * is rewritten in the run folder to the fixed `<os temp dir>/whiphand-corpus`.
 *
 * Generating is supported on Linux and macOS only: on Windows the temp folder
 * sits under %USERPROFILE%, so every kept file would name the home folder and
 * be refused. The corpus test itself runs on every OS.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { runSync } from './lib/exec.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const CORPUS_DIR = path.join(repoRoot, 'crates/whiphand-core/tests/fixtures/run-store');

/** The workflow every corpus run executes. `second` fails until `go` exists. */
export const WORKFLOW = `name: corpus
steps:
  - id: first
    kind: command
    run: echo first >> first.txt && echo first ran
    output: first.log
  - id: second
    kind: command
    run: test -f go && echo second ran
    output: second.log
`;

/**
 * `index` (index.json's content) with `entry` added, replacing any entry for
 * the same folder, sorted by manifest version and then release. When the index
 * holds a `pending` run-store change (see the corpus README) and `entry` is the
 * newest run of the pending manifest version, the release ships that change:
 * the pending `readerSchema` moves onto `entry` and `pending` goes. Returns the
 * new index, the pending change it resolved (or null), and the pending change
 * it left (or null). `index` is not modified.
 */
export function addEntry(index, entry) {
  const byOrder = (a, b) => a.manifestVersion - b.manifestVersion
    || a.release.localeCompare(b.release, 'en', { numeric: true });
  const { pending, ...rest } = index;
  const added = { ...entry };
  const runs = [...(index.runs ?? []).filter(r => r.dir !== entry.dir), added].sort(byOrder);
  const resolves = pending
    && pending.manifestVersion === entry.manifestVersion
    && runs.at(-1) === added;
  if (resolves) added.readerSchema = pending.readerSchema;
  const out = { ...rest, runs };
  if (pending && !resolves) out.pending = pending;
  return { index: out, resolved: resolves ? pending : null, kept: pending && !resolves ? pending : null };
}

/** Runs `argv` through the scripts' launch seam; a non-zero exit throws. */
function run(argv, opts = {}) {
  return runSync(argv, { stdio: ['ignore', 'pipe', 'inherit'], check: true, ...opts }).stdout;
}

/** The `version` of a Cargo.toml `[package]` (or its `[workspace.package]`). */
function cargoVersion(toml, section) {
  const body = toml.split(/^\[/m).find(part => part.startsWith(`${section}]`)) ?? '';
  return body.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
}

/** The TypeScript CLI (0.1.x to 0.3.x): install, then run `src/main.ts` with node. */
function typescriptCli(src) {
  const pkg = JSON.parse(fs.readFileSync(path.join(src, 'packages/cli/package.json'), 'utf8'));
  const bin = typeof pkg.bin === 'string' ? pkg.bin : pkg.bin?.whiphand;
  if (!bin) throw new Error('packages/cli/package.json has no whiphand bin');
  console.log('installing its dependencies');
  run(['npm', 'ci', '--ignore-scripts', '--no-audit', '--no-fund'], {
    cwd: src, stdio: ['ignore', 'ignore', 'inherit'],
  });
  return { version: pkg.version, argv: [process.execPath, path.join(src, 'packages/cli', bin)] };
}

/** The Rust CLI (0.4.0 on): build it, offline when the registry cache allows. */
function rustCli(src, targetDir) {
  const own = fs.readFileSync(path.join(src, 'crates/whiphand-cli/Cargo.toml'), 'utf8');
  const version = /^version\.workspace\s*=\s*true/m.test(own)
    ? cargoVersion(fs.readFileSync(path.join(src, 'Cargo.toml'), 'utf8'), 'workspace.package')
    : cargoVersion(own, 'package');
  if (!version) throw new Error('no version in crates/whiphand-cli/Cargo.toml');
  const env = { ...process.env, CARGO_TARGET_DIR: targetDir };
  const build = offline => runSync(
    ['cargo', 'build', '--locked', '-p', 'whiphand-cli', ...(offline ? ['--offline'] : [])],
    { cwd: src, env, stdio: ['ignore', 'inherit', 'inherit'] },
  ).status === 0;
  console.log('building its CLI');
  if (!build(true)) {
    console.log('the offline build failed; building again with the network');
    if (!build(false)) throw new Error('cargo build -p whiphand-cli failed');
  }
  const exe = path.join(targetDir, 'debug', process.platform === 'win32' ? 'whiphand.exe' : 'whiphand');
  return { version, argv: [exe] };
}

/** How to start the release's CLI, by which one the tag ships. */
function cliOf(src, targetDir) {
  if (fs.existsSync(path.join(src, 'crates/whiphand-cli/Cargo.toml'))) return rustCli(src, targetDir);
  if (fs.existsSync(path.join(src, 'packages/cli/package.json'))) return typescriptCli(src);
  throw new Error('the tag has neither crates/whiphand-cli nor packages/cli');
}

/**
 * The old CLI's whole environment: PATH, a home of its own (no user config,
 * global workflows or secrets reach the run) and, on Windows, what a process
 * needs to start. Nothing else of the caller's: no keys, user or host names.
 */
export function corpusEnv(home, from = process.env, platform = process.platform) {
  const pick = name => Object.keys(from).find(k => (platform === 'win32'
    ? k.toUpperCase() === name.toUpperCase() : k === name));
  const env = {};
  // No ProgramFiles: on Windows a release finds Git's sh only through `git` on
  // PATH, not through its `%ProgramFiles%\Git` fallback.
  const pass = platform === 'win32'
    ? ['PATH', 'SystemRoot', 'ComSpec', 'PATHEXT', 'TEMP', 'TMP']
    : ['PATH'];
  for (const name of pass) {
    const key = pick(name);
    if (key !== undefined) env[key] = from[key];
  }
  return {
    ...env,
    HOME: home,
    USERPROFILE: home,
    APPDATA: home,
    XDG_CONFIG_HOME: home,
    WHIPHAND_CONFIG_HOME: home,
    NO_COLOR: '1',
  };
}

/** A stand-in for this machine's name wherever a release records it. */
export const CORPUS_HOST = 'corpus-host';

/**
 * Since manifest version 5 `run.json` records `pidScope`, the platform and
 * this machine's hostname (plus a PID-namespace id). The hostname is the one
 * byte the script changes: it becomes CORPUS_HOST, in that value only. The
 * scope only matters for a run still marked running, and a corpus run is
 * failed, so readers treat both values alike.
 */
export function scrubHostname(file, host = os.hostname(), platform = process.platform) {
  const text = fs.readFileSync(file, 'utf8');
  // Windows hostnames compare without case.
  const fold = v => (platform === 'win32' ? v.toLowerCase() : v);
  const scrubbed = text.replace(/("pidScope"\s*:\s*"[^":]*:)([^"]*)"/, (whole, head, rest) => {
    const name = rest.slice(0, host.length);
    const after = rest.slice(host.length);
    return fold(name) === fold(host) && (after === '' || after.startsWith(':'))
      ? `${head}${CORPUS_HOST}${after}"`
      : whole;
  });
  if (scrubbed !== text) fs.writeFileSync(file, scrubbed);
}

/**
 * `text` with every path under the temp folder `actual` moved under `fixed`:
 * `actual` itself, or `actual` followed by anything that cannot continue a
 * folder name (`/`, a quote, a space, the end). A longer name that merely
 * starts with `actual` (`…/whiphand-corpus-abc123x`) is left alone.
 */
export function scrubTempDir(text, actual, fixed) {
  const escaped = actual.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return text.replace(new RegExp(`${escaped}(?![A-Za-z0-9._-])`, 'g'), () => fixed);
}

/**
 * Rewrites the random temp folder's path to the fixed one in every UTF-8 file
 * under `dir`, so a regenerated fixture differs only where the run did.
 * `pairs` are [actual, fixed] pairs, applied in order. A file that is not
 * valid UTF-8 is left as it is (a run folder holds only text; refuseLeaks
 * still reads every file).
 */
function scrubTempDirs(dir, pairs) {
  const decoder = new TextDecoder('utf-8', { fatal: true });
  for (const entry of fs.readdirSync(dir, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const full = path.join(entry.parentPath, entry.name);
    let text;
    try {
      text = decoder.decode(fs.readFileSync(full));
    } catch {
      continue;
    }
    const scrubbed = pairs.reduce((t, [actual, fixed]) => scrubTempDir(t, actual, fixed), text);
    if (scrubbed !== text) fs.writeFileSync(full, scrubbed);
  }
}

/** The corpus index, or an empty one when there is none yet. */
function readIndex(file) {
  let text;
  try {
    text = fs.readFileSync(file, 'utf8');
  } catch (err) {
    if (err.code === 'ENOENT') return { runs: [] };
    throw err;
  }
  return JSON.parse(text);
}

/** Throws when a kept file names this machine, its user or home, or an env value. */
function refuseLeaks(dir, runEnv) {
  const user = os.userInfo().username;
  const needles = new Set([os.hostname(), user, os.homedir()]);
  // The values the old CLI got from the caller, not the ones the script set
  // (those name the temp folder). PATH is left out: its system entries
  // (`/bin`) are named by any shell command, and a private one sits in the home.
  for (const [k, v] of Object.entries(runEnv)) {
    if (k.toUpperCase() !== 'PATH' && process.env[k] === v && v.length >= 4) needles.add(v);
  }
  const fold = v => (process.platform === 'win32' ? v.toLowerCase() : v);
  for (const entry of fs.readdirSync(dir, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const full = path.join(entry.parentPath, entry.name);
    const text = fold(fs.readFileSync(full, 'utf8'));
    for (const needle of needles) {
      if (needle && text.includes(fold(needle))) {
        throw new Error(`${full} contains '${needle}'; it must not be kept in the corpus`);
      }
    }
  }
}

function main() {
  const tag = process.argv[2];
  if (!tag) {
    console.error('usage: node scripts/run-store-corpus.mjs <tag>');
    process.exit(2);
  }
  const commit = run(['git', 'rev-parse', '--verify', `${tag}^{commit}`], { cwd: repoRoot }).trim();

  // A new folder with a random name, private to this user, so nobody else's
  // folder or file is ever written into. The store records the workspace's
  // absolute path (`workdir`, and in early versions each artifact's), so the
  // kept copy names the fixed `<os temp dir>/whiphand-corpus` instead (only
  // ever as text; nothing is written there), which keeps a regenerated
  // fixture's diff to what really changed. On macOS the temp dir is a
  // symlink and a CLI may record the real path, so both forms are rewritten,
  // the longer real one first.
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'whiphand-corpus-'));
  try {
    const fixed = path.join(os.tmpdir(), 'whiphand-corpus');
    const tempPairs = [
      [fs.realpathSync(tmp), path.join(fs.realpathSync(os.tmpdir()), 'whiphand-corpus')],
      [tmp, fixed],
    ];
    const src = path.join(tmp, 'src');
    const ws = path.join(tmp, 'ws');
    const home = path.join(tmp, 'home');
    for (const d of [src, ws, home]) fs.mkdirSync(d);

    console.log(`unpacking ${tag} (${commit})`);
    const archive = path.join(tmp, 'src.tar');
    run(['git', 'archive', '--format=tar', '-o', archive, commit], { cwd: repoRoot });
    // Relative to `src`, so no drive letter reaches tar on Windows.
    run(['tar', '-x', '-f', '../src.tar'], { cwd: src });
    const cli = cliOf(src, path.join(tmp, 'target'));

    fs.mkdirSync(path.join(ws, '.whiphand/workflows'), { recursive: true });
    fs.writeFileSync(path.join(ws, '.whiphand/workflows/corpus.yaml'), WORKFLOW);
    const env = corpusEnv(home);
    console.log(`running the corpus workflow with whiphand ${cli.version}`);
    const status = runSync([...cli.argv, 'run', 'corpus', '--yes'], {
      cwd: ws, env, stdio: ['ignore', 'inherit', 'inherit'],
    }).status;
    if (status === 0) throw new Error('the corpus run succeeded; it must stop failed at step second');

    const runsDir = path.join(ws, '.whiphand/runs');
    const ids = fs.readdirSync(runsDir);
    if (ids.length !== 1) throw new Error(`expected one run, found ${ids.length}`);
    const runId = ids[0];
    const runDir = path.join(runsDir, runId);
    const manifest = JSON.parse(fs.readFileSync(path.join(runDir, 'run.json'), 'utf8'));
    if (manifest.status !== 'failed') {
      throw new Error(`the run is ${manifest.status}, not failed`);
    }
    const version = manifest.version;
    const release = cli.version;
    const name = `v${version}-${release}`;
    const dest = path.join(CORPUS_DIR, name);
    // Scrubbed and checked in the temp folder first, so a refused run never
    // reaches the corpus and the entry already there stays.
    const kept = path.join(tmp, 'kept');
    fs.cpSync(runDir, kept, { recursive: true });
    scrubHostname(path.join(kept, 'run.json'));
    scrubTempDirs(kept, tempPairs);
    refuseLeaks(kept, env);
    fs.rmSync(dest, { recursive: true, force: true });
    fs.cpSync(kept, path.join(dest, 'runs', runId), { recursive: true });

    const indexPath = path.join(CORPUS_DIR, 'index.json');
    const index = readIndex(indexPath);
    const { index: updated, resolved, kept: stillPending } = addEntry(index, {
      dir: name, tag, commit, release, manifestVersion: version, runId,
    });
    fs.writeFileSync(indexPath, `${JSON.stringify(updated, null, 2)}\n`);
    console.log(`wrote ${path.relative(repoRoot, dest)} (run ${runId}, manifest v${version})`);
    if (resolved) {
      console.log(`resolved the pending run-store change (reader schema ${resolved.readerSchema}: `
        + `${resolved.note}): recorded it on ${name} and removed \`pending\` from index.json`);
      console.log(`check that ${tag} really ships that change before you commit: the pending `
        + `change is resolved onto any newest run of manifest version ${resolved.manifestVersion}`);
    } else if (stillPending) {
      console.log(`left \`pending\` in index.json: it is for manifest version `
        + `${stillPending.manifestVersion}, and ${name} is not the newest run of that version`);
    }
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
