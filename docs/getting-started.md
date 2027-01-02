# Getting started

This page installs Whiphand, checks your machine, sets up a folder and runs a first workflow.

## Install

Whiphand comes in two shapes, from the same
[releases](https://github.com/PlainBytes/whip-hand/releases):

- **`whiphand`**: the CLI and the terminal UI in one file, for terminals, tmux and SSH. Linux
  x86_64 and aarch64 (static, so any distribution), macOS on Apple silicon, and Windows x86_64.
  On an Intel Mac, build from source.
- **The desktop app** (`whiphand-desktop`): a `.deb`, an `.AppImage`, a Windows installer or a
  macOS `.dmg` (Apple silicon only). The `.deb` and the Windows installer also install `whiphand`,
  so installing the app gets you both. The macOS app carries `whiphand` too, but doesn't put it on
  your PATH; see [The desktop app on macOS](#the-desktop-app-on-macos).

```sh
# Linux and macOS: the binary into ~/.local/bin, checked against the release's SHA256SUMS
curl -fsSL https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.sh | sh

# Linux, as a package (conflicts with the desktop .deb, which carries the same /usr/bin/whiphand)
sudo apt install ./whiphand-cli_<version>_arm64.deb    # or _amd64
```

```powershell
# Windows: into %LOCALAPPDATA%\Programs\whiphand, added to your PATH
irm https://raw.githubusercontent.com/PlainBytes/whip-hand/main/scripts/install/install.ps1 | iex
winget install PlainBytes.Whiphand    # once its first version is accepted into winget-pkgs
```

`WHIPHAND_VERSION=0.5.1` picks a release for either script, and `WHIPHAND_INSTALL_DIR` the folder.
You can also download `whiphand-linux-x86_64`, `whiphand-linux-aarch64`, `whiphand-macos-aarch64`
or `whiphand-windows-x86_64.exe` from the release yourself and check it against `SHA256SUMS`.

The macOS binary is ad-hoc signed, not notarized. The install script's download isn't
quarantined, so it runs as is. A binary downloaded in a browser is quarantined by macOS: remove
that with `xattr -d com.apple.quarantine whiphand`.

The Windows downloads are not code-signed yet, so Windows SmartScreen shows "Windows protected
your PC" on first run, and antivirus software may flag them.

To update later, use the same route you installed with. A copy from the install scripts updates
itself: `whiphand update` downloads the latest release, checks it against the release's
`SHA256SUMS` and swaps it in (`whiphand update --check` only says whether one is out). For the
`.deb`, download the new `whiphand-cli_<version>_<arch>.deb` from the latest release and run
`sudo apt install ./whiphand-cli_<version>_<arch>.deb`. With winget, run
`winget upgrade PlainBytes.Whiphand`. The `.AppImage`, the Windows installer and the macOS app
update themselves, along with the `whiphand` they carry; the desktop `.deb` links you to the
release page instead. A source build is updated by pulling and rebuilding:
`cargo install --path crates/whiphand-cli`. For any copy it can't replace, `whiphand update` makes
no change and prints the right command instead. The CLI also mentions a new release at most once a
day; see [Update check](reference/configuration.md#update-check) to turn that off.

### The desktop app on macOS

The `.dmg` holds `Whiphand.app`, built for Apple silicon. Like the CLI, it is ad-hoc signed, not
notarized by Apple.

Open the `.dmg` and drag Whiphand to Applications. Run it from there, not from the mounted `.dmg`
or from Downloads: the app updates itself only where it can replace its own files. The `.dmg` is
read-only, and macOS runs a quarantined app in Downloads from a read-only copy.

Because the app isn't notarized, macOS blocks the first open of a copy downloaded in a browser.
Do one of these once:

- Remove the quarantine flag in a terminal:

  ```sh
  xattr -dr com.apple.quarantine /Applications/Whiphand.app
  ```

  (or `~/Applications/Whiphand.app`, if you put it there).

- Or open the app and click **Done** on the warning. Then go to **System Settings → Privacy &
  Security**, click **Open Anyway** next to the message about Whiphand, and confirm with your
  password or Touch ID.

Since macOS 15 (Sequoia), Control-click → **Open** no longer gets past this prompt.

The app updates itself in place. Because the ad-hoc signature changes with each version, macOS
may ask again for access to folders such as Desktop or Documents after an update.

The app carries the CLI at `Whiphand.app/Contents/MacOS/whiphand`. To use that copy in a
terminal, link it into a folder on your PATH:

```sh
mkdir -p ~/.local/bin
ln -s /Applications/Whiphand.app/Contents/MacOS/whiphand ~/.local/bin/whiphand
# once, if ~/.local/bin isn't on your PATH yet (zsh, the macOS default shell):
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zprofile
# or system-wide, in a folder already on PATH:
sudo mkdir -p /usr/local/bin && sudo ln -s /Applications/Whiphand.app/Contents/MacOS/whiphand /usr/local/bin/whiphand
```

After editing `~/.zprofile`, open a new terminal. The link follows the app's updates. Or install the CLI on its own with the install script above;
it goes to the same `~/.local/bin/whiphand`, so use one or the other.

The app reads PATH from your login shell when it starts, so it finds agents installed through
Homebrew, npm and the like even when you open it from the Dock or Finder. It waits up to 5 seconds
for the shell; if the shell takes longer, or is csh or tcsh, the app keeps macOS's minimal PATH.
If the Doctor page doesn't find an agent, a slow shell startup is the likely cause. Check what your
login shell's PATH holds, and how long it takes, with `time zsh -ilc 'echo $PATH'`, and fix it in
your shell's startup files.

To build from source, see [CONTRIBUTING.md](../CONTRIBUTING.md#building-from-source).

## Check your setup

You need at least one of `claude`, `copilot` or `opencode` on your PATH, logged in. The starter
workflows pick their models through [actors](reference/configuration.md#actors), which are
`claude` out of the box; to run them with `copilot` or `opencode`, change the actors' runner and
model (see [Switch an actor everywhere](guides/starter-workflows.md#switch-an-actor-everywhere)).
Command steps also need a POSIX shell; on Windows that is the one that comes with Git for Windows.

```sh
whiphand doctor
```

Doctor lists the AI CLIs and support tools it finds, with a note under any that is installed but
not logged in. See [Doctor](reference/doctor.md) for what each mark and note means.

## Set up a folder

```sh
cd ~/src/my-project
whiphand init
```

`init` asks two questions:

- **Where to keep data** (runs, worktrees, settings): in the folder (`local`, under
  `.whiphand/`) or in your home folder (`user`, under `~/.whiphand/`), which keeps the repository
  free of Whiphand files.
- **Where to put the starter workflows:** in this workspace (`local`: its project scope, or its
  private workspace scope with user storage) or in the global workflows folder shared by every
  workspace (`global`).

The terminal UI and the desktop app ask the same questions when you open a new folder.

`whiphand init --storage user --workflows global` answers both up front. See
[Configuration](reference/configuration.md) for the details.

The starter workflows are:

- `iterate`: plan once with you, then implement and review in a loop until you approve, and
  commit on the branch you are on.
- `develop`: a larger feature on its own branch and worktree, built, reviewed and committed one
  stage at a time, then pushed.
- `factory`: `develop` taken to a GitHub pull request, with CI watched and fixed.
- `research`: a question investigated and answered in a report with sources, no code changes.
- `author-workflow`: a new workflow designed with an AI session, validated and saved.

## Run a workflow

Preview what a run would do first. `--dry-run` prints every command line and spends nothing:

```sh
whiphand run iterate --dry-run --input feature="add a health endpoint"
```

Then run it:

```sh
whiphand run iterate --input feature="add a health endpoint"
```

`iterate` also takes `test_command` (default `npm test`, blank to skip) and `lint_command`, for
example `--input test_command="cargo test"`.

It opens a live chat with the planning model (the `planner` actor's). Agree a plan, then type `/exit` to end the
session. The headless steps implement, check and review it, and the run stops at a sign-off
where you approve, or request changes with comments for another round. On approval it commits
the work on your current branch. `whiphand run --resume <run id>` continues a stopped run.

The run's files are in `<data dir>/runs/<run id>/`: the plan, the reports, the logs, and
`run.json` with every step's status and cost.

To follow runs in the [terminal UI](guides/terminal-ui.md) instead, run `whiphand` on its own. To
use the [desktop app](guides/desktop-app.md), run `whiphand desktop`.

## Next

- [Starter workflows](guides/starter-workflows.md): what each starter workflow does.
- [Writing workflows](guides/writing-workflows.md): change them or write your own.
- [CLI reference](reference/cli.md): every command and option.
- [Configuration](reference/configuration.md): scopes, storage and settings.
