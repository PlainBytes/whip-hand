#!/usr/bin/env node
/**
 * Builds dist/whiphand — the standalone `whiphand` CLI, a native Rust binary
 * (crates/whiphand-cli, docs/migration.md Phase 2). It needs no SEA, no
 * embedded process guard (the Windows Job Object is held in-process) and no
 * template assets (they are compiled in).
 *
 * By default it is built for shippedTarget() (targets.mjs): on Linux musl for
 * this machine's arch, so it is one static file that runs on any
 * distribution, an old SSH server's included, not just on the glibc of the
 * machine that built it. `--target <triple>` builds for one of the release
 * targets instead (CI's matrix, .github/workflows/cli.yml), and `--host` for
 * this machine's own target with no `--target` at all. Either way the binary
 * lands at dist/whiphand[.exe].
 */
import fs from 'node:fs';
import path from 'node:path';
import { runSync } from '../lib/exec.mjs';
import { distDir, repoRoot, runSignCommand } from './common.mjs';
import { smokeCli } from './smoke.mjs';
import { shippedTarget } from './targets.mjs';

const exe = process.platform === 'win32' ? '.exe' : '';

/**
 * The Rust target cli.mjs's argv asks for: `--target <triple>`, null (the
 * host's own) for `--host`, shippedTarget() otherwise.
 */
export function targetFromArgs(argv) {
  const at = argv.indexOf('--target');
  if (at !== -1) {
    const triple = argv[at + 1];
    if (!triple || triple.startsWith('-')) throw new Error('--target needs a target triple');
    if (argv.includes('--host')) throw new Error('--target and --host are exclusive');
    return triple;
  }
  return argv.includes('--host') ? null : shippedTarget();
}

/**
 * `cargo build --release -p whiphand-cli` for `target`; returns the path of
 * the binary it wrote under target/.
 */
export function buildCli(target) {
  const argv = ['cargo', 'build', '--release', '-p', 'whiphand-cli'];
  if (target) argv.push('--target', target);
  runSync(argv, { cwd: repoRoot, stdio: 'inherit', check: true });
  return path.join(repoRoot, 'target', ...(target ? [target] : []), 'release', `whiphand${exe}`);
}

if (import.meta.filename === process.argv[1]) {
  process.stdout.write('packaging whiphand\n');
  const target = targetFromArgs(process.argv.slice(2));
  const built = buildCli(target);

  fs.mkdirSync(distDir, { recursive: true });
  const binary = path.join(distDir, `whiphand${exe}`);
  fs.copyFileSync(built, binary);
  fs.chmodSync(binary, 0o755);
  process.stdout.write(`  ${path.relative(repoRoot, binary)} (${(fs.statSync(binary).size / 1024 / 1024).toFixed(1)} MB)\n`);
  runSignCommand(binary);

  process.stdout.write('\n');
  smokeCli({ target });
  process.stdout.write(`\n  ${binary}\n`);
}
