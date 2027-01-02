# Contributing to Whiphand

This page is for working on Whiphand itself: building it, running its checks, regenerating its
screenshots, packaging it and releasing it. To use Whiphand, start with the [README](README.md)
and the [docs](docs/index.md).

## Building from source

You need a Rust toolchain (`cargo`) for the CLI, and Node 24 or later to build the desktop app's UI
and run the test scripts. On Linux the desktop app also needs the webkit2gtk development packages:

```sh
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev
```

```sh
npm install
cargo build --release -p whiphand-cli   # target/release/whiphand
target/release/whiphand --help          # or: cargo install --path crates/whiphand-cli
npm run tauri dev -w desktop            # the desktop app in dev mode
```

The repository holds:

- `crates/whiphand-core`: the engine (workflow schema, runs, runner adapters, doctor), shared by
  every front end.
- `crates/whiphand-cli`: the `whiphand` CLI.
- `crates/whiphand-tui`: the terminal UI, built into the CLI.
- `crates/whiphand-agent`: the agent the desktop app and the terminal UI talk to over NDJSON
  JSON-RPC.
- `apps/desktop`: the Tauri and Fluent UI desktop app.
- `parity/`: the suites that hold the CLI and the desktop app to the same behaviour.

[docs/design.md](docs/design.md) explains the architecture and why it is built the way it is.

## Tests and checks

```sh
npm test            # every test suite: scripts, Rust, desktop, parity
npm run verify      # the same checks as CI, in one fail-fast chain
npm run check:docs  # the published docs pages and every relative link
```

`npm test` runs every suite in one chain: the script tests (`test:scripts`), the Cargo workspace
(`test:rust`), the desktop app (`test:desktop`), and the parity suite against freshly built release
binaries (`build:parity`, then `test:parity`). Each piece also runs on its own under its name. It
needs `cargo`.

`npm run verify` runs the same checks as CI: root typecheck and tests, the CLI and desktop parity
suite (`npm run test:parity`, which checks that the desktop app's surface and behaviour match the
CLI and that the agent still answers as recorded), the desktop app's own tests and build, and
finally the Rust checks: fmt, clippy and tests for the Cargo workspace at the repo root
(`crates/*`), and clippy against `apps/desktop/src-tauri`. If `cargo` isn't installed, the Rust
checks are skipped with a warning instead of failing.

### Parity fixtures

The core parity corpus (`parity/fixtures/core/`) is a set of JSON op lists and the results the
TypeScript implementation gave for them before it was removed; `cargo test` compares against them.
After an intended change in behaviour (a template edit, say), run
`WHIPHAND_UPDATE_GOLDEN=1 cargo test -p whiphand-core --test parity`, which rewrites only the
results that changed, and review the diff.

The agent's regression check (`parity/agent.test.ts`) plays a scenario corpus that calls every
protocol method against `target/release/whiphand-agent` and compares the normalised transcripts
with the ones recorded for the platform in `parity/fixtures/agent/{posix,win32}/`.
`PARITY_RECORD=1` re-records them. Review the diff, since a recorded change is a change in
behaviour.

## Docs

The README and the pages under `docs/` are also published on the PlainBytes site. The site reads
them at the latest release tag, so a docs change shows there with the next release.

- Only the pages listed under `docs:` in [plainbytes.yml](plainbytes.yml) are published, in that
  order. Add, move or rename a page there in the same change.
- Start each page with exactly one `# Title`; it becomes the sidebar label.
- Link between pages with relative paths to the `.md` file. Never link to the site or to this
  repo's `blob/main` URLs.
- `docs/design.md` is not published: it is the architecture and the reasons behind it, for
  contributors.
- The workflow format reference is `crates/whiphand-core/reference/workflow-authoring.md`. It is
  compiled into the CLI (`whiphand workflow-reference`) and published as is, so the two never
  disagree.

`npm run check:docs` (also run by the script tests) fails on a listed page that is missing or has
no title, and on a relative link or anchor that points nowhere. It also fails when a CLI command
or option has no entry in `docs/reference/cli.md`, or a workflow key is missing from the guides
and the format reference, so a new command or key needs its docs in the same change.

## Screenshots

The PNGs in `docs/img/`, the terminal UI's (`tui-*`) and the desktop app's (`desktop-*`), are
generated, not taken by hand. Regenerate them after a UI change and commit the result:

```sh
npx playwright install chromium             # once
npm run build:parity                        # the desktop part runs these binaries
npm run screenshots                         # everything
npm run screenshots -- --only desktop       # one part: desktop or tui
npm run screenshots -- --out-dir target/shots   # write elsewhere than docs/img
```

Each screen comes in `-light` and `-dark`, and the pages pick one with `<picture>` and
`prefers-color-scheme`.

