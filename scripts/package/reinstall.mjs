#!/usr/bin/env node
/**
 * Builds the desktop `.deb` and swaps it in for whatever is installed on this
 * Ubuntu machine: compile, remove, install.
 *
 * This exists because testing a change against a *really installed* build
 * otherwise means knowing the artifact's exact filename, which encodes
 * productName, version and arch (`Whiphand_0.1.0_amd64.deb`) and so moves under
 * you. `buildDesktopBundles()` already returns the paths it wrote, so this
 * script installs the artifact it just built rather than globbing dist/ and
 * hoping.
 *
 * The remove step is load-bearing, not just tidiness: rebuilds between version
 * bumps (scripts/version.mjs) keep the same version, so `apt-get install` over
 * an already-installed copy of it is a no-op and the freshly built bundle would
 * silently not land. Removing first also lets an older version replace a newer
 * one without `--allow-downgrades`.
 *
 * The version check before installing is load-bearing too. Tauri never clears
 * its bundle directory, so once a version bump left `Whiphand_0.1.0_amd64.deb`
 * next to `Whiphand_0.1.3_amd64.deb`, this script installed the stale one.
 * desktop.mjs now clears old bundles before building; the check here makes
 * sure a regression there fails loudly instead of installing yesterday's build.
 *
 * Before building, either Rust target folder that has grown past 10 GB is
 * deleted (clean-targets.mjs), which makes that run a full rebuild.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { runSync } from '../lib/exec.mjs';
import { MAX_TARGET_BYTES, clearOversizedTargets, targetDirs } from './clean-targets.mjs';
import { buildDesktopBundles } from './desktop.mjs';
import { repoRoot } from './common.mjs';

// The `.deb`, dpkg and apt are all Ubuntu/Debian — on Windows this script's
// build step produces an NSIS installer it could do nothing with, and on macOS
// there is no bundle at all. Fail here rather than after a ten-minute build.
if (process.platform !== 'linux') {
  throw new Error(`reinstall is Linux-only (apt/.deb); this is ${process.platform}`);
}

// apt refuses to touch the dpkg database as a normal user. Escalate only when
// we are not already root, so this stays usable inside a root container.
const sudo = process.getuid() === 0 ? [] : ['sudo'];

/** Runs a command through to the terminal — `sudo`'s password prompt included. */
function run(argv) {
  runSync(argv, { stdio: 'inherit', check: true });
}

/**
 * Runs a command for its output, trimmed. execFileSync forwards the child's
 * stderr to ours by default, which is what you want everywhere except the
 * probe below, where a non-zero exit is an expected answer rather than a
 * fault — hence `quiet`.
 */
function capture(argv, { quiet = false } = {}) {
  return runSync(argv, { stdio: ['ignore', 'pipe', quiet ? 'ignore' : 'inherit'], check: true }).stdout.trim();
}

/**
 * dpkg-query exits non-zero for a package it has never heard of, and prints a
 * status of `deinstall ok config-files` for one that was removed but left its
 * config behind — neither is installed, and only ` installed` distinguishes the
 * case where there is something to remove.
 */
function isInstalled(name) {
  try {
    return capture(['dpkg-query', '-W', '-f=${Status}', name], { quiet: true }).endsWith(' installed');
  } catch {
    return false;
  }
}

for (const { dir, bytes } of clearOversizedTargets({ dirs: targetDirs(repoRoot), maxBytes: MAX_TARGET_BYTES })) {
  process.stdout.write(`  cleared ${path.relative(repoRoot, dir)} (${(bytes / 1000 ** 3).toFixed(1)} GB)\n`);
}

const artifacts = await buildDesktopBundles();
process.stdout.write('\n');
for (const artifact of artifacts) process.stdout.write(`  ${artifact}\n`);

const debs = artifacts.filter(artifact => artifact.endsWith('.deb'));
if (debs.length !== 1) {
  throw new Error(`expected the desktop build to produce exactly one .deb, got: ${artifacts.join(', ') || 'none'}`);
}
const [deb] = debs;

// The version tauri.conf.json says this build is, against the version dpkg will
// actually record — the one thing that must agree for the install to be this build.
const { version } = JSON.parse(fs.readFileSync(path.join(repoRoot, 'apps/desktop/src-tauri/tauri.conf.json'), 'utf8'));
const debVersion = capture(['dpkg-deb', '-f', deb, 'Version']);
if (debVersion !== version) {
  throw new Error(`${path.basename(deb)} is version ${debVersion}, but tauri.conf.json is ${version}; refusing to install a stale build`);
}

// Read the dpkg name out of the artifact instead of hardcoding `whiphand`. It
// comes from productName in tauri.conf.json, lowercased (renaming the crate to
// whiphand-desktop left it `whiphand`), and is *not* the filename — so a
// future rename removes the package that is actually installed rather than
// orphaning it.
const packageName = capture(['dpkg-deb', '-f', deb, 'Package']);

process.stdout.write(`\nreinstalling ${packageName} from ${path.basename(deb)}\n\n`);

if (isInstalled(packageName)) {
  run([...sudo, 'apt-get', 'remove', '-y', packageName]);
} else {
  process.stdout.write(`  ${packageName} is not installed, nothing to remove\n`);
}

// apt-get rather than dpkg -i, because the bundle declares runtime
// dependencies (libwebkit2gtk-4.1-0, libgtk-3-0) that dpkg will not resolve.
// The path must be absolute — apt only treats an argument as a local file when
// it contains a slash, otherwise it looks the name up in the repos and fails.
//
// apt reads local files as its sandbox user `_apt`, which cannot traverse a
// private home directory (0750/0700). It then falls back to reading as root
// and prints an alarming "Download is performed unsandboxed as root" notice.
// Installing from a world-readable copy in the temp dir keeps apt sandboxed.
const stagingDir = fs.mkdtempSync(path.join(os.tmpdir(), 'whiphand-reinstall-'));
try {
  fs.chmodSync(stagingDir, 0o755);
  const staged = path.join(stagingDir, path.basename(deb));
  fs.copyFileSync(deb, staged);
  fs.chmodSync(staged, 0o644);
  process.stdout.write('\n');
  run([...sudo, 'apt-get', 'install', '-y', staged]);
} finally {
  fs.rmSync(stagingDir, { recursive: true, force: true });
}

process.stdout.write(`\n  installed  ${capture(['dpkg-query', '-W', '-f=${Package} ${Version}', packageName])}\n`);
