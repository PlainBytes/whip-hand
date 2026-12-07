// Opens a folder, or a file in its folder, in the user's editor. This lives
// in the Tauri shell rather than behind an agent RPC so a remote (browser)
// client gains no way to spawn processes on the host. No shell is involved:
// the executable is spawned directly and each path is passed as exactly one
// argument. The one exception
// is Windows, where a `.cmd`/`.bat` launcher (VS Code's `code.cmd`) can only
// run through cmd.exe; core's launch planner finds it via PATH + PATHEXT and
// wraps it with quoting that survives both parsers.
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::Deserialize;
use whiphand_core::process::exec::{
    cmd_invocation, resolve_executable, LaunchDeps, LaunchPlan, Platform,
};
use whiphand_core::process::launch::command_for_plan;

/// Mirror of the protocol's `EditorPreference` — the shell does not depend on
/// `whiphand-protocol` for one enum.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum EditorPreference {
    Vscode,
    VscodeInsiders,
    Cursor,
    Windsurf,
    Zed,
    Custom { command: String },
}

impl EditorPreference {
    /// The executable to spawn. A custom command is used verbatim: never
    /// split on whitespace, so a path with spaces stays one program.
    fn executable(&self) -> &str {
        match self {
            Self::Vscode => "code",
            Self::VscodeInsiders => "code-insiders",
            Self::Cursor => "cursor",
            Self::Windsurf => "windsurf",
            Self::Zed => "zed",
            Self::Custom { command } => command,
        }
    }

    /// The arguments that open `target`. A folder is the one argument. A
    /// file is opened in its folder by the presets (`code <folder> <file>`:
    /// the workspace opens with the file in front); a custom command, whose
    /// arguments we can't know, gets the file alone.
    fn args(&self, target: &Target) -> Vec<PathBuf> {
        match target {
            Target::Dir(dir) => vec![dir.clone()],
            Target::File { dir, file } => match self {
                Self::Custom { .. } => vec![file.clone()],
                _ => vec![dir.clone(), file.clone()],
            },
        }
    }
}

/// What to open: a folder, or a file inside the folder it belongs to.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    Dir(PathBuf),
    File { dir: PathBuf, file: PathBuf },
}

/// `workdir` joined with `rel_path`, canonicalized. A folder may be anywhere
/// (a run's worktree is named by an absolute path). A file must sit inside
/// `workdir`, which it is opened with: a path that climbs out of it, by `..`
/// or a link, is refused.
fn resolve_target(workdir: &str, rel_path: &str) -> Result<Target, String> {
    let joined = Path::new(workdir).join(rel_path);
    let Ok(path) = std::fs::canonicalize(&joined) else {
        return Err(format!("No longer exists: {}", joined.display()));
    };
    if path.is_dir() {
        return Ok(Target::Dir(path));
    }
    let dir = std::fs::canonicalize(workdir)
        .map_err(|_| format!("Folder no longer exists: {workdir}"))?;
    if !path.starts_with(&dir) {
        return Err(format!(
            "Not inside {}: {}",
            dir.display(),
            joined.display()
        ));
    }
    Ok(Target::File { dir, file: path })
}

fn spawn_error(exe: &str, err: &std::io::Error) -> String {
    format!(
        "Couldn't start \"{exe}\": {err}. Is it on PATH? You can set a full path under Preferences → Editor → Custom command."
    )
}

