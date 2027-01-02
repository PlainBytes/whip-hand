# Writing workflows

A workflow is one YAML file of steps. This guide explains how the pieces fit together. Every key
is listed in the [workflow format reference](../../crates/whiphand-core/reference/workflow-authoring.md),
which `whiphand workflow-reference` also prints.

## Start from something that works

- `whiphand new-workflow <name>` copies the `iterate` starter into the project's
  `.whiphand/workflows/<name>.yaml` (`--workspace` or `--global` for the other scopes), and
  `--from <file>` saves a workflow you wrote there after validating it. See the
  [CLI reference](../reference/cli.md#new-workflow).
- `whiphand run author-workflow --input goal="…" --input name=<name>` designs one with an AI
  session, validates it and saves it after your sign-off. See
  [Starter workflows](starter-workflows.md#author-workflow).
- The desktop app's Workflows page has a form editor for the same files.

Check a file before you run it, and preview its commands:

```sh
whiphand validate .whiphand/workflows/review-pr.yaml
whiphand run review-pr --dry-run --input feature=demo
```

## A complete example

This workflow plans a feature with you, then implements, tests and reviews it in loops until you
approve it:

```yaml
name: cycle
inputs:
  feature: { required: true }
  test_command: { required: false, default: npm test }
steps:
  - id: plan          # live terminal chat; its artifact is harvested from the session afterwards
    runner: claude
    model: opus
    mode: interactive
    writes: false
    output: plan.md
    prompt: |
      We are planning: {{ inputs.feature }}. Work with me on a plan. Do not modify files.

  - id: human-review  # repeats fix-cycle until sign-off approves
    kind: loop
    until: sign-off
    max_iterations: 5
    steps:
      - id: fix-cycle   # repeats its body until review returns VERDICT: PASS
        kind: loop
        until: review
        max_iterations: 3
        steps:
          - id: test-fix    # repeats until the tests pass, before review ever runs
            kind: loop
            until: tests
            max_iterations: 3
            steps:
              - id: execute   # headless; may write
                runner: copilot
                model: gpt-5.5
                mode: headless
                writes: true
                # tests, review and sign-off are forward references: the previous
                # iteration's log, findings and feedback, each dropped when its own
                # loop has none yet to read.
                inputs: [plan, tests, review, sign-off]
                output: execute-report.md
                prompt: |
                  Implement the attached plan. If a tests log marked VERDICT: FAIL
                  is attached, fix every failure it shows first.

              - id: tests     # a shell command: no runner, no tokens
                kind: command
                run: eval "{{ inputs.test_command }}"
                verdict: true            # a non-zero exit sends test-fix round again
                output: tests.log

          - id: review    # headless, read-only, must answer VERDICT: PASS or FAIL
            runner: claude
            model: haiku
            mode: headless
            writes: false
            verdict: true
            inputs: [plan, execute, tests, sign-off]
            output: findings.md
            prompt: |
              Review the diff against the plan. If sign-off feedback is
              attached, FAIL unless every requested change is addressed.

      - id: sign-off      # stops and asks you, showing the diff
        kind: approval
        verdict: true             # what the outer loop's until reads
        title: Ship it?
        instructions: Approve, or request changes with comments on the whole change or on single files.
        show_diff: true
        capture: review           # per-file comments; required to request changes
        inputs: [review]
        output: feedback.md
```

## Step kinds

| Kind | What it is |
|---|---|
| `agent` (the default) | An LLM CLI: `actor` or `runner`, `model`, `mode` (`interactive` or `headless`), `writes`, `prompt`, `output`. |
| `command` | A shell line (`run`), with no runner and no tokens. |
| `manual`, `approval` | Stop and ask a person. See [Human steps](human-steps.md). |
| `loop` | Repeat its own `steps` until its `until` step passes, at most `max_iterations` times. |
| `stages` | Run its own `steps` once per file in a folder. See [Stages](stages.md). |

**Actors.** Instead of naming a harness and model, a step can name a configured
[actor](../reference/configuration.md#actors):

```yaml
- id: review
  actor: reviewer      # runner, model and effort come from your config
  mode: headless
  writes: false
  output: findings.md
  prompt: Review the diff.
```

Change the actor in the config and every workflow that uses it follows. Which value a step gets:

- Its own `runner`, `model` and `effort` win over the actor's.
- If its own `runner` differs from the actor's, the actor's `model` and `effort` are ignored,
  since they belong to another harness.
- With neither `actor` nor `runner`, the runner is `defaults.runner`, with the step's own `model`
  and `effort` only.

Actors are resolved when a run starts. An enabled step that names an actor your config doesn't
define stops the run before it begins; a disabled step doesn't. `whiphand validate` doesn't read
your config, so it accepts any well-formed name. The run records the resolved `runner`, `model`
and `effort`, so resuming it uses what it started with, even if you have changed the actor since.

**Interactive or headless.** An interactive agent step opens a live terminal session with you;
when you end it, Whiphand asks the same session to write the step's `output`. A headless step
runs on its own and writes its `output` itself.

**`writes`.** A `writes: false` step can't change the repository: its write tools are denied,
except for its own artifact in the run folder. A `writes: true` step may edit files. Add
`allow_paths` (globs) to a writing step to fail it if it touched anything else.

**Other agent fields** include `effort`, `tools` (a runner-neutral allowlist of `read`, `search`,
`edit`, `shell`, `web` and `task`, which makes each spawn cheaper), `fallback_model` (claude
only), `timeout_ms`, `max_budget_usd`, `context`, `mcp` and `plugins`. See
[Costs and budgets](costs-and-budgets.md) and [MCP servers and plugins](mcp-and-plugins.md).

## Passing work between steps

A step's `output` is its artifact, a file in the run folder. Another step names it by step id in
its `inputs:`, and receives the file's path in its prompt:

```yaml
- id: review
  inputs: [plan, execute, tests]
```

Artifacts are plain markdown and logs in `<data dir>/runs/<run id>/`, so you can read, diff and
keep them.

**Context packs.** A reviewer that gets only paths spends its first turns reading them. `context:`
packs the inputs' text, the working diff and the tail of a test log into the prompt up front:

```yaml
context:            # workflow level: the default for every agent step
  inputs: inline    # inline | paths
  diff: true        # true | false | { max_kb: 64 }
  tests: tail       # tail | full | none
```

A step's own `context:` replaces the workflow's; `context: none` turns it off. An interactive step
may set only `inputs`.

**Attachments.** Files given with `--attach` (or the desktop's New Run dialog) are copied into
the run before the first step. A step reads them by naming the reserved ref `attachments` in its
`inputs:`; a command step finds them in `"$WHIPHAND_RUN_DIR/attachments"`. A run whose steps never
read attachments refuses them. Each file is capped by `runs.max_attachment_mb` (default 25).

## Verdicts

`verdict: true` makes a step report pass or fail instead of failing the run:

- an agent step's artifact must open with `VERDICT: PASS` or `VERDICT: FAIL`;
- a command step passes when its exit code is in `expect_exit` (default `[0]`);
- a manual or approval step passes on *continue* and fails on *retry* (request changes).

A failing verdict is recorded as done, with a FAIL. Without `verdict: true`, a failing command
fails the run. A step that reads a verdict step's artifact sees the verdict beside it, for
example `tests: …/tests.log (VERDICT: FAIL)`.

## Loops

```yaml
- id: fix-cycle
  kind: loop
  until: review
  max_iterations: 3        # default: loop.max_iterations in the config
  on_exhausted: report     # report | interactive
  steps: [...]
```

- **`until` exits at once.** When the `until` step passes, the loop ends there and any body steps
  after it are skipped. Put the check last if the whole body should run every time.
- **A reference to a later step in the loop means its previous iteration.** That is how
  findings reach the next attempt: `execute` names `review` in its `inputs`, and gets the last
  review's findings from the second iteration on. On the first iteration the reference is
  dropped.
- **Each iteration keeps its own artifacts**, under `<run dir>/<loop id>/iter-<n>/`, so a later
  iteration never overwrites an earlier one. `inputs: [execute]` reads the newest.
- **Loops nest.** Each forward reference means the previous iteration of the loop that holds the
  step it names. `iterate` and `research` wrap their work loop in an outer loop that repeats
  until your sign-off; see [Human steps](human-steps.md#sending-work-back).

A loop that runs out of iterations fails the run, unless its `on_exhausted: interactive` opens a
live session with the findings instead; inside a stage, it hands the stage to the stage's gate.
A failed run stays resumable:
`whiphand run --resume <run id>` gives every exhausted loop one more iteration, or
`--extra-iterations <n>` gives `n`. `--max-iterations <n>` overrides every loop's budget for one
run.

**Findings outside a loop.** A failing verdict step that is not inside a loop follows
`on_findings` (workflow or config): `report` ends the run, `loop` re-runs the nearest earlier
writing step with the findings, and `interactive` opens a live session with them. Prefer an
explicit loop.

## Inputs and placeholders

A workflow's `inputs:` are the values you give at run start:

```yaml
inputs:
  feature: { required: true, prompt: "What are we building?" }
  lint_command: { required: false }          # blank when not given
  base: { required: false, default: main }
```

Use them as `{{ inputs.<name> }}` in prompts and other fields. Other placeholders read the run:
`{{ run.id }}`, `{{ run.name }}`, `{{ run.slug }}` (the name made safe for a branch),
`{{ run.dir }}`, `{{ run.workdir }}`, `{{ run.whiphand }}` (the `whiphand` CLI, to call it from a
command step as `'"{{ run.whiphand }}" …'`), `{{ loop.iteration }}` and `{{ loop.max_iterations }}`
inside a loop, and `{{ stage.* }}` inside a stage. The reference lists them all.

Inputs can also carry `remember` and `multiline`, hints for the desktop's New Run form. Other
top-level keys are `description`, `budget` (see [Costs and budgets](costs-and-budgets.md)),
`worktree` (see [Worktrees and workspaces](worktrees.md)), `context`, `mcp` and `plugins`.

## Command steps

Command steps run through a POSIX shell on every OS: `/bin/sh`, or on Windows the `sh.exe` that
comes with Git for Windows. Write them for `/bin/sh`; see [Windows](windows.md).

**Values are data, never code.** In a `run:` line, `{{ }}` becomes a shell variable reference,
not the value: `{{ inputs.base }}` becomes `${WHIPHAND_INPUT_BASE}`. A run named `; rm -rf ~` is
then harmless. Quote it as you would any shell variable, and don't put it in single quotes, where
it won't expand:

```yaml
- id: push
  kind: command
  run: git push -u origin "feature/{{ run.slug }}"
```

When an input is itself a command, such as a test command, run it with `eval`:

```yaml
run: eval "{{ inputs.test_command }}"
```

Only `eval` an input whose whole purpose is to be a command you typed. Never `eval` a run name, a
stage title or other free text.

A command step also gets each artifact it names in `inputs:` as `$WHIPHAND_ARTIFACT_<ID>` (the id
upper-cased, other characters turned to `_`), holding that artifact's path.

## Turning a step off

`enabled: false` parks a step without deleting it. It doesn't run and costs nothing, and
references to it are dropped. Disabling a loop disables its whole body. A loop's `until` step
can't be disabled.

## Editor support

Every starter begins with a modeline, a comment that points editors at the workflow schema:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/PlainBytes/whip-hand/main/schema/workflow.schema.json
```

Editors that use yaml-language-server read it and give you completion for keys and values, hover
text for each key, and errors as you type for unknown keys and wrong shapes. In VS Code that
means the Red Hat YAML extension. Other clients of yaml-language-server, such as Neovim with
`yamlls`, read the same line.

`whiphand init`, `new-workflow` and `restore-workflows` write the line into the files they create,
and so do cloning a workflow and saving a new one in the desktop app. `new-workflow --from` keeps your text as it
is, and saving over an existing file never adds the line. To add it to a file of your own, paste
the line above as the first line.

The schema checks shape only. `whiphand validate` stays the full check: it also follows
references between steps, unique step ids, loop and stage rules, and the inputs and placeholders
a step uses. Neither checks that runners are installed on this machine. `whiphand doctor` does.

The URL points at `main`, so the schema follows the latest format. If the editor flags a form
an older Whiphand accepted, `whiphand migrate <file>` rewrites it into the current one.

## Format version

A workflow can carry `version:`, the format version it is written in:

```yaml
version: 1
name: review-pr
```

It's optional, and a file without it is read as version 1. The starters and `whiphand init` write
`version: 1`. A file in a newer format than your Whiphand reads is refused with one error that
tells you to upgrade Whiphand. Nothing else in the file is checked until you do.

`whiphand migrate <workflow>` rewrites a file into the current format in place, keeping its
comments and layout, and prints each change. See the [CLI reference](../reference/cli.md#migrate).

### Deprecation policy

When a way of writing something changes, the old form is retired slowly:

- A file without `version:` is read as version 1, forever.
- A deprecated form keeps working, with a `whiphand validate` warning, for at least one minor
  release and until the next format version.
- `whiphand migrate` will rewrite deprecated forms, and stamps the version, without changing what
  the workflow does.
- Removing a form needs a new format version.
- A file in a newer format than your Whiphand reads is refused with a message to upgrade.
- Every deprecation is listed in the [changelog](../../CHANGELOG.md).

No form is deprecated today.

## Next

- [Human steps](human-steps.md): gates, sign-offs and sending work back.
- [Stages](stages.md): building a large feature one reviewed stage at a time.
- [Workflow format reference](../../crates/whiphand-core/reference/workflow-authoring.md): every
  key.
