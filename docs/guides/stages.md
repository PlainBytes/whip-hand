# Stages

A large feature is hard to review as one diff at the end. `kind: stages` builds it one stage at a
time instead: build stage 1, get it reviewed and accepted, commit it, then move to stage 2. The
`develop` and `factory` starter workflows work this way.

## How it works

```yaml
- id: build
  kind: stages
  items: "{{ run.dir }}/plans/*.md"   # a templated glob; one stage per file
  replan: planning                    # a rejected stage goes back to this loop
  steps: [...]
```

`stages` runs its own `steps` once per file that `items` matches, in path order. Typically a
planning step writes one markdown file per stage into the run folder (`{{ run.dir }}/plans/`),
and the stages step then builds them one by one. Plan files in the run folder aren't committed to
the branch or the pull request, and go when the run is pruned.

- **A stage's id is its file name without the extension** (`03a-api.md` is `03a-api`). Name files
  `NN-slug.md` so the order is obvious; a letter suffix (`03a`) slots a stage between two others.
  Renaming or renumbering a stage that is already done makes it run again under its new id.
- **A stage's title is its file's first `# heading`**, or its id.
- **The glob is read again before every stage**, so a file added during the run is picked up and
  a pending file you delete is skipped. The first glob must match something.
- A glob metacharacter (`[`, `*`, `?`, `{`) in the working folder's path would break an absolute
  glob like the one above.

## Inside a stage

Steps in a stages body can read the stage that is running:

| | prompts, gate titles and instructions | a command step's shell |
|---|---|---|
| title | `{{ stage.title }}` | `$WHIPHAND_STAGE_TITLE` |
| id | `{{ stage.id }}` | `$WHIPHAND_STAGE_ID` |
| position, from 1 | `{{ stage.index }}` | `$WHIPHAND_STAGE_INDEX` |
| number of stages | `{{ stage.total }}` | `$WHIPHAND_STAGE_TOTAL` |
| the stage file | `inputs: [stage]` | `$WHIPHAND_STAGE_PATH` |

Each stage starts clean: it sees what existed before the stages step began, plus its own work,
never an earlier stage's artifacts. Each attempt's artifacts are kept under
`<run dir>/<stages id>/<stage id>/attempt-<n>/`.

## Gating a stage

Every `verdict: true` step in a stages body, a loop's `until` included, must be followed by a
`manual` or `approval` step placed directly in the body, not inside a loop. `whiphand validate`
names the gate to add when one is missing. This makes sure a person sees every stage whose checks
or review failed.

- **Accept** (*continue*) at that gate accepts the stage, even if its review failed.
- **Request changes** (*retry*) rejects the stage. In `develop` and `factory`, the stages step
  sets `replan: planning`, so the run goes back to the interactive planning session with your
  comment. You rework that stage and the later ones with the planner; the stages already
  committed stay as they are, and the rejected attempt's changes are still uncommitted in the
  tree. The stage is then built again from the new plan. (The `factory` workflow does not open
  a second issue.) Without `replan`, a rejection runs the whole stage again with your comment
  handed to the last `writes: true` step before the gate; after `max_retries` (default 2, so 3
  attempts) the stage opens a live session with the last rejection, and the run stops,
  resumable at that stage.
- **A loop that runs out inside a stage** ends the stage's work there and hands it to the gate,
  with the loop's last findings attached, instead of failing the run.
- A stage that changed nothing still goes to the gate, which says so.

A stages step can't sit inside a loop or another stages step.

**Unattended runs.** `whiphand run --yes` refuses a workflow whose stage gate has no explicit
`default: continue` or `default: abort` (`default: ask` also counts), so an unattended run can't
wave every stage through by accident. The `develop` and `factory` stage gates say `default: continue`.

**Resuming** skips every accepted stage and restarts the unfinished one at the attempt it was
on. A stage that went to a live session after its last retry gets one more attempt.

## Checking stages without tokens

An AI reviewer shouldn't spend turns on mechanical facts. `whiphand check-stage`, run as a
`verdict: true` command step before the review, checks them for free and sends a failure straight
back to the executor:

```yaml
- id: checks
  kind: command
  inputs: [execute]
  verdict: true
  output: checks.log
  run: '"{{ run.whiphand }}" check-stage --approved-by approve-verify --require-stage'
```

It checks that:

1. **Diff**: the stage changed something.
2. **Scope**: every changed path is covered by the stage file's `## Files`, or explained in the
   executor's report under `## Deviations from the plan`.
3. **Changed**: the executor report's `## Changed` lists exactly the changed paths.
4. **Approval** (with `--approved-by`): the Verify commands are the ones a person approved.
5. **Stage file**: the stage file hasn't changed since the commands were collected.
6. **Verify**: the stage's approved `## Verify` commands pass.

Every check runs and every failure is listed. The log ends with `VERDICT: PASS` or
`VERDICT: FAIL`. Without a stage file, as in `iterate`, only the diff and the report are checked.

### The stage file

````markdown
# Add the health endpoint

## Goal

Expose GET /health returning 200 and the build version.

## Files

- src/routes/health.ts
- src/routes/index.ts
- tests/health.test.ts

## Verify

```sh
npm test -- tests/health.test.ts
```
````

- `## Files`: one path or glob per line, relative to the repository root, optionally as a `- `
  bullet. A directory covers everything under it. A path with spaces goes in backticks.
- `## Verify`: exactly one fenced `sh` block, one command per line (a trailing `\` continues a
  line). Heredocs and invisible control characters are refused, so the command you approve is
  the command that runs.

The executor's report needs `## Changed` (one path per line; a rename lists both paths) and, for
any change outside `## Files`, a reason under `## Deviations from the plan`.

### Approving the Verify commands

At the end of planning, `whiphand check-stage --collect` reads every stage file and writes
`verify.md` (every stage's commands, for you to read) and `verify.lock` (the frozen commands and
the stage files' hashes) to the run folder. A gate after it, with `default: ask` so nothing
answers it automatically, shows you the commands:

```yaml
- id: approve-verify
  kind: approval
  verdict: true
  default: ask
  capture: review
  attest: ["{{ run.dir }}/verify.md", "{{ run.dir }}/verify.lock"]
  inputs: [plan, collect-verify]
  title: Approve the Verify commands
  instructions: Read every stage's commands. They run unattended once you approve.
```

When you approve, `attest:` records both files' hashes in the run's state. Each stage's checks then
run the commands from the lock, and only if the lock is the one you approved. An executor that
"fixes" a failing check by rewriting its stage's commands fails the approval check instead.

## Next

- [Starter workflows](starter-workflows.md#develop): `develop` and `factory`, which use all of this.
- [Human steps](human-steps.md): gates, `default: ask` and `attest:`.
