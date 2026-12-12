//! `whiphand desktop`: start the desktop app, which installs its executable
//! as `whiphand-desktop` (`mainBinaryName` in tauri.conf.json) and ships this
//! CLI beside it as `whiphand`.

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Stdio};

use crate::io::err_line;

pub const NOT_INSTALLED: &str = "Whiphand desktop is not installed — get it from \
                                 https://github.com/PlainBytes/whip-hand/releases/latest";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    Linux,
    Macos,
    Windows,
}

impl Platform {
    const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    const fn exe(self) -> &'static str {
        match self {
            Self::Windows => "whiphand-desktop.exe",
            _ => "whiphand-desktop",
        }
    }
}

/// Everything the search reads from the environment, so it can be tested
/// without touching it.
struct Search {
    platform: Platform,
    /// `WHIPHAND_DESKTOP`.
    override_path: Option<PathBuf>,
    /// The folder this binary is in.
    exe_dir: Option<PathBuf>,
    /// `PATH`, already split.
    path_dirs: Vec<PathBuf>,
    /// The user's home folder (macOS).
    home: Option<PathBuf>,
    /// `LOCALAPPDATA` and `ProgramFiles` (Windows).
    local_app_data: Option<PathBuf>,
    program_files: Option<PathBuf>,
}

impl Search {
    fn from_env() -> Self {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        Self {
            platform: Platform::current(),
            override_path: var("WHIPHAND_DESKTOP"),
            exe_dir: std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf)),
            path_dirs: std::env::var_os("PATH")
                .map(|path| std::env::split_paths(&path).collect())
                .unwrap_or_default(),
            home: var("HOME"),
            local_app_data: var("LOCALAPPDATA"),
            program_files: var("ProgramFiles"),
        }
    }
}

/// The executable inside the app bundle: Tauri puts `mainBinaryName` in
/// `Contents/MacOS`.
const MACOS_BUNDLE_EXE: &str = "Applications/Whiphand.app/Contents/MacOS/whiphand-desktop";

/// Where the app is looked for, in order. `WHIPHAND_DESKTOP` replaces the
/// search with one path: what the tests use, and a way out for an unusual
/// install.
fn candidates_for(s: &Search) -> Vec<PathBuf> {
    if let Some(path) = &s.override_path {
        return vec![path.clone()];
    }
    let exe = s.platform.exe();
    let mut out = Vec::new();
    // Beside this binary: the sidecar case (/usr/bin from the .deb, the
    // install folder on Windows).
    if let Some(dir) = &s.exe_dir {
        out.push(dir.join(exe));
    }
    out.extend(s.path_dirs.iter().map(|dir| dir.join(exe)));
    match s.platform {
        // NSIS installs per user by default, per machine when asked.
        Platform::Windows => {
            for (base, sub) in [
                (&s.local_app_data, "Whiphand"),
                (&s.program_files, "Whiphand"),
            ] {
                if let Some(base) = base {
                    out.push(base.join(sub).join(exe));
                }
            }
        }
        // Dragged to /Applications, or to ~/Applications without admin.
        Platform::Macos => {
            out.push(PathBuf::from(format!("/{MACOS_BUNDLE_EXE}")));
            if let Some(home) = &s.home {
                out.push(PathBuf::from(format!(
                    "{}/{MACOS_BUNDLE_EXE}",
                    home.to_string_lossy().trim_end_matches('/')
                )));
            }
        }
        Platform::Linux => {}
    }
    out
}

fn candidates() -> Vec<PathBuf> {
    candidates_for(&Search::from_env())
}

pub fn find() -> Option<PathBuf> {
    candidates().into_iter().find(|path| path.is_file())
}

/// Starts the app on its own, so it outlives this process and the terminal
/// it was started from, and returns at once.
pub fn launch() -> i32 {
    let Some(app) = find() else {
        err_line(NOT_INSTALLED);
        return 1;
    };
    match spawn(&app) {
        Ok(()) => 0,
        Err(e) => {
            err_line(&format!("Error: could not start {}: {e}", app.display()));
            1
        }
    }
}

/// In its own process group, so the terminal's Ctrl-C and hangup don't
/// reach it. Rust opens its descriptors close-on-exec, so the app holds
/// nothing of ours.
#[cfg(unix)]
fn spawn(app: &Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    Command::new(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
}

/// Through the shell, not `Command`: `Command` hands the child every
/// inheritable handle this process has, so the app would keep open the pipe
/// a caller reads us through (`whiphand desktop | more`, a script capturing
/// the output), and the caller would wait for the app to exit. ShellExecute
/// inherits nothing, and the app gets no console of ours.
#[cfg(windows)]
fn spawn(app: &Path) -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide(OsStr::new("open"));
    let file = wide(app.as_os_str());
    // SAFETY: both strings are NUL-terminated and outlive the call; the
    // other pointers may be null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Anything above 32 is success; below it, an error code.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(platform: Platform) -> Search {
        Search {
            platform,
            override_path: None,
            exe_dir: Some(PathBuf::from("/opt/cli")),
            path_dirs: vec![PathBuf::from("/usr/bin")],
            home: Some(PathBuf::from("/Users/ann")),
            local_app_data: None,
            program_files: None,
        }
    }

    fn strings(s: &Search) -> Vec<String> {
        candidates_for(s)
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn macos_looks_in_both_applications_folders_after_path() {
        let got = strings(&search(Platform::Macos));
        let n = got.len();
        assert_eq!(
            got[n - 2..],
            [
                "/Applications/Whiphand.app/Contents/MacOS/whiphand-desktop",
                "/Users/ann/Applications/Whiphand.app/Contents/MacOS/whiphand-desktop",
            ]
        );
        assert_eq!(n, 4);
    }

    #[test]
    fn macos_without_home_skips_the_user_folder() {
        let mut s = search(Platform::Macos);
        s.home = None;
        assert_eq!(strings(&s).len(), 3);
    }

    #[test]
    fn linux_has_no_bundle_candidates() {
        assert_eq!(candidates_for(&search(Platform::Linux)).len(), 2);
    }

    #[test]
    fn windows_adds_install_folders() {
        let mut s = search(Platform::Windows);
        s.local_app_data = Some(PathBuf::from("L"));
        s.program_files = Some(PathBuf::from("P"));
        let got = candidates_for(&s);
        assert_eq!(got.len(), 4);
        assert!(
            got[2].ends_with("Whiphand/whiphand-desktop.exe")
                || got[2].ends_with("whiphand-desktop.exe")
        );
    }

    #[test]
    fn override_replaces_everything() {
        let mut s = search(Platform::Macos);
        s.override_path = Some(PathBuf::from("/x/app"));
        assert_eq!(strings(&s), ["/x/app"]);
    }
}