For the terminal UI, the insta snapshot tests (`crates/whiphand-tui/tests/snapshots.rs`) already build every screen
from fixed data. With `WHIPHAND_TUI_SHOTS=<dir>` set, they also write each screen at 110×26,
styles included, as JSON. `scripts/screenshots/terminal-html.mjs` renders that as a terminal
window for Chromium to capture. To add a screen, add `{ file, snapshot }` to `SCENES` in
`scripts/screenshots/tui.mjs`, where `snapshot` is a name passed to `snapshot()` in
`snapshots.rs`, or add a new snapshot test first.

The desktop shots come from a screenshot-only build of the desktop UI
(`apps/desktop/vite.shots.config.ts`), loaded in Chromium. A real `whiphand-agent` talks to the
page over stdio, its lines relayed through Playwright, so no port is opened. It works on a demo
workspace (`scripts/screenshots/demo-workspace.mjs`) with the clock frozen. To add a screen, add
`{ file, prepare }` to `SCENES` in `scripts/screenshots/desktop.mjs`, where `prepare` leaves the
page showing what the shot should show. Chromium stands in for the Tauri webview (WebKitGTK on
Linux), so fonts and rendering can differ slightly from the installed app.

Re-running the terminal UI part on the same machine reproduces its PNGs byte for byte. Another
machine's fonts can shift pixels, so regenerate when the UI changed, not as a matter of course.

## Packaging

Both the CLI and the desktop app build as self-contained executables that need no repo, no
`npm install` and no Node on the target machine.

```sh
npm run package:cli       # dist/whiphand (dist/whiphand.exe on Windows): the CLI, a native Rust binary
npm run package:cli-deb   # Linux: dist/whiphand-cli_<version>_<amd64|arm64>.deb, from dist/whiphand
npm run package:desktop   # dist/*.deb + dist/*.AppImage on Linux, an NSIS installer on Windows, a .dmg on macOS
npm run package           # the CLI and the desktop app
npm run reinstall         # Ubuntu: build the .deb, then apt-remove and reinstall it
```

