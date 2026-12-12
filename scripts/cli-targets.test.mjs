import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { parse } from 'yaml';
import { TARGETS, assetName, shippedTarget } from './package/targets.mjs';
import { binaryArch, hasInterpreter } from './package/smoke.mjs';
import { controlFile, debArchFor, debFileName } from './package/cli-deb.mjs';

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
