import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parse } from 'yaml';
import { TARGETS, assetName, shippedTarget } from './package/targets.mjs';
import { binaryArch, hasInterpreter } from './package/smoke.mjs';
import { controlFile, debArchFor, debFileName } from './package/cli-deb.mjs';

const escapeRegExp = (text) => text.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&');

// The CLI's release targets: one table (scripts/package/targets.mjs), one
// asset naming scheme, and the CI matrix that builds them held to the table.

test('every asset is named whiphand-<os>-<arch>[.exe]', () => {
  for (const { os, arch, asset } of TARGETS) assert.equal(asset, assetName(os, arch));
});

test('the asset names already released do not change', () => {
  const assets = TARGETS.map(target => target.asset);
  assert.ok(assets.includes('whiphand-linux-x86_64'));
  assert.ok(assets.includes('whiphand-windows-x86_64.exe'));
});

test('Linux rows name their .deb arch, and only Linux rows', () => {
  for (const { os, debArch } of TARGETS) {
    if (os === 'linux') assert.match(debArch, /^(amd64|arm64)$/);
    else assert.equal(debArch, undefined);
  }
});

test('the .deb takes its arch from the target the binary was built for', () => {
  assert.equal(debArchFor('x86_64-unknown-linux-musl'), 'amd64');
  assert.equal(debArchFor('aarch64-unknown-linux-musl'), 'arm64');
  assert.throws(() => debArchFor('aarch64-apple-darwin'), /no \.deb/);
  assert.throws(() => debArchFor(null), /no \.deb/);
});

test('the .deb control file and file name carry its arch', () => {
  for (const arch of ['amd64', 'arm64']) {
    const control = controlFile({ version: '1.2.3', arch, installedSize: 42 });
    assert.match(control, new RegExp(`^Architecture: ${arch}$`, 'm'));
    assert.match(control, /^Package: whiphand-cli$/m);
    assert.match(control, /^Version: 1\.2\.3$/m);
  }
  // The amd64 name is the one already released, byte for byte.
  assert.equal(debFileName({ version: '1.2.3', arch: 'amd64' }), 'whiphand-cli_1.2.3_amd64.deb');
  assert.equal(debFileName({ version: '1.2.3', arch: 'arm64' }), 'whiphand-cli_1.2.3_arm64.deb');
});

test('the CLI workflow builds exactly the table', () => {
  const workflow = parse(readFileSync(new URL('../.github/workflows/cli.yml', import.meta.url), 'utf8'));
  assert.deepEqual(workflow.jobs.build.strategy.matrix.include, TARGETS);
});

test('the shipped target is static musl for the host arch on Linux, the host triple elsewhere', () => {
  assert.equal(shippedTarget({ platform: 'linux', arch: 'x64' }), 'x86_64-unknown-linux-musl');
  assert.equal(shippedTarget({ platform: 'linux', arch: 'arm64' }), 'aarch64-unknown-linux-musl');
  assert.equal(shippedTarget({ platform: 'darwin', arch: 'arm64' }), 'aarch64-apple-darwin');
  assert.equal(shippedTarget({ platform: 'win32', arch: 'x64' }), 'x86_64-pc-windows-msvc');
  assert.equal(shippedTarget({ platform: 'linux', arch: 'riscv64' }), null);
});

/** A minimal ELF64 little-endian header: e_machine, and one program header of type `phType`. */
function elf(machine, phType = 1) {
  const bytes = Buffer.alloc(0x40 + 0x38);
  bytes.write('\x7fELF', 0, 'latin1');
  bytes[4] = 2; // ELFCLASS64
  bytes[5] = 1; // little-endian
  bytes.writeUInt16LE(machine, 0x12);
  bytes.writeBigUInt64LE(0x40n, 0x20); // e_phoff
  bytes.writeUInt16LE(0x38, 0x36); // e_phentsize
  bytes.writeUInt16LE(1, 0x38); // e_phnum
  bytes.writeUInt32LE(phType, 0x40);
  return bytes;
}

function macho(cputype) {
  const bytes = Buffer.alloc(32);
  bytes.writeUInt32LE(0xfeedfacf, 0);
  bytes.writeUInt32LE(cputype, 4);
  return bytes;
}

function pe(machine) {
  const bytes = Buffer.alloc(0x80 + 24);
  bytes.write('MZ', 0, 'latin1');
  bytes.writeUInt32LE(0x80, 0x3c);
  bytes.write('PE\0\0', 0x80, 'latin1');
  bytes.writeUInt16LE(machine, 0x84);
  return bytes;
}

test('the arch parser reads ELF e_machine', () => {
  assert.deepEqual(binaryArch(elf(0x3e)), { format: 'elf', arch: 'x86_64' });
  assert.deepEqual(binaryArch(elf(0xb7)), { format: 'elf', arch: 'aarch64' });
  assert.deepEqual(binaryArch(elf(0x28)), { format: 'elf', arch: 'unknown:0x28' });
});

