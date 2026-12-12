// A Finder- or Dock-launched macOS app gets launchd's minimal PATH
// (/usr/bin:/bin:/usr/sbin:/sbin), so `claude`, `copilot` and `opencode`
// installed under Homebrew, nvm, ~/.local/bin and so on are not found. At
// startup we ask the user's login shell for its PATH and put it in front of
// the inherited one.
//
// The command run in the shell is
//
//     echo __WH_PATH_START__; /usr/bin/printenv PATH; echo __WH_PATH_END__
//
// which reads the same in zsh, bash and fish. It deliberately avoids
// expanding `$PATH` in the shell: bash would read `$PATH__WH...` as one
// variable name, `${PATH}` is a syntax error in fish, and fish joins its PATH
// list with spaces when it is expanded into a string. `printenv` sees the
// exported environment instead, where every shell (fish included) joins PATH
// with colons. The markers let us skip whatever an interactive rc file prints.
// csh/tcsh don't accept `-i -l -c` together; with them the run prints no
// markers and we keep the inherited PATH.
//
// Only `apply` (and the spawning it does) is macOS-only; the helpers below
// are compiled on macOS and in tests on every OS (see the `mod` declaration
// in lib.rs), so nothing is dead code elsewhere.

pub(crate) const START_MARKER: &str = "__WH_PATH_START__";
pub(crate) const END_MARKER: &str = "__WH_PATH_END__";
pub(crate) const PRINT_PATH_COMMAND: &str =
    "echo __WH_PATH_START__; /usr/bin/printenv PATH; echo __WH_PATH_END__";
const FALLBACK_SHELL: &str = "/bin/zsh";

/// `$SHELL` if it is an absolute path to an existing file, else /bin/zsh
/// (the macOS default login shell).
pub(crate) fn choose_shell(
    shell_var: Option<&str>,
    is_file: impl Fn(&std::path::Path) -> bool,
) -> std::path::PathBuf {
    match shell_var.map(std::path::Path::new) {
        Some(p) if p.is_absolute() && is_file(p) => p.to_path_buf(),
        _ => std::path::PathBuf::from(FALLBACK_SHELL),
    }
}

/// The PATH printed between the markers, or None when the markers are
/// missing or nothing non-empty sits between them. Only line breaks around
/// the value are trimmed: spaces may belong to an entry.
pub(crate) fn parse_marked_path(output: &str) -> Option<&str> {
    let after_start = &output[output.find(START_MARKER)? + START_MARKER.len()..];
    let between = &after_start[..after_start.find(END_MARKER)?];
    let path = between.trim_matches(|c| c == '\n' || c == '\r');
    (!path.split(':').all(str::is_empty)).then_some(path)
}

/// The shell's entries first, then the inherited ones not already present;
/// empty entries dropped, order and the first occurrence kept.
pub(crate) fn merge_paths(shell: &str, inherited: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    shell
        .split(':')
        .chain(inherited.split(':'))
        .filter(|e| !e.is_empty() && seen.insert(*e))
        .collect::<Vec<_>>()
        .join(":")
}

/// An anonymous, private scratch file in `dir`: created with O_EXCL and mode
/// 0600 (so a planted file or symlink at the name makes this fail instead of
/// being written through), then unlinked at once, so it can only be reached
/// through the returned handle and never reopened by path.
#[cfg(unix)]
pub(crate) fn private_scratch_file(dir: &std::path::Path) -> std::io::Result<std::fs::File> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let path = dir.join(format!(
        "whiphand-shell-path-{}-{nanos}.txt",
        std::process::id()
    ));
    private_scratch_file_at(&path)
}

#[cfg(unix)]
fn private_scratch_file_at(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    std::fs::remove_file(path)?;
    Ok(file)
}