/// How to start `exe` on `paths`: core's PATH + PATHEXT lookup and, on
/// Windows, core's cmd.exe wrapper for a `.cmd`/`.bat`. This is `plan_launch`
/// without its npm-shim bypass: VS Code's `code.cmd` (and Cursor's and
/// Windsurf's) names a `cli.js` that has to run inside the editor's own
/// executable, so the bypass, which would run it with `node` from PATH, would
/// not open the editor.
fn plan_editor_launch(
    exe: &str,
    paths: &[PathBuf],
    deps: &LaunchDeps,
) -> Result<LaunchPlan, String> {
    let args = paths
        .iter()
        .map(|path| {
            path.to_str().map(str::to_string).ok_or_else(|| {
                format!(
                    "Couldn't start \"{exe}\": the path is not valid Unicode ({}).",
                    path.display()
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let resolved = resolve_executable(exe, deps);
    if deps.platform != Platform::Win32 || !resolved.uses_shell {
        return Ok(LaunchPlan {
            file: resolved.file,
            args,
            invocation: None,
        });
    }
    let invocation = cmd_invocation(&resolved.file, &args, &deps.env)
        .map_err(|e| format!("Couldn't start \"{exe}\": {e}."))?;
    Ok(LaunchPlan {
        file: invocation.file.clone(),
        args: invocation.args.clone(),
        invocation: Some(invocation),
    })
}

#[tauri::command]
pub fn open_in_editor(
    workdir: String,
    rel_path: String,
    editor: EditorPreference,
) -> Result<(), String> {
    let target = resolve_target(&workdir, &rel_path)?;
    let exe = editor.executable();
    if exe.trim().is_empty() {
        return Err("No editor command is set. Choose one under Preferences → Editor.".to_string());
    }
    let plan = plan_editor_launch(exe, &editor.args(&target), &LaunchDeps::default())?;
    let mut command = command_for_plan(&plan);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashes for the `.cmd` shims.
        command.creation_flags(0x0800_0000);
    }
    // Not waited on: the editor outlives this call.
    command.spawn().map(drop).map_err(|e| spawn_error(exe, &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_map_to_their_executables() {
        let cases = [
            (EditorPreference::Vscode, "code"),
            (EditorPreference::VscodeInsiders, "code-insiders"),
            (EditorPreference::Cursor, "cursor"),
            (EditorPreference::Windsurf, "windsurf"),
            (EditorPreference::Zed, "zed"),
        ];
        for (pref, exe) in cases {
            assert_eq!(pref.executable(), exe);
        }
    }

    #[test]
    fn custom_command_is_passed_through_unsplit() {
        let pref = EditorPreference::Custom {
            command: "/opt/My Editor/bin/edit --wait".to_string(),
        };
        assert_eq!(pref.executable(), "/opt/My Editor/bin/edit --wait");
    }

    #[test]
    fn deserializes_the_wire_shape() {
        let vscode: EditorPreference =
            serde_json::from_str(r#"{"kind":"vscode-insiders"}"#).unwrap();
        assert_eq!(vscode, EditorPreference::VscodeInsiders);
        let custom: EditorPreference =
            serde_json::from_str(r#"{"kind":"custom","command":"my ed"}"#).unwrap();
        assert_eq!(custom.executable(), "my ed");
    }

    #[test]
    fn a_folder_resolves_canonicalized() {
        let tmp = tempdir("join");
        std::fs::create_dir_all(tmp.join(".whiphand/worktrees/abc")).unwrap();
        let target = resolve_target(tmp.to_str().unwrap(), ".whiphand/worktrees/abc").unwrap();
        assert_eq!(
            target,
            Target::Dir(std::fs::canonicalize(tmp.join(".whiphand/worktrees/abc")).unwrap())
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn empty_rel_path_resolves_to_the_workdir() {
        let tmp = tempdir("empty");
        let target = resolve_target(tmp.to_str().unwrap(), "").unwrap();
        assert_eq!(target, Target::Dir(std::fs::canonicalize(&tmp).unwrap()));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_folder_outside_the_workdir_still_opens() {
        // A run's worktree is named by an absolute path, which join keeps.
        let tmp = tempdir("outside-dir");
        let other = tempdir("outside-dir-other");
        let target = resolve_target(tmp.to_str().unwrap(), other.to_str().unwrap()).unwrap();
        assert_eq!(target, Target::Dir(std::fs::canonicalize(&other).unwrap()));
        std::fs::remove_dir_all(&tmp).unwrap();
        std::fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn a_missing_path_is_named() {
        let tmp = tempdir("missing");
        let err = resolve_target(tmp.to_str().unwrap(), "gone").unwrap_err();
        assert!(err.starts_with("No longer exists: "), "{err}");
        assert!(err.contains("gone"), "{err}");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_file_resolves_with_the_workdir_it_sits_in() {
        let tmp = tempdir("file");
        std::fs::create_dir_all(tmp.join("docs")).unwrap();
        std::fs::write(tmp.join("docs/plan.md"), "x").unwrap();
        let target = resolve_target(tmp.to_str().unwrap(), "docs/plan.md").unwrap();
        assert_eq!(
            target,
            Target::File {
                dir: std::fs::canonicalize(&tmp).unwrap(),
                file: std::fs::canonicalize(tmp.join("docs/plan.md")).unwrap(),
            }
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_file_outside_the_workdir_is_refused() {
        let tmp = tempdir("escape");
        let inner = tmp.join("work");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(tmp.join("secret.txt"), "x").unwrap();
        let err = resolve_target(inner.to_str().unwrap(), "../secret.txt").unwrap_err();
        assert!(err.starts_with("Not inside "), "{err}");
        let absolute = tmp.join("secret.txt");
        let err = resolve_target(inner.to_str().unwrap(), absolute.to_str().unwrap()).unwrap_err();
        assert!(err.starts_with("Not inside "), "{err}");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn presets_open_a_file_in_its_folder_and_a_custom_command_gets_the_file() {
        let dir = PathBuf::from("/work");
        let file = PathBuf::from("/work/a.md");
        let target = Target::File {
            dir: dir.clone(),
            file: file.clone(),
        };
        assert_eq!(
            EditorPreference::Vscode.args(&target),
            [dir.clone(), file.clone()]
        );
        assert_eq!(
            EditorPreference::Zed.args(&target),
            [dir.clone(), file.clone()]
        );
        let custom = EditorPreference::Custom {
            command: "ed".to_string(),
        };
        assert_eq!(custom.args(&target), [file]);
        assert_eq!(custom.args(&Target::Dir(dir.clone())), [dir]);
    }

    #[test]
    fn spawn_error_names_the_executable_and_preferences() {
        let io = std::io::Error::new(std::io::ErrorKind::NotFound, "not found");
        let msg = spawn_error("code", &io);
        assert!(
            msg.starts_with("Couldn't start \"code\": not found."),
            "{msg}"
        );
        assert!(
            msg.contains("Preferences → Editor → Custom command"),
            "{msg}"
        );
    }

    fn win32_deps(path_dir: &Path) -> LaunchDeps {
        use std::collections::BTreeMap;
        use whiphand_core::process::exec::Env;
        LaunchDeps {
            platform: Platform::Win32,
            env: Env::Map(BTreeMap::from([
                ("PATH".to_string(), path_dir.to_str().unwrap().to_string()),
                ("PATHEXT".to_string(), ".COM;.EXE;.BAT;.CMD".to_string()),
                (
                    "COMSPEC".to_string(),
                    "C:\\Windows\\system32\\cmd.exe".to_string(),
                ),
            ])),
        }
    }

    #[test]
    fn posix_launches_the_executable_with_the_folder() {
        let deps = LaunchDeps {
            platform: Platform::Posix,
            env: whiphand_core::process::exec::Env::Map(Default::default()),
        };
        let plan = plan_editor_launch("code", &[PathBuf::from("/work/my repo")], &deps).unwrap();
        assert_eq!(plan.file, "code");
        assert_eq!(plan.args, ["/work/my repo"]);
        let plan = plan_editor_launch(
            "code",
            &[
                PathBuf::from("/work/my repo"),
                PathBuf::from("/work/my repo/a b.md"),
            ],
            &deps,
        )
        .unwrap();
        assert_eq!(plan.args, ["/work/my repo", "/work/my repo/a b.md"]);
        assert_eq!(plan.invocation, None);
    }

    #[test]
    fn a_windows_exe_is_spawned_directly() {
        let tmp = tempdir("zed");
        std::fs::write(tmp.join("zed.exe"), "").unwrap();
        let plan =
            plan_editor_launch("zed", &[PathBuf::from("C:\\repo")], &win32_deps(&tmp)).unwrap();
        assert_eq!(plan.invocation, None);
        assert!(plan.file.ends_with("zed.exe"), "{}", plan.file);
        assert_eq!(plan.args, ["C:\\repo"]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn vscodes_cmd_launcher_runs_through_cmd_not_node() {
        // VS Code's layout: bin\code.cmd runs resources\app\out\cli.js inside
        // Code.exe. A node.exe beside it would let plan_launch "bypass" the shim.
        let tmp = tempdir("vscode");
        let bin = tmp.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(tmp.join("resources/app/out")).unwrap();
        std::fs::write(tmp.join("resources/app/out/cli.js"), "").unwrap();
        std::fs::write(bin.join("node.exe"), "").unwrap();
        std::fs::write(
            bin.join("code.cmd"),
            "@echo off\r\nsetlocal\r\nset ELECTRON_RUN_AS_NODE=1\r\n\
             \"%~dp0..\\Code.exe\" \"%~dp0..\\resources\\app\\out\\cli.js\" %*\r\nendlocal\r\n",
        )
        .unwrap();
        let deps = win32_deps(&bin);
        let plan = plan_editor_launch(
            "code",
            &[
                PathBuf::from("C:\\my repo"),
                PathBuf::from("C:\\my repo\\a b.md"),
            ],
            &deps,
        )
        .unwrap();
        let invocation = plan.invocation.expect("code.cmd goes through cmd.exe");
        assert_eq!(plan.file, "C:\\Windows\\system32\\cmd.exe");
        assert!(
            invocation.command_line.contains("code.cmd"),
            "{}",
            invocation.command_line
        );
        assert!(
            invocation
                .command_line
                .ends_with(" \"C:\\my repo\" \"C:\\my repo\\a b.md\"\""),
            "{}",
            invocation.command_line
        );
        // Why this module does not call plan_launch: it would run cli.js with node.
        let generic = whiphand_core::process::exec::plan_launch(
            &["code".to_string(), "C:\\my repo".to_string()],
            &deps,
        )
        .unwrap();
        assert!(generic.file.ends_with("node.exe"), "{generic:?}");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    fn tempdir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("whiphand-editor-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
