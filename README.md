# Whiphand (`whiphand`)

<img src="apps/desktop/src-tauri/icons/source.png" alt="" width="96" align="right" />

`whiphand` runs **workflows** against a working folder: an ordered set of steps — an LLM CLI runner
(`claude`, `copilot`, `opencode`) with its own model and tool policy, a shell command, or a stop to
ask a human — which can be wrapped in a **cycle** that repeats until a check passes. The
canonical workflow plans a feature interactively with one model, then implements, tests and
reviews it in a loop until the review comes back clean. Every run keeps its log and the
artifacts its steps wrote.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/desktop-review-dark.png"><img src="docs/screenshots/desktop-review-light.png" alt="Reviewing a diff"></picture>

<table>
<tr>
<td width="33%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/desktop-runs-dark.png"><img src="docs/screenshots/desktop-runs-light.png" alt="Runs list"></picture><br><sub><a href="#desktop-app">Runs</a></sub></td>
<td width="33%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/desktop-workflow-editor-dark.png"><img src="docs/screenshots/desktop-workflow-editor-light.png" alt="Workflow editor"></picture><br><sub><a href="#workflow-format">Workflow editor</a></sub></td>
<td width="33%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/tui-run-detail-dark.png"><img src="docs/screenshots/tui-run-detail-light.png" alt="Run view in the terminal"></picture><br><sub><a href="#terminal-ui">Terminal UI</a></sub></td>
</tr>
</table>

## Install

