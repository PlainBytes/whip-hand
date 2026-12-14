# Terminal UI

The terminal UI follows and drives runs from a terminal, tmux or an SSH session, with the keyboard
only. It runs the same engine as the desktop app, so runs, sessions and approvals behave the same
in both, and the two can be open on one workspace at once.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../img/tui-runs-dark.png">
  <img alt="The runs list in the terminal UI" src="../img/tui-runs-light.png">
</picture>

## Starting it

```sh
whiphand                    # in a terminal: the terminal UI on the current folder
whiphand tui -C ~/src/shop  # on another workspace
```

It opens `-C`, else the current folder if it has a `.whiphand/`, else a list of recent workspaces,
where `a` opens another folder by its path and `p` pins one. Plain `whiphand` opens it only when
both its input and output are a terminal; from a script or a pipe it prints the usage.

Press `?` on any screen to list its keys. [Terminal UI keys](../reference/terminal-ui-keys.md) lists
every screen's keys on one page.

## Runs

- **The runs list.** `/` filters it, and `o` shows what is running in every recent workspace.
- **A run.** Its step tree sits beside its log, costs, events, artifacts and diff, on tabs `1` to
  `5`. Enter on a step filters the log to that step. Agent steps, stages and the run show what
  they spent in USD; the Costs tab breaks it down into turns, tokens by kind, premium requests,
  models and steps.
- **Actions.** `n` starts a run from a form built from the workflow's inputs. `c` cancels, `r`
  resumes, `R` renames, `L` locks and `x` deletes.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../img/tui-run-detail-dark.png">
  <img alt="A run in the terminal UI" src="../img/tui-run-detail-light.png">
</picture>

## Interactive steps

`t`, or Enter on the step, hands the terminal to the step's session. The session's terminal is
passed straight through, so the AI CLI looks as it does in a plain terminal.

- `Ctrl-]` comes back to the terminal UI, and the session keeps going.
- `Ctrl-] e` asks the session to end.
- `Ctrl-] Ctrl-]` sends a literal `Ctrl-]`.

The detach key, and whether a run started here attaches by itself, are in Settings.

## Gates and manual steps

`m` opens the step waiting on you: its instructions, artifacts, the run's diff, a note (`i`) and
per-file comments. `a` continues, `b` sends the work back, and `X` aborts. See
[Human steps](human-steps.md).

## Workflows and settings

- `g f` lists workflows. `e` edits one in `$VISUAL` or `$EDITOR`, and only a draft that validates
  is saved.
- `g s` holds the workspace and global config, run retention and pruning, the terminal UI's own
  preferences and each runner's models.

## Handing off to other tools

`o` opens an artifact in `$PAGER`, `e` edits it in `$EDITOR`, and `D` runs `git diff` in the run's
worktree.

## Runs started elsewhere

A run another Whiphand process is driving, such as the desktop app or the CLI, shows as
*foreign*. You can follow it, and the process that started it answers its questions and cancels
it.

Quitting always asks first. With runs in progress, it warns that they will be cancelled; you can
resume them later. A closed terminal or a `kill` stops them the same way, after the terminal is
put back.

## Over SSH

To work on another machine, SSH in and run `whiphand` there. Inside tmux, the session survives a
dropped connection:

```sh
ssh host
tmux new -A -s whiphand whiphand
```

To open a workspace other than the current folder, run `whiphand tui -C <dir>` instead:
`tmux new -A -s whiphand whiphand tui -C <dir>`.

`tmux new -A` attaches to the `whiphand` session if it exists and creates it if not. Runs go on
while you are away, and the same command brings you back to them.

## Notifications and colour

- The terminal rings and sets its title when a run needs you or ends, through tmux too.
  `WHIPHAND_TUI_NOTIFY=off` turns that off, and `WHIPHAND_TUI_NOTIFY=bell` keeps only the bell.
- `NO_COLOR` turns colour off. Colours are reduced to 256 or 16 unless `COLORTERM` says the
  terminal shows 24-bit colour.
- While the terminal UI owns the screen, diagnostics go to `tui.log` beside the app state; Settings
  shows the path.

The file browser and an embedded terminal pane are only in the
[desktop app](desktop-app.md).

## Next

- [Desktop app](desktop-app.md): the same runs in a window.
- [Terminal UI keys](../reference/terminal-ui-keys.md): every key, screen by screen.
- [CLI reference](../reference/cli.md): the commands behind it.
