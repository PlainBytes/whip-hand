/**
 * The CLI's release targets: one row per `whiphand` binary a release ships.
 * .github/workflows/cli.yml builds this table as its matrix (and
 * scripts/cli-targets.test.mjs holds the two equal).
 *
 * `os` and `arch` are Rust's std::env::consts::OS and ARCH, so the asset a
 * running binary wants is assetName(OS, ARCH), with no table of its own.
 * Intel macOS is not built. Linux is musl on both arches: one static file that
 * runs on any distribution.
 */

export const TARGETS = [
  {
    os: 'linux', arch: 'x86_64', asset: 'whiphand-linux-x86_64',
    triple: 'x86_64-unknown-linux-musl', runner: 'ubuntu-24.04', debArch: 'amd64',
  },
  {
    os: 'linux', arch: 'aarch64', asset: 'whiphand-linux-aarch64',
    triple: 'aarch64-unknown-linux-musl', runner: 'ubuntu-24.04-arm', debArch: 'arm64',
  },
  {
    os: 'macos', arch: 'aarch64', asset: 'whiphand-macos-aarch64',
    triple: 'aarch64-apple-darwin', runner: 'macos-latest',
  },
  {
    os: 'windows', arch: 'x86_64', asset: 'whiphand-windows-x86_64.exe',
    triple: 'x86_64-pc-windows-msvc', runner: 'windows-latest',
  },
];

/** The release asset for an os and arch in Rust's vocabulary: `whiphand-<os>-<arch>[.exe]`. */
export function assetName(os, arch) {
  return `whiphand-${os}-${arch}${os === 'windows' ? '.exe' : ''}`;
}

/** Node's process.arch in Rust's vocabulary, or null for one the CLI is not built for. */
export function rustArch(nodeArch = process.arch) {
  return { x64: 'x86_64', arm64: 'aarch64' }[nodeArch] ?? null;
}

/**
 * The triple the shipped CLI is built for on this machine: musl for the
 * host's own arch on Linux (static), the host's own triple elsewhere. Null
 * when the machine is not one Rust names here, which builds for the host.
 */
export function shippedTarget({ platform = process.platform, arch = process.arch } = {}) {
  const cpu = rustArch(arch);
  const system = { linux: 'unknown-linux-musl', darwin: 'apple-darwin', win32: 'pc-windows-msvc' }[platform];
  return cpu && system ? `${cpu}-${system}` : null;
}