`dist/whiphand` is the Rust CLI (`crates/whiphand-cli`), about 5.5 MB with the starter workflows
compiled in. On Linux it is built for musl, so it is static and runs on any distribution;
`node scripts/package/cli.mjs --host` builds for this machine's glibc instead. `npm run
package:cli` finishes by smoke-testing the binary it built (`scripts/package/smoke.mjs`), so a
broken CLI is not produced silently.

The CLI has four targets, listed in `scripts/package/targets.mjs`, the source for the release
assets, Rust triples, CI runners and .deb architectures. `cli.yml` keeps a hand-written copy of
that table as its matrix, and `release.yml` lists the asset names by hand;
`scripts/cli-targets.test.mjs` fails when they drift apart. With no flag, `package:cli` builds
for this machine. `--target <triple>` builds one row of the table, and `package:cli-deb` takes the
same flag. It has to be a row for this machine's OS and arch, because the build ends by running
the binary it made (the smoke test) and no cross linker is set up:

```sh
npm run package:cli -- --target x86_64-unknown-linux-musl
npm run package:cli-deb -- --target x86_64-unknown-linux-musl   # dist/whiphand-cli_<version>_amd64.deb
```

The `aarch64-unknown-linux-musl` target works the same way on an arm64 Linux machine, and
produces the `_arm64.deb`.

Add the Rust target once with `rustup target add`:

```sh
rustup target add x86_64-unknown-linux-musl    # Linux x86_64
rustup target add aarch64-unknown-linux-musl   # Linux aarch64
rustup target add aarch64-apple-darwin         # macOS, Apple silicon
rustup target add x86_64-pc-windows-msvc       # Windows x86_64
```

CI builds each target natively, on a runner of its own OS and arch, so the smoke test and the
`install.sh` and .deb install checks can run the binary it built. The macOS build is built and
smoke-tested on an Apple silicon runner (`macos-latest`) and is ad-hoc signed, not notarized.
Intel Macs are not a target.

`npm run package:desktop` has Tauri's bundler produce a `.deb` to install and an `.AppImage` to run
from anywhere (an NSIS installer on Windows). The agent is compiled into the app, so there is no
Node runtime to ship. The one sidecar is the `whiphand` CLI itself (`scripts/package/sidecar.mjs`),
which the `.deb` installs as `/usr/bin/whiphand` beside `/usr/bin/whiphand-desktop`, and the
Windows installer beside the app with its folder added to the user's PATH (removed again on
uninstall).

`npm run reinstall` is the Ubuntu edit, install and verify loop in one command: it builds the
`.deb`, removes the installed package, then installs what it just built (`sudo` is used for the
two apt steps, so expect a password prompt). The removal matters: the version is pinned across
builds, so `apt-get install` over an already-installed copy of the same version is a no-op and the
new bundle would silently not land. Before building, it also deletes either Rust target folder
(`target/` or `apps/desktop/src-tauri/target/`) once that folder is over 10 GB, because Cargo never
clears old build output; a run that cleans does a full rebuild, so it is slower.

On a Mac with Apple silicon, `npm run package:desktop` builds the ad-hoc signed `Whiphand.app`,
which stays in `apps/desktop/src-tauri/target/release/bundle/macos/`, and the .dmg that carries it;
only `Whiphand_<version>_aarch64.dmg` goes to `dist/`. CI's `macos-app` job builds the same on pull
requests that touch packaging and on every push to `main`, then checks the .dmg, the app inside it
and the updater archive with `scripts/package/macos-bundle.mjs`.

The Linux desktop bundles are built natively and link this machine's glibc, so they run on the Ubuntu
release that built them, not on older ones (the CLI inside them is the static one). Building for
wider reach means building in an older-glibc container.

### Code signing

The macOS binary is ad-hoc signed, not notarized, and the Windows downloads are unsigned: there
is no code-signing certificate yet. The seam for one exists, `WHIPHAND_SIGN_COMMAND` for
`whiphand.exe` and Tauri's `bundle.windows.signCommand` for the installer, but both are unset.
`WHIPHAND_SIGN_COMMAND` must name a single executable, not a
full command line with its own arguments: it is resolved and spawned directly, never through a
shell. Until a certificate is in place, users see Windows SmartScreen's "Windows protected your
PC" prompt on first run, and antivirus software may flag either binary.

## Releases

Releases are started by hand from GitHub Actions:

1. **Bump the version** in a PR and merge it: `npm run bump -- 0.1.4` writes the version
   everywhere it lives, `package-lock.json` included.
2. **Run the release workflow.** On GitHub, go to **Actions → Release → Run workflow**, keep
   the branch on `main`, enter the version (`0.1.4`), and run it.
3. **Wait for the build** (about 10–15 minutes). `.github/workflows/release.yml` checks that
   the version matches the code, then builds into a draft release: the four CLI binaries
   (`whiphand-linux-x86_64` and `whiphand-linux-aarch64`, both static, `whiphand-macos-aarch64`
   and `whiphand-windows-x86_64.exe`), the two `whiphand-cli` .debs (`_amd64` and `_arm64`), the
   Linux x86_64 and Windows desktop bundles (which carry the same CLI as a sidecar),
   `latest.json` for Tauri's updater, and a `SHA256SUMS` file. The CLI builds come from
   `.github/workflows/cli.yml`, the same workflow CI runs on pull requests that touch the CLI. It
   publishes the release as `v0.1.4` only once everything is uploaded, with notes generated from
   the merged PRs. You can edit the title and notes afterwards.

The CLI asset names follow `whiphand-<os>-<arch>[.exe]`, with `os` and `arch` as Rust's
`std::env::consts::OS` and `ARCH` give them. Other tools rely on this (the install scripts, and a
future `whiphand update` that picks its own asset from those two constants), so don't rename an
asset. To add a target, edit `scripts/package/targets.mjs`, the matrix in `cli.yml` and the asset
list in `release.yml`; `scripts/cli-targets.test.mjs` catches a miss.

Releases in this repo are **immutable**: once published, their files can't be changed, and a
version can't be released twice, even after deleting the release. A mistake ships as a new
patch version. If the build fails partway, nothing is published and the draft stays hidden:
re-run the failed jobs from the run page, or run the workflow again with the same version,
which reuses the draft.

Once the release is public, the `winget` job opens the PR to
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) that adds the new version of
`PlainBytes.Whiphand` (the Windows CLI, as a portable exe). It is skipped until an operator has
set it up, once:

1. Fork `microsoft/winget-pkgs` under the account that will open the PRs.
2. Submit the first version by hand: `wingetcreate new
   https://github.com/PlainBytes/whip-hand/releases/download/v<version>/whiphand-windows-x86_64.exe`,
   with identifier `PlainBytes.Whiphand`, installer type `portable` and command `whiphand`.
   The job can only add versions to a package that exists.
3. Add a classic token of that account with `public_repo` as the `WINGET_TOKEN` secret.

A winget failure never touches the release, which is already published by then; rerun the job.
The standalone CLI does not update itself: winget, apt or the install scripts do it, while the
copy inside the desktop bundle updates with the app.

Only the `.AppImage` and the Windows NSIS installer self-update. The `.deb` prompts with a
link to the release page instead, since Tauri's updater cannot install into a `.deb`.

