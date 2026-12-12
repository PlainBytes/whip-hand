# Whiphand

Whiphand runs repeatable workflows for LLM coding CLIs (`claude`, `copilot`, `opencode`) against a
working folder. A workflow is a YAML file of steps: an AI CLI with its own model and tool policy,
a shell command, or a stop to ask you. Steps can repeat in a loop until a check passes. The
typical workflow plans a feature with you, then implements, tests and reviews it until the review
is clean and you sign it off. Every run keeps its log and the files its steps wrote.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/img/desktop-review-dark.png"><img src="docs/img/desktop-review-light.png" alt="Reviewing a diff in the desktop app"></picture>

<table>
<tr>
<td width="33%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/img/desktop-runs-dark.png"><img src="docs/img/desktop-runs-light.png" alt="Runs list"></picture><br><sub><a href="docs/guides/desktop-app.md">Desktop app</a></sub></td>
<td width="33%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/img/desktop-workflow-editor-dark.png"><img src="docs/img/desktop-workflow-editor-light.png" alt="Workflow editor"></picture><br><sub><a href="docs/guides/writing-workflows.md">Writing workflows</a></sub></td>
<td width="33%"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/img/tui-run-detail-dark.png"><img src="docs/img/tui-run-detail-light.png" alt="Run view in the terminal"></picture><br><sub><a href="docs/guides/terminal-ui.md">Terminal UI</a></sub></td>
</tr>
</table>

## Install

Whiphand comes as `whiphand`, the CLI and terminal UI in one file (macOS on Apple silicon,
Linux x86_64 and arm64, Windows x86_64), and as a desktop app (`.deb`, `.AppImage`, Windows installer or a `.dmg` for Apple silicon Macs); the `.deb` and the
Windows installer also install `whiphand`. Get them from the [releases](https://github.com/PlainBytes/whip-hand/releases), or:

```sh
# Linux and macOS: into ~/.local/bin, checked against the release's SHA256SUMS
curl -fsSL https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.sh | sh
```

```powershell
# Windows: into %LOCALAPPDATA%\Programs\whiphand, added to your PATH
irm https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.ps1 | iex
```

You also need at least one of `claude`, `copilot` or `opencode` on your PATH, logged in; the
starter workflows use `claude`. See
[Getting started](docs/getting-started.md) for the `.deb` package, winget, first launch on macOS and other options.

## Use

```sh
whiphand doctor                                    # check the AI CLIs and tools it needs
whiphand init                                      # set up this folder and its starter workflows
whiphand run iterate --dry-run --input feature=x   # print every command, spend nothing
whiphand run iterate --input feature="add a health endpoint"
whiphand                                           # follow and drive runs in the terminal UI
whiphand desktop                                   # or in the desktop app
```

`whiphand init` gives you five starter workflows:

- `iterate`: plan with you, then implement, check and review in a loop until you approve, and
  commit on your current branch.
- `develop`: a larger feature on its own branch and worktree, built and committed one reviewed
  stage at a time, then pushed.
- `factory`: `develop` taken to a GitHub pull request, with CI watched and fixed.
- `research`: a question answered in a report where every claim has a source.
- `author-workflow`: a new workflow designed with an AI session, validated and saved.

What it does:

- Runs interactive steps in a live terminal session, and headless steps on their own.
- Runs your tests and checks between AI steps, and sends failures back to the agent.
- Stops at gates for your sign-off, with the diff, and sends the work back with your comments.
- Runs each feature in its own git worktree, so several can run at once.
- Limits each step's tools, MCP servers and plugins, and each step's or run's spend.
- Keeps every run's artifacts as plain files, and resumes a stopped run where it left off.

What it doesn't do: run steps in parallel, merge a run's branch for you, or talk to models
directly. It drives the AI CLIs you already have.

## Docs

- [Getting started](docs/getting-started.md)
- [Starter workflows](docs/guides/starter-workflows.md)
- [Writing workflows](docs/guides/writing-workflows.md), and the
  [workflow format reference](crates/whiphand-core/reference/workflow-authoring.md)
- [Stages](docs/guides/stages.md) and [human steps](docs/guides/human-steps.md)
- [Worktrees and workspaces](docs/guides/worktrees.md)
- [MCP servers and plugins](docs/guides/mcp-and-plugins.md)
- [Costs and budgets](docs/guides/costs-and-budgets.md)
- [Desktop app](docs/guides/desktop-app.md) and [terminal UI](docs/guides/terminal-ui.md)
- [Windows](docs/guides/windows.md)
- [CLI reference](docs/reference/cli.md), [configuration](docs/reference/configuration.md) and
  [doctor](docs/reference/doctor.md)

To build Whiphand or change it, see [CONTRIBUTING.md](CONTRIBUTING.md); for how it works inside,
[docs/design.md](docs/design.md). To report a security problem, see [SECURITY.md](SECURITY.md).

## License

MIT. See [LICENSE](LICENSE).
