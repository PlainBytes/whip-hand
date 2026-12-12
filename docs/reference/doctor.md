# Doctor

`whiphand doctor` checks that this machine has what Whiphand needs: the AI CLIs, logged in,
and the tools that help agents work. Run it after installing, and whenever a step fails to start.
It reports in two groups, and the desktop app's Doctor page shows the same data, so the two never
disagree.

```text
AI harnesses
✔ claude 2.1.263
  · not logged in — run `claude` and use /login
✔ copilot 1.0.83
✔ opencode 2.0.32

Support tools
✔ git 2.53.0
✔ node 24.16.0
○ fd not installed
```

`✔` installed · `✘` missing and required · `○` missing but optional. The harness group lists
exactly the registered runners, so any harness in it can be a workflow's `runner:`; `doctor.yaml`
may override a harness entry but not add one. The support group also lists tools that make agents
more effective (`gh`, `ast-grep`, `yq`, `uv`, `ctags`, `scc`); all of them are optional, so a machine
without them shows `○`, never `✘`. A tool found under another name (`fdfind` for `fd`, say) gets
a "found as" note.

The support group also has rows about the machine rather than a binary:

- **posix-shell**: the shell command steps run through (`/bin/sh`, or Git for Windows' `sh.exe`).
  Without one it is `✘`, and command steps refuse to run.
- **git launcher** (Windows): shown when `git` resolves to a `.cmd` wrapper, which can't be
  launched directly; the write-guard and the diff need a real `git.exe`.

## Login notes

An installed tool that has no login gets a note under its row, with the fix. The row stays `✔`
(the binary is there); the note is what will fail the first step:

| Tool | Note | Counts as logged in |
|---|---|---|
| claude | ``not logged in — run `claude` and use /login`` | `~/.claude/.credentials.json` (or under `CLAUDE_CONFIG_DIR`), `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, Bedrock/Vertex/Foundry, or an `apiKeyHelper` / key in `~/.claude/settings.json`. Not checked on macOS (the login is in the Keychain). |
| copilot | ``not logged in — run `copilot login` `` | `COPILOT_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`; `COPILOT_PROVIDER_BASE_URL` (bring your own key); or a login recorded in `~/.copilot/config.json` |
| opencode | ``no provider credentials — only opencode's free models will work; run `opencode auth login` `` | a credential in `auth.json` under `$XDG_DATA_HOME/opencode`, or a provider key `opencode auth list` finds in the environment |
| gh | ``not logged in — run `gh auth login` `` | `gh auth token --hostname github.com` finds a token (keyring, `hosts.yml` or `GH_TOKEN`) |

These checks are local: nothing is sent to a server and no token is read into the output, so an
offline machine is not reported as logged out. A note appears only when doctor is sure — a timeout, an
unreadable file or an answer it does not recognise gives no note, so a missing note is not proof of a login.

## Other notes

Two more notes cover an install that is present but not doing its job:

- **rtk hook** — when claude and rtk are both installed and neither `~/.claude/settings.json` nor
  `settings.local.json` (under `CLAUDE_CONFIG_DIR` if set) has a hook whose command invokes `rtk`, the rtk row says
  ``rtk is installed but no Claude Code hook calls it — run `rtk init -g` to set it up``. A settings file that
  cannot be read or parsed gives no note; project-level settings are not consulted.
- **Minimum version** — a harness older than the oldest version whiphand's adapter was verified against (claude
  2.1.260, copilot 1.0.83, opencode 2.0.30) gets ``older than <version>, the oldest version whiphand is tested with
  — update it``. A version doctor cannot read as plain numbers gets no note.

## Checks on the working folder

Run inside a project (or with `-C <dir>`; the desktop passes the open workspace), doctor also checks
that folder and adds a row only when something is wrong with it: git refusing the repository
(`detected dubious ownership` — the row carries the `git config --global --add safe.directory …` fix,
and steps that need the write-guard fail until it is applied) and, on Windows, a path too long to leave
headroom under the 260-character limit (open it through `subst` instead).

## Whiphand

The CLI's doctor ends with a section about this copy of Whiphand: its version, how it was
installed and where, and the [update check](configuration.md#update-check). The desktop app's
Doctor page doesn't show it.

```text
Whiphand
  version 0.22.0
  installed as standalone: /home/you/.local/bin/whiphand
  updates: up to date (checked 2026-12-11)
```

`installed as` is one of `standalone` (the install scripts, or a binary you placed yourself),
`whiphand-cli .deb`, `winget`, `desktop app` or `source build`. See [update](cli.md#update) for
how each kind is updated. The path is `(path unknown)` when the binary can't be found.

`updates` is read from `update-check.json` alone. Doctor never makes the lookup itself, so it
works offline. It is one of:

| Status | Meaning |
|---|---|
| `no check yet` | The check is on but hasn't run. |
| `up to date (checked <date>)` | The last answer was no newer than this version. The date is UTC. |
| `a newer release <version> is out. <how to update>` | The last answer was newer. The second sentence depends on the install kind. |
| `no answer yet (last tried <date>)` | No lookup has been answered yet: each one failed, or its command ended first. |
| `update check off (<reason>)` | The check is off for every command. |

The reason the check is off is one of:

- `CI is set`
- `WHIPHAND_NO_UPDATE_CHECK is set`
- `DO_NOT_TRACK is set`
- `no home folder`: there is nowhere to keep `update-check.json`.
- `turned off by, or could not read, <path>`: `updates.yaml` says `check: false`, or can't be read.
- `source build`

Doctor leaves out the conditions that depend on how a command is run, such as piped output or
`--json`. So `no check yet` can stay while you only run commands that never check.

## Adding your own tools

Doctor's built-in table lives in `crates/whiphand-core/src/doctor/tools.rs`. To extend it on your
own machine, hand-write `doctor.yaml` beside your global `config.yaml`: `~/.whiphand/doctor.yaml`
on every platform, or under `WHIPHAND_CONFIG_HOME` when that is set. A `doctor.yaml` left in the
old config folder is not copied over; move it by hand.

```yaml
tools:
  - id: bun                # a new id is appended to its group
    label: Bun
    group: support         # 'harness' or 'support'
    argv: [bun, --version]
    url: https://bun.sh

  - id: rtk                # an existing id REPLACES that built-in, in place
    label: rtk
    group: support
    argv: [rtk, --version]
    version_pattern: 'v?(\d+\.\d+\.\d+)'   # capture group 1 is the version
    optional: false        # missing is then an error, not a shrug
    aliases: [rtk-bin]     # other binary names to try, in order

hide: [fd, jq]     # drop built-ins you do not care about
```

Every key is validated and unknown ones are rejected, so a typo tells you rather than
silently doing nothing. Overriding a support tool replaces its whole row. Overriding a
harness (`claude`, `copilot`, `opencode`) changes only its label, url and `optional`: its
detection always goes through its adapter, which is where its setup advice (login notes,
opencode's PATH note) comes from.

It is a **separate file from `config.yaml` on purpose**: `config.yaml` is rewritten
wholesale whenever settings are saved, so anything unrecognized in it would be lost.
Nothing writes `doctor.yaml`.
