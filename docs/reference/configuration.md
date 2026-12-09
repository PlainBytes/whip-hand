# Configuration

Where Whiphand keeps a workspace's runs, workflows and settings, and the settings it reads.

## The user folder

Per-user state lives in `~/.whiphand` on every platform. `WHIPHAND_CONFIG_HOME` replaces it when
set. It holds:

- `config.yaml`: the global settings.
- `workflows/`: the global workflows.
- `doctor.yaml`: your additions to `whiphand doctor`, if you write one (see [Doctor](doctor.md)).
- `<basename>-<hash6>/`: one folder per workspace that needs one. `<basename>` is the
  workspace folder's name, lowercased and made safe (at most 24 characters), and `<hash6>` is
  six hex digits of a hash of its canonical path.

On first run, unless `WHIPHAND_CONFIG_HOME` is set, the global `config.yaml` and workflows are copied once from the old per-platform
folder (`~/.config/whiphand`, `~/Library/Application Support/whiphand` or `%APPDATA%\whiphand`).
Nothing is overwritten and the old files stay.

## Storage: the data dir

A workspace's *data dir* holds its runs (`runs/`), its worktrees (`wt/`) and its `config.yaml`.
`whiphand init --storage` chooses where it is:

- **`local`** (the default): `<workspace>/.whiphand`.
- **`user`**: `~/.whiphand/<basename>-<hash6>`, which holds a `workspace.yaml` marker naming the
  workspace's path. The repository stays free of Whiphand runs and worktrees.

A workspace keeps the storage it was set up with: `init --storage user` on a workspace that
already has a `.whiphand/` data dir is refused, since moving it isn't supported yet. User storage
only applies when the marker names this exact path; a missing, unreadable or mismatched marker
means local. User storage also keeps
paths short, which avoids Windows path-length problems in deep repositories.

A run's artifacts land in `<data dir>/runs/<run id>/` as plain markdown and logs, unless the
config's `artifacts_dir` says otherwise.

A workspace's secrets are always in `~/.whiphand/<basename>-<hash6>/secrets.yaml`, even with local
storage, so they stay out of the repository. That file alone doesn't make the workspace
user-stored.

## Workflow scopes

| Scope | Location | Use it to |
|---|---|---|
| project | `<workspace>/.whiphand/workflows/` | commit workflows to the repository and share them with a team |
| workspace | `~/.whiphand/<basename>-<hash6>/workflows/` | keep private workflows for one workspace, out of the repository |
| global | `~/.whiphand/workflows/` | reuse workflows across all your workspaces |

When a bare name such as `iterate` exists in several scopes, the first of project, workspace,
global wins, and the others are shadowed. Pick one explicitly with `project:<name>`,
`workspace:<name>` or `global:<name>`. A path to a YAML file skips the lookup.

`whiphand new-workflow` and `restore-workflows` write to the project scope by default, to the
workspace scope with `--workspace` and to the global scope with `--global`. `whiphand init
--workflows local` copies the starter workflows into this workspace: its project scope with local
storage, or its workspace scope with user storage. `--workflows global` adds only the missing ones
to the global scope. The terminal UI and the desktop app ask the same two questions when they set
up a folder. `init` only ever adds missing starter workflows, so an
existing workspace keeps its copies until you replace them with `restore-workflows --replace`.

## Settings

Settings are layered, later over earlier:

1. Built-in defaults.
2. Global: `~/.whiphand/config.yaml`.
3. Workspace: `config.yaml` in the data dir (read only in user storage; in local storage it is
   the project file below).
4. Project: `<workspace>/.whiphand/config.yaml`.

`whiphand config set` writes the workspace layer, or the global one with `--global`. The desktop
app and the terminal UI edit the same files. Keep comments and unknown keys out of these files:
they are rewritten whole when settings are saved.

```yaml
defaults:
  runner: claude
on_findings: report        # report | loop | interactive
loop:
  max_iterations: 3
artifacts_dir: .whiphand/runs   # default: <data dir>/runs
runs:
  max_retained: null       # keep every run; a number prunes the oldest
  auto_name: false         # ask the default runner to name unnamed runs
  max_attachment_mb: 25    # per-file cap on --attach and the New Run dialog's attachments
```

| Key | Default | Meaning |
|---|---|---|
| `defaults.runner` | `claude` | The runner of an agent step that doesn't name one. |
| `on_findings` | `report` | What happens when a `verdict: true` step outside a loop fails (below). A workflow can set its own. |
| `loop.max_iterations` | `3` | The iteration budget of a loop that doesn't set `max_iterations`. |
| `artifacts_dir` | `<data dir>/runs` | Where runs are kept. |
| `runs.max_retained` | `null` | How many runs to keep; older ones are pruned with their artifacts. `null` keeps every run. |
| `runs.auto_name` | `false` | Ask the default runner for a short name when a run starts without one. Best effort: a run that gets no answer stays unnamed. |
| `runs.max_attachment_mb` | `25` | The largest file, in MB, that `--attach` or the New Run dialog accepts, per file. |

`on_findings` takes:

- **`report`**: write the findings and end the run. Nothing else happens automatically, so there
  is no risk of runaway spend.
- **`loop`**: feed the findings back to the nearest earlier `writes: true` step for another pass,
  bounded by `loop.max_iterations`. A run with no earlier writing step refuses to start. Prefer an explicit `kind: loop` in the workflow, which says
  what this only implies.
- **`interactive`**: open a live session with the findings preloaded.

`on_findings` is also the default `on_exhausted` of a loop that runs out of iterations, where
`report` and `interactive` apply (`loop` is refused there).

## Environment variables

| Variable | Effect |
|---|---|
| `WHIPHAND_CONFIG_HOME` | Use this folder instead of `~/.whiphand`. |
| `WHIPHAND_DESKTOP` | The desktop app executable `whiphand desktop` starts. |
| `WHIPHAND_TUI_NOTIFY` | `off` turns off the terminal UI's bell and title changes; `bell` keeps only the bell. |
| `NO_COLOR` | Turn off colour in the terminal UI. |
| `WHIPHAND_VERSION` | The release the install scripts download. |
| `WHIPHAND_INSTALL_DIR` | The folder the install scripts install into. |

Command steps also see variables Whiphand sets for them, such as `WHIPHAND_RUN_DIR` and
`WHIPHAND_INPUT_<NAME>`; the [workflow format reference](../../crates/whiphand-core/reference/workflow-authoring.md)
lists them.
