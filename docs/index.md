# Whiphand

Whiphand runs **workflows** against a working folder. A workflow is a YAML file of ordered steps:
an LLM CLI (`claude`, `copilot` or `opencode`) with its own model and tool policy, a shell
command, or a stop that asks you. Steps can sit in a **loop** that repeats until a check passes,
so a workflow can plan a feature with one model, then implement, test and review it until the
review comes back clean. Every run keeps its log and the files its steps wrote.

## When to use it

Use Whiphand when you want an AI coding session to follow the same steps every time, instead of
steering it by hand. For example:

- Plan with a strong model in a live chat, then let cheaper headless models build and review.
- Run your tests and linters between AI steps, and send failures straight back to the agent.
- Stop for your sign-off on the diff, and send the work back with comments if it isn't right.
- Build a large feature as stages, each one reviewed and committed before the next, ending in a
  pull request whose CI is watched and fixed.

## The main ideas

- **Workflow:** a YAML file in one of three scopes (project, workspace or global) or anywhere
  on disk. `whiphand init` gives you five starter workflows to use or copy.
- **Step:** an `agent` step runs an LLM CLI, `interactive` (a live terminal chat) or `headless`.
  A `command` step runs a shell line. A `manual` or `approval` step stops and asks you. A `loop`
  repeats its steps until a check passes, and `stages` runs its steps once per plan file.
- **Verdict:** a step with `verdict: true` reports pass or fail (an agent's `VERDICT:` line, a
  command's exit code, your answer) instead of failing the run. Loops watch verdicts.
- **Run:** one execution of a workflow. It has an id, an optional name, a log, a cost, and a
  folder of artifacts (plain markdown and logs). A stopped run can be resumed.
- **Workspace:** the folder you run in. Its runs, worktrees and settings live in its *data dir*,
  inside the folder or in your home folder.

## Three ways to drive it

- **The [CLI](reference/cli.md)** (`whiphand run …`) for scripts and quick runs.
- **The [terminal UI](guides/terminal-ui.md)** (`whiphand` on its own) for terminals, tmux and
  SSH.
- **The [desktop app](guides/desktop-app.md)** for a full view of runs, diffs, reviews and the
  workflow editor, and optionally a browser on your network.

All three use the same engine, so runs, approvals and cancellation behave the same in each.

## Where to go next

- [Getting started](getting-started.md): install, check your setup, and run your first workflow.
- [Starter workflows](guides/starter-workflows.md): what `iterate`, `develop`, `factory`,
  `research` and `author-workflow` do.
- [Writing workflows](guides/writing-workflows.md): steps, loops, verdicts and inputs.
- [Stages](guides/stages.md): build a large feature one reviewed stage at a time.
- [Human steps](guides/human-steps.md): gates, sign-offs and sending work back.
- [Worktrees and workspaces](guides/worktrees.md): runs side by side, and folders of
  repositories.
- [MCP servers and plugins](guides/mcp-and-plugins.md): what each step may use, and secrets.
- [Costs and budgets](guides/costs-and-budgets.md): limits, leaner steps and the cost report.
- [Desktop app](guides/desktop-app.md): runs, reviews and the workflow editor in a window, and
  remote access from a browser.
- [Terminal UI](guides/terminal-ui.md): the same from a terminal, tmux or SSH.
- [Windows](guides/windows.md): what to install and what differs.
- [CLI reference](reference/cli.md): every command and option.
- [Configuration](reference/configuration.md): where Whiphand keeps things, and the settings.
- [Doctor](reference/doctor.md): what `whiphand doctor` checks, and how to extend it.
