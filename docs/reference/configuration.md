# Configuration

Where Whiphand keeps a workspace's runs, workflows and settings, and the settings it reads.

## The user folder

Per-user state lives in `~/.whiphand` on every platform. `WHIPHAND_CONFIG_HOME` replaces it when
set. It holds:

- `config.yaml`: the global settings.
- `workflows/`: the global workflows.
- `doctor.yaml`: your additions to `whiphand doctor`, if you write one (see [Doctor](doctor.md)).
- `updates.yaml`: the update check's off switch, if you write one, and `update-check.json`, its
  record of the last check (see [Update check](#update-check)).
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

`whiphand config set` writes the workspace layer, or the global one with `--global`, and
`whiphand config unset` removes a key from one of them (see [config](cli.md#config)). The desktop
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
actors:                    # see Actors below
  reviewer:
    runner: claude
    model: opus
    effort: high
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

## Actors

An actor is a named choice of harness, model and effort. An agent step uses one with `actor:`
(see [Writing workflows](../guides/writing-workflows.md#step-kinds)). Four are built in:

```yaml
actors:
  planner:
    runner: claude
    model: opus
  executor:
    runner: claude
    model: sonnet
    effort: medium
  reviewer:
    runner: claude
    model: opus
    effort: high
  summarizer:
    runner: claude
    model: haiku
    effort: low
```

You can change any of them and add your own under `actors`:

| Field | Required | Meaning |
|---|---|---|
| `runner` | yes | The harness. |
| `model` | no | The model. |
| `effort` | no | `low`, `medium`, `high`, `xhigh` or `max`. |

A name is made of letters, digits, `_` and `-`.

An override replaces the whole actor: fields are never merged with the actor of the same name in
an earlier layer, so a model can't carry over to another harness. With `reviewer: { runner:
copilot }` in a workspace, that workspace's reviewer has no model and no effort, whatever the
global file says. Actors a layer doesn't name are inherited. `whiphand init` leaves `actors` out
of the file it creates, so a workspace follows your global actors until you override one.

`whiphand config` reads and writes actors too, as `actors.<name>` (see [config](cli.md#config)).

## Update check

The CLI and the terminal UI tell you when a newer release is out, at most once a day. The notice
is two lines on stderr after the command finishes (for the terminal UI, after it closes). It says
how to update this copy and how to turn the notice off:

```text
whiphand 0.23.0 is out (this is 0.22.0). Update it with `whiphand update`.
To stop these notices, set `check: false` in /home/you/.whiphand/updates.yaml or DO_NOT_TRACK=1.
```

The second sentence of the first line depends on how this copy was installed; see
[update](cli.md#update) for each kind.

### When it runs

Only when all of these hold:

- stdout and stderr are both terminals. A command whose output is piped or redirected never
  checks.
- The command isn't `update`, `doctor`, `check-stage`, `desktop` or `help`, and has no `--help`,
  `--version`, `--json` or `--csv`. An unknown command doesn't check either.
- For the terminal UI (`whiphand` with no command, or `whiphand tui`), stdin is a terminal too.
- None of the off switches below is set.
- The binary isn't a source build (a cargo build in a `target` folder or `~/.cargo/bin`).

The lookup runs at most once a day, on a background thread that starts with the command. The
command never waits for it: if the answer hasn't arrived when the command ends, it is dropped and
the next lookup is a day later. A lookup that fails counts for the day too. The notice is shown
at most once a day, from the last answer, and only when that release is newer than this one.

### What is sent

One HTTPS GET to `https://github.com/PlainBytes/whip-hand/releases/latest`. GitHub answers with a
redirect to the latest release's tag, and the version is read from that redirect, which is not
followed. The only identifying header is `User-Agent: whiphand/<version>`. Nothing else is sent:
no account, token, cookie, machine id, usage or command line. As with any HTTPS request, GitHub
sees your IP address.

The request gives up after 3 seconds to connect and 5 seconds in all. It uses Whiphand's own TLS
and trusted roots, not the system's, and goes through the proxy named by `HTTPS_PROXY`,
`HTTP_PROXY` or `ALL_PROXY` (either case), except for hosts in `NO_PROXY`.

### What is stored

`update-check.json` in the user folder (`~/.whiphand`, or `WHIPHAND_CONFIG_HOME`):

| Field | Meaning |
|---|---|
| `checked_at` | When the last lookup started, in seconds since 1970 (UTC). |
| `latest` | The latest release the last answered lookup saw, such as `0.23.0`. |
| `notified_at` | When the notice was last shown, in seconds since 1970 (UTC). |

A missing or broken file is treated as empty. Delete it to check again on the next command.
Nothing is written when the check is off.

### Turning it off

Any one of these turns it off:

- `updates.yaml` in the user folder with `check: false`:

  ```yaml
  check: false
  ```

  The check stays on only with no file, an empty file, or `check: true`. Any other value, or a
  file that can't be read or parsed, turns it off.
- `DO_NOT_TRACK` set to anything but empty, `0` or `false`.
- `WHIPHAND_NO_UPDATE_CHECK` set, to any value.
- `CI` set, to any value.

`whiphand doctor` shows whether the check is on, and why not (see [Doctor](doctor.md#whiphand)).

### Release mirrors

`WHIPHAND_RELEASES_URL` replaces `https://github.com/PlainBytes/whip-hand/releases` for the
check and for `whiphand update`, for tests and for networks that can't reach GitHub. A mirror
must answer `<url>/latest` with a redirect to a URL ending in `/tag/v<version>`, and serve each
release's files at `<url>/download/v<version>/<file>`. An `https://` URL keeps every request on
https; only an `http://` URL allows plain http.

## Environment variables

| Variable | Effect |
|---|---|
| `WHIPHAND_CONFIG_HOME` | Use this folder instead of `~/.whiphand`. |
| `WHIPHAND_DESKTOP` | The desktop app executable `whiphand desktop` starts. |
| `WHIPHAND_TUI_NOTIFY` | `off` turns off the terminal UI's bell and title changes; `bell` keeps only the bell. |
| `NO_COLOR` | Turn off colour in the terminal UI. |
| `DO_NOT_TRACK` | Anything but empty, `0` or `false` turns off the [update check](#update-check). |
| `WHIPHAND_NO_UPDATE_CHECK` | Set to any value, turns off the update check. |
| `CI` | Set to any value, turns off the update check. |
| `WHIPHAND_RELEASES_URL` | Where the update check and `whiphand update` look for releases (a [mirror](#release-mirrors)). |
| `WHIPHAND_VERSION` | The release the install scripts download. |
| `WHIPHAND_INSTALL_DIR` | The folder the install scripts install into. |

Command steps also see variables Whiphand sets for them, such as `WHIPHAND_RUN_DIR` and
`WHIPHAND_INPUT_<NAME>`; the [workflow format reference](../../crates/whiphand-core/reference/workflow-authoring.md)
lists them.
