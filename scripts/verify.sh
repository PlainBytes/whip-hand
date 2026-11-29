#!/usr/bin/env bash
# Local CI-equivalent gate. Mirrors .github/workflows/ci.yml's jobs,
# run in one fail-fast chain instead of parallel jobs.
set -euo pipefail

npm run typecheck
if command -v cargo >/dev/null 2>&1; then
  # Every test suite: scripts, the Cargo workspace, desktop, and parity
  # against freshly built release CLI and agent binaries.
  npm test
else
  npm run test:scripts
  npm run test:desktop
  npm run test:parity
fi
npm run build -w desktop
npm run build:web -w desktop

if command -v cargo >/dev/null 2>&1; then
  cargo fmt --all --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo clippy -p whiphand-agent --no-default-features --all-targets -- -D warnings
  # Same bundle-input override as ci.yml's tauri job: the web resource and
  # the CLI sidecar only exist after `npm run package`.
  TAURI_CONFIG='{"bundle":{"resources":null,"externalBin":null}}' \
    cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
else
  echo "WARNING: cargo not found — skipping the Rust workspace and the Tauri clippy; install Rust to verify them" >&2
fi

echo "verify: all checks passed"