Whiphand comes in two shapes, from the same [releases](https://github.com/PlainBytes/whip-hand/releases):

- **`whiphand`**: the CLI and the terminal UI in one file, for terminals, tmux and SSH. Linux
  x86_64 (static, so any distribution) and Windows x86_64.
- **The desktop app** (`whiphand-desktop`): a `.deb`, an `.AppImage` or a Windows installer. The
  `.deb` and the Windows installer also install `whiphand`, so installing the app gets you both.

Either way you need at least one of `claude` / `copilot` / `opencode` on PATH; `whiphand doctor`
checks.

```bash
# Linux: the binary into ~/.local/bin, checked against the release's SHA256SUMS
curl -fsSL https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.sh | sh

# Linux, as a package (conflicts with the desktop .deb, which carries the same /usr/bin/whiphand)
sudo apt install ./whiphand-cli_<version>_amd64.deb

# Windows: into %LOCALAPPDATA%\Programs\whiphand, added to your PATH
irm https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.ps1 | iex
winget install PlainBytes.Whiphand    # once its first version is accepted into winget-pkgs
```

`WHIPHAND_VERSION=0.5.1` picks a release for either script, and `WHIPHAND_INSTALL_DIR` the folder.
Or download `whiphand-linux-x86_64` / `whiphand-windows-x86_64.exe` from the release yourself and
check it against `SHA256SUMS`.

From source, you need a Rust toolchain for the CLI, and Node ≥ 24 to build the desktop app's UI
and run the test scripts:

```bash
npm install
cargo build --release -p whiphand-cli   # target/release/whiphand
target/release/whiphand --help          # or: cargo install --path crates/whiphand-cli && whiphand --help
```

## Quickstart

```bash
whiphand doctor                                                              # check the tools whiphand needs are installed
whiphand init                                                                # set up this folder (asks where to keep data and the starter workflows)
whiphand init --storage user --workflows global                              # keep data in ~/.whiphand, starter workflows shared by every workspace
whiphand new-workflow review-pr                                              # scaffold .whiphand/workflows/review-pr.yaml
whiphand new-workflow review-pr --from draft.yaml                            # save a written workflow there instead (validated; name: set; --replace overwrites; '-' reads stdin)
whiphand restore-workflows                                                   # bring back deleted starter workflows (existing ones are kept and reported)
whiphand restore-workflows iterate --replace                                 # reset an edited starter workflow to stock (--list shows missing/stock/modified)
whiphand validate examples/cycle.yaml                                        # check a workflow without running it (exit 0 ok, 1 problems; '-' reads stdin)
whiphand workflow-reference                                                  # print the workflow format reference (for whoever, or whichever agent, writes one)
whiphand run author-workflow --input goal="plan, build, review" --input name=pbr  # design a workflow with an AI session, check it, sign it off, save it
whiphand run examples/cycle.yaml --dry-run --input feature=demo              # print every argv, spend nothing
whiphand run examples/feature.yaml --input feature="oauth support"           # the real thing
whiphand run examples/cycle.yaml --input feature=x --max-iterations 5 --yes  # override the loop budget; don't ask
whiphand run --resume 20260907-141233-a3f1 --extra-iterations 2              # continue a stopped run; grant 2 more iterations to any exhausted loop
whiphand run examples/cycle.yaml --input feature=x --max-cost 5              # stop before an agent spawn once the run has recorded $5
whiphand run --resume 20260907-141233-a3f1 --extra-budget 2                  # continue a run a budget stopped, with $2 more
whiphand run iterate --input feature=x --mcp execute=allow:playwright        # this run only: [STEP=]all|inherit|none|allow:a,b|deny:a,b; kept on resume
whiphand run --resume 20260907-141233-a3f1 --plugins none                    # resume with different plugins (--mcp and --plugins repeat)
whiphand run iterate --input feature="oauth support" --name "OAuth support"  # label the run
whiphand run iterate --input feature="fix login" --attach ./bug.png --attach ./server.log  # hand files to the plan step
whiphand rename-run 20260907-141233-a3f1 "Something better"                  # relabel it later ('' clears)
whiphand run examples/feature.yaml --input feature=x --worktree              # run on a new branch in its own git worktree
whiphand run develop --input feature=x --no-worktree                         # run in the working folder even if the workflow asks for a worktree
whiphand run develop --input feature=y --in-worktree 20260907-141233-a3f1   # run again in that run's worktree, on its branch (refused while another run is using it)
whiphand run develop -C ~/src --input feature=x --subdir api                 # in a folder of repositories: work in ~/src/api, runs stay with the ~/src workspace
whiphand worktree remove 20260907-141233-a3f1                                # remove a run's worktree (--force discards uncommitted changes); the branch stays
whiphand check-stage --collect --run-dir <run dir>                           # (a workflow's command step) every stage's ## Verify into verify.md and verify.lock
whiphand check-stage <stage file> --report <execute report> --approved-by approve-verify  # (a workflow's command step) diff, scope, ## Changed, the approved lock, frozen Verify commands; VERDICT line
whiphand report --since 7d                                                   # what each workflow's steps cost over the last week, from the runs' run.json
whiphand report --workflow factory --csv > cost.csv                          # one CSV row per step, for a spreadsheet
whiphand                                                                     # the terminal UI, on the current folder
whiphand tui -C ~/src/shop                                                   # the terminal UI on another workspace
whiphand desktop                                                             # start the desktop app
```

Workflows live in one of three scopes (see below) or anywhere as a path, so `whiphand run iterate` works.
Artifacts land in `<data dir>/runs/<run-id>/` as plain markdown. Workspace defaults live in
`<data dir>/config.yaml`.

### Where whiphand keeps things

`whiphand init` asks two questions on a terminal; `--storage <local|user>` and
`--workflows <local|global>` answer them up front.

- **Storage** decides the *data dir*, which holds a workspace's runs (`runs/`), worktrees (`wt/`) and
  `config.yaml`. `local` is `<folder>/.whiphand`. `user` is `~/.whiphand/<basename>-<hash6>`
  (a `workspace.yaml` marker there names the workspace), so the repository stays free of whiphand runs and worktrees.
  Workspaces that already have a `.whiphand/` stay local.
- **Workflows** decides where the starter workflows are copied: into this workspace (`local`), or into
  the global workflows folder (`global`; only the ones missing there are added).

| Scope | Location | Use it to |
|---|---|---|
| project | `<folder>/.whiphand/workflows/` | commit workflows to the repository and share them with a team |
| workspace | `~/.whiphand/<basename>-<hash6>/workflows/` | keep private workflows for one workspace, out of the repository |
| global | `~/.whiphand/workflows/` | reuse workflows across all your workspaces |

When a bare name such as `iterate` exists in several scopes, the first of project, workspace,
global wins; the others are shadowed. Pick one explicitly with `project:<name>`, `workspace:<name>`
or `global:<name>`. `new-workflow` writes to project by default, to workspace with `--workspace` and
to global with `--global`. Config layers the same way: global (`~/.whiphand/config.yaml`), then the
workspace's data dir, then the project's `.whiphand/config.yaml`; the later one wins.

A workspace's [secrets](#restricting-mcp-servers-and-plugins) are always in
`~/.whiphand/<basename>-<hash6>/secrets.yaml`, even with `local` storage, so they stay out of the
repository. That file alone doesn't make the workspace user-stored.

User storage keeps worktrees and runs at a short path under your home folder, which avoids Windows
path-length problems that deep repository paths can cause. `~/.whiphand` is replaced by
`WHIPHAND_CONFIG_HOME` when that is set.

**Terminal UI.** `whiphand` on its own (or `whiphand tui`) drives runs from a terminal, tmux or an
SSH session, beside the desktop app. See [Terminal UI](#terminal-ui).

`whiphand init` ships five starter workflows: `iterate`, `develop`, `factory`, `research` and
`author-workflow`. The three that build something end the same way: a
human gate that can send the work back with comments for another cycle, not just ship it or kill
it. `iterate` works on the branch you are on, in your own checkout: it plans once, interactively,
then implements and reviews in a cycle until the sign-off approves it, and commits the signed-off
work with a message it writes from the diff. Before any AI review, a `checks` command runs your
test command, an optional lint command and `whiphand check-stage` (the diff is not empty, the
executor's report lists exactly the changed files), and sends any failure straight back to the
executor. Headless steps load no plugins or MCP servers and get only the tools and effort their
role needs, with their inputs, the diff and the checks log already in the prompt; the
interactive plan keeps your usual setup. It never switches or creates a branch, so run it again
for the next small step on the same branch. Anything already uncommitted when it starts ends up in
its commit; a first step records it, so the review does not count it against the run. `develop` is for a larger feature: on `feature/<run slug>` in its own git worktree,
brought up to your trunk's remote state, it cuts the plan into stages and builds, reviews, accepts
and commits them one at a time, then pushes the branch (leave the push command blank to skip that).
Before any stage is built you approve, at a gate `--yes` never answers, the `## Verify` commands
the planner wrote for every stage; each stage's `checks` then runs exactly those, plus your test
and lint commands and `whiphand check-stage`, which also fails a change outside the stage's
`## Files` that the executor does not explain. Its headless steps get the same lean defaults as
`iterate`'s, and each stage's commit message is the stage's title and `## Goal`, written by a
command rather than a model. `factory` is `develop` taken all the way to a pull request, and is
GitHub only: it needs the `gh` CLI, logged in, and an `origin` remote on GitHub. After the same
planning and Verify gate it opens one GitHub issue for the run (or links the one its `issue` input
names), builds the stages with each commit referring to that issue, stops the run if a stage's AI
review never passed, pushes, opens the pull request (or updates the branch's open one) with a body
a command writes from the plan's summary, the stages' titles and goals and the commits, and then
waits for CI, handing a failed or cancelled check's log to a fixing agent, up to four rounds.
A pull request that reports no checks fails that wait, so the run stops for you, unless you set
`allow_no_checks` to `yes` for a repository without CI (never when the branch changed
`.github/workflows`). Its stage gate
defaults to `continue`, so `whiphand run factory --yes` runs unattended from the Verify gate to a
green pull request.
`whiphand new-workflow` scaffolds from `iterate`. With `--from <file>` (or `--from -` for stdin) it
saves that workflow file instead: it is validated first, and a file with problems prints them and
writes nothing; its `name:` becomes the given name, its comments and layout are kept. An existing
workflow of that name in that scope is refused unless `--replace` is given.

`whiphand init` only adds starter workflows that are missing, and only where it was told to put
them. To get one back after deleting it, or to undo your edits to one, run `whiphand
restore-workflows [name…]`: it writes the named starter workflows (all of them by default) that are
missing from the project's `.whiphand/workflows/` (`--workspace`: the workspace's private dir,
`--global`: the global one), and keeps and reports the ones already there. `--replace` resets the
named (or all) existing ones to stock, discarding your edits to them; `--list` prints each one's
status — `missing`, `stock` or `modified` — and writes nothing. An unknown name is refused, with the
valid names listed, before anything is written. Restoring is also how a workspace set up by an
earlier version picks up a starter workflow added since, such as `factory`
(`whiphand restore-workflows factory`).

**Running workflows side by side.** `develop` declares `worktree:`, so each run gets its own checkout
under `<data dir>/wt/<suffix>-<short-slug>` (`<suffix>` is the run id's random tail; just that for an unnamed run) on a new branch, and your main checkout is never touched: start
two features at once and they cannot collide.
`--worktree` / `--no-worktree` (or the New Run dialog's switch) override the workflow's choice for one
run; `--in-worktree <run-id>` instead continues in the worktree an earlier run made, on its branch;
`--resume` always returns to the tree the run started in. Deleting a run removes its worktree
(refusing if it has uncommitted changes) but never its branch; `whiphand worktree remove` does it by
hand. A worktree starts from the base's fetched upstream (`worktree.sync`, on by default; set it to
`false` to start from the local base). `whiphand init` writes templates to new workspaces only, so an
existing workspace keeps its old copies until you replace them. See `docs/design.md`, *Worktrees*.

**Several repositories in one workspace.** For work across repositories, open the folder that holds
them (`~/src` with `~/src/api` and `~/src/web` in it) as the workspace. When that folder is not a git
repository itself, each run can pick a **work directory**: `--subdir api`, or *work directory* in the
desktop's New Run dialog and the terminal UI's new-run form, which list the repositories found one
or two levels down. Steps run there, and the
git guard, the diff and worktrees use that repository, as if it had been opened on its own; runs,
workflows, config and worktree folders stay with the workspace (its data dir), and the Files view
keeps showing the whole folder. Leaving the choice at the workspace root works as it always did,
with no git guard and no worktree. A resumed run, or one continued with `--in-worktree`, keeps the
work directory it started in.

`research` builds nothing. You settle the question with the agent in a live chat, then a headless
agent investigates and writes a report whose every claim carries a `file:line` or a URL, a second
agent checks it against your question and spot-checks its sources, and you read the result: accept
it, or send it round again with a comment.

**Designing a workflow with AI.** `author-workflow` builds a workflow, not code. Give it a `goal`
and the `name` to save it as (and `scope`: `project`, the default, `workspace` or `global`). An
interactive session reads `whiphand workflow-reference`, works the steps, runners, loops, gates and
inputs out with you one question at a time, and keeps the draft in the run folder, validating it
before it ends. A `check` step then runs `whiphand validate` on the draft and prints it: a draft
with problems goes back to the session with the log attached. You read the YAML at the sign-off and
approve it, or request changes and the session reopens with your comments; once approved, `save`
writes it with `whiphand new-workflow <name> --from <draft> --replace`. To change an existing
workflow instead, attach it: `whiphand run author-workflow --attach .whiphand/workflows/x.yaml
--input goal="add a test gate" --input name=x`. Nothing in the repository changes until `save`.

A run can carry a **name** (`--name`, the desktop's New run dialog, or later with
`whiphand rename-run`, where `''` clears it), shown in place of its id in the UI and
notifications. See `docs/design.md` for how a step sees its run's name and how auto-naming
works.

### What runs cost (`whiphand report`)

`whiphand report` sums the runs under the workspace's runs folder per workflow and step:
the runs the step ran in, its spawns (every execution, retries included), retries, gate
rejections, a loop's fix rounds (rounds past the first, so factory's `ci-loop` shows its CI fix
rounds), cost, turns and tokens by kind (input, output, cache read, cache write). It reads only
the runs' `run.json` files and spends nothing. A figure a runner did not report (copilot and
opencode tokens, runs recorded before usage was) shows `—`, not `0`. One only some of a step's
executions reported is marked `*`. A run folder it cannot read is skipped with a warning. `--since` takes a date (`2026-12-01`) or an age (`12h`, `7d`,
`2w`), `--workflow` one workflow, and `--csv` prints CSV with a header row. `docs/design.md`
defines each column.

## Checking your setup (`whiphand doctor`)

`whiphand doctor` reports what this machine has, in two groups — the same data the desktop's
Doctor page renders, so the two can never disagree:

```
AI harnesses
✔ claude 2.1.263
  · not logged in — run `claude` and use /login
✔ copilot 1.0.83
✔ opencode 2.0.32

Support tools
✔ git 2.53.0
✔ node 24.16.0
○ fd not installed
```

`✔` installed · `✘` missing and required · `○` missing but optional. The harness group lists
exactly the registered runners, so any harness in it can be a workflow's `runner:`; `doctor.yaml`
may override a harness entry but not add one. The support group also lists tools that make agents
more effective (`gh`, `ast-grep`, `yq`, `uv`, `ctags`, `scc`); all of them are optional, so a machine
without them shows `○`, never `✘`.

An installed tool that has no login gets a note under its row, with the fix. The row stays `✔`
(the binary is there); the note is what will fail the first step:

| Tool | Note | Counts as logged in |
|---|---|---|
| claude | ``not logged in — run `claude` and use /login`` | `~/.claude/.credentials.json` (or under `CLAUDE_CONFIG_DIR`), `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, Bedrock/Vertex/Foundry, or an `apiKeyHelper` / key in `~/.claude/settings.json`. Not checked on macOS (the login is in the Keychain). |
| copilot | ``not logged in — run `copilot login` `` | `COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`; `COPILOT_PROVIDER_BASE_URL` (bring your own key); or a login recorded in `~/.copilot/config.json` |
| opencode | ``no provider credentials — only opencode's free models will work; run `opencode auth login` `` | a credential in `auth.json` under `$XDG_DATA_HOME/opencode`, or a provider key `opencode auth list` finds in the environment |
| gh | ``not logged in — run `gh auth login` `` | `gh auth token --hostname github.com` finds a token (keyring, `hosts.yml` or `GH_TOKEN`) |

These checks are local: nothing is sent to a server and no token is read into the output, so an
offline machine is not reported as logged out. A note appears only when doctor is sure — a timeout, an
unreadable file or an answer it does not recognise gives no note, so a missing note is not proof of a login.

Two more notes cover an install that is present but not doing its job:

- **rtk hook** — when claude and rtk are both installed and neither `~/.claude/settings.json` nor
  `settings.local.json` (under `CLAUDE_CONFIG_DIR` if set) has a hook whose command invokes `rtk`, the rtk row says
  ``rtk is installed but no Claude Code hook calls it — run `rtk init -g` to set it up``. A settings file that
  cannot be read or parsed gives no note; project-level settings are not consulted.
- **Minimum version** — a harness older than the oldest version whiphand's adapter was verified against (claude
  2.1.260, copilot 1.0.83, opencode 2.0.30) gets ``older than <version>, the oldest version whiphand is tested with
  — update it``. A version doctor cannot read as plain numbers gets no note.

Run inside a project (or with `-C <dir>`; the desktop passes the open workspace), doctor also checks
that folder and adds a row only when something is wrong with it: git refusing the repository
(`detected dubious ownership` — the row carries the `git config --global --add safe.directory …` fix,
and steps that need the write-guard fail until it is applied) and, on Windows, a path too long to leave
headroom under the 260-character limit (open it through `subst` instead).

### Adding your own tools

Doctor's built-in table lives in `crates/whiphand-core/src/doctor/tools.rs`. To extend it on your own
machine, hand-write `doctor.yaml` beside your global `config.yaml`, at `~/.whiphand/doctor.yaml` on every platform
(a `doctor.yaml` left in the old config folder is not copied over; move it by hand).

(`WHIPHAND_CONFIG_HOME` overrides the directory.)

```yaml
tools:
  - id: bun                # a new id is appended to its group
    label: Bun
    group: support         # 'harness' or 'support'
    argv: [bun, --version]
    url: https://bun.sh

  - id: rtk                # an existing id REPLACES that built-in, in place
    label: rtk
    group: support
    argv: [rtk, --version]
    version_pattern: 'v?(\d+\.\d+\.\d+)'   # capture group 1 is the version
    optional: false        # missing is then an error, not a shrug
    aliases: [rtk-bin]     # other binary names to try, in order

hide: [fd, jq]     # drop built-ins you do not care about
```

Every key is validated and unknown ones are rejected, so a typo tells you rather than
silently doing nothing. Overriding a built-in changes its label, group, url and
`optional`, but detection for `claude`, `copilot` and `opencode` always goes through their
adapters — that is where their setup advice (login notes, opencode's PATH note) comes
from.

It is a **separate file from `config.yaml` on purpose**: `config.yaml` is rewritten
wholesale whenever settings are saved, so anything unrecognized in it would be lost.
Nothing writes `doctor.yaml`.

## Workflow format

See `docs/design.md` for the full reference. The short version:

```yaml
name: cycle
inputs:
  feature: { required: true }
  test_command: { required: false, default: npm test }
steps:
  - id: plan          # live terminal chat; artifact harvested from the session afterwards
    runner: claude
    model: opus
    mode: interactive
    writes: false
    output: plan.md
    prompt: |
      We are planning: {{ inputs.feature }}. Work with me on a plan. Do not modify files.

  - id: human-review  # repeats fix-cycle until `sign-off` approves
    kind: loop
    until: sign-off
    max_iterations: 5
    steps:
      - id: fix-cycle   # repeat the body until `review` returns VERDICT: PASS
        kind: loop
        until: review
        max_iterations: 3
        steps:
          - id: test-fix    # repeats until the tests pass, before `review` ever runs
            kind: loop
            until: tests
            max_iterations: 3
            steps:
              - id: execute   # headless; may write
                runner: copilot
                model: gpt-5.5
                mode: headless
                writes: true
                # `tests`, `review` and `sign-off` are forward references: the
                # previous iteration's/round's log, findings and feedback,
                # each dropped when its own loop has none yet to read.
                inputs: [plan, tests, review, sign-off]
                output: execute-report.md
                prompt: |
                  Implement the attached plan. If a tests log marked VERDICT: FAIL
                  is attached, fix every failure it shows first.

              - id: tests     # a shell command: no runner, no tokens
                kind: command
                run: eval "{{ inputs.test_command }}"
                verdict: true            # non-zero exit sends test-fix round again
                output: tests.log

          - id: review    # headless, read-only, must emit VERDICT: PASS|FAIL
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
        verdict: true             # required: this is what the outer loop's `until` reads
        title: Ship it?
        instructions: Approve, or request changes with comments on the whole change or on individual files.
        show_diff: true
        capture: review           # per-file comments; required to answer "request changes"
        inputs: [review]
        output: feedback.md
```

`execute` reads `tests`, `review` and `sign-off` as forward references, each resolving to its
own loop's previous pass and dropped when that loop has none yet — so a round that requests
changes, or a run that just failed its tests, sends fresh feedback back into the next attempt.
That's the shape the starter workflows ship with (`iterate`, `develop` and `factory` name the step `checks`
and run more than the tests in it) — see `docs/design.md`'s "Sending work back" section for the
nested-loop details.

**Step kinds.** `agent` (the default), `command`, `manual`, `approval`, and `loop` — a cycle
over its own `steps` that repeats until its `until` step passes, bounded by
`max_iterations`. `verdict: true` makes any step report pass/fail (an agent's `VERDICT:`
line, a command's exit code, a human's answer) instead of failing the run outright — that is
what a loop's `until` watches, and what `on_findings` (below) reacts to outside a loop.

**Human steps.** `manual` and `approval` stop the run and ask — on a terminal `whiphand`
prompts you; without one it fails naming the step, unless `--yes` takes the step's default.
The terminal prompt lists the step's inputs by path and prints any that is a command log
(`.log`, up to 32 KB) in full, such as `develop`'s Verify commands.
A gate with `default: ask` is never answered by `--yes` (or the desktop's auto-approve): it is
asked on a terminal, and without one the run fails there, resumable.
The desktop app gives the decision the whole page: `show_diff: true` shows the working tree
side by side, and `capture: review` turns the screen into a place to leave per-file feedback
that feeds back into the next loop iteration on `retry`.

**Stages.** `kind: stages` runs its own `steps` once per file in a directory instead of once
over one input — build stage 1, get it reviewed and accepted, commit it, then move to stage
2 — so a large feature never needs one sign-off over the whole diff at the end. `items` is a
templated glob (`{{ run.dir }}/plans/*.md`, re-globbed before every stage, so an added file
is picked up and a deleted pending one is skipped). `{{ run.dir }}` is the run folder — an
absolute path with forward slashes, the same value as `$WHIPHAND_RUN_DIR` — so the shipped
workflow's planner writes its stage files there, not into the repository: they are not
committed to the branch or the PR, and go when `runs.max_retained` prunes the run. (A glob
metacharacter — `[`, `*`, `?`, `{` — in the workdir path would break that glob.) A stage's
id is its file's basename
without extension, and renaming or renumbering an already-completed stage file makes it run
again under its new id. `{{ stage.index }}`, `{{ stage.total }}`, `{{ stage.id }}`,
`{{ stage.title }}` (and `$WHIPHAND_STAGE_ID`/`_TITLE`/`_INDEX`/`_TOTAL`/`_PATH` for a
`command` step) read the stage currently running, and `inputs: [stage]` attaches its file —
all four only exist inside a `stages` body. Every `verdict: true` step in a stage's body
(a loop's `until` included) must be followed by a gate placed directly in the body, not
inside a loop. A loop that runs out inside a stage ends there and hands over to that gate.
Rejecting at the gate re-runs the whole stage, with the rejection handed to the last
`writes: true` step before the gate, up to `max_retries` (default 2) before it hands the
stage to you in a live session. `allow_paths` on a `writes: true` step fails it, naming the
file, if it touched anything outside the given globs. See the shipped
`develop` workflow and `docs/design.md`'s "Stages" section for the rest.
The shipped `develop` and `factory` workflows' stage gate defaults to `continue`, so `whiphand
run --yes` or the desktop's "Approve gates automatically" switch accepts every stage without
asking (`factory` first stops the run at a stage whose AI review never passed).
Their Verify gate (`approve-verify`) is `default: ask`, so a run waits there for a human, and an
unattended `--yes` run without a terminal fails there, resumable.
Their command steps are POSIX shell lines; command steps run through a POSIX shell on every
OS (see *Windows* below), so they run unchanged on Linux, macOS and Windows.

**Restricting MCP servers and plugins.** An agent step normally gets whatever MCP servers
and plugins its runner has configured. `mcp:` and `plugins:` narrow that, per workflow and
per step:

```yaml
mcp:                         # workflow level: the default for every agent step
  servers:                   # servers this workflow brings; steps can only name them
    docs: { type: http, url: "https://example.test/mcp", headers: { Authorization: "Bearer ${DOCS_TOKEN}" } }
    pw:   { command: npx, args: ["@playwright/mcp@1.2.3"], env: { DEBUG: "0" } }
  deny: [github]             # or allow: [...], never both
plugins:
  deny: [superpowers]        # or allow: [...], never both
steps:
  - id: research
    runner: claude
    mode: headless
    writes: false
    output: findings.md
    mcp: { allow: [docs] }   # replaces the workflow default; it does not merge
    prompt: Find the answer using the docs server.
  - id: build
    runner: claude
    mode: headless
    writes: true
    output: build.md
    mcp: { allow: [] }       # no MCP servers at all
    plugins: { allow: [] }   # no plugins
    prompt: Make the change.
```

- **Fields.** `mcp` takes `servers` (workflow level only), and at most one of `allow` /
  `deny`, each a list of non-blank names. `plugins` takes at most one of `allow` / `deny`.
  `allow` and `deny` together is an error, and so is any unknown key.
- **Server definitions.** Either stdio — `command` (required), `args`, `env` — or remote —
  `type: http | sse` and `url` (required), `headers`. Server names use letters, digits, `-`
  and `_`.
- **Precedence.** A step's `mcp` / `plugins` replaces the workflow's whole setting. With
  neither set, nothing is restricted and the step runs as it always did.
- **`allow` is exact, `deny` is subtractive.** `allow: [a, b]` leaves exactly `a` and `b`;
  `allow: []` leaves none. `deny: [a]` leaves everything the runner has except `a`
  (`deny: []` does nothing).
- **Headless Claude and Copilot steps may call what they allow.** Nobody is there to answer a
  permission prompt, so an allowed server's tools are pre-approved, including any that change
  things outside the repo. `writes: false` does not limit them. Interactive steps still prompt.
  Under a `deny`, or with no restriction, a headless step can call only what the runner's own
  settings already permit (a Copilot step with `writes: true` already allows every tool).
- **Server names are the runner's own.** On Claude, a plugin's server is
  `plugin:<plugin>:<server>`, for example `plugin:playwright:playwright`, and a connector is
  named as `claude mcp list` shows it, for example `claude.ai Gmail`.
- **Workflow-defined servers are off unless allowed.** A server in `mcp.servers` reaches a
  step only when that step's resolved `allow` names it. Under `deny`, or with no `mcp`
  restriction on the step, no workflow-defined server is added.
- **Names not defined by the workflow** are expected to exist in the runner's own config.
  An allowlisted name that is neither workflow-defined nor configured fails the step before
  it starts, naming the step and the server. A mistyped name never silently gives a step
  fewer servers than you meant.

**Keeping credentials out of workflows.** In a workflow-defined server's `env`, `headers`, `url`
or `args`, `${NAME}` stands for a value kept elsewhere, and `${NAME:-default}` gives a fallback.
`$${` is a literal `${`. A run fills references in just before each spawn, looking in the
workspace's secrets, then the environment, then the default. Only servers a step actually uses
need values: a missing one fails that step before it starts, naming the step, server and variable.
Add the value and `--resume`. The workflow file and the run's snapshot keep the reference, and the
value goes only into the step's private config, which is deleted when the step ends.

The workspace's secrets are managed in the desktop app under **Settings → Secrets**, which only
ever shows names; a browser using remote access can't reach them. They live in
`~/.whiphand/<basename>-<hash6>/secrets.yaml`, outside the repository whichever storage the
workspace uses, and terminal runs read the same file. Without the desktop app, edit that file
(`path:` names the workspace, and `secrets:` maps names to quoted values) or use environment variables.

- The file is **not encrypted**. It is readable only by your user on POSIX; on Windows it relies on
  your home folder's permissions. It keeps secrets out of repositories and logs, but an agent
  running as you could read it, so it does not hide them from agents.
- Removing a workspace from the Workspaces list leaves its secrets file in place.
- A literal value still works. A name such as `API_KEY` or `Authorization` with a literal value
  gets a warning, because the value stays in the workflow file and in every run's snapshot. Snapshots
  are readable only by their owner on POSIX, but aren't redacted: resume needs the real definition.

What each runner enforces:

| Runner | MCP `allow` / `deny` | Plugins `allow` / `deny` |
| --- | --- | --- |
| claude | Full. `allow`: a per-step `--strict-mcp-config` file holds exactly the allowed servers, so plugin servers and claude.ai connectors are off unless named, and a connector can't be named (whiphand can't see it, so the step fails). `deny`: the named servers' tools are blocked with `--disallowedTools`, but the servers still start. | Full. Plugins that must be off are set `false` in the step's `enabledPlugins`. An `allow` needs the plugin list to be readable, or the step fails. |
| copilot | Servers switched off with `--disable-mcp-server` (`--disable-builtin-mcps` when no built-in is allowed); allowed workflow servers added with `--additional-mcp-config`; a read-only headless step approves the allowed servers' tools with `--allow-tool`. | Not enforceable: copilot has no per-session way to switch an installed plugin off. |
| opencode | Per-step config: allowed workflow servers added, every other configured server set `enabled: false`. | Not enforceable: opencode has no per-session way to switch a configured plugin off. |

Whatever a runner can't enforce is reported, not hidden: the step still runs and a
`run:degraded` event with capability `agent-restrictions` ("Agent restriction not
enforceable for this runner") names what was not applied. It is emitted for a `plugins:`
restriction on copilot or opencode, and for an MCP `allow` on copilot or opencode when the
runner's configured servers could not all be read (one unreadable config file is enough), so
none could be switched off. Claude has no such fallback: an `allow` naming a server from the
runner's own config fails the step before it starts if that config can't be read in full. A
`deny` needs no list, so it never fails this way. Claude's built-in plugins aren't in the list
whiphand reads, so they stay on under `plugins: { allow: [] }`. whiphand's own await-state hooks are never
restricted.

**Attachments.** `--attach <path>` (repeatable — or the desktop's New Run dialog: pick,
drop, or paste an image) copies a file into the run before step one; a step reads them by
naming the reserved ref `attachments` in its `inputs:`.

See `docs/design.md` for the full reference: cycles and resuming an exhausted loop, stages,
disabling a step, `on_findings` (what happens when a review outside a loop finds problems),
and every rule above in detail.

## Desktop app

`apps/desktop` is a Tauri + Fluent UI shell over the same Rust engine
(`crates/whiphand-core`) the CLI uses — workflows, runs, and cancellation behave identically in both; the desktop app
just adds a GUI (workflow picker, live run view, xterm-backed interactive handoff, and a
Files tab: a tree of the opened workspace with rendered-markdown preview and in-place
editing).

The sidebar is grouped by scope: a workspace switcher on top, then the pages that act
on the open workspace (Runs, Workflows, Files, Settings), then the ones that don't
(Activity, Doctor, Preferences). Activity lists runs across every recent workspace;
workspaces can be pinned, and Ctrl/Cmd+K switches between them.

Above Activity, an "Ongoing runs" section lists live jobs — running, or blocked on
you — as clickable rows with a status pill, so switching to the one that needs
attention doesn't require a detour through the Activity grid; waiting jobs sort to the
top. It's capped at 5 rows, with a "+N more" row into Activity, and can be turned off
from Preferences.

The Workflows page can hand a workflow to `author-workflow`. "Design with AI" opens
New run on it with `goal`, `name` and `scope` to fill in. "Edit with AI", in a workflow's
editor, attaches that workflow's saved file and fills in its `name` and `scope`, leaving
only the goal ("What should change?"). It is disabled until unsaved changes are saved.
If no scope has `author-workflow`, either action first offers to add it, the way
"Restore built-in workflows…" would. Once the run's `save` step has succeeded, its run
page shows "Open in editor", which opens the saved workflow in the Workflows editor.

The Files tab reaches the filesystem through Tauri's fs plugin, whose scope
starts empty and is extended at runtime to directories you explicitly open, pick in a
folder dialog, or drop on the window; the agent's RPC surface has no file methods.

Prerequisites: Node ≥ 24, a Rust toolchain (`cargo`), and on Linux the webkit2gtk
dev packages (`libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev
librsvg2-dev`).

```bash
npm run tauri dev -w desktop   # launch the desktop app in dev mode
npm test                       # every test suite: scripts, Rust, desktop, parity
npm run verify                 # local CI-equivalent gate — see below
```

`npm test` runs every suite in one chain: the script tests (`test:scripts`), the
Cargo workspace (`test:rust`), the desktop app (`test:desktop`), and the parity
suite against freshly built release binaries (`build:parity`, then `test:parity`).
Each piece also runs on its own under its name. It needs `cargo`.

`npm run verify` runs the same checks as CI in one fail-fast chain: root
typecheck/tests, the CLI/desktop parity suite (`npm run test:parity` — verifies the
desktop app's surface and behavior match the CLI, and that the agent still answers
as recorded, see `parity/`), the desktop app's own tests and build,
and finally the Rust checks: fmt, clippy and tests for the Cargo workspace at the
repo root (`crates/*`), and `cargo check` against `apps/desktop/src-tauri`. If
`cargo` isn't installed, the Rust checks are skipped with a warning instead of failing.

The core parity corpus (`parity/fixtures/core/`) is a set of JSON op lists and the
results the TypeScript implementation gave for them before it was removed; `cargo test`
compares against them. After an intended change in behavior (a template edit, say), run
`WHIPHAND_UPDATE_GOLDEN=1 cargo test -p whiphand-core --test parity`, which rewrites only
the results that changed, and review the diff.

The agent's regression check (`parity/agent.test.ts`) plays a scenario corpus that
calls every protocol method against `target/release/whiphand-agent` and compares the
normalized transcripts with the ones recorded for the platform in
`parity/fixtures/agent/{posix,win32}/`. `PARITY_RECORD=1` re-records them; review the
diff, since a recorded change is a change in behavior.

**Wayland troubleshooting**: if the desktop window opens with a blank webview under
Wayland/webkitgtk, set `WEBKIT_DISABLE_COMPOSITING_MODE=1` and
`WEBKIT_DISABLE_DMABUF_RENDERER=1` in the environment before launching.

### Remote access (browser, LAN only)

The desktop app can serve the same UI to a browser on another computer on your
network, so you can watch a run, read its logs and diff, answer an approval, or
start and cancel work from a laptop in another room. Turn it on in
**Preferences → Remote access**, then open the URL it shows (or scan the QR code).

> **Read this before turning it on.**
>
> - **Anyone with the link can run commands on the host machine.** That is what
>   Whiphand does: `startRun` executes a workflow, `ptyInput` types into a live
>   session, and the browser can edit workflow YAML — which *is* the list of commands
>   to run. Treat the link exactly as you would an open terminal on that machine.
> - **The connection is plain HTTP, with no TLS.** The token and everything the run
>   prints cross the network in the clear. Anyone who can capture your network traffic
>   — shared Wi-Fi without client isolation, a compromised device on the LAN — gets the
>   token, and with it the machine.
>
> Use it on a network you control. It is off by default and stays off until you
> explicitly enable it.

How it works: the agent built into the desktop app also listens on a TCP
port (61338 by default), serving the browser bundle over HTTP and the same NDJSON
JSON-RPC protocol over a WebSocket. Access is gated on a 256-bit token carried in the
URL fragment — never sent to the server, so it stays out of access logs — and stored
per-origin in the browser. Because a WebSocket upgrade is not subject to CORS, the
agent additionally validates the `Host` and `Origin` headers on every request, which
is what stops a DNS-rebinding attack from a page you visit elsewhere. Rotating the
token disconnects every device using the old link.

The browser UI adapts to phone-sized screens: navigation moves into a menu, and
artifacts and review show a list first, then the item you tap. A phone viewing an
interactive session is a guest in portrait and in landscape alike: it never resizes
the host's terminal. It shows the session at the host's size, follows it when the
host's window is resized, and scrolls sideways where the screen is narrower.

Two differences from the desktop app:

- **No Files tab.** Browsing the workspace reads the local disk directly, which a
  browser on another machine cannot do. Run artifacts and diffs still work, because
  those go through the agent's RPC rather than the filesystem.
- **No folder picker.** Recent workspaces are one click away; anything else is opened
  by typing its path.

Runs already in progress replay in full when a browser attaches — the agent keeps a
per-job transcript of terminal and log output, so checking in halfway through a run
shows what already happened rather than an empty pane.

## Terminal UI

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/tui-runs-dark.png"><img src="docs/screenshots/tui-runs-light.png" alt="Runs list in the terminal"></picture>

`whiphand tui`, or plain `whiphand` in a terminal, is a keyboard-only front end for people who live
in a terminal or work over SSH. It
runs the same in-process agent as the desktop app, so runs, sessions and approvals behave the same
in both; it is not a replacement for the desktop app, and the two can be open on one workspace at
once. It opens `-C`, else the current folder if it has `.whiphand/`, else a list of recent
workspaces (`a` opens another folder by its path, `p` pins one). Plain `whiphand` opens the TUI
only when both its input and output are a terminal; from a script or a pipe it prints the usage
as before. `whiphand desktop` starts the desktop app, looking beside `whiphand`, then on PATH
(and on Windows in the installer's folders); `WHIPHAND_DESKTOP` names the executable outright.

- **Runs.** The runs list (`/` filters, `o` shows what is running in every recent workspace), and a
  run's step tree beside its log, costs, events, artifacts and diff (`1`-`5`). Agent steps, stages and
  the run's header show what was spent in USD (`$0.42`); the Costs tab breaks it down into turns,
  tokens by kind, premium requests, models and steps. Enter on a step filters the log to it. `n` starts a run from a
  form built from the workflow's inputs; `c` cancels, `r` resumes, `R` renames, `L` locks and `x`
  deletes.
- **Interactive steps.** `t` (or Enter on the step) hands the terminal to the step's session: the
  agent's PTY is passed straight through, so the harness looks as it does in a plain terminal.
  `Ctrl-]` comes back to the TUI and the session keeps going; `Ctrl-] e` asks it to end, and
  `Ctrl-] Ctrl-]` sends a literal `Ctrl-]`. The detach key, and whether a run started here attaches
  by itself, are in Settings.
- **Approvals and manual steps.** `m` opens the step waiting on you: instructions, artifacts, the
  run's diff, a note (`i`) and per-file comments; `a` continues, `b` sends the work back, `X` aborts.
- **Workflows and settings.** `g f` lists workflows; `e` edits one in `$VISUAL`/`$EDITOR`, and only
  a draft that validates is saved. `g s` holds the workspace and global config, run retention and
  pruning, the TUI's own preferences and each runner's models.
- **Hand-offs.** `o` opens an artifact in `$PAGER`, `e` edits it in `$EDITOR`, `D` runs `git diff`
  in the run's worktree. `?` lists every key on the screen you are on.

A run another whiphand process is driving (the desktop app, the CLI) shows as *foreign*: you can
follow it, and the process that started it answers its prompts and cancels it. Quitting always
asks first; with runs in progress the question warns they will be cancelled, and they can be
resumed. A closed terminal or a `kill` stops them
the same way, after the terminal is put back.

The terminal rings and sets its title when a run needs you or ends, through tmux too;
`WHIPHAND_TUI_NOTIFY=off` (or `bell`) quiets that. `NO_COLOR` is honoured, and colours are brought
down to 256 or 16 unless `COLORTERM` says the terminal shows 24-bit colour. While the TUI owns the
screen, diagnostics go to `tui.log` beside the app state (Settings shows the path).

Desktop-only by design: the file explorer and its viewers, remote access, and an embedded terminal
pane.

## Windows

whiphand treats Windows as one more platform with one way to do paths and processes, not a special case.

- **A POSIX shell is required for command steps.** `command` steps run through `/bin/sh` on POSIX and,
  on Windows, through the `sh.exe`/`bash.exe` that comes with **Git for Windows** — found by deriving it
  from the `git` on your `PATH` (never a bare `bash` lookup, which on a WSL machine finds
  `C:\Windows\System32\bash.exe`, a launcher into the wrong filesystem). `whiphand doctor` shows the shell it
  resolved. With none installed, doctor is red and command steps refuse to run with the fix named; agent
  steps still work. Write command steps for `/bin/sh`.
- **Breaking changes** (Windows and, for 2–3, everywhere): (1) the default Windows shell is no longer
  `cmd.exe`; (2) `{{ }}` in `run:` expands to a shell variable reference (`${WHIPHAND_RUN_NAME}`), so
  single-quoted uses stop expanding — quote it as you would any shell variable (an input that is itself
  a command, like the shipped templates' `test_command`, is run as `eval "{{ inputs.test_command }}"`;
  `eval` only an input whose whole purpose is to be a command, never a run name or stage title); (3) an
  explicit `shell:` of `cmd`/`cmd.exe`/PowerShell is rejected at parse time.
- **Portable names.** Anything that becomes a file or directory name — a workflow name, step/loop/stage
  id, a step's `output` (a *relative path*: `reports/plan.md` is fine, `..`, absolute paths and `\` are
  not), an attachment name — is rejected at parse time on **every** platform if Windows would reject it:
  `\ / : * ? " < > |`, control characters, reserved device names (`CON`, `NUL`, `COM1`…, also with an
  extension), and a trailing dot or space. A workflow authored on Linux with `output: report:v1.md` is
  refused where you write it.
- **Prompts are not on the command line.** An agent's prompt travels in a file in the run directory (piped
  on stdin to `claude -p`, or named by a one-line pointer for the other runners), and Claude's settings are
  passed by path — so a `%VAR%`, a newline or a long prompt can no longer be eaten by `cmd.exe`.
- **One path style.** Everything whiphand shows a model or writes to a manifest is workspace-relative
  with forward slashes; `run.json` stores paths relative to the run directory, so a run directory that
  moves still resumes.
- **Nothing outlives the run.** A Windows Job Object per run (held by the CLI itself, and
  by the desktop app) ends the whole process tree on cancel, timeout or crash. Liveness
  is a heartbeat lease (renewed every 30 s, stale at 5 min), cut short when the owning process provably no
  longer exists on this machine, so a run whose process was killed is marked crashed **at next start**. A host suspended for more than five minutes loses its run on wake, and a step
  that deliberately left a process running does not keep it past the run.
- **What is out of scope.** A workspace on a *typed* UNC path (`\\server\share\proj`) is refused with a
  clear message — map the share to a drive letter instead. Paths over 260 characters are not guaranteed, but a
  workspace deep enough to hit the limit warns when it is opened (`subst X: <folder>` is the escape hatch).
  App state and run directories on redirected or network paths are best-effort and not tested in CI. The
  remote-access token file is `0666` on Windows (file permissions there only toggle read-only); `doctor` says so. WSL is
  neither supported nor blocked — it is Linux as far as whiphand is concerned.

## Standalone binaries

Both artifacts can be built as self-contained executables that need no repo, no
`npm install`, and no Node on the target machine.

```bash
npm run package:cli       # dist/whiphand (dist/whiphand.exe on Windows) — the CLI, a native Rust binary
npm run package:cli-deb   # Linux: dist/whiphand-cli_<version>_amd64.deb, from dist/whiphand
npm run package:desktop   # dist/*.deb + dist/*.AppImage on Linux, an NSIS installer on Windows
npm run package           # the CLI and the desktop app
npm run reinstall         # Ubuntu: build the .deb, then apt-remove and reinstall it
```

`dist/whiphand` is the Rust CLI (`crates/whiphand-cli`), about 5.5 MB with the starter
workflows compiled in. Copy it anywhere on PATH and run `whiphand` as usual. On Linux it is
built for musl (`rustup target add x86_64-unknown-linux-musl` once), so it is static and runs on
any distribution; `node scripts/package/cli.mjs --host` builds for this machine's glibc instead.
`claude` / `copilot` / `opencode` are still runtime prerequisites;
`whiphand doctor` reports them, along with everything else this machine needs.

`npm run package:desktop` builds the browser UI that remote access serves as a Tauri
resource, then has Tauri's bundler produce a `.deb` to install and an `.AppImage` to run
from anywhere (an NSIS installer on Windows). The agent is compiled into the app, so
there is no Node runtime to ship. The one sidecar is the `whiphand` CLI itself
(`scripts/package/sidecar.mjs`), which the `.deb` installs as `/usr/bin/whiphand` beside
`/usr/bin/whiphand-desktop`, and the Windows installer beside the app with its folder added
to the user's PATH (removed again on uninstall). `npm run package:cli` finishes by smoke-testing
the binary it built (`scripts/package/smoke.mjs`), so a broken CLI is not produced silently.

`npm run reinstall` is the Ubuntu edit/install/verify loop in one command: it builds the
`.deb`, removes the installed package, then installs what it just built (`sudo` is used
for the two apt steps, so expect a password prompt). The removal is not just tidiness —
the version is pinned across builds, so `apt-get install` over an already-installed
`0.1.0` is a no-op and the new bundle would silently not land.

**The desktop bundles are built natively and link this machine's glibc**, so they run on the
Ubuntu release that built them, not on older ones (the CLI inside them is the static one). Building for wider reach means building in
an older-glibc container.

**Releases are started by hand from GitHub Actions**: bump the version
(`npm run bump -- 0.1.4`) in a PR and merge it, then on GitHub go to
**Actions → Release → Run workflow** on `main` and enter `0.1.4`. Releases are immutable, so
a version can only be released once. See `docs/design.md` for the full release,
auto-update, and updater-signing-key process, for setting up winget, and for how to roll
back a bad release.

**Windows downloads are unsigned.** There is no code-signing certificate yet — the seam for
one exists (`WHIPHAND_SIGN_COMMAND` for `whiphand.exe`, Tauri's `bundle.windows.signCommand`
for the installer) but is unset. `WHIPHAND_SIGN_COMMAND` must name a single executable, not
a full command line with its own arguments — it is resolved and spawned directly, never
through a shell. Expect Windows SmartScreen's "Windows protected your PC" prompt on first
run, and don't be surprised if antivirus software flags either binary: a ~110 MB
`postject`-modified `node.exe` and an installer with no publisher signature are both shapes
heuristic scanners dislike. Neither is a defect in the build; both go away once a real
certificate is in place.

## Docs

- `docs/design.md` — why this exists, the architecture, and every workflow-format detail
- `SECURITY.md` — how to report a security vulnerability privately, and which versions get fixes
