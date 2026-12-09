# Desktop app

The desktop app is a window onto the same engine the CLI uses, so workflows, runs and
cancellation behave the same in both. It adds a live view of each run, a terminal for interactive
steps, a full-page review screen for gates, a workflow editor and a file browser. Start it from
your applications menu, or with `whiphand desktop`.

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
retention and automatic run names) and the workspace's **Secrets**, which only ever shows names
(see [MCP servers and plugins](mcp-and-plugins.md)). **Preferences** holds the app's own options
and the global ones, such as the theme, the editor, keyboard shortcuts, the ongoing runs list, how
many runs to keep, and remote access.

## Remote access from a browser

The app can serve the same UI to a browser on another computer on your network, so you can watch a
run, read its logs and diff, answer a gate, or start and cancel work from another room. Turn it on
under **Remote access** in **Preferences**, then open the URL it shows or scan its QR code.

Read this before you turn it on:

- **Anyone with the link can run commands on the host machine.** That is what Whiphand does: it
  starts workflows, types into live sessions and edits workflow YAML, which is the list of
  commands to run. Treat the link as you would an open terminal on that machine.
- **The connection is plain HTTP, with no TLS.** The token and everything the run prints cross
  the network unencrypted. Anyone who can capture your network traffic, such as on shared Wi-Fi
  without client isolation or from a compromised device on the network, gets the token, and with
  it the machine.

Use it on a network you control. It is off until you turn it on.

How it is protected: the app listens on a TCP port (61338 by default). Access needs a 256-bit token
carried in the URL fragment, which is never sent to the server, so it stays out of access logs;
the browser stores it per site. The app also checks the `Host` and `Origin` headers on every
request, which stops a DNS-rebinding attack from a page you visit elsewhere. Rotating the token
disconnects every device using the old link.

The browser UI fits phone screens: navigation moves into a menu, and artifacts and reviews show a
list first, then the item you tap. A phone viewing an interactive session never resizes the host's
terminal; it shows the session at the host's size, follows it when the host's window is
resized, and scrolls sideways. Runs already in progress
replay in full when a browser connects.

A browser has no Files page, since that reads the host's disk directly, and no folder picker:
recent workspaces are one click away, and others are opened by typing their path. Run artifacts
and diffs still work. Secrets can't be reached from a browser.

## Updates

The `.AppImage` and the Windows installer update themselves. The `.deb` can't, so it links you to
the release page instead.

## Troubleshooting

**A blank window under Wayland.** If the window opens with a blank page under Wayland, set
`WEBKIT_DISABLE_COMPOSITING_MODE=1` and `WEBKIT_DISABLE_DMABUF_RENDERER=1` in the environment
before starting the app.

## Next

- [Terminal UI](terminal-ui.md): the same runs from a terminal.
- [Human steps](human-steps.md): what gates ask and how to answer them.
