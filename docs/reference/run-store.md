# Run store

Every run lives in its own folder, `<data dir>/runs/<run id>/` (see
[Configuration](configuration.md#storage-the-data-dir)): `run.json` records the run and its steps,
`run.log` and the step logs hold what happened, and `workflow.yaml` is the workflow as it was when
the run started. This page is what Whiphand promises about those folders across upgrades.

## The promise

A run written by any release since 0.1.2 (run-store version 3 onward) lists, shows and resumes in
every later release. Upgrading Whiphand never strands a run: you can still open it, read its logs,
and continue it from its first unfinished step.

The one exception is resuming a run recorded before version 4 (releases before 0.1.5) whose
workflow has a loop nested inside another loop. Those versions did not track an inner loop's
rounds separately, so the resume can't tell one round's work from another's and refuses:

```text
run '<run id>' was recorded before whiphand tracked nested-loop rounds separately (manifest v3), and workflow '<name>' now has a loop nested inside another loop; resuming it could not tell one round's work from another's — start a fresh run instead
```

The run still lists and shows; start a fresh run instead. The resume also refuses, for runs of
any version, when the run folder itself is incomplete: `run.json` is missing or unreadable, the
`workflow.yaml` snapshot is missing and the workflow it names now resolves from a different scope,
or a file attached when the run started is no longer in the run folder.

## What is covered

- **Listing**: the run appears in the terminal UI's and the desktop app's run lists, with its
  status, workflow and times.
- **The run detail and step rows**: each step's status, timing, cost and artifact.
- **Logs**: `run.log` and the step logs, including the rows the terminal UI and the desktop parse.
- **Artifacts inside the run folder**.
- **Resuming** a failed, interrupted or cancelled run with `whiphand run --resume <run id>`, without
  running again the steps that were done.

## What is not covered

- **Downgrades.** An older release reading a run written by a newer one may not show it, or may
  refuse to resume it. A run started from a workflow in a newer workflow format can't be resumed by
  a release that predates that format.
- **`events.ndjson`'s exact contents.** Whiphand writes it for other tools and never reads it back,
  so its events may change between releases.
- **Absolute artifact paths after the workspace moves.** Releases before 0.3.0 recorded each step's
  artifact as an absolute path. If the workspace has since moved, those paths point at the old
  location; the files are still in the run folder.

## How it's enforced

The repository keeps a corpus of run folders written by earlier releases, one for each run-store
version that shipped. A test in CI copies each into a fresh workspace and checks that today's
Whiphand lists it, shows it and resumes it. A guard in the same test fails the build when the shape
of `run.json` (or of the `.fenced` marker beside it) changes without a run from a release that
shipped the change, or a recorded `pending` change until that release exists, so a store change
can't slip in untested. The
[corpus README](../../crates/whiphand-core/tests/fixtures/run-store/README.md) has the details.

## Changing the run store

For contributors, a change to what the store writes or reads goes like this:

1. **Decide whether to bump.** Raise `MANIFEST_VERSION` in `store/journal.rs` (under
   `crates/whiphand-core/src/`) when a newer reader needs to tell new runs from old ones (as version
   4 did for nested loops), and add the new version to `READABLE_VERSIONS` in `store/schema.rs`. A
   change that old runs read correctly without a marker doesn't need a bump. Either way, keep every
   older version readable.
2. **Record it as `pending`.** The corpus test fails and prints the new reader fingerprint; add it
   to `index.json` in the corpus as a `pending` change, with the manifest version and a note.
3. **Add the release's run.** Once the release that ships the change is tagged, run
   `node scripts/run-store-corpus.mjs <tag>`. It adds a run written by that release to the corpus
   and moves the `pending` fingerprint onto it. Check that the release really ships the change,
   then commit the new folder and `index.json`.
