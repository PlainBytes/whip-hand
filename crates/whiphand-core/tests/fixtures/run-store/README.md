# Run-store corpus

Run folders written by earlier Whiphand releases: one per run-store (manifest)
version that shipped, and for version 5 one from each CLI that wrote it (0.3.5,
the last TypeScript CLI, and the latest Rust CLI). `tests/run_store_corpus.rs` copies each into a fresh
workspace and checks that today's engine lists it, shows it (detail, artifacts,
step rows, `run.log`) and resumes it to success without running again the step
that was done.

Versions 1 and 2 never shipped, so the corpus starts at version 3.

The promise this corpus enforces, its exceptions and what it does not cover
are in [Run store](../../../../../docs/reference/run-store.md), for users and
contributors alike. This README is the contributor's detail behind it.

## Layout

- `index.json`: one entry per folder, with the release `tag`, its `commit`, the
  `release` version, the `manifestVersion` its run recorded and the `runId`.
  An entry may also record `readerSchema`, the fingerprint of the run store's
  reader when the run was added (see [The guard](#the-guard)), and the index
  may hold one `pending` change.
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
do the events in `events.ndjson` and `run.log`. The generator runs in a new
private folder with a random name, `<os temp dir>/whiphand-corpus-<random>`,
and before keeping a run folder rewrites that folder's path in its text files
to the fixed `<os temp dir>/whiphand-corpus` (the symlinked macOS temp dir's
real path too), so these paths point there and a regenerated fixture differs
only where the run did. The test does not rely on them: it resumes with its own workspace (the engine takes
the workspace from the caller, not from `workdir`) and only checks that a
recorded artifact path ends in the artifact's file name.

## Hostname

Since version 5, `run.json` records `pidScope`: the platform, the machine's
hostname and a PID-namespace id. The generator replaces the hostname there with
`corpus-host`, the only change it makes to a run folder besides the temp
folder's path (above). The scope only matters
for a run still marked running, and every corpus run is failed. It then refuses
to keep a folder that names the machine, the user, the home folder or a value
from the caller's environment; the old CLI runs with PATH, a temp home and, on
Windows, what a process needs to start, and nothing else.

## The guard

`tests/run_store_corpus.rs` fails the build when the run store changes and
the corpus does not:

1. every manifest version from 3 to `MANIFEST_VERSION` (in
   `src/store/journal.rs`) needs a run here;
2. the reader-schema fingerprint must equal the `readerSchema` of the newest
   entry that records one, or the `pending` one;
3. `index.json` and the folders must agree: every entry has its folder holding
   exactly its one run under `runs/`, and every folder has an entry.

The fingerprint (`store::schema::reader_schema_fingerprint`) covers the
declared shapes the store reads, and changes only with them:

- `MANIFEST_VERSION` and the manifest versions a `run.json` may record;
- the `run.json` shape `store::schema` accepts and rebuilds: every field in
  order, optional or defaulted, its type, enum options and integer rules;
- the `.fenced` marker as `read_fence` reads it (its keys and reasons, built
  from the constants `read_fence` uses). No corpus run has a fence, so the
  fingerprint is its only guard.

What the store does with those shapes is covered only by the corpus test
reading, showing and resuming these runs: the `store::schema` interpreter
itself, the post-processing in `store::runs`, the `run.log` rows the terminal
UI and the desktop parse (every line here must parse with `parse_log_line`,
which they share, with the expected kinds and step ids), and the
`workflow.yaml` snapshot as far as the corpus's small workflow exercises it.
`events.ndjson` is written and never read back.

Corpus runs come only from release tags. A store change on `main` waits for
the release that ships it, so until then record it in `index.json` (the failing
test prints the values):

```json
"pending": {
  "readerSchema": "<the new fingerprint>",
  "manifestVersion": 6,
  "note": "steps record x"
}
```

`pending` stands in for a run of its `manifestVersion` (only the one written
today) and for its fingerprint. A later store change still fails until
`pending` is updated. Once the release is tagged, add its run (below): when the
new run is the newest of the pending `manifestVersion`, the generator moves the
pending `readerSchema` onto its entry, removes `pending` and says so. Otherwise
(a run of another version, or an older release) it leaves `pending` alone and
says that too. It resolves `pending` onto any newest run of that version, so
check that the tag really ships the change before you commit; it reminds you.
The test fails while `pending` and an entry name the same fingerprint, so a
`pending` the release shipped lingers only until the generator runs for that
release. If you revert a pending change, remove `pending`.

## Adding a release

```bash
node scripts/run-store-corpus.mjs v0.1.4
```

The script unpacks the tag with `git archive` into a temp folder, readies that
release's CLI there (`npm ci` for the TypeScript CLI up to 0.3.x; `cargo build
-p whiphand-cli` into a target folder in the temp folder for the Rust CLI from
0.4.0), runs it, copies the run folder here and updates `index.json` (the entries already there
keep their fields; a `pending` change it ships is resolved, see above). It never
checks the tag out in your working tree. The temp folder is a new
`<os temp dir>/whiphand-corpus-<random>`, removed when the script ends.

Generating is supported on Linux and macOS: on Windows the temp folder sits
under `%USERPROFILE%`, so the generator would refuse every run folder for
naming the home folder. The test itself runs on every OS.