### The updater signing key

Set up once for this repo. The steps below are kept for a fork or a change of owner, and
neither can be done by CI:

1. **Generate the key**, on your own machine:

   ```bash
   npx @tauri-apps/cli signer generate -w ~/.tauri/whiphand-updater.key
   ```

   Back the private key up somewhere outside GitHub before going further: Tauri's updater
   only accepts a manifest signed by the key matching the `pubkey` compiled into the
   installed app. If the private key is lost, every copy already out there is permanently
   unable to auto-update — there is no recovery path short of every user reinstalling by
   hand.
2. **Put the key into the repo and the CI secrets.** The *public* key is committed in
   `plugins.updater.pubkey` in `apps/desktop/src-tauri/tauri.conf.json`. The private key
   and its password are repository secrets named `TAURI_SIGNING_PRIVATE_KEY` and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, which `release.yml` passes to `tauri-action`.
   `node scripts/version.mjs --check-release` confirms the committed key is no longer the
   `REPLACE_WITH_OPERATOR_GENERATED_PUBKEY` placeholder.

The release URLs are already resolved, in the two places they are written — the
`plugins.updater.endpoints` entry in `tauri.conf.json`, and `RELEASE_PAGE_URL` in
`apps/desktop/src/lib/updater.ts`. Both point at `PlainBytes/whip-hand`. If the repo moves
to another owner, update both by hand: GitHub redirects the old slug, so nothing breaks the
day of the move and nothing tells you the values are stale either. The endpoint is the one
already-installed copies poll, so letting it rot is how a release quietly stops reaching
anyone; the `RELEASE_PAGE_URL` is the link a `.deb` user is sent to, so a stale one 404s for
exactly the people who cannot self-update.

`createUpdaterArtifacts` is passed by `release.yml` rather than set in `tauri.conf.json` on
purpose: set globally it would make every `tauri build` demand the signing key, including
local `npm run package` and CI's own packaging job, neither of which should need it just to
prove the bundle still builds.

### Rolling back a bad release (R6)

Every rollback below assumes the updater is actually configured — see "The updater signing
key" above. That matters here specifically: a release built with the placeholder pubkey
installs perfectly well and *then* cannot update, so the failure surfaces only when the next
release fails to reach anyone — at which point none of the rollback below can help, because
the broken copies are no longer listening.

`.github/workflows/release.yml` uploads the CLI binaries, the Linux/Windows bundles, and
`latest.json` into each release — the file every installed copy's Tauri updater polls via
`releases/latest/download/latest.json`. That URL always resolves to whatever GitHub
currently considers the repository's *latest* release, so un-shipping a bad one is a
release-metadata operation, not a rebuild:

- On the bad release's page, **Edit** it and tick **Set as a pre-release**. The repo's
  releases are immutable, but GitHub still allows changing the pre-release and "latest"
  flags, the title and the notes. **Deleting** the release works too, but it permanently
  retires that tag name. Either way GitHub stops considering it "latest", and the URL falls
  back to the most recent full release before it — whose own `latest.json`, uploaded when
  *it* was current, still points at itself, so already-updated clients see no further prompt.
- This does not un-install the bad version from a machine that already updated — it only
  stops the version from reaching anyone else. Whether a given install already has it has to
  be answered separately (`whiphand --version`, or the app's own version string).
- Do this **before** debugging the underlying break. Every minute the bad release stays
  "latest" is another running copy's updater offering it. The fix then ships as a new patch
  version, not as a re-publish of the bad one.

The workflow builds into a **draft** and publishes it last, and immutable releases are why.
Once a release is published, GitHub rejects any further asset upload
(`HTTP 422: Cannot upload assets to an immutable release`), so a flow that publishes first
and builds after cannot work. Drafts are still writable. The `prepare` job creates the draft,
or reuses one an earlier failed run left for the same version, and refuses a version that is
already published or whose tag already exists, since a tag from a deleted immutable release
can never be reused. `publish` attaches `SHA256SUMS` and only then flips `draft` to false. A
build that fails partway therefore leaves a hidden draft, not a half-populated public
release, and never reaches the updater.

Two matrix legs (`ubuntu-24.04`, `windows-latest`) both upload into that draft, addressed
by the id `prepare` outputs rather than by tag. Both also write its `latest.json`
— see the `build` job's `max-parallel: 1`, which exists specifically so the second leg's
read of the current manifest happens after the first leg's write, not concurrently with it
(confirmed by reading `tauri-action`'s `upload-version-json.ts`: it downloads any existing
`latest.json` asset, seeds its `platforms` map from that, and only overwrites the keys for
its own artifacts before re-uploading — a merge on read, not a blind overwrite, but still a
race if two legs read before either writes).
