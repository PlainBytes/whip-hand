#!/usr/bin/env node
/**
 * Checks what a macOS desktop build produced, on the macOS machine that built
 * it: `node scripts/package/macos-bundle.mjs [<bundle folder>] [--updater]`.
 *
 * The bundle folder is Tauri's `bundle/` output (src-tauri/target/release/bundle
 * by default), holding `dmg/` and `macos/`. The check mounts the one .dmg,
 * read-only, and asks of the Whiphand.app inside it what a person installing
 * it would rely on: both binaries are Apple silicon, the app carries a valid
 * ad-hoc signature, its Info.plist names the configured identifier and
 * version, and the bundled CLI reports that same version. With `--updater`, it
 * also checks the updater's Whiphand.app.tar.gz and its signature are there.
 *
 * Prints one line per check and stops at the first failure, exiting non-zero.
 * The image is always detached again, failure or not; a failed detach fails
 * the run too, but never hides the check failure that came before it.
 *
 * The parsers below are pure and exported so scripts/macos-bundle.test.mjs
 * can hold them on any OS; only the main block needs macOS.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { runSync } from '../lib/exec.mjs';
import { repoRoot } from './common.mjs';

const tauriConf = path.join(repoRoot, 'apps/desktop/src-tauri/tauri.conf.json');
const defaultBundleRoot = path.join(repoRoot, 'apps/desktop/src-tauri/target/release/bundle');

/**
 * What tauri.conf.json says the bundle holds. Tauri places each
 * `bundle.externalBin` entry in Contents/MacOS under its base name, the target
 * triple it carries on disk stripped.
 */
export function expectedBundle(conf) {
  return {
    appName: `${conf.productName}.app`,
    mainBinary: conf.mainBinaryName,
    sidecars: (conf.bundle?.externalBin ?? []).map(entry => path.posix.basename(entry)),
    identifier: conf.identifier,
    version: conf.version,
  };
}

/** The one .dmg among `files` (names); throws when there is none or more than one. */
export function findDmg(files) {
  const dmgs = files.filter(name => name.endsWith('.dmg'));
  if (dmgs.length !== 1) {
    throw new Error(`expected exactly one .dmg, found ${dmgs.length}${dmgs.length ? `: ${dmgs.join(', ')}` : ''}`);
  }
  return dmgs[0];
}

const ARCHS = new Set(['arm64', 'arm64e', 'x86_64', 'x86_64h', 'i386']);

/**
 * The architectures in `lipo -archs` output (`arm64`, `x86_64 arm64`) or in
 * `file` output (`…: Mach-O 64-bit executable arm64`, one line per slice for
 * a universal binary), sorted and without duplicates.
 */
export function parseArchs(output) {
  const found = new Set();
  for (const line of output.split('\n')) {
    // `file` puts the path before a colon; the path could hold an arch name.
    const text = line.includes('Mach-O') ? line.slice(line.indexOf('Mach-O')) : line;
    for (const word of text.split(/[\s:\]\[]+/)) if (ARCHS.has(word)) found.add(word);
  }
  return [...found].sort();
}

/** Whether `codesign -dv` output (it writes to stderr) describes an ad-hoc signature. */
export function isAdhocSignature(output) {
  return /^Signature=adhoc$/m.test(output);
}

