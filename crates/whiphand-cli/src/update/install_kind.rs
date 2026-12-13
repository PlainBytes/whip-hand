//! How this copy of whiphand was installed, which decides who updates it:
//! `whiphand update` replaces only a [`InstallKind::Standalone`] binary and
//! hands every other kind a one-line hint.
//!
//! Matching works on the path as text, lowercased with `/` separators, so a
//! Windows path is matched case-insensitively with either separator and the
//! Windows cases are tested on every OS. The only filesystem reads are the
//! symlink resolution on unix and the dpkg file lists.

use std::path::{Path, PathBuf};

use super::release::DEFAULT_RELEASES_URL;

/// Where dpkg keeps each installed package's file list (`<package>.list`).
pub(crate) const DPKG_INFO_DIR: &str = "/var/lib/dpkg/info";

/// The CLI's own .deb (`scripts/package/cli-deb.mjs`).
const CLI_DEB: &str = "whiphand-cli";
/// The desktop app's .deb, named after tauri.conf.json's productName; it
/// carries the CLI as a sidecar at /usr/bin/whiphand.
const DESKTOP_DEB: &str = "whiphand";
/// The desktop app's executable (tauri.conf.json's mainBinaryName), which
/// every desktop install puts beside the CLI sidecar.
const DESKTOP_EXE: &str = "whiphand-desktop";
/// The winget package id (`.github/workflows/release.yml`).
pub(crate) const WINGET_ID: &str = "PlainBytes.Whiphand";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallKind {
    /// The CLI bundled inside the desktop app: updated with the app.
    Desktop,
    /// The `whiphand-cli` .deb, a direct download from the releases.
    AptCli,
    /// The winget portable package.
    Winget,
    /// A cargo build: inside a target dir or `~/.cargo/bin`.
    SourceBuild,
    /// The install scripts' binary, or one the user placed: the only kind
    /// `whiphand update` replaces in place.
    Standalone,
}

impl InstallKind {
    /// One line telling the user how this kind is updated.
    pub(crate) fn hint(self) -> String {
        match self {
            Self::Desktop => "Update it with the desktop app.".to_owned(),
            Self::AptCli => format!(
                "Download the new {CLI_DEB} .deb from {DEFAULT_RELEASES_URL}/latest and run \
                 `sudo apt install ./{CLI_DEB}_<version>_<arch>.deb`."
            ),
            Self::Winget => format!("Update it with `winget upgrade {WINGET_ID}`."),
            Self::SourceBuild => {
                "Rebuild it from source: `cargo install --path crates/whiphand-cli`.".to_owned()
            }
            Self::Standalone => "Update it with `whiphand update`.".to_owned(),
        }
    }
}

/// How the binary at `exe` was installed. `env` reads an environment
/// variable (`LOCALAPPDATA`, `ProgramFiles`, `CARGO_HOME`, ...); dpkg's file
/// lists are read from `dpkg_info_dir` ([`DPKG_INFO_DIR`] outside tests);
/// `exists` says whether a file is there (`Path::is_file` outside tests), and
/// is asked only about the desktop app's executable beside `exe`.
pub(crate) fn classify(
    exe: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    dpkg_info_dir: &Path,
    exists: &dyn Fn(&Path) -> bool,
) -> InstallKind {
    let resolved = resolve(exe);
    let path = norm(&resolved.to_string_lossy());
    let env_dir = |name: &str| {
        env(name)
            .map(|v| norm(v.trim()))
            .filter(|v| !v.is_empty())
            .map(|v| v.trim_end_matches('/').to_owned())
    };

    if is_desktop_bundle(&path, &env_dir) {
        return InstallKind::Desktop;
    }
    // Both .debs install /usr/bin/whiphand and conflict, so at most one
    // lists it. The original path is asked too: dpkg lists the path it
    // unpacked, which a resolved symlink may not be.
    let unresolved = norm(&exe.to_string_lossy());
    let listed = |package: &str| {
        let lines = dpkg_list(dpkg_info_dir, package);
        lines.iter().any(|l| *l == path || *l == unresolved)
    };
    if listed(CLI_DEB) {
        return InstallKind::AptCli;
    }
    if listed(DESKTOP_DEB) {
        return InstallKind::Desktop;
    }
    if path.contains("/winget/packages/") || path.contains("/winget/links/") {
        return InstallKind::Winget;
    }
    if is_source_build(&path, &env_dir) {
        return InstallKind::SourceBuild;
    }
    // The desktop app beside it, whatever the folder (a custom NSIS folder,
    // an unpacked bundle): a sidecar, updated with the app. After the source
    // build check, since a workspace build puts both in target/<profile>.
    if exists(&desktop_beside(&resolved)) {
        return InstallKind::Desktop;
    }
    // A packaged copy dpkg doesn't know about (the desktop's .rpm, which
    // installs the same /usr/bin/whiphand): the install scripts never put it
    // there, so it is not ours to replace.
    if path.starts_with("/usr/bin/") || path.starts_with("/usr/lib/") {
        return InstallKind::Desktop;
    }
    InstallKind::Standalone
}