test('the arch parser reads the Mach-O cputype', () => {
  assert.deepEqual(binaryArch(macho(0x0100000c)), { format: 'macho', arch: 'aarch64' });
  assert.deepEqual(binaryArch(macho(0x01000007)), { format: 'macho', arch: 'x86_64' });
});

test('the arch parser reads the PE machine', () => {
  assert.deepEqual(binaryArch(pe(0x8664)), { format: 'pe', arch: 'x86_64' });
  assert.deepEqual(binaryArch(pe(0xaa64)), { format: 'pe', arch: 'aarch64' });
});

test('the arch parser refuses anything else', () => {
  assert.throws(() => binaryArch(Buffer.from('#!/bin/sh\necho hi\n')), /not an ELF/);
});

test('an aarch64 ELF with or without PT_INTERP reads as dynamic or static', () => {
  assert.equal(hasInterpreter(elf(0xb7, 3)), true);
  assert.equal(hasInterpreter(elf(0xb7, 1)), false);
});

// The release attaches the CLI that cli.yml built (the workflow PRs run), then
// publishes the draft once everything is on it.

const release = parse(readFileSync(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8'));

/** The job that runs `gh release upload` for the CLI, and its upload command. */
function cliUpload() {
  const [name, job] = Object.entries(release.jobs).find(([, job]) => (job.needs ?? []).includes('cli')
    && job.steps?.some(step => /gh release upload/.test(step.run ?? '')));
  const run = job.steps.map(step => step.run ?? '').join('\n');
  return { name, job, run };
}

test('the release builds the CLI with the workflow PRs run', () => {
  const callers = Object.values(release.jobs).filter(job => job.uses === './.github/workflows/cli.yml');
  assert.equal(callers.length, 1);
  assert.deepEqual(callers[0].permissions, { contents: 'read' });
});

test('the release uploads every CLI asset and both .debs', () => {
  const { run } = cliUpload();
  for (const { asset } of TARGETS) assert.match(run, new RegExp(`(^|\\s)${escapeRegExp(asset)}(\\s|$)`));
  for (const debArch of ['amd64', 'arm64']) assert.ok(run.includes(`whiphand-cli_*_${debArch}.deb`), debArch);
  assert.match(run, /--clobber/);
});

test('the CLI upload retries its artifact download', () => {
  const { job } = cliUpload();
  // actions/download-artifact gives up on the first network error.
  assert.ok(!job.steps.some(step => step.uses?.startsWith('actions/download-artifact@')));
  const download = job.steps.findIndex(step => /gh run download/.test(step.run ?? ''));
  const upload = job.steps.findIndex(step => /gh release upload/.test(step.run ?? ''));
  assert.ok(download >= 0 && download < upload);
  assert.match(job.steps[download].run, /for attempt in 1 2 3; do/);
  assert.match(job.steps[download].run, /exit 1/);
  // gh lists the run's artifacts through the API, which needs actions: read.
  assert.deepEqual(job.permissions, { actions: 'read', contents: 'write' });
});

test('the desktop build no longer uploads the CLI itself', () => {
  const run = release.jobs.build.steps.map(step => step.run ?? '').join('\n');
  assert.doesNotMatch(run, /gh release upload/);
});

test('winget picks the windows asset out of the release', () => {
  const step = release.jobs.winget.steps.find(s => s.uses?.startsWith('vedantmgoyal9/winget-releaser@'));
  const installers = new RegExp(step.with['installers-regex']);
  const assets = TARGETS.map(target => target.asset);
  assert.deepEqual(assets.filter(asset => installers.test(asset)), [assetName('windows', 'x86_64')]);
});

test('publish waits for the CLI upload and is the only job that publishes', () => {
  const { name } = cliUpload();
  assert.ok(release.jobs.publish.needs.includes(name));
  assert.ok(release.jobs.publish.needs.includes('build'));
  const publishers = Object.entries(release.jobs)
    .filter(([, job]) => (job.steps ?? []).some(step => /draft=false/.test(step.run ?? '')))
    .map(([jobName]) => jobName);
  assert.deepEqual(publishers, ['publish']);
  // The draft is created first: prepare makes it with draft=true, and every
  // job that attaches or publishes runs after prepare.
  assert.match(release.jobs.prepare.steps.map(step => step.run ?? '').join('\n'), /-F draft=true/);
  for (const [jobName, job] of Object.entries(release.jobs)) {
    if (jobName !== 'prepare') assert.ok([job.needs].flat().includes('prepare'), jobName);
  }
  // SHA256SUMS sums every asset on the draft, the CLI's included, then publishes.
  const steps = release.jobs.publish.steps.map(step => step.run ?? '');
  assert.ok(steps.findIndex(r => /sha256sum -- \*/.test(r)) < steps.findIndex(r => /draft=false/.test(r)));
});