/** The first `x.y.z` version (with any pre-release suffix) in `output`, or null. */
export function parseVersion(output) {
  const match = output.match(/\b(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\b/);
  return match ? match[1] : null;
}

/** The updater archive and its signature Tauri writes into `bundle/macos/`. */
export function updaterArtifacts(bundleRoot, appName) {
  const archive = path.join(bundleRoot, 'macos', `${appName}.tar.gz`);
  return { archive, signature: `${archive}.sig` };
}

const USAGE = 'usage: node scripts/package/macos-bundle.mjs [<bundle folder>] [--updater]';

/**
 * The command line's bundle folder (undefined when none is given) and whether
 * `--updater` was passed. Throws a usage error on an unknown option or a
 * second folder, so a typo such as `--updatr` fails instead of skipping a check.
 */
export function parseArgs(args) {
  let updater = false;
  const positional = [];
  for (const arg of args) {
    if (arg === '--updater') updater = true;
    else if (arg.startsWith('-')) throw new Error(`unknown option ${arg}\n${USAGE}`);
    else positional.push(arg);
  }
  if (positional.length > 1) throw new Error(`expected at most one bundle folder, got ${positional.length}\n${USAGE}`);
  return { bundleRoot: positional[0], updater };
}

/**
 * Runs `body`, then `cleanup` whatever happened. When both throw, the body's
 * error is the one rethrown and the cleanup's is passed to `warn`, so a failed
 * detach cannot hide the failed check; a cleanup error alone is rethrown.
 */
export function runThenCleanUp(body, cleanup, warn) {
  let failed = false;
  let bodyError;
  try {
    body();
  } catch (error) {
    failed = true;
    bodyError = error;
  }
  try {
    cleanup();
  } catch (cleanupError) {
    if (!failed) throw cleanupError;
    warn(cleanupError);
  }
  if (failed) throw bodyError;
}

function ok(message) {
  process.stdout.write(`  ok    ${message}\n`);
}

/** stdout and stderr of a command that must succeed. */
function capture(argv) {
  const { stdout, stderr } = runSync(argv, { stdio: ['ignore', 'pipe', 'pipe'], check: true });
  return { stdout, stderr, both: `${stdout}${stderr}` };
}

function checkArm64(binary) {
  if (!fs.existsSync(binary)) throw new Error(`${binary} is missing`);
  const archs = parseArchs(capture(['lipo', '-archs', binary]).stdout);
  if (archs.length !== 1 || archs[0] !== 'arm64') {
    throw new Error(`${binary} is ${archs.join(', ') || 'no known arch'}, expected arm64 only`);
  }
  ok(`${path.basename(binary)} is arm64`);
}

function checkApp(app, expected) {
  const macos = path.join(app, 'Contents', 'MacOS');
  checkArm64(path.join(macos, expected.mainBinary));
  for (const sidecar of expected.sidecars) checkArm64(path.join(macos, sidecar));

  const signature = capture(['codesign', '-dv', app]).both;
  if (!isAdhocSignature(signature)) throw new Error(`${expected.appName} is not ad-hoc signed:\n${signature.trim()}`);
  ok(`${expected.appName} has an ad-hoc signature`);
  capture(['codesign', '--verify', '--deep', '--strict', app]);
  ok(`codesign --verify --deep --strict passes`);

  const plist = path.join(app, 'Contents', 'Info.plist');
  const plistValue = key => capture(['plutil', '-extract', key, 'raw', '-o', '-', plist]).stdout.trim();
  const identifier = plistValue('CFBundleIdentifier');
  if (identifier !== expected.identifier) {
    throw new Error(`CFBundleIdentifier is ${identifier}, expected ${expected.identifier}`);
  }
  ok(`CFBundleIdentifier is ${identifier}`);
  const shortVersion = plistValue('CFBundleShortVersionString');
  if (shortVersion !== expected.version) {
    throw new Error(`CFBundleShortVersionString is ${shortVersion}, expected ${expected.version}`);
  }
  ok(`CFBundleShortVersionString is ${shortVersion}`);

  for (const sidecar of expected.sidecars) {
    const reported = parseVersion(capture([path.join(macos, sidecar), '--version']).stdout);
    if (reported !== expected.version) {
      throw new Error(`${sidecar} --version reports ${reported ?? 'no version'}, expected ${expected.version}`);
    }
    ok(`${sidecar} --version reports ${reported}`);
  }
}

function checkUpdater(bundleRoot, expected) {
  const { archive, signature } = updaterArtifacts(bundleRoot, expected.appName);
  if (!fs.existsSync(archive)) throw new Error(`updater archive ${archive} is missing`);
  if (!fs.existsSync(signature)) throw new Error(`updater signature ${signature} is missing`);
  if (fs.readFileSync(signature, 'utf8').trim() === '') throw new Error(`updater signature ${signature} is empty`);
  ok(`${path.basename(archive)} and its non-empty .sig are in macos/`);
}

function detach(mountpoint) {
  try {
    runSync(['hdiutil', 'detach', mountpoint], { stdio: ['ignore', 'pipe', 'pipe'], check: true });
  } catch {
    // A Finder or Spotlight handle can hold the volume for a moment.
    runSync(['hdiutil', 'detach', '-force', mountpoint], { stdio: ['ignore', 'pipe', 'pipe'], check: true });
  }
  fs.rmSync(mountpoint, { recursive: true, force: true });
}

export function checkMacosBundle({ bundleRoot, updater }) {
  const expected = expectedBundle(JSON.parse(fs.readFileSync(tauriConf, 'utf8')));

  const dmgDir = path.join(bundleRoot, 'dmg');
  if (!fs.existsSync(dmgDir)) throw new Error(`${dmgDir} does not exist; was the dmg bundle built?`);
  const dmg = path.join(dmgDir, findDmg(fs.readdirSync(dmgDir)));
  ok(`found ${path.basename(dmg)}`);

  // Real path: os.tmpdir() is under /var, a symlink to /private/var, and
  // hdiutil reports the mount by its real path.
  const mountpoint = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'whiphand-dmg-')));
  try {
    capture(['hdiutil', 'attach', '-nobrowse', '-readonly', '-mountpoint', mountpoint, dmg]);
  } catch (error) {
    fs.rmSync(mountpoint, { recursive: true, force: true });
    throw error;
  }
  runThenCleanUp(
    () => {
      ok(`mounted at ${mountpoint}`);
      const app = path.join(mountpoint, expected.appName);
      if (!fs.existsSync(app)) throw new Error(`${path.basename(dmg)} does not hold ${expected.appName}`);
      ok(`the image holds ${expected.appName}`);
      checkApp(app, expected);
    },
    () => detach(mountpoint),
    error => process.stderr.write(`  also  could not detach ${mountpoint}: ${error.message}\n`),
  );

  if (updater) checkUpdater(bundleRoot, expected);
}

if (import.meta.filename === process.argv[1]) {
  try {
    const args = parseArgs(process.argv.slice(2));
    const bundleRoot = path.resolve(args.bundleRoot ?? defaultBundleRoot);
    checkMacosBundle({ bundleRoot, updater: args.updater });
    process.stdout.write('\n  the macOS bundle is good\n');
  } catch (error) {
    process.stderr.write(`  FAIL  ${error.message}\n`);
    process.exitCode = 1;
  }
}