/// Where the desktop app's executable would be if `exe` is its sidecar:
/// `whiphand-desktop.exe` beside a `.exe`, `whiphand-desktop` otherwise. The
/// folder is split off as text on either separator, so a Windows path keeps
/// its form on every OS.
fn desktop_beside(exe: &Path) -> PathBuf {
    let text = exe.to_string_lossy();
    let desktop = if text.to_lowercase().ends_with(".exe") {
        format!("{DESKTOP_EXE}.exe")
    } else {
        DESKTOP_EXE.to_owned()
    };
    match text.rfind(['/', '\\']) {
        // The folder and the separator it was written with.
        Some(i) => PathBuf::from(format!("{}{desktop}", &text[..=i])),
        None => PathBuf::from(desktop),
    }
}

/// Symlinks resolved on unix, so a `~/.local/bin/whiphand` link into an app
/// bundle or a target dir is classified by what it points at.
fn resolve(exe: &Path) -> PathBuf {
    if cfg!(unix) {
        std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf())
    } else {
        exe.to_path_buf()
    }
}

/// Lowercase, `/` separators, no `\\?\` verbatim prefix.
fn norm(path: &str) -> String {
    let path = path.replace('\\', "/").to_lowercase();
    match path.strip_prefix("//?/") {
        Some(rest) => rest.to_owned(),
        None => path,
    }
}

fn is_desktop_bundle(path: &str, env_dir: &dyn Fn(&str) -> Option<String>) -> bool {
    // AppImage: run from its mount, /tmp/.mount_<name><random>/usr/bin/whiphand,
    // or from wherever the runtime says it is mounted.
    if path.split('/').any(|c| c.starts_with(".mount_")) {
        return true;
    }
    if env_dir("APPDIR").is_some_and(|dir| path.starts_with(&format!("{dir}/"))) {
        return true;
    }
    // macOS: Whiphand.app/Contents/MacOS/whiphand.
    if path.contains(".app/contents/macos/") {
        return true;
    }
    // NSIS: per user by default, per machine when asked, the CLI beside the app.
    let parent = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let nsis_dirs = ["LOCALAPPDATA", "ProgramFiles", "ProgramW6432"]
        .iter()
        .filter_map(|var| env_dir(var))
        .map(|base| format!("{base}/whiphand"));
    let fallback = ["/appdata/local/whiphand", "/program files/whiphand"];
    nsis_dirs.into_iter().any(|dir| parent == dir)
        || fallback.iter().any(|tail| parent.ends_with(tail))
}

fn is_source_build(path: &str, env_dir: &dyn Fn(&str) -> Option<String>) -> bool {
    let under = |dir: Option<String>| dir.is_some_and(|d| path.starts_with(&format!("{d}/")));
    if under(env_dir("CARGO_TARGET_DIR")) {
        return true;
    }
    if under(env_dir("CARGO_HOME").map(|home| format!("{home}/bin"))) {
        return true;
    }
    if path.contains("/.cargo/bin/") {
        return true;
    }
    // target/<profile>/whiphand or target/<triple>/<profile>/whiphand.
    let parts: Vec<&str> = path.split('/').collect();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    let is_profile = |c: &&str| matches!(*c, "debug" | "release");
    dirs.iter().enumerate().any(|(i, c)| {
        *c == "target"
            && (dirs.get(i + 1).is_some_and(is_profile)
                || (dirs.get(i + 2).is_some_and(is_profile) && dirs.len() == i + 3))
    })
}

