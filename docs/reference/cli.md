# CLI reference

Every `whiphand` command, with its options. `whiphand <command> --help` prints the same from the
binary you have. Most commands take `-C <dir>` to act on another working folder than the current
one.

`whiphand` with no command opens the [terminal UI](#tui) when both its input and output are a
terminal; from a script or a pipe it prints the usage.

## Running workflows

### run

Runs a workflow, or resumes a stopped run.

```sh
whiphand run <workflow> [options]
whiphand run --resume <run id> [options]
```

`<workflow>` is a name (looked up in the project, then the workspace, then the global scope), a
path to a YAML file, or `project:<name>`, `workspace:<name>` or `global:<name>`.

| Option | What it does |
|---|---|
| `--input <key=value>` | A workflow input. Repeatable. |
| `--attach <path>` | Copy a file into the run, for steps whose `inputs` name `attachments`. Repeatable. Relative paths resolve against the current directory, not `-C`. |
| `--name <name>` | Label the run. Shown instead of its id, and available to steps as `{{ run.name }}` and `{{ run.slug }}`. |
| `--dry-run` | Resolve and print every step's command line without running anything. |
| `--yes` | Answer manual and approval steps with their default instead of asking. A gate with `default: ask` is never answered this way. |
| `--json` | Print one NDJSON line per event instead of human output. |
| `--resume <run id>` | Continue a failed, interrupted or cancelled run from its first unfinished step. |
| `--fresh-session` | On resume, start a new agent session instead of continuing the recorded one. |
| `--max-iterations <n>` | Override every loop's iteration budget for this run. |
| `--extra-iterations <n>` | On resume, give each loop that ran out this many more iterations (default 1). |
| `--max-cost <usd>` | Stop the run before an agent spawn once its recorded cost reaches this. Overrides the workflow's `budget`. |
| `--extra-budget <usd>` | On resume, raise the run's budget, and that of a step stopped at its own `max_budget_usd`, by this many US dollars. |
| `--mcp <[STEP=]SPEC>` | Override which MCP servers may be used: `all`, `inherit` (steps only), `none`, `allow:a,b` or `deny:a,b`, for the workflow or, with `STEP=`, one agent step. Repeatable. Kept when the run is resumed. |
| `--plugins <[STEP=]SPEC>` | The same for plugins. |
| `--worktree` | Run in a new git worktree on its own branch, even if the workflow doesn't ask for one. |
| `--no-worktree` | Run in the working folder even if the workflow asks for a worktree. |
| `--in-worktree <run id>` | Run in the worktree an earlier run made, on its branch. Refused while another run is using it. |
| `--subdir <dir>` | Work in this folder below the workspace, such as one repository in a folder of them. Runs, workflows and worktrees stay with the workspace. |

```sh
whiphand run iterate --input feature="oauth support" --name "OAuth support"
whiphand run iterate --input feature="fix login" --attach ./bug.png --attach ./server.log
whiphand run examples/cycle.yaml --input feature=x --max-iterations 5 --yes
whiphand run --resume 20260907-141233-a3f1 --extra-iterations 2
whiphand run --resume 20260907-141233-a3f1 --extra-budget 2
whiphand run iterate --input feature=x --mcp execute=allow:playwright
whiphand run develop -C ~/src --input feature=x --subdir api
```

### rename-run

Sets or clears a run's label. `''` clears it.

```sh
whiphand rename-run 20260907-141233-a3f1 "Something better"
```

### worktree remove

Removes the git worktree a run was made in. The branch and the run are kept. `--force` removes
it even with uncommitted or untracked changes, discarding them.

```sh
whiphand worktree remove 20260907-141233-a3f1
```

### report

Sums what each workflow's steps cost across the workspace's runs, from their `run.json` files.
It spends nothing. See
[Costs and budgets](../guides/costs-and-budgets.md#the-cost-report) for the columns.

| Option | What it does |
|---|---|
| `--since <date or age>` | Only runs started since a date (`2026-12-01`, UTC) or within an age (`12h`, `7d`, `2w`). |
| `--workflow <name>` | Only runs of this workflow. |
| `--csv` | Print CSV, one row per workflow and step, with a header row. |

```sh
whiphand report --since 7d
whiphand report --workflow factory --csv > cost.csv
```

## Writing workflows

### validate

Checks a workflow without running it. Prints one `error:` or `warning:` line per problem, then a
summary. Exits 0 with no errors, 1 with errors, and 2 when the workflow can't be found or read.
`-` reads the YAML from stdin.

```sh
whiphand validate examples/cycle.yaml
```

### migrate

Rewrites a workflow file into the current format without changing what it does, keeping its
comments and layout. Today that means adding `version: 1` to a file that has no `version:`. A
changed file is rewritten in place and the command prints `migrated:` with one line per change;
a current file is left untouched and it prints `up to date:`. A file that doesn't validate, or
can't be rewritten safely as it is written, is left alone with one `error:` line per reason. Exits
0 when the file is current, 1 when it can't be migrated, and 2 when the workflow can't be found or
read. `-` reads the YAML from stdin and writes the result to stdout, with the messages on stderr.

```sh
whiphand migrate examples/cycle.yaml
whiphand migrate - < old.yaml > new.yaml
```

### workflow-reference

Prints the workflow format reference as markdown, for whoever is writing a workflow, such as an
authoring agent. It is the same text as the [workflow format reference](../../crates/whiphand-core/reference/workflow-authoring.md).

### new-workflow

Scaffolds a workflow from the `iterate` template into the project's `.whiphand/workflows/`. The
name uses lowercase letters, digits, `-` and `_`.

| Option | What it does |
|---|---|
| `--from <file>` | Save this workflow file instead (`-` reads stdin). It is validated first, and nothing is written when it has problems. Its `name:` becomes the given name (the file still needs a valid `name:` of its own); its comments and layout are kept. |
| `--replace` | With `--from`, overwrite an existing workflow of that name in that scope. |
| `--workspace` | Write to the workspace's private workflows folder. |
| `--global` | Write to the global workflows folder. |

```sh
whiphand new-workflow review-pr
whiphand new-workflow review-pr --from draft.yaml
```

### restore-workflows

Brings back the starter workflows. Missing ones are written; existing ones are kept and reported.
With names, only those. An unknown name is refused before anything is written.

| Option | What it does |
|---|---|
| `--replace` | Reset the named (or all) existing starter workflows to stock, discarding your edits. |
| `--list` | Print each one's status, `missing`, `stock` or `modified`, and write nothing. |
| `--workspace` | Act on the workspace's private workflows folder. |
| `--global` | Act on the global workflows folder. |

```sh
whiphand restore-workflows
whiphand restore-workflows iterate --replace
whiphand restore-workflows factory   # pick up a starter workflow added since you ran init
```

### check-stage

The deterministic checks a staged workflow runs before review, called from a workflow's command
step. See [Stages](../guides/stages.md#checking-stages-without-tokens).

```sh
whiphand check-stage [<stage file>] [--report <file>] [--run-dir <dir>] [-C <work tree>]
                     [--approved-by <gate step id>] [--require-stage]
whiphand check-stage --collect [--run-dir <dir>]
```

`<stage file>` defaults to `$WHIPHAND_STAGE_PATH`, which a command step inside a stages body has.
It exits 0 when every check passes, 1 when one fails, and 2 when the step is miswired.

| Option | What it does |
|---|---|
| `--collect` | Read every stage file in `<run dir>/plans/` and write `verify.md` and `verify.lock` to the run folder. |
| `--approved-by <step>` | The gate whose `attest:` recorded `verify.lock`. Fails unless `verify.lock` is what it approved. |
| `--report <file>` | The executor's report, for `## Changed` and `## Deviations from the plan` (default `$WHIPHAND_ARTIFACT_EXECUTE`). |
| `--run-dir <dir>` | The run folder (default `$WHIPHAND_RUN_DIR`). |
| `--require-stage` | Fail as miswired (exit 2) when there is no stage file, instead of skipping. |
| `-C <dir>` | The work tree to check and run the Verify commands in. |

## Setting up

### doctor

Checks the tools Whiphand needs on this machine, and the working folder. See
[Doctor](doctor.md).

### init

Sets up the working folder: its data dir, its config and the starter workflows.

| Option | What it does |
|---|---|
| `--storage <local\|user>` | Keep data in `<folder>/.whiphand` (`local`) or under `~/.whiphand` (`user`). Asked on a terminal when omitted. |
| `--workflows <local\|global>` | Copy the starter workflows into this workspace (`local`), or add the missing ones to the global folder (`global`). Asked on a terminal when omitted. |

### config

Reads or writes settings. See [Configuration](configuration.md) for the keys.

```sh
whiphand config get                        # the resolved config
whiphand config get loop.max_iterations    # one dotted key
whiphand config set runs.max_retained 50   # the workspace layer
whiphand config set defaults.runner copilot --global
whiphand config get actors.reviewer        # one actor, as YAML
whiphand config get actors.reviewer.model  # one field; null when unset
whiphand config set actors.reviewer.model sonnet
whiphand config unset runs.max_retained    # back to what it inherits
whiphand config unset actors.reviewer --global
```

`get --global` reads only the global layer, over the built-in defaults. `set --global` and
`unset --global` write it. `null` clears `runs.max_retained` to keep every run.

[Actors](configuration.md#actors) are addressed as `actors.<name>`:

- `set actors.<name>.runner|model|effort` starts from the actor as it resolves at that level and
  writes all of it to the layer.
- Setting `runner` on a new name creates the actor. Setting it to a different harness clears the
  actor's model and effort, and the output says so.
- `model` and `effort` need an existing actor. `null` clears them.

`unset <key>` takes any settings key or `actors.<name>` (not a single actor field) and removes it
from that one layer: a custom actor is gone, and anything else returns to what it inherits. When
the layer doesn't set the key, `unset` says so and changes nothing.

### update

Replaces this `whiphand` with the latest release, when that is newer. It only replaces a copy
the install scripts put there, or one you placed yourself.

```sh
whiphand update
whiphand update --check
```

| Option | What it does |
|---|---|
| `--check` | Only say whether a newer release is out. Downloads nothing and changes nothing. |

It first works out how this copy was installed, following a symlink to the real file:

| Install | Found by | What `update` does |
|---|---|---|
| Install scripts, or placed by you | anything not below | Updates it. |
| `whiphand-cli` .deb | dpkg lists the file | Prints ``Download the new whiphand-cli .deb from https://github.com/PlainBytes/whip-hand/releases/latest and run `sudo apt install ./whiphand-cli_<version>_<arch>.deb`.`` |
| winget | a path under WinGet's `Packages` or `Links` folder | Prints ``Update it with `winget upgrade PlainBytes.Whiphand`.`` |
| Desktop app | inside the AppImage, the macOS app or the Windows installer's folder; beside `whiphand-desktop`; from the desktop .deb; or any other copy in `/usr/bin` or `/usr/lib` | Prints `Update it with the desktop app.` |
| Source build | in `CARGO_TARGET_DIR`, `~/.cargo/bin` or a `target/debug` or `target/release` folder | Prints ``Rebuild it from source: `cargo install --path crates/whiphand-cli`.`` |

For every kind but the first, the hint follows a line saying `update` leaves this copy alone.
Nothing is sent over the network. `update` prints it on stderr and exits 1; `update --check`
prints it on stdout and exits 0.

For a standalone copy, `update` asks GitHub for the latest release, the same request as the
[update check](configuration.md#update-check). When this version is the latest or newer, it
prints `whiphand <version> is up to date (latest release: <version>)` and exits 0. It never
installs an older release. Otherwise it:

1. Checks that it can write to the binary's folder. If not, it stops and suggests running it
   with `sudo` (an elevated terminal on Windows), or reinstalling into a folder you own.
2. Downloads the release's `SHA256SUMS`.
3. Downloads this platform's binary into a temporary `.whiphand-update-<pid>-<n>` file in the
   same folder, and checks its SHA-256 against the line `SHA256SUMS` has for it.
4. Gives it the old binary's permissions and runs it with `--version`. It must exit 0 within 15
   seconds and print the expected version.
5. Moves it over the old binary. On Linux and macOS that is one rename; a running `whiphand`
   keeps the old file until it exits. On Windows, where a running `.exe` can't be replaced,
   `whiphand.exe` is first renamed to `whiphand.exe.old`, then the new one is moved in. If that
   fails, the old one is put back. The `.old` file is removed right away if nothing is running
   it, and otherwise by a later `update`.

If any step before the move fails, the installed binary is left as it was and the download is
removed. On success it prints `updated whiphand <old> -> <new>: replaced <path>`, adding
`(through the link <link>)` when it was run through a symlink; the link itself is left as it
is.

The downloads come from the same place as the check (or `WHIPHAND_RELEASES_URL`), over https
only. They follow GitHub's redirects to its download servers, and give up after 10 seconds
connecting, 30 seconds without data, or 5 minutes in all.

`update --check` prints the up-to-date line, or
``a newer release <version> is available (this is <version>); run `whiphand update` ``, and exits
0. When no release build exists for this platform, it says to build from source instead.

Exit codes: 0 when up to date, updated, or for any answer of `--check`; 1 for a copy it doesn't
update, and for any error, which is one `Error:` line on stderr.

## Front ends

### tui

Opens the [terminal UI](../guides/terminal-ui.md) on the working folder, or on `-C <dir>`.

### desktop

Starts the [desktop app](../guides/desktop-app.md). It looks beside `whiphand`, then on PATH
(and on Windows in the installer's folders). `WHIPHAND_DESKTOP` names the executable outright.
