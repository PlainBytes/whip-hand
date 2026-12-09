# MCP servers and plugins

An agent step normally gets whatever MCP servers and plugins its runner has configured. That
costs tokens on every spawn, and gives a step tools it may not need. `mcp:` and `plugins:` narrow
it, for the whole workflow and per step. `iterate`, `develop` and `factory` give their headless
steps none at all.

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

## The rules

- **Fields.** `mcp` takes `servers` (workflow level only) and at most one of `allow` or `deny`,
  each a list of names. `plugins` takes at most one of `allow` or `deny`. Both together, and any
  unknown key, are errors.
- **Server definitions.** Either stdio, with `command` (required), `args` and `env`, or remote,
  with `type: http` or `sse`, `url` (required) and `headers`. Names use letters, digits, `-` and
  `_`.
- **A step's setting replaces the workflow's whole setting.** With neither set, nothing is
  restricted.
- **`allow` is exact, `deny` subtracts.** `allow: [a, b]` leaves exactly `a` and `b`, and
  `allow: []` leaves none. `deny: [a]` leaves everything except `a`; `deny: []` does nothing.
- **Workflow servers are off unless allowed.** A server in `mcp.servers` reaches a step only when
  that step's resolved `allow` names it.
- **Other names must exist in the runner's own config.** An allowed name that is neither defined
  by the workflow nor configured fails the step before it starts, naming it, so a typo never
  quietly gives a step fewer servers than you meant.
- **Names are the runner's own.** On Claude, a plugin's server is `plugin:<plugin>:<server>`, for
  example `plugin:playwright:playwright`, and a connector is named as `claude mcp list` shows it,
  for example `claude.ai Gmail`.
- **Headless Claude and Copilot steps may call what they allow.** Nobody is there to answer a
  permission prompt, so an allowed server's tools are pre-approved, including tools that change
  things outside the repository. `writes: false` doesn't limit them. Interactive steps still
  prompt. Under a `deny`, or with no restriction, a headless step can call only what the runner's
  own settings already permit; a Copilot step with `writes: true` already allows every tool.

## Changing them for one run

`--mcp` and `--plugins` override the workflow for one run without editing it, and are kept when
the run is resumed:

```sh
whiphand run iterate --input feature=x --mcp execute=allow:playwright
whiphand run --resume 20260907-141233-a3f1 --plugins none
```

The value is `[STEP=]SPEC`: without `STEP=` it applies to the workflow, with it to one agent step.
`SPEC` is `all` (no restriction), `inherit` (steps only: use the workflow's), `none`,
`allow:a,b` or `deny:a,b`. Both options repeat.

- A workflow-level override doesn't change a step that sets its own: `iterate`'s `plan` step has
  its own setting, so `--plugins none` leaves it alone. Use `--plugins plan=none` for that step.
- An `allow` can turn on a server the workflow defines but doesn't allow.

The desktop's New Run dialog has the same under Advanced, and a run's page offers "Resume with
different MCP servers and plugins". The terminal UI has no equivalent.

## Keeping credentials out of workflows

In a workflow server's `env`, `headers`, `url` or `args`, `${NAME}` stands for a value kept
elsewhere, and `${NAME:-default}` gives a fallback. `$${` is a literal `${`.

Just before each spawn, a run fills references in from the workspace's secrets, then the
environment, then the default. Only servers a step uses need values; a missing one fails that step
before it starts, naming the step, server and variable. Add the value and `--resume`. The workflow
file and the run's snapshot keep the reference, and the value goes only into the step's private
config, which is deleted when the step ends.

**The workspace's secrets** are managed in the desktop app under Settings, Secrets, which only
ever shows names; a browser using remote access can't reach them. They live in
`~/.whiphand/<basename>-<hash6>/secrets.yaml`, outside the repository whichever storage the
workspace uses, and terminal runs read the same file. Without the desktop app, edit that file
(`path:` names the workspace, and `secrets:` maps names to quoted values) or use environment
variables.

- The file is not encrypted. It is readable only by your user on POSIX; on Windows it relies on
  your home folder's permissions. It keeps secrets out of repositories and logs, but an agent
  running as you could read it.
- Removing a workspace from the desktop's Workspaces list leaves its secrets file in place.
- A literal value still works. A name such as `API_KEY` or `Authorization` with a literal value
  gets a warning, because the value stays in the workflow file and in every run's snapshot.
  Snapshots are readable only by their owner on POSIX, but aren't redacted: resume needs the real
  definition.

## What each runner enforces

| Runner | MCP `allow` and `deny` | Plugins `allow` and `deny` |
| --- | --- | --- |
| claude | Full. `allow`: a per-step strict MCP config holds exactly the allowed servers, so plugin servers and claude.ai connectors are off unless named. A connector can't be allowed (Whiphand can't read its definition, so the step fails). `deny`: the named servers' tools are blocked, but the servers still start. | Full. An `allow` needs the plugin list to be readable, or the step fails. |
| copilot | Other servers are switched off and allowed workflow servers added; a read-only headless step pre-approves the allowed servers' tools. | Not enforceable: copilot can't switch an installed plugin off per session. |
| opencode | Allowed workflow servers added, every other configured server disabled for the step. | Not enforceable: opencode can't switch a configured plugin off per session. |

What a runner can't enforce is reported, not hidden: the step still runs, and the run log shows
"Agent restriction not enforceable for this runner", naming what was not applied. That happens
for a `plugins:` restriction on copilot or opencode, and for an MCP `allow` on copilot or opencode
when the runner's configured servers couldn't all be read. On Claude, an `allow` naming a server
from the runner's own config fails the step instead if that config can't be read in full. A
`deny` never fails this way. Claude's built-in plugins aren't in the list Whiphand reads, so they
stay on under `plugins: { allow: [] }`. Whiphand's own hooks, which tell it when a session is
waiting for you, are never restricted.

Finding the configured servers never starts one: Whiphand reads the runners' config files rather
than asking them to connect.

## Next

- [Writing workflows](writing-workflows.md): the other agent step fields, such as `tools:`.
- [Costs and budgets](costs-and-budgets.md): what leaner steps save.