/// Replaces this process's PATH with the login shell's PATH merged with the
/// inherited one. Must run before any thread is spawned (see lib.rs). Never
/// fails: on any problem the inherited PATH stays as it is.
#[cfg(target_os = "macos")]
pub(crate) fn apply() {
    let inherited = match std::env::var_os("PATH") {
        None => String::new(),
        Some(p) => match p.into_string() {
            Ok(p) => p,
            Err(_) => {
                #[cfg(debug_assertions)]
                eprintln!("whiphand: keeping the inherited PATH: not UTF-8");
                return;
            }
        },
    };
    match login_shell_path() {
        Ok(shell_path) => {
            // SAFETY: the crate is edition 2021, where set_var is safe, but it
            // is still only sound with no other thread reading the
            // environment. lib.rs calls this first thing in run(), before the
            // Tauri builder, the agent or any other thread exists.
            std::env::set_var("PATH", merge_paths(&shell_path, &inherited));
        }
        Err(_why) => {
            #[cfg(debug_assertions)]
            eprintln!("whiphand: keeping the inherited PATH: {_why}");
        }
    }
}

#[cfg(target_os = "macos")]
fn login_shell_path() -> Result<String, String> {
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(5);
    const POLL: Duration = Duration::from_millis(20);

    let shell_var = std::env::var("SHELL").ok();
    let shell = choose_shell(shell_var.as_deref(), |p| p.is_file());

    // stdout goes to a file, not a pipe: reading a pipe could block forever
    // if the shell left a background child holding it open, and a full pipe
    // would stall the shell. A file needs no reader thread, which we can't
    // have yet (see apply). The file is private and already unlinked.
    let mut out_file = private_scratch_file(&std::env::temp_dir()).map_err(|e| e.to_string())?;
    let child_out = out_file.try_clone().map_err(|e| e.to_string())?;
    let mut child = Command::new(&shell)
        .args(["-i", "-l", "-c", PRINT_PATH_COMMAND])
        .stdin(Stdio::null())
        .stdout(child_out)
        .stderr(Stdio::null())
        // Its own process group, so a timeout can kill everything the rc files
        // started. Launched from a terminal (dev only), an interactive zsh may
        // still open /dev/tty and take the foreground; only setsid would stop
        // that. Finder and Dock launches have no terminal.
        .process_group(0)
        .spawn()
        .map_err(|e| format!("{}: {e}", shell.display()))?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(_) => break,
            None if started.elapsed() >= TIMEOUT => {
                // The group id is the shell's pid (process_group(0)).
                let _ = Command::new("/bin/kill")
                    .args(["-KILL", &format!("-{}", child.id())])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} timed out", shell.display()));
            }
            None => std::thread::sleep(POLL),
        }
    }
    // The exit status is ignored on purpose: rc files often make an
    // interactive shell exit non-zero after it printed PATH just fine.
    let mut output = Vec::new();
    out_file
        .seek(SeekFrom::Start(0))
        .and_then(|_| out_file.read_to_end(&mut output))
        .map_err(|e| e.to_string())?;
    let output = String::from_utf8_lossy(&output);
    parse_marked_path(&output)
        .map(str::to_owned)
        .ok_or_else(|| format!("no PATH in {} output", shell.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn shell_var_used_when_absolute_existing_file() {
        let got = choose_shell(Some("/opt/homebrew/bin/fish"), |_| true);
        assert_eq!(got, PathBuf::from("/opt/homebrew/bin/fish"));
    }

    #[test]
    fn falls_back_to_zsh() {
        assert_eq!(choose_shell(None, |_| true), PathBuf::from("/bin/zsh"));
        assert_eq!(choose_shell(Some(""), |_| true), PathBuf::from("/bin/zsh"));
        assert_eq!(
            choose_shell(Some("bash"), |_| true),
            PathBuf::from("/bin/zsh")
        );
        assert_eq!(
            choose_shell(Some("/bin/missing"), |p: &Path| p
                != Path::new("/bin/missing")),
            PathBuf::from("/bin/zsh")
        );
    }

    #[test]
    fn parses_plain_output() {
        let out = "__WH_PATH_START__\n/opt/homebrew/bin:/usr/bin\n__WH_PATH_END__\n";
        assert_eq!(parse_marked_path(out), Some("/opt/homebrew/bin:/usr/bin"));
    }

    #[test]
    fn ignores_rc_noise_around_markers() {
        let out = "Welcome back!\nnvm: using node v24\n\
                   __WH_PATH_START__\r\n/a/bin:/b/bin\r\n__WH_PATH_END__\n\
                   bye from .zlogout\n";
        assert_eq!(parse_marked_path(out), Some("/a/bin:/b/bin"));
    }

    #[test]
    fn fish_output_is_colon_joined_by_printenv() {
        // fish prints its greeting and then printenv's exported, colon-joined
        // PATH, never the space-joined list form.
        let out = "Welcome to fish, the friendly interactive shell\n\
                   __WH_PATH_START__\n/Users/a/.local/bin:/opt/homebrew/bin:/usr/bin\n\
                   __WH_PATH_END__\n";
        assert_eq!(
            parse_marked_path(out),
            Some("/Users/a/.local/bin:/opt/homebrew/bin:/usr/bin")
        );
    }

    #[test]
    fn keeps_spaces_inside_entries() {
        let out = "__WH_PATH_START__\n/Users/a/My Tools/bin:/usr/bin \n__WH_PATH_END__\n";
        assert_eq!(
            parse_marked_path(out),
            Some("/Users/a/My Tools/bin:/usr/bin ")
        );
    }

    #[test]
    fn rejects_missing_markers_or_empty_path() {
        assert_eq!(parse_marked_path("/usr/bin\n"), None);
        assert_eq!(parse_marked_path("__WH_PATH_START__\n/usr/bin\n"), None);
        assert_eq!(parse_marked_path("/usr/bin\n__WH_PATH_END__\n"), None);
        assert_eq!(
            parse_marked_path("__WH_PATH_END__\n__WH_PATH_START__\n"),
            None
        );
        assert_eq!(
            parse_marked_path("__WH_PATH_START__\n\n__WH_PATH_END__\n"),
            None
        );
        assert_eq!(
            parse_marked_path("__WH_PATH_START__\n::\n__WH_PATH_END__\n"),
            None
        );
    }

    #[test]
    fn merge_puts_shell_first_and_dedupes() {
        assert_eq!(
            merge_paths(
                "/opt/homebrew/bin:/usr/bin:/bin",
                "/usr/bin:/bin:/usr/sbin:/sbin"
            ),
            "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        );
    }

    #[test]
    fn merge_drops_empty_entries_and_keeps_order() {
        assert_eq!(merge_paths(":/b::/a:/b:", "/c::/a"), "/b:/a:/c");
        assert_eq!(merge_paths("/x", ""), "/x");
        assert_eq!(
            merge_paths("/My Tools/bin", "/usr/bin"),
            "/My Tools/bin:/usr/bin"
        );
    }

    #[test]
    fn command_carries_the_markers() {
        assert!(PRINT_PATH_COMMAND.contains(START_MARKER));
        assert!(PRINT_PATH_COMMAND.contains(END_MARKER));
    }

    // Runs the real command through sh on Unix CI/dev machines to check the
    // printenv form produces the marked, colon-joined PATH.
    #[cfg(unix)]
    #[test]
    fn real_shell_output_parses() {
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", PRINT_PATH_COMMAND])
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("run /bin/sh");
        let out = String::from_utf8_lossy(&out.stdout);
        assert_eq!(parse_marked_path(&out), Some("/usr/bin:/bin"));
    }

    #[cfg(unix)]
    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "whiphand-shell-path-test-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn scratch_file_is_private_unlinked_and_readable() {
        use std::io::{Read, Seek, SeekFrom, Write};
        let dir = scratch_dir("ok");
        let mut f = private_scratch_file(&dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "not unlinked");
        let mut writer = f.try_clone().unwrap();
        writer.write_all(b"hello").unwrap();
        let mut got = String::new();
        f.seek(SeekFrom::Start(0)).unwrap();
        f.read_to_string(&mut got).unwrap();
        assert_eq!(got, "hello");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn scratch_file_refuses_a_planted_file_or_symlink() {
        let dir = scratch_dir("planted");
        let planted = dir.join("planted.txt");
        std::fs::write(&planted, "keep").unwrap();
        assert!(private_scratch_file_at(&planted).is_err());

        let target = dir.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(private_scratch_file_at(&link).is_err());

        assert_eq!(std::fs::read_to_string(&planted).unwrap(), "keep");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
