// Minimal Tauri 2 app: the webview talks to the agent, which runs in-process
// (see agent.rs), through three commands. The fs plugin ships with an EMPTY static scope
// and is granted directory access only at runtime (see grant_workspace below).
use tauri::Manager;
use tauri_plugin_fs::FsExt;

mod agent;
mod editor;
mod notify;
// Pure helpers are exercised by tests on every OS; only macOS uses them at
// runtime, so the module is left out of non-macOS builds rather than dead.
#[cfg(any(target_os = "macos", test))]
mod shell_path;

// Checks the path canonicalizes to a real directory and refuses the
// filesystem root, but cannot verify it's the workspace the user actually
// opened — Rust has no independent record of that without coupling to the
// agent's state, which this design avoids. A compromised webview can still
// grant an arbitrary directory by calling this directly; the checks narrow
// that (no root, no non-directories, no unresolved symlinks) but don't close
// it. See docs/review-backlog.md.
#[tauri::command]
fn grant_workspace(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let dir = std::fs::canonicalize(&path).map_err(|e| e.to_string())?;
    if !dir.is_dir() {
        return Err(format!("not a directory: {}", dir.display()));
    }
    if dir.parent().is_none() {
        return Err("refusing to grant the filesystem root".into());
    }
    app.fs_scope()
        .allow_directory(&dir, true)
        .map_err(|e| e.to_string())
}

/// Which of the artifact matrix's self-updating shapes this running process
/// was installed as — the updater plugin can tell an update exists for any
/// install, but only `"nsis"`, `"appimage"` and `"app"` have a way to actually
/// apply one. `"deb"` covers everything else, including a `.deb` install
/// (Tauri's updater cannot install into one) and a binary just run in place —
/// on macOS that is a dev build run from `target/`, which is not a bundle.
///
/// The AppImage runtime sets `APPIMAGE` in its own process's environment
/// before exec-ing the contained app, and this process inherits it — the same
/// signal Tauri's own AppImage updater support uses internally. On macOS the
/// updater replaces the whole `.app`, so it needs the executable to sit in one
/// it can write to: a bundle run from the mounted .dmg or translocated out of
/// Downloads is read-only, so it gets the release-page link like a `.deb`.
#[tauri::command]
fn install_kind() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        if std::env::current_exe().is_ok_and(|exe| is_updatable_app_bundle(&exe)) {
            return "app";
        }
    }
    if cfg!(target_os = "windows") {
        "nsis"
    } else if std::env::var_os("APPIMAGE").is_some() {
        "appimage"
    } else {
        "deb"
    }
}

/// True when `path` is an executable inside a macOS app bundle, that is
/// `<name>.app/Contents/MacOS/<exe>`. Compared component by component, so it
/// holds for whatever separators `Path` parses; the `.app` suffix is
/// case-sensitive, as macOS itself treats it. Only macOS calls it at runtime;
/// tests run it on every OS.
#[cfg(any(target_os = "macos", test))]
fn is_app_bundle(path: &std::path::Path) -> bool {
    fn name_of(p: Option<&std::path::Path>) -> Option<&str> {
        p.and_then(|p| p.file_name()).and_then(|n| n.to_str())
    }
    let macos = path.parent();
    let contents = macos.and_then(|p| p.parent());
    let bundle = contents.and_then(|p| p.parent());
    name_of(macos) == Some("MacOS")
        && name_of(contents) == Some("Contents")
        && name_of(bundle).is_some_and(|n| n.len() > ".app".len() && n.ends_with(".app"))
}