/// The normalized paths in `<dir>/<package>.list` (or its multiarch
/// `<package>:<arch>.list`); empty when there is none.
fn dpkg_list(dir: &Path, package: &str) -> Vec<String> {
    let mut files = vec![dir.join(format!("{package}.list"))];
    if let Ok(entries) = std::fs::read_dir(dir) {
        let prefix = format!("{package}:");
        files.extend(entries.flatten().map(|e| e.path()).filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".list"))
        }));
    }
    files
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .flat_map(|text| {
            text.lines()
                .map(|l| norm(l.trim()))
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn classify_with(exe: &str, vars: &[(&str, &str)], dpkg: &Path) -> InstallKind {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        classify(
            Path::new(exe),
            &|name| vars.get(name).cloned(),
            dpkg,
            &|_| false,
        )
    }

    fn empty_dpkg() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn classifies_by_path() {
        let dpkg = empty_dpkg();
        let win = [
            ("LOCALAPPDATA", r"C:\Users\Ann\AppData\Local"),
            ("ProgramFiles", r"C:\Program Files"),
        ];
        type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], InstallKind);
        let cases: &[Case] = &[
            // Desktop bundles.
            (
                "/tmp/.mount_WhiphaAbC123/usr/bin/whiphand",
                &[],
                InstallKind::Desktop,
            ),
            (
                "/run/user/1000/appimage/usr/bin/whiphand",
                &[("APPDIR", "/run/user/1000/appimage")],
                InstallKind::Desktop,
            ),
            (
                "/Applications/Whiphand.app/Contents/MacOS/whiphand",
                &[],
                InstallKind::Desktop,
            ),
            ("/usr/bin/whiphand", &[], InstallKind::Desktop),
            ("/usr/lib/whiphand/whiphand", &[], InstallKind::Desktop),
            (
                r"C:\Users\Ann\AppData\Local\Whiphand\whiphand.exe",
                &win,
                InstallKind::Desktop,
            ),
            (
                r"c:/users/ann/appdata/local/WHIPHAND/WhipHand.EXE",
                &win,
                InstallKind::Desktop,
            ),
            (
                r"C:\Program Files\Whiphand\whiphand.exe",
                &win,
                InstallKind::Desktop,
            ),
            (
                r"\\?\C:\Program Files\Whiphand\whiphand.exe",
                &[],
                InstallKind::Desktop,
            ),
            // Winget.
            (
                r"C:\Users\Ann\AppData\Local\Microsoft\WinGet\Packages\PlainBytes.Whiphand_Microsoft.Winget.Source_8wekyb3d8bbwe\whiphand.exe",
                &win,
                InstallKind::Winget,
            ),
            (
                r"C:\Users\Ann\AppData\Local\Microsoft\WinGet\Links\whiphand.exe",
                &win,
                InstallKind::Winget,
            ),
            (
                r"C:/Program Files/WinGet/Packages/PlainBytes.Whiphand_x/whiphand.exe",
                &win,
                InstallKind::Winget,
            ),
            // Source builds.
            (
                "/home/ann/src/whip-hand/target/release/whiphand",
                &[],
                InstallKind::SourceBuild,
            ),
            (
                "/home/ann/src/whip-hand/target/x86_64-unknown-linux-musl/debug/whiphand",
                &[],
                InstallKind::SourceBuild,
            ),
            (
                r"D:\src\whip-hand\target\release\whiphand.exe",
                &win,
                InstallKind::SourceBuild,
            ),
            (
                "/home/ann/.cargo/bin/whiphand",
                &[],
                InstallKind::SourceBuild,
            ),
            (
                r"C:\Users\Ann\.cargo\bin\whiphand.exe",
                &win,
                InstallKind::SourceBuild,
            ),
            (
                "/opt/cargo/bin/whiphand",
                &[("CARGO_HOME", "/opt/cargo")],
                InstallKind::SourceBuild,
            ),
            (
                "/build/out/release/whiphand",
                &[("CARGO_TARGET_DIR", "/build/out")],
                InstallKind::SourceBuild,
            ),
            // Standalone: the install scripts' places and user-placed copies.
            (
                "/home/ann/.local/bin/whiphand",
                &[],
                InstallKind::Standalone,
            ),
            ("/usr/local/bin/whiphand", &[], InstallKind::Standalone),
            ("/home/ann/target/whiphand", &[], InstallKind::Standalone),
            (
                r"C:\Users\Ann\AppData\Local\Programs\whiphand\whiphand.exe",
                &win,
                InstallKind::Standalone,
            ),
            (
                r"C:\Users\Ann\AppData\Local\Programs\whiphand\whiphand.exe",
                &[],
                InstallKind::Standalone,
            ),
            (r"C:\tools\whiphand.exe", &win, InstallKind::Standalone),
        ];
        for (exe, vars, want) in cases {
            assert_eq!(classify_with(exe, vars, dpkg.path()), *want, "{exe}");
        }
    }

    // dpkg exists only on Linux, and its `<package>:<arch>.list` names hold a
    // colon, which NTFS reads as an alternate data stream.
    #[cfg(unix)]
    #[test]
    fn dpkg_lists_decide_usr_bin() {
        let dpkg = empty_dpkg();
        std::fs::write(
            dpkg.path().join("whiphand-cli.list"),
            "/.\n/usr\n/usr/bin\n/usr/bin/whiphand\n",
        )
        .unwrap();
        assert_eq!(
            classify_with("/usr/bin/whiphand", &[], dpkg.path()),
            InstallKind::AptCli
        );

        let dpkg = empty_dpkg();
        std::fs::write(
            dpkg.path().join("whiphand.list"),
            "/usr/bin/whiphand\n/usr/bin/whiphand-desktop\n",
        )
        .unwrap();
        assert_eq!(
            classify_with("/usr/bin/whiphand", &[], dpkg.path()),
            InstallKind::Desktop
        );

        let dpkg = empty_dpkg();
        std::fs::write(
            dpkg.path().join("whiphand-cli:arm64.list"),
            "/usr/bin/whiphand\n",
        )
        .unwrap();
        assert_eq!(
            classify_with("/usr/bin/whiphand", &[], dpkg.path()),
            InstallKind::AptCli
        );
    }

    #[test]
    fn desktop_beside_is_a_sidecar_whatever_the_folder() {
        let dpkg = empty_dpkg();
        let asked = &std::cell::RefCell::new(Vec::new());
        let only = |want: &'static str| {
            move |p: &Path| {
                asked.borrow_mut().push(p.to_string_lossy().into_owned());
                p == Path::new(want)
            }
        };
        let none = |_: &str| None;

        // A custom NSIS folder, matched on every OS.
        let nsis = r"D:\Apps\Whiphand\whiphand.exe";
        assert_eq!(
            classify(
                Path::new(nsis),
                &none,
                dpkg.path(),
                &only(r"D:\Apps\Whiphand\whiphand-desktop.exe")
            ),
            InstallKind::Desktop
        );
        // Without the app beside it, the same folder is standalone.
        assert_eq!(
            classify(Path::new(nsis), &none, dpkg.path(), &|_| false),
            InstallKind::Standalone
        );
        // An unpacked Linux bundle in a folder of the user's.
        let tarball = "/opt/whiphand-desktop-0.21.0/whiphand";
        assert_eq!(
            classify(
                Path::new(tarball),
                &none,
                dpkg.path(),
                &only("/opt/whiphand-desktop-0.21.0/whiphand-desktop")
            ),
            InstallKind::Desktop
        );
        assert!(
            asked
                .borrow()
                .contains(&r"D:\Apps\Whiphand\whiphand-desktop.exe".to_owned()),
            "{:?}",
            asked.borrow()
        );
        // A workspace build has both in target/<profile>: still a source build.
        assert_eq!(
            classify(
                Path::new("/src/whip-hand/target/release/whiphand"),
                &none,
                dpkg.path(),
                &|_| true
            ),
            InstallKind::SourceBuild
        );
    }

    #[test]
    fn missing_dpkg_dir_is_not_an_error() {
        assert_eq!(
            classify_with(
                "/home/ann/.local/bin/whiphand",
                &[],
                Path::new("/nonexistent/dpkg/info")
            ),
            InstallKind::Standalone
        );
    }

    #[test]
    fn hints_name_the_way_to_update() {
        assert_eq!(
            InstallKind::Desktop.hint(),
            "Update it with the desktop app."
        );
        assert_eq!(
            InstallKind::Winget.hint(),
            "Update it with `winget upgrade PlainBytes.Whiphand`."
        );
        let apt = InstallKind::AptCli.hint();
        assert!(apt.contains("releases/latest"), "{apt}");
        assert!(apt.contains("sudo apt install ./whiphand-cli_"), "{apt}");
        assert!(InstallKind::SourceBuild.hint().contains("cargo install"));
        assert_eq!(
            InstallKind::Standalone.hint(),
            "Update it with `whiphand update`."
        );
        for kind in [
            InstallKind::Desktop,
            InstallKind::AptCli,
            InstallKind::Winget,
            InstallKind::SourceBuild,
            InstallKind::Standalone,
        ] {
            assert!(!kind.hint().contains('\n'), "{kind:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_resolved() {
        let root = tempfile::tempdir().unwrap();
        let macos = root.path().join("Whiphand.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let sidecar = macos.join("whiphand");
        std::fs::write(&sidecar, "").unwrap();
        let bin = root.path().join("home/.local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let link = bin.join("whiphand");
        std::os::unix::fs::symlink(&sidecar, &link).unwrap();

        let dpkg = empty_dpkg();
        assert_eq!(
            classify(&link, &|_| None, dpkg.path(), &|p| p.is_file()),
            InstallKind::Desktop
        );

        let target = root.path().join("src/target/release");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("whiphand"), "").unwrap();
        let link2 = bin.join("whiphand-dev");
        std::os::unix::fs::symlink(target.join("whiphand"), &link2).unwrap();
        assert_eq!(
            classify(&link2, &|_| None, dpkg.path(), &|p| p.is_file()),
            InstallKind::SourceBuild
        );

        // A plain file there stays standalone.
        let plain = bin.join("whiphand-plain");
        std::fs::write(&plain, "").unwrap();
        assert_eq!(
            classify(&plain, &|_| None, dpkg.path(), &|p| p.is_file()),
            InstallKind::Standalone
        );
    }
}
