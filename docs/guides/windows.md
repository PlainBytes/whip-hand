# Windows

Whiphand runs on Windows with the same workflows as on Linux and macOS. This page covers what to
install and what differs.

## What you need

- **Git for Windows.** Command steps run through a POSIX shell on every OS, and on Windows that is
  the `sh.exe` (or `bash.exe`) that comes with Git for Windows. Whiphand finds it from the `git`
  on your PATH, never from a bare `bash` lookup, which on a machine with WSL finds
  `C:\Windows\System32\bash.exe`, a launcher into the wrong filesystem. `whiphand doctor` shows
  the shell it found. Without one, doctor shows an error and command steps refuse to run, naming
  the fix; agent steps still work.
- **A real `git.exe`.** A `git` that resolves to a `.cmd` wrapper can't be launched directly, and
  doctor says so.

Write command steps for `/bin/sh`. Git's `sh.exe` is bash, so it accepts most bash-only syntax
that a Linux `/bin/sh` would reject; test on Linux too if you share the workflow.

## Differences to know

- **`cmd.exe` and PowerShell are not supported** as a command step's `shell:`. An explicit
  `cmd`, `cmd.exe`, `powershell`, `powershell.exe`, `pwsh` or `pwsh.exe` is rejected when the
  workflow is read.
- **Portable names.** Anything that becomes a file or folder name (a workflow name, a step, loop
  or stage id, a step's `output`, an attachment name) is rejected on every OS if Windows would
  reject it: `\ / : * ? " < > |`, control characters, reserved device names (`CON`, `NUL`,
  `COM1` and so on, also with an extension), and a trailing dot or space. An `output` is a
  relative path: `reports/plan.md` is fine, while `..`, absolute paths and `\` are not. A
  workflow written on Linux with `output: report:v1.md` is refused there too.
- **Prompts aren't on the command line.** An agent's prompt travels in a file in the run folder,
  so a `%VAR%`, a newline or a long prompt can't be mangled by `cmd.exe`.
- **One path style.** Everything Whiphand shows a model or writes to a manifest is
  workspace-relative with forward slashes, and `run.json` stores paths relative to the run
  folder, so a moved run folder still resumes.
- **Nothing outlives the run.** A Windows Job Object per run ends the whole process tree on
  cancel, timeout or crash. A run whose process was killed is marked crashed the next time
  Whiphand starts. A machine suspended for more than five minutes loses its run on wake, and a
  step that deliberately left a process running doesn't keep it past the run.

## If your workflows predate the POSIX shell

Three changes broke workflows written for earlier versions:

1. On Windows, the default shell for command steps is no longer `cmd.exe`. Rewrite such steps for
   `/bin/sh`.
2. On every OS, `{{ }}` in a `run:` line expands to a shell variable reference such as
   `${WHIPHAND_RUN_NAME}`, so a placeholder in single quotes no longer expands. Quote it as you
   would any shell variable, and run an input that is itself a command with
   `eval "{{ inputs.test_command }}"`. See [Writing workflows](writing-workflows.md#command-steps).
3. On every OS, an explicit `shell:` of `cmd` or PowerShell is rejected when the workflow is read.

## Paths and limits

- **Long paths.** Paths over 260 characters aren't guaranteed. A workspace deep enough to come
  close warns when it is opened, and doctor reports it; open it through `subst X: <folder>`
  instead. User storage (`whiphand init --storage user`) also keeps run and worktree paths short.
- **Network shares.** A workspace on a typed UNC path (`\\server\share\proj`) is refused; map the
  share to a drive letter instead. App state and run folders on redirected or network paths are
  best effort and not tested.
- **WSL** is neither supported nor blocked: to Whiphand, it is Linux.
- **The remote-access token file** can't be made private on Windows, where file permissions only
  toggle read-only. Doctor says so.

## Unsigned downloads

The Windows downloads aren't code-signed yet, so Windows SmartScreen shows "Windows protected your
PC" on first run, and antivirus software may flag them.

## Next

- [Getting started](../getting-started.md): installing on Windows.
- [Doctor](../reference/doctor.md): what doctor checks.
