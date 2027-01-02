# Desktop app

The desktop app is a window onto the same engine the CLI uses, so workflows, runs and
cancellation behave the same in both. It adds a live view of each run, a terminal for interactive
steps, a full-page review screen for gates, a workflow editor and a file browser. Start it from
your applications menu (on macOS, the Applications folder, Launchpad or Spotlight), or with
`whiphand desktop`. On macOS, see
[The desktop app on macOS](../getting-started.md#the-desktop-app-on-macos) for the first launch.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../img/desktop-runs-dark.png">
  <img alt="The runs list in the desktop app" src="../img/desktop-runs-light.png">
</picture>

## Finding your way

The sidebar has a workspace switcher on top, then the pages for the open workspace (Runs,
Workflows, Files, Settings), then the pages that aren't about one workspace (Activity, Doctor,
Preferences).

- **Activity** lists runs across every recent workspace. Pin workspaces you use often, and switch
  between them with Ctrl+K (Cmd+K on macOS).
- **Ongoing runs**, above Activity, lists live runs, running or waiting on you, with a status;
  runs waiting on you sort first. It shows up to five, with a link to the rest, and can be turned
  off in Preferences.

## Running a workflow

**New run** builds a form from the workflow's inputs. It also has:

- **Attachments**: pick, drop or paste files and images to hand to steps that read
  `attachments`.
- **Run in a separate worktree**: run in a new git worktree, or not, whatever the workflow says.
  See [Worktrees and workspaces](worktrees.md).
- **Work directory**: in a folder of repositories, the repository to work in.
- **Advanced**: the maximum cost in USD, the maximum loop iterations, and the MCP servers and
  plugins steps may use.
- **Approve gates automatically**: answer gates with their default, as `--yes` does. A gate with
  `default: ask` still waits for you.

The run page shows the steps, the live log, the costs, the artifacts and the diff. An interactive
step opens its session in a terminal in the app; **End session** ends it. In that terminal,
Shift+Enter or Alt+Enter adds a new line, and Enter sends.

The run page's header resumes, renames, locks and deletes the run. Resume's menu also resumes with
a fresh session, more iterations, more budget, or different MCP servers and plugins; a run a
budget stopped asks for more budget.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../img/desktop-run-detail-dark.png">
  <img alt="A run's page in the desktop app" src="../img/desktop-run-detail-light.png">
</picture>

## Reviewing at a gate

When a run stops at a gate, the decision takes the whole page: a list on the left of what to
review, the changes file by file and side by side when the step shows the diff, and each of the
step's inputs in full. The choices sit along the bottom. With `capture: review` on a gate inside a loop, you
can leave a comment on any file, and **Request changes** sends them back for another round. You can step back
to the run page and return without losing what you typed. See [Human steps](human-steps.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../img/desktop-review-dark.png">
  <img alt="Reviewing a diff at a gate" src="../img/desktop-review-light.png">
</picture>

## Editing workflows

The **Workflows** page lists the workflows in every scope, and opens each in an editor.

- **Design with AI** opens **New run** on `author-workflow`, with its `goal`, `name` and `scope` to
  fill in.
- **Edit with AI**, in a workflow's editor, attaches that workflow's saved file and fills in its
  `name` and `scope`, leaving only "What should change?". Save your changes first.
- If no scope has `author-workflow`, either action first offers to add it. Once the run's `save`
  step has succeeded, its page shows **Open in editor**.
- **Restore built-in workflows** brings back the starter workflows.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../img/desktop-workflow-editor-dark.png">
  <img alt="The workflow editor" src="../img/desktop-workflow-editor-light.png">
</picture>

## Files

The **Files** page is a tree of the open workspace, with a rendered markdown preview and editing
in place. The app can only read folders you opened, picked in a folder dialog or dropped on the
window.

## Settings

**Settings** holds the workspace's config (the default runner, what happens on findings, run
retention, automatic run names and actor overrides) and the workspace's **Secrets**, which only
ever shows names (see [MCP servers and plugins](mcp-and-plugins.md)). **Preferences** holds the
app's own options and the global ones, in two tabs: **Settings** holds the theme, the editor, the
ongoing runs list, how many runs to keep and the global actors, and **Shortcuts** holds the
keyboard shortcuts.

### Actors

An [actor](../reference/configuration.md#actors) is a named runner, model and effort that
workflow steps share, so changing it in one place switches every step that names it. Both pages
list one row per actor. Changing an actor's runner clears its model and effort. A new actor's
name takes letters, numbers, `-` and `_`.

- **Preferences** edits the global actors, with or without a workspace open, and saves each change
  as you make it (a typed model once you press Enter or leave the field). **Reset to default**
  takes your change to a built-in actor back out of the global config; **Remove** deletes a custom
  one.
- **Settings** overrides actors for the open workspace, and saves them with **Save**. Each actor
  reads **Inherited from global** until the workspace sets it. **Reset to inherited** drops the
  override, and an actor that only this workspace has offers **Remove**.

## From another computer

The app has no network listener. To work on a machine you are not sitting at, SSH to it and run
the [terminal UI](terminal-ui.md#over-ssh), `whiphand` or `whiphand tui -C <path>`, inside tmux so
it survives a dropped connection:

```sh
ssh host
tmux new -A -s whiphand whiphand
```

An earlier version could serve the app to a browser. A `remote-access.json` left beside the app
state by that version is ignored and can be deleted. The app state is the `whiphand` folder under
`$XDG_DATA_HOME` (or `~/.local/share`) on Linux, `%APPDATA%` on Windows and
`~/Library/Application Support` on macOS.

## Updates

The `.AppImage` and the Windows installer update themselves. The `.deb` can't, so it links you to
the release page instead.

The macOS app updates itself in place when it runs from Applications, not from the mounted `.dmg`
or from Downloads: the `.dmg` is read-only, and macOS runs a quarantined app in Downloads from a
read-only copy. After an update, macOS may ask again for access to folders such as Desktop or
Documents. See [The desktop app on macOS](../getting-started.md#the-desktop-app-on-macos).

## Troubleshooting

**A blank window under Wayland.** If the window opens with a blank page under Wayland, set
`WEBKIT_DISABLE_COMPOSITING_MODE=1` and `WEBKIT_DISABLE_DMABUF_RENDERER=1` in the environment
before starting the app.

## Next

- [Terminal UI](terminal-ui.md): the same runs from a terminal.
- [Human steps](human-steps.md): what gates ask and how to answer them.
