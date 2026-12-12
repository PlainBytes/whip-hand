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
 * never touched), built there, and made to run a small command-only workflow
 * in a temp workspace: step `first` succeeds, step `second` fails until a
 * file named `go` exists in the workspace. The run folder it leaves is copied
 * byte for byte to `v<manifest version>-<release>/runs/<run id>/`, and the
 * entry in index.json records the tag, its commit and the manifest version.
 *
 * Run by hand, once per release; needs git, tar, npm and the network (for
 * `npm ci` of the release). The workflow itself spawns no agent and uses no
 * network.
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

/** Runs `argv` through the scripts' launch seam; a non-zero exit throws. */
function run(argv, opts = {}) {
  return runSync(argv, { stdio: ['ignore', 'pipe', 'inherit'], check: true, ...opts }).stdout;
}

/** How to start the release's CLI, read from its own package files. */
function cliOf(src) {
  const pkgPath = path.join(src, 'packages/cli/package.json');
  if (!fs.existsSync(pkgPath)) {
    throw new Error(`no packages/cli/package.json in the tag; this script knows only the TypeScript CLI`);
  }
  const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
  const bin = typeof pkg.bin === 'string' ? pkg.bin : pkg.bin?.whiphand;
  if (!bin) throw new Error('packages/cli/package.json has no whiphand bin');
  return { version: pkg.version, argv: [process.execPath, path.join(src, 'packages/cli', bin)] };
}

function main() {
  const tag = process.argv[2];
  if (!tag) {
    console.error('usage: node scripts/run-store-corpus.mjs <tag>');
    process.exit(2);
  }
  const commit = run(['git', 'rev-parse', '--verify', `${tag}^{commit}`], { cwd: repoRoot }).trim();

  // A fixed folder rather than a random one: the store records the workspace's
  // absolute path (`workdir`, and in early versions each artifact's), so a
  // fixed one keeps a regenerated fixture's diff to what really changed.
  const tmp = path.join(os.tmpdir(), 'whiphand-corpus');
  fs.rmSync(tmp, { recursive: true, force: true });
  fs.mkdirSync(tmp);
  try {
    const src = path.join(tmp, 'src');
    const ws = path.join(tmp, 'ws');
    const home = path.join(tmp, 'home');
    for (const d of [src, ws, home]) fs.mkdirSync(d);

    console.log(`unpacking ${tag} (${commit})`);
    const archive = path.join(tmp, 'src.tar');
    run(['git', 'archive', '--format=tar', '-o', archive, commit], { cwd: repoRoot });
    // Relative to `src`, so no drive letter reaches tar on Windows.
    run(['tar', '-x', '-f', '../src.tar'], { cwd: src });
    console.log('installing its dependencies');
    run(['npm', 'ci', '--ignore-scripts', '--no-audit', '--no-fund'], {
      cwd: src, stdio: ['ignore', 'ignore', 'inherit'],
    });
    const cli = cliOf(src);

    fs.mkdirSync(path.join(ws, '.whiphand/workflows'), { recursive: true });
    fs.writeFileSync(path.join(ws, '.whiphand/workflows/corpus.yaml'), WORKFLOW);
    // A home of its own: no user config, global workflows or secrets reach the run.
    const env = {
      ...process.env,
      HOME: home,
      USERPROFILE: home,
      APPDATA: home,
      XDG_CONFIG_HOME: home,
      WHIPHAND_CONFIG_HOME: home,
      NO_COLOR: '1',
    };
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
    fs.rmSync(dest, { recursive: true, force: true });
    fs.cpSync(runDir, path.join(dest, 'runs', runId), { recursive: true });

    const indexPath = path.join(CORPUS_DIR, 'index.json');
    const index = fs.existsSync(indexPath)
      ? JSON.parse(fs.readFileSync(indexPath, 'utf8'))
      : { runs: [] };
    index.runs = index.runs.filter(r => r.dir !== name);
    index.runs.push({ dir: name, tag, commit, release, manifestVersion: version, runId });
    index.runs.sort((a, b) => a.manifestVersion - b.manifestVersion
      || a.release.localeCompare(b.release, 'en', { numeric: true }));
    fs.writeFileSync(indexPath, `${JSON.stringify(index, null, 2)}\n`);
    console.log(`wrote ${path.relative(repoRoot, dest)} (run ${runId}, manifest v${version})`);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
