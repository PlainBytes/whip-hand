# Terminal UI keys

Every key of the [terminal UI](../guides/terminal-ui.md), screen by screen. `?` shows the
same list for the screen you are on.

Where a screen gives a key listed under *Everywhere* a meaning of its own, the screen's meaning
takes precedence. `g` waits for a second key that names the screen to go to.

## Keys by screen

<!-- BEGIN GENERATED: the keymap. WHIPHAND_UPDATE_TUI_KEYS=1 cargo test -p whiphand-tui --test keys_doc -->

### Everywhere

| Key | What it does |
|---|---|
| `?` | list the keys of the screen you are on |
| `q`, `Esc` | back; quit from the first screen |
| `Q` | quit |
| `Ctrl-c` | cancel the run in focus, else quit |
| `g` | go to a screen (then w, r, f, d or s) |
| `j`, `↓` | down |
| `k`, `↑` | up |
| `PgDn`, `Ctrl-d` | page down |
| `PgUp`, `Ctrl-u` | page up |
| `Home` | top |
| `G`, `End` | bottom; the log follows again |
| `Enter` | open |

### Go to (after g)

| Key | What it does |
|---|---|
| `g w` | workspaces |
| `g r` | runs |
| `g f` | workflows |
| `g d` | doctor |
| `g s` | settings |

### Workspaces

| Key | What it does |
|---|---|
| `p` | pin or unpin |
| `a` | open a folder by its path |

### Runs

| Key | What it does |
|---|---|
| `/` | filter |
| `n` | new run |
| `m` | answer the step waiting on you |
| `o` | ongoing runs in every workspace |
| `c` | cancel the run |
| `r` | resume the run |
| `R` | rename the run |
| `L` | lock or unlock the run |
| `x` | delete the run |

### Run detail

| Key | What it does |
|---|---|
| `Tab` | switch pane |
| `1` | log |
| `2` | costs |
| `3` | events |
| `4` | artifacts |
| `5` | diff |
| `h`, `←` | collapse |
| `l`, `→` | expand |
| `f` | errors only |
| `A` | every step's rows |
| `o` | open the artifact in $PAGER |
| `D` | git diff in a terminal |
| `Ctrl-r` | reload the diff |
| `c` | cancel the run |
| `r` | resume the run |
| `R` | rename the run |
| `L` | lock or unlock the run |
| `x` | delete the run |
| `t` | attach to the interactive session (see Settings for the detach key) |
| `e` | edit the artifact in $EDITOR |
| `w` | new run in this run's worktree |
| `E` | end the interactive session |
| `m` | answer the step waiting on you |

### Manual or approval step

| Key | What it does |
|---|---|
| `a` | continue / approve |
| `b` | send back (retry) with the note and comments |
| `X` | abort the run |
| `i` | write the note (Ctrl-e: $EDITOR) |
| `e` | edit the open artifact in $EDITOR |
| `o` | open the artifact in $PAGER |

### New run

| Key | What it does |
|---|---|
| `s` | start the run |

### Workflows

| Key | What it does |
|---|---|
| `r` | run it |
| `e` | edit in $EDITOR; checked before it is saved |
| `n` | new workflow in this repo |
| `w` | new workflow for this workspace, kept in your user folder |
| `N` | new global workflow |
| `c` | clone |
| `x` | delete |
| `o` | show the file in $PAGER |
| `i` | set up this workspace (asks where) |
| `Ctrl-r` | reload |

### Settings

| Key | What it does |
|---|---|
| `Tab` | next pane |
| `u` | use the global value here |
| `P` | delete runs beyond the maximum now |
| `Ctrl-r` | reload; models are asked again |

### Doctor

| Key | What it does |
|---|---|
| `r` | check again |

<!-- END GENERATED -->
