# Changelog

## Unreleased

### Actors

- An actor is a named choice of harness, model and effort, set under `actors` in `config.yaml`.
  `planner`, `executor`, `reviewer` and `summarizer` are built in, and you can change them or add
  your own, globally or per workspace. See
  [Actors](docs/reference/configuration.md#actors).
- An agent step can name one with the new `actor:` key. The step's own `runner`, `model` and
  `effort` win over the actor's. Releases before this one don't accept a workflow that has
  `actor:`.
- `whiphand config get` and `set` take `actors.<name>` keys, and the new `whiphand config unset`
  removes a setting or a custom actor from one layer.
- The desktop app has an **Actors** section in **Preferences**, for the global actors, and on a
  workspace's **Settings** page, to override them there. The workflow editor can pick a step's
  actor.
- An agent step with neither `actor` nor `runner` now runs on `defaults.runner`, as the
  configuration reference says.
- The starter workflows name actors instead of Claude models, so changing an actor changes all of
  them. With the built-in actors, `factory`'s `issue-body` and `pr-summary` move from `sonnet` to
  `haiku` (still low effort), and `research`'s `check` gains high effort.
- Existing copies of the starter workflows don't change by themselves. See
  [Bring existing copies along](docs/guides/starter-workflows.md#bring-existing-copies-along).

### The desktop app on macOS

- The desktop app now ships for macOS on Apple silicon as `Whiphand_<version>_aarch64.dmg`. It is
  ad-hoc signed, not notarized, so macOS blocks the first open: run
  `xattr -dr com.apple.quarantine /Applications/Whiphand.app`, or use **Open Anyway** in System
  Settings → Privacy & Security. See
  [The desktop app on macOS](docs/getting-started.md#the-desktop-app-on-macos).
- Drag the app to Applications before you run it. It updates itself in place from there. An
  update fails when the app runs from the mounted `.dmg` or a quarantined copy in Downloads,
  because macOS runs both from a read-only location.
- The app reads PATH from your login shell when it starts, so it finds `claude`, `copilot` and
  `opencode` installed through Homebrew, npm and the like, even when you open it from the Dock or
  Finder.
- `whiphand desktop` finds the app in `/Applications` and `~/Applications`. The app carries the
  CLI at `Whiphand.app/Contents/MacOS/whiphand`; link it into your PATH to use it in a terminal.
- `latest.json` now lists the macOS update.

### The CLI on macOS and Linux arm64

- `whiphand` is now built for macOS on Apple silicon and for Linux arm64 (static, like the x86_64
  build), next to Linux x86_64 and Windows x86_64. Linux arm64 also gets
  `whiphand-cli_<version>_arm64.deb`. The install script installs the new builds; on an Intel Mac
  it stops with a message to build from source.
- Release assets are named `whiphand-<os>-<arch>` (`.exe` on Windows). The existing names are
  unchanged, so current installs and the winget package keep working.
- The macOS binary is ad-hoc signed, not notarized. A copy downloaded in a browser needs
  `xattr -d com.apple.quarantine whiphand` before it runs; the install script's download doesn't.

### Workflow format version and `whiphand migrate`

- A workflow file can now say which format it's written in with a top-level `version: 1`. It is
  optional: a file without it is version 1, and every existing workflow runs unchanged. A file in
  a newer format than your Whiphand reads is refused with a message to upgrade.
- `whiphand migrate <workflow>` rewrites a workflow into the current format in place, keeping
  comments and layout, and refuses anything it can't rewrite without changing what the workflow
  does. Today it only adds `version: 1`.
- `whiphand init` and the starter workflows now write `version: 1`, so an unedited copy of a
  starter from an earlier release shows as modified.
- Releases before this one can't resume a run started from a workflow that has `version:`, because
  the run keeps a copy of the workflow as it was.
- The deprecation policy is in [Writing workflows](docs/guides/writing-workflows.md#format-version).

### Editor support for workflow files

- `schema/workflow.schema.json` is a JSON Schema for workflow files, generated from the
  validator's own tables. Editors that use yaml-language-server, such as VS Code with the Red Hat
  YAML extension, give completion, hover text and errors as you type. It checks shape only:
  `whiphand validate` stays the full check.
- The starters, `whiphand init`, `new-workflow` and `restore-workflows`, and cloning or saving a
  new workflow in the desktop app write a `# yaml-language-server: $schema=...` line at the top.
  `new-workflow --from` keeps your text, and saving over an existing file never adds the line. An
  unedited starter copy from an earlier release shows as modified.
- Each release attaches `workflow.schema.json`, the schema for that release's workflow format.
- See [Editor support](docs/guides/writing-workflows.md#editor-support).

### Update notice and `whiphand update`

- The CLI and the terminal UI now say when a newer release is out, at most once a day, as two
  lines on stderr after the command. The lookup runs in the background and the command never waits
  for it. It only runs when stdout and stderr are both terminals, and never for `--json`, `--csv`,
  `update`, `doctor`, `check-stage`, `desktop`, `help` or a source build.
- The lookup is one HTTPS GET to GitHub's `releases/latest`, with `User-Agent: whiphand/<version>`
  and nothing else: no ids, no tokens, no usage. Its result is kept in `update-check.json` in the
  user folder. See [Update check](docs/reference/configuration.md#update-check).
- To turn it off, put `check: false` in `~/.whiphand/updates.yaml`, or set `DO_NOT_TRACK=1` or
  `WHIPHAND_NO_UPDATE_CHECK`. It is also off whenever `CI` is set.
- `whiphand update` replaces a binary from the install scripts with the latest release. It checks
  the download against the release's `SHA256SUMS` and runs its `--version` before swapping it in;
  on Windows the old `.exe` is moved aside. `--check` only reports. A copy from the `.deb`, winget,
  the desktop app or a source build is left alone: `update` prints how to update it and exits 1,
  with no network call.
- `whiphand doctor` ends with a Whiphand section: the version, how and where this copy was
  installed, and the update status from the last check.

### Remote access is removed

- The desktop app no longer serves its UI to a browser on your network: the Remote access card in
  Preferences, the listener on port 61338, the browser UI and the `remoteAccessGet`,
  `remoteAccessSet` and `remoteAccessRotateToken` calls are gone. Nothing in Whiphand listens on a
  network port any more. Links saved on phones stop working.
- To work from another computer, SSH in and run `whiphand` (the terminal UI), for example inside
  tmux. See [From another computer](docs/guides/desktop-app.md#from-another-computer).
- A `remote-access.json` left beside the app state by an earlier version is ignored and can be
  deleted. `WHIPHAND_REMOTE_CONFIG_FILE` and `WHIPHAND_WEB_ROOT` are no longer read.
- Doctor on Windows no longer shows the "Remote token file mode" row.

- Resuming with a fresh session no longer fails with "session exited with code 1": the step
  now starts under a new session id.

### Runs keep working after an upgrade

- Runs from any release since 0.1.2 list, show and resume in this release and later ones. CI now
  checks it against runs saved by 0.1.4, 0.1.5, 0.3.5 and 0.21.0, and fails when the run store
  changes without a matching saved run. See [Run store](docs/reference/run-store.md) for what is
  covered and the one exception.

### `whiphand report`

- `whiphand report [--since <date|age>] [--workflow <name>] [--csv] [-C <dir>]` sums every
  run's `run.json` under the workspace's runs folder, one line per workflow and step. The
  columns are the runs the step ran in, spawns (executions, retries and a resume's re-run
  included), retries (a stage's later attempts, a resume's re-run; a findings-loop retry under
  `on_findings: loop` reuses its row and is not counted, though its cost is), gate rejections
  (`manual` or `approval` answered retry or abort), fix rounds (a loop's rounds past the first, factory's
  CI fix rounds), cost (every attempt, `earlierCostUsd` included, as the run totals count it),
  turns, and input, output, cache read and cache write tokens. Figures nobody reported show
  `—` (blank in the CSV), never `0`. A figure only some executions reported is marked `*`, and
  the CSV's `usage_reported` column counts the executions that reported usage. CSV text cells
  that a spreadsheet would run as a formula get a leading `'`. Dry runs are left out. A run folder whose `run.json` is
  missing, unreadable or malformed is skipped with a warning on stderr. `--since` takes an ISO
  date or an age (`12h`, `7d`, `2w`), and `--csv` prints a header row and stable columns. It
  reads files only: no runner, no network, nothing written. It is CLI-only; the app shows each
  run's own totals.

### New starter workflow: `factory`, from plan to a green pull request on GitHub

- `factory` is `develop` taken to a pull request. It is GitHub only: it needs the `gh` CLI,
  logged in, and an `origin` remote on GitHub. Planning and the `default: ask` Verify gate are
  `develop`'s. Then an `issue` step opens one GitHub issue from the approved plan and its stage
  list (or links the one the new `issue` input names; a resumed run reuses it), and each stage
  is built, checked and reviewed as in `develop`. A `guard` step stops the run (resumable) when
  a stage's review never passed, so the stage gate, `default: continue`, only ever accepts a
  stage an AI review passed; with `--yes` the run goes on unattended from the Verify gate.
  Each commit message is `develop`'s with a `Refs: #<issue>` trailer.
- After the stages it pushes, writes the pull request body with a command (no model): the
  plan's summary, every stage's title and `## Goal`, the commits, and `Closes #<issue>`, then
  opens the pull request against `base`, or updates the title and body of the branch's open one.
- A `ci-loop` of up to four rounds waits for the pull request's checks (`gh pr checks --json`,
  polled while any is pending, for up to the `ci_timeout_minutes` input, capped at four hours).
  Only `pass` and `skipping` pass: a failed or cancelled check fails, and its GitHub Actions
  job's last 30 log lines go, with the checks, to a `ci-fix` agent in its prompt
  (`context: { inputs: inline, tests: tail }`), which fixes it; the fix is committed and pushed,
  and the wait runs again. The first round's `ci-fix` has no log yet and changes nothing.
- No checks after five minutes fails the wait, and `ci-fix` is told to change nothing for it, so
  the run stops for a human, unless the new `allow_no_checks` input is `yes` (a repository
  without CI). It fails regardless when the branch changed `.github/workflows`.
- `factory` stops the run, without pushing, when `ci-fix` changes anything under `.github`.
- `whiphand init` writes it with the others; an existing workspace gets it with
  `whiphand restore-workflows factory`.
- The issue and pull request title now comes from the `#` heading the planner writes at the top
  of the plan; the feature's first line is only a fallback. The issue body no longer repeats the
  title, and a resumed run updates the open pull request's title as well as its body.

### `develop` approves its Verify commands and writes commit messages without a model

- Planning in the `develop` starter workflow is now a loop: the interactive `plan` writes the
  stage files, a new `collect-verify` command runs `whiphand check-stage --collect`, and a stage
  file whose `## Files` or `## Verify` it cannot parse sends the planner back with the log. Then
  a new `approve-verify` gate shows you every stage's Verify commands. It is `default: ask`, so
  `--yes` and the desktop's auto-approve never answer it; approving records the SHA-256 of
  `verify.md` and `verify.lock` (`attest:`), and requesting changes reopens the planner with your
  comments. The planner's prompt gives the strict section formats: `## Files` one path or glob
  per line (both sides of a rename), `## Verify` one fenced `sh` block, one command per line, no
  heredocs, and no command that runs a script the same stage adds.
- Each stage's `tests` step is now `checks`, in a loop renamed `check-fix`, the same script as
  `iterate`'s with a new optional `lint_command` input, and `check-stage --approved-by
  approve-verify --require-stage`: besides an empty diff and `## Changed`, it fails a change
  outside the stage's `## Files` that the report does not explain under `## Deviations from the
  plan`, a `verify.lock` that is not what you approved or a stage file changed since, and runs
  the stage's approved Verify commands. A stage that changes nothing now fails its checks and
  reaches `accept` with that log.
- `commit-message` is a command step, not a Haiku session: the subject is the stage's `# title`,
  cut at 72 bytes on a character boundary, and the body its `## Goal`, wrapped at 72, fenced
  blocks kept as they are. The message is written to
  `commit-messages/<stage id>.txt` in the run folder, which `commit` passes to
  `git commit --cleanup=whitespace -F`.
- The same lean defaults as `iterate`: no plugins or MCP servers in headless steps, the
  interactive `plan` keeps yours; `execute` read, search, edit, shell at `medium` with its inputs
  and the checks log's tail in its prompt; `review` read, search, shell at `high` with its
  inputs, the diff and the checks log's tail, and a prompt trimmed to the judgement.
- A copy of the old `develop` reads as *modified*; `whiphand restore-workflows develop --replace`
  takes the new one.
- The terminal's gate prompt prints, under the list of input paths, every input that is a command
  log (`.log`, up to 32 KB) in full, so `approve-verify` shows the commands themselves.
- `whiphand check-stage` no longer runs a stage's Verify commands when the `approval` check
  failed: they come from a lock no human approved, and are reported as `[skipped]`.
- `check-stage` (and so `--collect`) refuses a `## Verify` line holding a control character
  other than tab (ESC, a lone CR, DEL, C1 controls), a Unicode bidi override, isolate or mark, or
  a zero-width or line-separator character, naming
  the line: such a line can show the human one command while running another. The terminal's
  gate prompt prints any such character in what it shows visibly (`^[`, `\u{202e}`).

### Leaner `iterate` with deterministic checks

- The `iterate` starter workflow loads no plugins or MCP servers in its headless steps
  (`plugins:`/`mcp:` `{ allow: [] }` at the workflow level); the interactive `plan` step keeps
  your own (`{ deny: [] }`). Each headless step gets a `tools:` list and an `effort:` for its
  role: `execute` read, search, edit, shell at `medium`; `review` read, search, shell at
  `high`; `commit-message` (still Haiku) read, search, shell at `low`.
- Its `tests` step is now `checks`, in a loop renamed `check-fix` from `test-fix`: one command
  that runs the test command, a new optional `lint_command` input, and `whiphand check-stage`
  (an empty diff, or a report whose `## Changed` differs from the changed files, fails), reports
  every failure and ends with a `VERDICT:` line. The log is `checks.log`. `execute` must now
  list under `## Changed` exactly the changed paths outside `.whiphand`, including any that were
  uncommitted before the run.
- `execute` gets its inputs inline, `review` its inputs, the diff and the tail of the checks
  log, and `commit-message` its inputs and the staged diff, in their prompts (`context:`). The
  review prompt drops the checks now done before it (HEAD moved, empty diff, re-running tests)
  and keeps the judgement: each requirement met, the code correct, the report's claims true,
  scope.
- A copy of the old `iterate` reads as *modified* in `restore-workflows --list` and the
  desktop's restore dialog; `whiphand restore-workflows iterate --replace` takes the new one.
- An optional workflow input that a run is not given and that has no `default` is now the
  empty string. Naming it in a step used to fail the step with "unknown input".

### `attest:` for gates

- A `manual` or `approval` step accepts `attest:`, a list of templated file paths. When the gate
  is answered *continue*, the engine records each file's path and SHA-256 on the step's row in
  `run.json` (`attested`) and on its `step:manual-resolved` event, so a later step can check the
  file is still what the human approved. A file that cannot be read then fails the step, and the
  event carries an `error` saying why the answer was not recorded.

### `whiphand check-stage`

- A hidden subcommand for a staged workflow's `command` steps: the mechanical checks an AI
  reviewer used to spend turns on, for no tokens. `whiphand check-stage [<stage file>]
  [--report <file>]` checks a built stage and reports every failure: an empty diff, a changed
  path outside the stage's `## Files` (unless the report names it under `## Deviations from the
  plan`, which the log lists as explained), the report's `## Changed` against the real changes,
  a stage file edited after its Verify commands were approved, and each approved Verify command
  run with its exit code. With `--approved-by <gate>` it also fails when `verify.lock` is no
  longer the file that gate's latest answer attested (`attest:`), so re-collecting or editing
  the lock after approval is caught; an attested `verify.md` is held to its hash too. The log ends with `VERDICT: PASS` or `VERDICT: FAIL`; exit 1 on any
  failure, 2 when the step is miswired (no run folder, lock or `run.json`, an unreadable stage
  file, or none at all under `--require-stage`). Inputs default to the step's `WHIPHAND_STAGE_PATH`, `WHIPHAND_ARTIFACT_EXECUTE` and
  `WHIPHAND_RUN_DIR`.
- `whiphand check-stage --collect` reads every stage file in `<run dir>/plans/` at the end of
  planning and writes `verify.md` (the Verify commands by stage, for a human to approve) and
  `verify.lock` (each stage's commands and the SHA-256 of its file) to the run folder. It fails
  when there are no stage files or any `## Files` or `## Verify` section cannot be parsed,
  naming every one.
- Strict formats: `## Files` one path or glob per line, `## Verify` one fenced `sh` block
  with one command per line (no heredocs), `## Changed` one path per line (a `- ` bullet allowed; `\r\n` line endings read the same).
  No shipped workflow calls it yet.

### `default: ask` for gates

- A `manual` or `approval` step accepts `default: ask`: a gate only a human answers.
  `whiphand run --yes` on a terminal asks it as if `--yes` were not given; without a terminal
  the run fails at it, naming the step, and stays resumable. The desktop's "Approve gates
  automatically" switch does not answer it either: desktop and remote runs wait there like at
  any gate. It counts as an explicit default for a gate inside a `stages` step, so `--yes`
  accepts such a workflow. The editor's "Default without a human" offers it.
- Gates with `default: continue`, `default: abort` or no default behave as before.

### `context:` for agent steps

- Workflows accept a `context:` key, at the root as the default for every agent step and on
  an agent step, naming what to pack into the agent's prompt up front: `inputs: inline |
  paths`, `diff: true | false | { max_kb: n }` and `tests: tail | full | none`, or `context:
  none` for no pack. A step's `context` replaces the workflow's wholesale, and a key left out
  takes its default (`paths`, `false`, `none`), so a mapping turns on only what it names.
  `whiphand validate` and the editor refuse unknown keys, bad values, `context` on any step
  that is not an agent step, and `diff` or `tests` on an interactive step.
- The pack follows the step's task in its prompt. `inputs: inline` puts each input
  artifact's text there under its id and verdict, up to 32 KB each; an image or other
  non-text file stays a path. `diff` adds the working diff against HEAD, untracked files
  included and `.whiphand/` left out, up to 60 KB or `max_kb`; past it, each remaining file
  is listed with its line counts and the git command that shows it. `tests` adds a command
  step's captured log among the inputs, with its verdict and exit code: the last 200 lines
  (`tail`) or the whole log (`full`), up to 32 KB. Every cut says what was left out and where
  it is, and the pack ends by naming what it holds so the agent does not fetch it again.
- The pack sits between the task and the verdict and artifact instructions, so the prompt
  still ends with what to produce. When git cannot produce the diff, the pack says so and the
  run records a "Context pack without the diff" degradation; the step still runs. A dry run
  does not gather the diff. Without `context:` every prompt is exactly as before.
- `step:start` records the pack's size in bytes and each part that was cut, with its
  original and kept size.

### `tools:` for agent steps

- An agent step accepts `tools:`, a list of the built-in tools its runner offers the model:
  `read`, `search`, `edit`, `shell`, `web` and `task`. A reviewer with `tools: [read, search,
  shell]` loads far fewer tool definitions on every spawn. Each runner gets its own names:
  claude `--tools` (headless steps also get `--exclude-dynamic-system-prompt-sections`, which
  keeps the system prompt cacheable), copilot `--available-tools`, and opencode a `deny` per
  tool permission left out. `whiphand validate` and the editor refuse an unknown name and
  `tools` anywhere but an agent step.
- The step's file-writing tool always stays so it can write its artifact, and `writes:` still
  decides where it may write; leaving out `edit` only trims claude's edit tools. Runner tools
  outside the six names (claude's Skill and TodoWrite, copilot's skill and memory tools) are
  left out too. An interactive step and its harvest keep the shell, which ends the session,
  and the tool that asks the human. On copilot the list also names the MCP servers the step
  may use; when copilot's servers can't be listed in full, the list is left off and the run
  shows a "Built-in tool allowlist not enforced for this runner" notice; the step still runs.
- A step without `tools:` spawns exactly as before.

### `fallback_model:` for agent steps

- An agent step accepts `fallback_model: <model>`, the model its runner switches to when
  `model` is busy or unavailable, so a step pinned to one model no longer fails outright
  when that model is overloaded. Claude gets it as `--fallback-model` on headless steps,
  interactive sessions and harvests; a turn served by the fallback shows as a second model
  in the step's per-model usage. Copilot and opencode have no such flag: their steps run
  without it and the run records a "Fallback model not supported by this runner"
  degradation. `whiphand validate` and the editor refuse it anywhere but an agent step.
  Steps without it start exactly as before.

### A run budget

- A workflow accepts `budget: { usd: <n> }`, and `whiphand run --max-cost <usd>` (or the
  desktop's new "Max cost (USD)" field) sets or replaces it for one run. Before every agent
  spawn, a run whose recorded cost, every step and attempt included, has reached it stops as
  failed with the reason "run budget exhausted", and stays resumable. Claude spawns get what is
  left as `--max-budget-usd` (the smaller of the run's and the step's remainder).
- `whiphand run --resume <id> --extra-budget <usd>` raises, by that amount, whichever budgets
  ran out at the stop: the run's, the stopped step's own `max_budget_usd`, or both at once; the raised values are kept
  in `run.json` (`budgetUsd`, a row's `extraBudgetUsd`). In the desktop, Resume on a run a
  budget stopped asks how much to add.
- Copilot spawns and interactive sessions, whose cost is not recorded in USD, count $0; the
  first one in a run with a budget shows a "Run budget counts some spawns as $0" notice.
- The TUI has no extra-budget resume yet: resume a run a budget stopped with
  `whiphand run --resume <id> --extra-budget <usd>` or from the desktop.
- A run without a budget runs exactly as before.

### `timeout_ms` and `max_budget_usd` for agent steps

- A headless agent step accepts `timeout_ms`, as a command step does: past it the runner's
  whole process tree is killed and the step fails with "timed out", resumable like any
  failure. `whiphand validate` and the editor refuse it on an interactive step, whose harvest
  already has `harvest_timeout_ms`.
- An agent step accepts `max_budget_usd`, a cap on what it spends across every attempt in
  the run: a retry or a resume gets only what earlier attempts left. Claude headless steps
  and harvests get that remainder as `--max-budget-usd`; when Claude stops there, or any
  runner's recorded cost ends up over the budget, the step fails saying so, and the run stays
  resumable. opencode is checked after the step; copilot reports premium requests rather
  than dollars, so its budget is not checked. Either way, and for every interactive session
  (whose cost is not recorded), the run shows a "Step budget not enforced by this runner"
  notice.
- `run.json` keeps what a step's earlier attempts cost in the row's `earlierCostUsd`, since
  a retry starts the row's `progress` over. Step pills, stage rollups and the run total in
  the desktop and the TUI now include that cost, so a retried step no longer shows only its
  last attempt's spend; earlier attempts' tokens are still not kept.
- A command-like step without `kind:` (so read as an agent step) is no longer told that
  `timeout_ms` belongs to command steps; its other command fields still say so.
- A step without either field spawns exactly as before.

### Token usage for Claude steps

- A headless Claude step now records its input, cache-read, cache-write and output tokens, and
  the same per model, beside its turns and cost in `run.json`. Step pills, stage rollups, the
  CLI and `run.log` show them as one `N tokens` figure. An interactive Claude step's artifact
  harvest now reports its cost and tokens too, so those steps no longer show no spend at all.
- An interactive Claude step also records the tokens its session spent, read from Claude
  Code's own transcript of the session once it ends, per model and each message once; the
  harvest's spend is added to it rather than replacing it. An interactive Copilot step
  records its session's tokens and premium requests the same way, from the session's own
  usage summary (Copilot 1.0.83 and later). When the session's usage cannot be read (an
  opencode step, or a transcript that is missing or unreadable), the step keeps the harvest's
  spend and the run shows a "Session usage unavailable" notice; the step still succeeds. The
  CLI now prints the spend line for interactive steps too.
- The desktop run page shows the run's total cost and tokens beside its elapsed time, every
  step and loop iteration added up. Hovering it, or a stage row, and opening a step's pill
  break the tokens down into input, cache read, cache write and output, and by model. The TUI
  shows each agent step's cost and tokens on its line in the step tree and the run total in the
  header; Enter on a step shows its breakdown above its log. Token counts are now compact
  everywhere (`12.3k tokens`, `1.2M tokens`), in the CLI and `run.log` too.
- A loop step's pill and a stage's rollup now add up the spend of every iteration, not only the
  newest one, so step, stage and run figures agree.
- Copilot and opencode headless steps, and runs recorded before this, look as they did.

### Security policy

- A new `SECURITY.md` says which versions get security fixes (the latest release only, while
  Whiphand is pre-1.0) and how to report a vulnerability privately through GitHub's "Report a
  vulnerability" button instead of a public issue. The README's Docs section links to it.

### Approve gates automatically from the New Run form

- The desktop New Run form has an "Approve gates automatically" switch that does what
  `whiphand run --yes` does: manual and approval steps take their default without stopping the
  run. As with `--yes`, a workflow whose gate inside a `stages` step has no explicit `default`
  is refused before the run starts.
- The shipped `develop` workflow's stage gate now sets `default: continue`, so it runs
  unattended under `--yes` or the new switch; an interactive run still asks at every stage.

### Pasted images survive the start of a worktree run

- Starting a run from the New Run form with a pasted image could fail with a bare "path not
  found" error (`No such file or directory` on Linux, "The system cannot find the path
  specified" on Windows), most often in a worktree run: the form deleted the draft, and the
  image with it, before the run had copied the file. The image is now kept until the run
  ends; the draft still disappears at once.

### Phone-sized screens in the browser UI

- The remote-access browser UI now fits a phone. Navigation moves into a menu, the run tabs
  collapse into one, and artifacts and review show a list first, then the file you pick. Forms,
  settings, dialogs and the workflow editor fit the width too.
- A phone viewing an interactive session does not resize the host's terminal: it shows the
  session at its own size and scrolls sideways.
- `npm run mobile-check` checks every screen at phone size in both themes.

### Restrict a step's MCP servers and plugins

- New `mcp:` and `plugins:` fields, on the workflow and on each agent step, with `allow` or
  `deny` lists; the workflow can also define `mcp.servers`, which a step gets only if it
  allows them. A step's setting replaces the workflow's. `allow: []` means none, and an
  allowlisted server that doesn't exist fails the step before it starts.
- Claude enforces both. An `allow` loads exactly the named servers, and headless steps may call
  their tools without a prompt. A `deny` blocks the named servers' tools and leaves every other
  server, connector and plugin server in place; the denied servers still start. Copilot and opencode enforce MCP servers by switching off the ones not
  allowed (headless Copilot steps also pre-approve the allowed servers' tools), but cannot switch plugins off per session; what a runner can't enforce is reported
  as an `agent-restrictions` degradation and the step still runs. The desktop workflow editor
  has pickers for both.
- Workflow-defined servers can use `${NAME}` references in `env`, `headers`, `url` and `args`,
  filled in from the workspace's secrets, then the environment, then a `${NAME:-default}`. The
  workflow file and run snapshot keep the reference, and a missing value fails the step before it
  starts. Manage secrets in the desktop app under Settings → Secrets; they stay outside the
  repository, are readable only by your user on POSIX, and are not encrypted. Literal credentials
  still work but now get a warning, and run snapshots are owner-only on POSIX.

### A run started without a worktree resumes where it ran

- Resuming a run that had skipped its workflow's worktree (`--no-worktree`) tried to create one.
  It was refused ("worktree: base 'main' is not a commit") when the base was missing, and otherwise
  continued in a fresh worktree without the earlier steps' work. It now resumes in the folder it
  ran in. A run stopped before any step started, and a stopped dry run, still get their worktree.

### Runs from workspace-scoped workflows can be resumed

- A run started from a workflow in the workspace's own folder showed as `unknown` and could not be
  resumed ("has no readable run.json"), though its `run.json` was intact. It now lists with its real
  status and resumes. Existing runs recover after upgrading; nothing needs migrating.

### The shipped `develop` workflow no longer assumes `npm test`

- The `develop` template's `test_command` has no default now. Leave it blank to skip tests, or
  enter your project's command; with `remember`, it is asked for once. A fresh worktree has no
  installed dependencies, so include the install step, e.g. `npm ci && npm test`. Existing
  workspaces keep their old copy until replaced.

### Where whiphand keeps things

- The global root is now `~/.whiphand` on every platform (override: `WHIPHAND_CONFIG_HOME`). On
  first run the global config and workflows are copied from the old per-platform config folder; the
  old files are left in place and nothing is overwritten.
- New storage mode: keep a workspace's runs, worktrees and config in the user folder
  (`~/.whiphand/<basename>-<hash6>`) instead of `<folder>/.whiphand`. Existing workspaces are
  unaffected and stay local.
- New **workspace** workflow scope, private to one workspace and stored in its user folder. Lookup
  order is project, workspace, global; `workspace:<name>` selects it, and `new-workflow --workspace`
  writes to it.
- `whiphand init` asks where to keep data and where to put the starter workflows, in the CLI
  (`--storage <local|user>`, `--workflows <local|global>`), the terminal UI and the desktop app.
- Worktree folders are shorter: `<data dir>/wt/<suffix>-<short-slug>`, falling back to the full run id
  when that name is taken. Older runs keep their recorded path.
- The `iterate` template's commit step now reads the commit message through `inputs` instead of a
  hardcoded `.whiphand/runs/...` path, so it works with any data dir. Existing workspaces keep
  their old copy until replaced.

### Click a notification to open its run

- Clicking a desktop notification (Windows and Linux) brings Whiphand to the front and opens the
  tab of the run that sent it, switching workspace first when the run belongs to another one.
  On Windows this works while Whiphand is running; on GNOME Wayland the window may only show a
  "ready" prompt instead of coming forward. The web build's notifications do not navigate.
  
### Durations count active time only

- Every duration in the desktop app — step pills, stage rollups, the run header and the runs grid —
  now counts active time only, as the TUI and the CLI do. It leaves out waits for the human,
  manual and approval gates, the gap between a stop and a resume, and host suspend. A run that is
  waiting right now stands still instead of ticking, and manual and approval steps show no duration.

### Work in one repository of a folder that holds several

- A workspace whose root is not a git repository can now run each workflow in one of the
  repositories below it: `whiphand run --subdir <dir>`, or *Work directory* in the desktop's New run
  form and the TUI's new-run form, which list the repositories they find. Steps run there, and the git guard, the diff and
  worktrees use that repository; runs, workflows and worktree folders stay in the workspace.
- The form starts from the workspace's last choice; with the root chosen, the worktree switch is
  off, since there is no repository to branch from. The CLI names the repositories when a run
  starts at such a root without `--subdir`.
- Run lists and the run header name a run's work directory, and "Open repository" opens it.
- A resumed run, or one continued in another run's worktree, keeps the work directory it started in.

### Warnings can be dismissed

- Every warning bar in the desktop app now has a close button. A dismissed warning stays hidden
  while its condition holds and comes back when the condition recurs or changes.
- The "Saving rewrites the config file" note on workspace settings stays dismissed across restarts.
- Errors, and the "agent down" banner, still cannot be dismissed.

### The TUI always asks before it quits

- Quitting the TUI by key now asks first even when no run is in progress. It used to exit at once, so
  a burst of `q` on the first screen could close it. With runs in progress the question still warns
  that they will be cancelled and can be resumed.
- A repeated `q` stops at the question; only `y` confirms.
- A signal or a dead host still quits without asking.
### Ctrl+Tab cycles run tabs

- Ctrl+Tab moves to the next tab of the current workspace on the Runs page, and Ctrl+Shift+Tab
  to the next tab across all workspaces (Ctrl, not Cmd, on macOS). Ctrl+PageUp/PageDown still work.

### Read-only steps always write their artifact, and worktree runs stay in the worktree

- A read-only claude step may now use Write and Edit on its own artifact and on nothing else. It
  used to need a shell heredoc, which a user's hook or policy could block. When that happened the
  step "succeeded" without its artifact and the run failed.
- A read-only opencode step in a worktree run can write its artifact in the run folder.
- An interactive step inside a loop or stage now has its artifact harvested to the path the engine
  checks (`<loop>/iter-N/…`), not to the top of the run folder.
- In a worktree run, a step that changes the main checkout instead of the worktree now fails and
  names the files, and agents are told which tree is theirs.
- "Expected artifact was not written" now names the artifact by its workspace-relative path.

### The terminal UI ships on its own

- Plain `whiphand` in a terminal opens the TUI. From a script or a pipe it prints the usage, as
  before.
- `whiphand desktop` starts the desktop app.
- **The desktop executable is now `whiphand-desktop`.** The desktop `.deb` and the Windows installer
  now also install the `whiphand` CLI beside it, and the Windows installer adds its folder to your
  PATH. Menu entries and shortcuts are updated by the upgrade.
- The Linux CLI is a static binary, so it runs on any distribution, an old SSH server's included,
  not only on the Ubuntu release that built it.
- New ways to get the CLI and TUI without the desktop app: a `whiphand-cli` `.deb` on each release,
  `install.sh` / `install.ps1` (they check the download against `SHA256SUMS`), and winget
  (`PlainBytes.Whiphand`).

### opencode steps work with OpenCode 2.0

- Interactive opencode steps report when the session is waiting for you again, and the session id is
  captured as soon as the session starts. The plugin was listening for OpenCode 1.x events that 2.0
  no longer sends, so it captured nothing, and harvest had to guess the session from
  `opencode session list`.
- The config whiphand passes opencode uses 2.0's own `agents`, `permissions` and `plugins` keys
  instead of the 1.x ones 2.0 still migrates.
- Headless opencode steps count every turn. opencode 2.0 usually leaves out the last turn's
  `step_finish`, so the count was one short. That turn's cost is still missing, because opencode never
  prints it.
- `whiphand doctor` asks for opencode 2.0.30 or newer. Older 2.0 releases ignore the instructions
  whiphand gives an interactive session, so the model is never told how to end the step, and up to
  2.0.18 the step's prompt sits in the input box unsent.
- Runners now see `$PWD` set to the folder they run in. opencode's `run` takes its project from
  `$PWD`, so `whiphand run -C <dir>` started elsewhere had opencode treat the step's own folder as
  outside the project and reject reading it. The "no provider credentials" note now says that opencode's
  free models still work without a login.

### Copilot steps are more reliable

- A copilot step that fails now says why. The reason copilot reports (an unavailable model, an exceeded
  quota, a missing login) is added to "exited with code 1", from its JSON stream or its `Error:` line.
- Interactive copilot steps report when the session is waiting for you (your turn, a permission prompt,
  a question it asked), as claude and opencode steps already did. The report comes from hooks in a
  plugin mounted for that one session, and copilot's `beep` setting is no longer needed. The doctor
  note asking for it is gone.
- Harvest no longer passes the step's `--model` again. The resumed session keeps the model it ran with,
  so a model copilot replaced with a fallback during the session no longer fails the harvest.
- Run auto-naming with copilot gets the name alone. Before, copilot's narration of reading the prompt
  file ended up in the name.
- Headless and harvest spawns pass `--no-ask-user`, and effort is passed as the documented
  `--reasoning-effort`.

### A terminal UI: `whiphand tui`

- `whiphand tui [-C dir]` is a keyboard-only front end for terminals, tmux and SSH, beside the desktop
  app, on the same in-process agent. It is no longer marked experimental.
- Follow runs (step tree, log, events, artifacts, diff), start them from a form built from the
  workflow's inputs, and cancel, resume, rename, lock or delete them.
- Interactive steps: `t` hands the terminal to the step's session and `Ctrl-]` comes back while it
  keeps going. Settings picks the detach key and can attach a run started here by itself.
- Approvals and manual steps with the run's diff, a note and per-file comments.
- Workflows edited in `$EDITOR` and saved only once they validate; config, run retention, pruning and
  each runner's models in Settings.
- A run another whiphand process drives shows as foreign and read-only.
- A signal or a closed terminal puts the terminal back and stops runs the way quitting does, so they
  can be resumed. AltGr characters type on Windows, a paste goes into a field whole, and colours are
  brought down to 256 or 16 when the terminal shows no more.

### Worktrees start from the up-to-date base

- A run's worktree now starts from the base branch's fetched upstream by default. `worktree.sync: false`
  opts out and starts from the local base.
- The base branch is never checked out, so concurrent runs no longer fail with "already checked out".
- A failed or non-fast-forward sync falls back to the local base and records a `worktree-sync` degraded
  warning.
- Worktree folders are named `<run-id>-<slug>` (just `<run-id>` for an unnamed run).
- `develop` no longer has a `sync-base` step; the engine does the fetch, so `develop` can no longer
  `git reset --hard` your own checkout when it runs without a worktree.
- An existing workspace keeps its old `develop.yaml`, which still works, until you replace it
  (`whiphand init` writes templates to new workspaces only).

### Three starter workflows instead of six

- `whiphand init` now ships `iterate`, `develop` and `research` only. `feature`, `feature-development`,
  `spec-driven` and `bugfix` are no longer shipped.
- `iterate` is new: on the branch you are on, in your own checkout, it plans, implements, tests and reviews
  in a cycle, then commits on sign-off. It never switches or creates a branch, so it suits several small
  iterations on one branch. Changes already uncommitted when it starts end up in its commit; its first step,
  `baseline`, records them (`git status --porcelain`) so the review does not hold them against the run.
- `develop` is `staged-feature-development` renamed. Its push is now `eval "{{ inputs.push_command }}"`,
  default `git push -u origin HEAD`; leave the input blank to skip pushing.
- `iterate`'s planning step takes `--attach` files, like `develop` and `research`.
- `whiphand new-workflow` scaffolds from `iterate` instead of `feature`.
- `whiphand init` leaves existing workflow files alone. To switch an existing workspace over, delete the old
  files from `.whiphand/workflows/` and run `whiphand init`.

### Runs can execute in their own git worktree

- A workflow can declare `worktree:` (`true`, `false`, or `base` and `branch` templates). The engine then
  creates a worktree under `.whiphand/worktrees/<run-id>` on a new branch before step one, and every step
  runs there, so two runs of the same workflow no longer share a checkout. The run folder and its artifacts
  stay in the workspace; agents that need them are given `--add-dir`. Resuming returns to the same worktree
  and is refused if it is gone.
- `{{ run.workdir }}` / `$WHIPHAND_WORKDIR` is the directory steps run in: the worktree, or the workspace
  when the run has none.
- `whiphand run --worktree` and `--no-worktree`, and a switch in the desktop's New Run dialog, override the
  workflow's setting for one run.
- A run's diff is read from its own worktree, so the review screen shows that run's changes.
- Deleting a run, and pruning, remove its worktree. A worktree with uncommitted or untracked changes is not
  removed: delete refuses and pruning skips it. Branches are never deleted.
- `whiphand worktree remove <run-id> [--force]` removes a run's worktree by hand and keeps the run.

### The shipped branching workflows run in a worktree

- `feature-development`, `staged-feature-development` and `bugfix` now declare a worktree on `feature/<run slug>`
  (`fix/<run slug>` for `bugfix`) and no longer have a `branch` step. `sync-base` fetches the base and resets the
  fresh branch to it (`git fetch origin <base> && git reset --hard FETCH_HEAD`) instead of checking out the
  base in your working folder, so your checkout is left alone.
- `whiphand init` writes these to new workspaces only. An existing workspace keeps its copies, which still
  check out and branch in the working folder; delete one and run `whiphand init` to get the new version.

### A `bugfix` workflow that proves the bug before fixing it

- `whiphand init` now ships `bugfix`, which fixes a bug test-first. It syncs your trunk and cuts `fix/<run slug>`,
  then you and the agent settle the diagnosis in a live chat: the root cause, where the regression test goes, and
  the exact command that runs just that test. A headless agent writes only that test and the command, and the
  run stops with a clear message unless the test fails. A test that passes before the fix does not reproduce the
  bug, and a command that could not run does not count as a failure.
- Only then does the fix start. It runs in the usual cycle of fix, tests and review, then your sign-off, then a
  commit. The tests step runs the regression test first and your test command after it, so a blank test command
  still checks the fix against the test that proves the bug. The review fails a fix that masks the symptom
  instead of removing the root cause, a regression test that was weakened, and unrelated changes.
- It asks what is broken (steps, expected against actual), the branch to start from, and a test command that is
  remembered like the other workflows'. The agent hands the test command to the workflow as a file, `repro.sh` in
  the run folder, so it must be POSIX `sh`, the same shell command steps use on Windows. The steps source it in a
  subshell rather than run `sh repro.sh`, so they need no `sh` on the Windows PATH.

### A real `research` workflow

- `whiphand init` now ships `research`, which answers a question instead of building something. You settle the
  question with the agent in a live chat first (the precise questions, what is in and out of scope, which sources
  count, what the answer must contain). A headless agent then writes a report with an answer, evidence, confidence
  and gaps, and open questions, tying every claim to a `file:line` or a URL. A second agent checks the report
  against your question and spot-checks its sources, and the two go round up to three times until the check passes.
  You then read the report and either accept it or send it round again with a comment.
- It replaces the old `research.yaml` stub in this repo, which asked "What are we building?" and ran only a plan.
  An existing `.whiphand/workflows/research.yaml` in your own project is left alone; delete it and run `whiphand init` to get
  the new one. It has no test command and never changes your files. Web access depends on the tools your runner has.
- Running it prints a warning that the `read` step's review has no diff to comment on. That is expected here.

### An agent step that commits now fails the run

- A workflow's agents are told not to commit, and in one run four of five stages were committed by the executor
  anyway — so the reviewers looked at "the commit" instead of the working tree, and the commit-message step found
  nothing staged. whiphand now compares `HEAD` before and after every agent step and fails the step if it moved,
  naming the step and both commits. Nothing is reverted; you decide what to do with the commit.
- `allow_commits: true` on an agent step lets that one step commit (it is a switch on the step in the workflow editor
  too). `command` steps are never checked. It is an error on any other kind of step. The shipped workflows need no
  change.
### Shift+Enter and Alt+Enter add a new line in the terminal

- In an interactive session's terminal, Shift+Enter and Alt+Enter now insert a newline in the CLI's prompt instead
  of submitting it. Enter still submits. The same applies in the web build.

### The run's step strip is smaller and stays put

- On a run with several stages, each stage now collapses to a single line showing its step count, elapsed time and
  spend, and opens on click. The stage that is running stays open by itself and follows the run along, until you
  open or close one yourself.
- The strip has a height limit: with many stages open it scrolls instead of pushing the Terminal, Artifacts and Logs
  panel off the screen. The chevron still hides it completely.
- Resizing the window no longer rearranges the strip. Steps that do not fit scroll sideways instead of wrapping onto
  new rows.

### Doctor says when an installed tool is not logged in, or not set up

- `whiphand doctor` and the desktop's Doctor page add a note under `claude`, `copilot`, `opencode` and `gh` when the
  tool is installed but has nothing to authenticate with, naming the fix (for example
  ``not logged in — run `claude` and use /login``). The row stays `✔`: the binary is there.
- The checks are local and never interactive — an env var, a credentials file, or a subcommand that stays on the
  machine — so being offline never reads as logged out. When a check times out, cannot read its file or gets an
  answer it does not recognise, there is no note. The claude check is skipped on macOS, where the login lives in the
  Keychain.
- Two more notes for an install that is present but not doing its job. The rtk row says when claude is installed
  and no user-level Claude Code settings file has a hook that calls rtk (``run `rtk init -g` to set it up``). A
  harness older than the oldest version its adapter was verified against (claude 2.1.260, copilot 1.0.83, opencode
  1.17.13) says so, and that it should be updated. Neither changes the row's `✔`, and an unreadable settings file
  or an unparseable version gives no note.

### Doctor checks for tools that make agents more effective

- The support group gains six optional rows: `gh` (PRs, issues and CI logs without scraping the web),
  `ast-grep` (structural search and rewrite), `yq` (jq for YAML), `uv` (fast Python environments, `uvx`),
  Universal Ctags (a symbol index) and `scc` (a size and language map; `tokei` answers for it). A machine
  without them shows `○`, never `✘`.
- `whiphand doctor` wall time is unchanged at ~0.6s: the new probes run in parallel and the slowest existing
  one, opencode, still sets the pace.

### Doctor lists only harnesses whiphand can drive

- The `[detect only]` marker and badge are gone from `whiphand doctor` and the desktop's Doctor page: every row in
  the "AI harnesses" group is a registered runner, so any of them can be a workflow's `runner:`. `codex`, `gemini`
  and `cursor-agent`, which had no adapter, no longer appear.
- The harness group is built from the adapter registry. `doctor.yaml` may override a harness entry's label, url
  and `optional`, but a `group: harness` entry for an id with no registered adapter is rejected.
### `{{ run.dir }}`, and unknown placeholders are refused

- `{{ run.dir }}` names the run directory, the same absolute, forward-slash path as `$WHIPHAND_RUN_DIR`, so a
  planning step can write stage files there and a `stages` step can glob them (`items: "{{ run.dir }}/plans/*.md"`).
- A `{{ run.* }}`, `{{ stage.* }}` or `{{ loop.* }}` with a field that does not exist is now a parse-time error
  naming the step and field. It used to stay in the text as written, so a stages glob over it failed only after
  the steps before it had run.

### Windows: one way to do paths and processes

**Breaking changes**

1. **The Windows default shell is no longer `cmd.exe`.** Command steps run through one POSIX shell on every
   OS: `/bin/sh` on POSIX, and on Windows the `sh.exe`/`bash.exe` that ships with Git for Windows, found by
   deriving it from the `git` on `PATH` (never a bare `bash` lookup — `C:\Windows\System32\bash.exe` is the WSL
   launcher and is rejected by name). Workflows that implicitly assumed `cmd` must be rewritten for `/bin/sh`.
   With no POSIX shell present, `whiphand doctor` is red and command steps refuse to run, naming the fix;
   agent steps still work.
2. **`{{ }}` in a `run:` line expands to a shell variable reference, not the value.** `{{ run.name }}` becomes
   `${WHIPHAND_RUN_NAME}`; the shell substitutes it, so a value is data and never syntax. Consequently a
   placeholder inside single quotes no longer expands (`echo '{{ run.name }}'` prints `${WHIPHAND_RUN_NAME}`).
   Quote it the way you would any shell variable. The shipped templates' whole-command input now reads
   `run: eval "{{ inputs.test_command }}"` — the author's explicit statement that this input is a command they
   typed (it was already run as code before, spliced in as text). `eval` only an input whose whole purpose is to
   be a command, never a run name or stage title. See `docs/design.md`, "Command steps and shell injection".
3. **An explicit `shell:` of `cmd`, `cmd.exe`, `powershell`, `powershell.exe`, `pwsh` or `pwsh.exe` is rejected
   at parse time.**

**Also changed**

- Names that become a file or directory name (workflow name, step/loop/stage id, a step's `output`, attachment
  names, the desktop's New file / Rename) are rejected on every platform if Windows would reject them: `\ / : * ? " < > |`,
  control characters, reserved device names, a trailing dot or space. A step's `output` is a *relative path*.
- New environment variables for command steps: `WHIPHAND_INPUT_<KEY>` (only for inputs the step references),
  `WHIPHAND_LOOP_ITERATION`, `WHIPHAND_LOOP_MAX_ITERATIONS`. Paths in the environment are absolute with `/`.
- Prompts leave the command line: an agent prompt is written to `.whiphand/runs/<id>/.<step>.prompt` and reaches
  the runner on stdin (`claude -p`) or through a one-line pointer (other runners); Claude's settings are passed by
  path. `--dry-run` prints each prompt file's content.
- Every path a model sees is workspace-relative with `/`; `run.json` paths are run-directory-relative, so a moved
  run directory still resumes (absolute paths from older runs are still read).
- Artifacts are LF on every platform; live terminal and pty output is untouched.
- Cancel, timeout and crash end the whole process tree (a process group on POSIX, a Windows Job Object per run
  through the embedded `whiphand-job.exe` guard). A cancelled or timed-out step now settles at once in the
  desktop as well as the CLI. Processes a step deliberately left running do not survive the run.
- Run liveness is a heartbeat lease (renewed every 30 s, stale at 5 min) instead of a PID probe; a run whose owner
  died is marked crashed (`interruptedReason: lease-expired`) by the next process that reads the store. A host
  suspended for more than five minutes loses its run on wake. The pid can only cut the lease short, never extend
  it: when the owner provably no longer exists (ESRCH, probed only from the same PID space, recorded as `pidScope`
  in `run.json`), the run is marked crashed at once (`interruptedReason: owner-exited`). So quitting the desktop
  mid-run and reopening it shows the run interrupted right away, not as running with no updates for five minutes.
- Losses that used to be silent are now visible: `run:degraded` events, `degradations[]` in `run.json`, and a summary in
  the CLI. A `writes: false` step (or one with `allow_paths`) fails when git is unavailable, instead of losing its
  write-guard silently; a failed post-step tree snapshot always fails the step.
- `C:\Proj` and `c:\proj` are one workspace. A typed UNC workspace is refused; a workspace too deep for Windows'
  260-character limit warns when opened.
- Atomic state writes (app state, remote-access config, `run.json`) use unique temp names and retry through a
  scanner holding the file; pruning old runs can no longer fail a run.
- `whiphand doctor` gains a POSIX-shell row (and, on Windows, git-launcher and token-file-mode notes). Given a
  working folder (`-C <dir>`, default the current one; the desktop passes the open workspace) it also reports what
  is wrong with *that folder*, only when something is: git refusing its repository (dubious ownership, with the
  `git config --global --add safe.directory` remediation) and, on Windows, too little headroom under the
  260-character path limit.

### New icon

- The desktop app has a new icon: a masked gear that drives two smaller ones. It follows the same
  recipe as the other PlainBytes marks and stays readable at small sizes.
