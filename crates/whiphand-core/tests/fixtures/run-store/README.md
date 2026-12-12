# Run-store corpus

Run folders written by earlier Whiphand releases: one per run-store (manifest)
version that shipped, and for version 5 one from each CLI that wrote it (0.3.5,
the last TypeScript CLI, and the latest Rust CLI). `tests/run_store_corpus.rs` copies each into a fresh
workspace and checks that today's engine lists it, shows it (detail, artifacts,
step rows, `run.log`) and resumes it to success without running again the step
that was done.

Versions 1 and 2 never shipped, so the corpus starts at version 3.

## Layout

- `index.json`: one entry per folder, with the release `tag`, its `commit`, the
  `release` version, the `manifestVersion` its run recorded and the `runId`.
- `v<manifest version>-<release>/runs/<run id>/`: the run folder, byte for byte
  as that release left it under `.whiphand/runs/`, but for the hostname (see
  below). Nothing here is edited by hand.

`.gitattributes` keeps these bytes as written on every OS; `.editorconfig`
keeps editors from rewriting them.

## The run

Every run executes the same workflow, with commands only (no agent, no
network):

- `first` appends to `first.txt` in the workspace and succeeds;
- `second` runs `test -f go`, so it fails: the workspace has no `go`.

The test creates `go` before resuming, so the resumed run succeeds. Because
only the run folder is kept, `first.txt` is absent from the test's workspace,
and its absence after the resume shows that `first` did not run again.

## Absolute paths

The store records the workspace as an absolute path (`workdir` in `run.json`),
and early versions also recorded each artifact as one (`steps[].artifact`), as
do the events in `events.ndjson` and `run.log`. The generator runs in a fixed
folder, `<os temp dir>/whiphand-corpus/ws`, so these paths point there. The
test does not rely on them: it resumes with its own workspace (the engine takes
the workspace from the caller, not from `workdir`) and only checks that a
recorded artifact path ends in the artifact's file name.

## Hostname

Since version 5, `run.json` records `pidScope`: the platform, the machine's
hostname and a PID-namespace id. The generator replaces the hostname there with
`corpus-host`, the only change it makes to a run folder. The scope only matters
for a run still marked running, and every corpus run is failed. It then refuses
to keep a folder that names the machine, the user, the home folder or a value
from the caller's environment; the old CLI runs with PATH, a temp home and, on
Windows, what a process needs to start, and nothing else.

## Adding a release

```bash
node scripts/run-store-corpus.mjs v0.1.4
```

The script unpacks the tag with `git archive` into a temp folder, readies that
release's CLI there (`npm ci` for the TypeScript CLI up to 0.3.x; `cargo build
-p whiphand-cli` into a target folder in the temp folder for the Rust CLI from
0.4.0), runs it, copies the run folder here and updates `index.json`. It never
checks the tag out in your working tree. The temp folder is
`<os temp dir>/whiphand-corpus`; the script refuses to start while it exists,
so remove a leftover one first.

Generating is supported on Linux and macOS: on Windows the temp folder sits
under `%USERPROFILE%`, so the generator would refuse every run folder for
naming the home folder. The test itself runs on every OS.
