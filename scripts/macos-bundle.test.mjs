import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  expectedBundle, findDmg, isAdhocSignature, parseArchs, parseArgs, parseVersion, runThenCleanUp, updaterArtifacts,
} from './package/macos-bundle.mjs';

// The macOS bundle check only runs on a Mac (CI's macos-app job). Its parsers
// are held here, on every OS, against the outputs the macOS tools print.

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('expectedBundle reads the app, binaries, identifier and version from tauri.conf.json', () => {
  const conf = JSON.parse(fs.readFileSync(path.join(root, 'apps/desktop/src-tauri/tauri.conf.json'), 'utf8'));
  const expected = expectedBundle(conf);
  assert.equal(expected.appName, 'Whiphand.app');
  assert.equal(expected.mainBinary, 'whiphand-desktop');
  // Tauri drops the `binaries/` folder and the target triple in Contents/MacOS.
  assert.deepEqual(expected.sidecars, ['whiphand']);
  assert.equal(expected.identifier, conf.identifier);
  assert.equal(expected.version, conf.version);
});

test('expectedBundle copes with no externalBin', () => {
  const expected = expectedBundle({ productName: 'X', mainBinaryName: 'x', identifier: 'a.b', version: '1.0.0', bundle: {} });
  assert.deepEqual(expected.sidecars, []);
});

test('findDmg picks the one .dmg among the other files', () => {
  assert.equal(findDmg(['bundle_dmg.sh', 'Whiphand_0.21.0_aarch64.dmg', 'icon.icns']), 'Whiphand_0.21.0_aarch64.dmg');
});

test('findDmg refuses none and more than one', () => {
  assert.throws(() => findDmg(['bundle_dmg.sh']), /exactly one \.dmg, found 0/);
  assert.throws(
    () => findDmg(['Whiphand_0.20.0_aarch64.dmg', 'Whiphand_0.21.0_aarch64.dmg']),
    /exactly one \.dmg, found 2: Whiphand_0\.20\.0_aarch64\.dmg, Whiphand_0\.21\.0_aarch64\.dmg/,
  );
});

test('parseArchs reads `lipo -archs` output', () => {
  assert.deepEqual(parseArchs('arm64\n'), ['arm64']);
  assert.deepEqual(parseArchs('x86_64 arm64\n'), ['arm64', 'x86_64']);
  assert.deepEqual(parseArchs(''), []);
});

test('parseArchs reads `file` output, thin and universal', () => {
  assert.deepEqual(
    parseArchs('/Volumes/W/Whiphand.app/Contents/MacOS/whiphand: Mach-O 64-bit executable arm64\n'),
    ['arm64'],
  );
  const universal = [
    '/tmp/x86_64/whiphand: Mach-O universal binary with 2 architectures: [x86_64:Mach-O 64-bit executable x86_64] [arm64]',
    '/tmp/x86_64/whiphand (for architecture x86_64):\tMach-O 64-bit executable x86_64',
    '/tmp/x86_64/whiphand (for architecture arm64):\tMach-O 64-bit executable arm64',
  ].join('\n');
  assert.deepEqual(parseArchs(universal), ['arm64', 'x86_64']);
  // An arch name in the path alone is not an arch of the file.
  assert.deepEqual(parseArchs('/tmp/x86_64/whiphand: Mach-O 64-bit executable arm64'), ['arm64']);
});

test('isAdhocSignature recognises an ad-hoc signature in `codesign -dv` output', () => {
  const adhoc = [
    'Executable=/Volumes/Whiphand/Whiphand.app/Contents/MacOS/whiphand-desktop',
    'Identifier=eu.plainbytes.whiphand.desktop',
    'Format=app bundle with Mach-O thin (arm64)',
    'CodeDirectory v=20400 size=12345 flags=0x2(adhoc) hashes=375+7 location=embedded',
    'Signature=adhoc',
    'Info.plist entries=14',
    'TeamIdentifier=not set',
    'Sealed Resources version=2 rules=13 files=4',
    'Internal requirements count=0 size=12',
  ].join('\n');
  assert.equal(isAdhocSignature(adhoc), true);
});

test('isAdhocSignature rejects a Developer ID signature and an unsigned binary', () => {
  const developerId = [
    'Executable=/Applications/Other.app/Contents/MacOS/Other',
    'Authority=Developer ID Application: Someone (ABCDE12345)',
    'Signature size=9000',
    'TeamIdentifier=ABCDE12345',
  ].join('\n');
  assert.equal(isAdhocSignature(developerId), false);
  assert.equal(isAdhocSignature('/tmp/x: code object is not signed at all'), false);
  // The CodeDirectory flag alone is not the Signature line.
  assert.equal(isAdhocSignature('CodeDirectory v=20400 flags=0x2(adhoc)'), false);
});

test('parseVersion takes the first version in the output', () => {
  assert.equal(parseVersion('0.21.0\n'), '0.21.0');
  assert.equal(parseVersion('whiphand 1.2.3-beta.1 (abc)\n'), '1.2.3-beta.1');
  assert.equal(parseVersion('no version here'), null);
});

test('updaterArtifacts names the archive and signature in bundle/macos', () => {
  assert.deepEqual(updaterArtifacts('/b', 'Whiphand.app'), {
    archive: path.join('/b', 'macos', 'Whiphand.app.tar.gz'),
    signature: path.join('/b', 'macos', 'Whiphand.app.tar.gz.sig'),
  });
});

test('parseArgs takes an optional bundle folder and --updater, in any order', () => {
  assert.deepEqual(parseArgs([]), { bundleRoot: undefined, updater: false });
  assert.deepEqual(parseArgs(['out/bundle']), { bundleRoot: 'out/bundle', updater: false });
  assert.deepEqual(parseArgs(['--updater', 'out/bundle']), { bundleRoot: 'out/bundle', updater: true });
  assert.deepEqual(parseArgs(['out/bundle', '--updater']), { bundleRoot: 'out/bundle', updater: true });
});

test('parseArgs refuses unknown options and a second folder with the usage', () => {
  assert.throws(() => parseArgs(['--bogus']), /unknown option --bogus\nusage: /);
  assert.throws(() => parseArgs(['--updatr', 'out/bundle']), /unknown option --updatr/);
  assert.throws(() => parseArgs(['-u']), /unknown option -u/);
  assert.throws(() => parseArgs(['a', 'b']), /at most one bundle folder, got 2\nusage: /);
});

test('runThenCleanUp cleans up after a passing body, and a failed cleanup alone fails', () => {
  const calls = [];
  runThenCleanUp(() => calls.push('body'), () => calls.push('cleanup'), () => calls.push('warn'));
  assert.deepEqual(calls, ['body', 'cleanup']);
  assert.throws(
    () => runThenCleanUp(() => {}, () => { throw new Error('detach failed'); }, () => assert.fail('no warning')),
    /detach failed/,
  );
});

test('runThenCleanUp keeps the body error when the cleanup fails too', () => {
  const warned = [];
  assert.throws(
    () => runThenCleanUp(
      () => { throw new Error('check failed'); },
      () => { throw new Error('detach failed'); },
      error => warned.push(error.message),
    ),
    /check failed/,
  );
  assert.deepEqual(warned, ['detach failed']);
  // The cleanup still runs, and the body error is rethrown, when only the body fails.
  let cleaned = false;
  assert.throws(() => runThenCleanUp(() => { throw new Error('check failed'); }, () => { cleaned = true; }, () => {}), /check failed/);
  assert.equal(cleaned, true);
});