/// True when `path` is an executable in an app bundle the updater can replace:
/// [`is_app_bundle`], and not somewhere macOS keeps read-only. That is a
/// mounted disk image under `/Volumes/` (the .dmg opened and the app run from
/// it) or an `AppTranslocation` folder, where Gatekeeper runs a quarantined
/// app that was never moved out of Downloads. Only macOS calls it at runtime;
/// tests run it on every OS.
#[cfg(any(target_os = "macos", test))]
fn is_updatable_app_bundle(path: &std::path::Path) -> bool {
    use std::path::Component;
    let mut components = path.components();
    let on_volume = components.next() == Some(Component::RootDir)
        && components.next() == Some(Component::Normal("Volumes".as_ref()));
    let translocated = path
        .components()
        .any(|c| c == Component::Normal("AppTranslocation".as_ref()));
    is_app_bundle(path) && !on_volume && !translocated
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // First, while the process is still single-threaded: it sets PATH.
    #[cfg(target_os = "macos")]
    shell_path::apply();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(agent::AgentState::default())
        .setup(|app| {
            app.state::<agent::AgentState>().start()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            grant_workspace,
            install_kind,
            editor::open_in_editor,
            notify::notify,
            agent::agent_attach,
            agent::agent_send,
            agent::agent_detach,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Whiphand desktop app")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<agent::AgentState>().shutdown();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{is_app_bundle, is_updatable_app_bundle};
    use std::path::Path;

    #[test]
    fn recognises_an_executable_inside_an_app_bundle() {
        assert!(is_app_bundle(Path::new(
            "/Applications/Whiphand.app/Contents/MacOS/whiphand"
        )));
        assert!(is_app_bundle(Path::new(
            "/Users/me/Downloads/My App.app/Contents/MacOS/whiphand"
        )));
        assert!(is_app_bundle(Path::new(
            "Whiphand.app/Contents/MacOS/whiphand"
        )));
    }

    #[test]
    fn rejects_paths_outside_an_app_bundle() {
        // A dev build run from target/.
        assert!(!is_app_bundle(Path::new(
            "/Users/me/whip-hand/target/debug/whiphand"
        )));
        // Not directly under Contents/MacOS.
        assert!(!is_app_bundle(Path::new(
            "/Applications/Whiphand.app/Contents/Resources/whiphand"
        )));
        assert!(!is_app_bundle(Path::new(
            "/Applications/Whiphand.app/Contents/MacOS/sub/whiphand"
        )));
        assert!(!is_app_bundle(Path::new(
            "/Applications/Whiphand.app/whiphand"
        )));
        // The bundle dir must end in a case-sensitive `.app` and have a name.
        assert!(!is_app_bundle(Path::new(
            "/Applications/Whiphand.APP/Contents/MacOS/whiphand"
        )));
        assert!(!is_app_bundle(Path::new(
            "/Applications/Whiphand/Contents/MacOS/whiphand"
        )));
        assert!(!is_app_bundle(Path::new(
            "/Applications/.app/Contents/MacOS/whiphand"
        )));
        assert!(!is_app_bundle(Path::new(
            "/Applications/Whiphand.app/contents/macos/whiphand"
        )));
        // Too short to hold a bundle at all.
        assert!(!is_app_bundle(Path::new("Contents/MacOS/whiphand")));
        assert!(!is_app_bundle(Path::new("/")));
        assert!(!is_app_bundle(Path::new("")));
    }

    #[test]
    fn an_app_bundle_outside_read_only_locations_is_updatable() {
        assert!(is_updatable_app_bundle(Path::new(
            "/Applications/Whiphand.app/Contents/MacOS/whiphand-desktop"
        )));
        assert!(is_updatable_app_bundle(Path::new(
            "/Users/me/Applications/Whiphand.app/Contents/MacOS/whiphand-desktop"
        )));
        // `Volumes` further down is an ordinary folder, not a mount.
        assert!(is_updatable_app_bundle(Path::new(
            "/Users/me/Volumes/Whiphand.app/Contents/MacOS/whiphand-desktop"
        )));
    }

    #[test]
    fn an_app_bundle_on_a_mounted_image_or_translocated_is_not_updatable() {
        assert!(!is_updatable_app_bundle(Path::new(
            "/Volumes/Whiphand/Whiphand.app/Contents/MacOS/whiphand-desktop"
        )));
        assert!(!is_updatable_app_bundle(Path::new(
            "/private/var/folders/ab/cd/T/AppTranslocation/0A1B-2C3D/d/Whiphand.app/Contents/MacOS/whiphand-desktop"
        )));
        // Not a bundle at all stays not updatable.
        assert!(!is_updatable_app_bundle(Path::new(
            "/Users/me/whip-hand/target/debug/whiphand-desktop"
        )));
    }
}
