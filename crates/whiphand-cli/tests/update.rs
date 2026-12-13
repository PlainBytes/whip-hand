//! `whiphand update [--check]` run as a built binary against a local HTTP
//! server standing in for the releases (`WHIPHAND_RELEASES_URL`). Each test
//! copies the binary into a temp folder, so it classifies as a standalone
//! install (the built one sits in `target/<profile>/`, a source build) and
//! can be replaced without touching the build.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use sha2::{Digest, Sha256};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const NEWER: &str = "99.0.0";
const EXE: &str = if cfg!(windows) {
    "whiphand.exe"
} else {
    "whiphand"
};

// ------------------------------------------------------------ test server

/// A raw HTTP/1.1 response: `status`, `headers`, a Content-Length and
/// `Connection: close`, then `body`.
fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut head = format!("HTTP/1.1 {status} X\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// Canned responses by path (404 otherwise), the paths requested, and a
/// count of accepted connections; stops when dropped.
struct Server {
    addr: SocketAddr,
    accepts: Arc<AtomicUsize>,
    paths: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
}

impl Server {
    fn start(routes: Vec<(String, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let paths = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (accepts, paths, stop) = (accepts.clone(), paths.clone(), stop.clone());
            thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    accepts.fetch_add(1, Ordering::SeqCst);
                    serve(stream, &routes, &paths);
                }
            });
        }
        Server {
            addr,
            accepts,
            paths,
            stop,
        }
    }

    /// The releases URL this server stands in for.
    fn base(&self) -> String {
        format!("http://{}/releases", self.addr)
    }

    fn accepts(&self) -> usize {
        self.accepts.load(Ordering::SeqCst)
    }

    fn paths(&self) -> Vec<String> {
        self.paths.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
    }
}

fn serve(mut stream: TcpStream, routes: &[(String, Vec<u8>)], paths: &Mutex<Vec<String>>) {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split(' ').nth(1).unwrap_or("").to_owned();
    paths.lock().unwrap().push(path.clone());
    let not_found = response(404, &[], b"");
    let reply = routes
        .iter()
        .find(|(p, _)| *p == path)
        .map_or(&not_found, |(_, r)| r);
    let _ = stream.write_all(reply);
    let _ = stream.flush();
}

// ---------------------------------------------------------------- helpers

/// The release asset for this platform, as the CLI names it; `None` where
/// no build is published (the tests that download skip there).
fn asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("whiphand-linux-x86_64"),
        ("linux", "aarch64") => Some("whiphand-linux-aarch64"),
        ("macos", "aarch64") => Some("whiphand-macos-aarch64"),
        ("windows", "x86_64") => Some("whiphand-windows-x86_64.exe"),
        _ => None,
    }
}

/// `/releases/latest`, redirecting to the tag of `version`.
fn latest(version: &str) -> (String, Vec<u8>) {
    let location = format!("/releases/tag/v{version}");
    (
        "/releases/latest".to_owned(),
        response(302, &[("Location", &location)], b""),
    )
}

/// The release `version`'s `SHA256SUMS`, listing `digest` for `asset`, and
/// the asset itself.
fn release(version: &str, asset: &str, digest: &str, body: &[u8]) -> Vec<(String, Vec<u8>)> {
    let sums = format!("{digest}  {asset}\n");
    vec![
        (
            format!("/releases/download/v{version}/SHA256SUMS"),
            response(200, &[], sums.as_bytes()),
        ),
        (
            format!("/releases/download/v{version}/{asset}"),
            response(200, &[], body),
        ),
    ]
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A temp folder in cargo's target tmp dir (`target/tmp/`, which is no
/// `target/<profile>/`), on the build's filesystem, so the binary can be
/// hard-linked there rather than copied: a debug build is large.
fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

/// The built binary at `dir/<rel>/whiphand`: a hard link, or a copy where
/// one can't be made. An update renames its new binary over the link, so the
/// build's own file is never written.
fn copy_binary(dir: &Path, rel: &str) -> PathBuf {
    let folder = dir.join(rel);
    std::fs::create_dir_all(&folder).unwrap();
    let exe = folder.join(EXE);
    let built = env!("CARGO_BIN_EXE_whiphand");
    if std::fs::hard_link(built, &exe).is_err() {
        std::fs::copy(built, &exe).unwrap();
    }
    exe
}

/// `exe update <args>` against `base`, with nothing from the environment
/// that would classify it otherwise or send it through a proxy.
fn update(exe: &Path, base: &str, args: &[&str]) -> Output {
    let mut cmd = Command::new(exe);
    cmd.arg("update")
        .args(args)
        .env("WHIPHAND_RELEASES_URL", base)
        .stdin(Stdio::null());
    for var in [
        "CARGO_TARGET_DIR",
        "APPDIR",
        "ALL_PROXY",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "all_proxy",
        "https_proxy",
        "http_proxy",
    ] {
        cmd.env_remove(var);
    }
    cmd.output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// ------------------------------------------------------------------ tests

#[test]
fn up_to_date_downloads_nothing() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    let server = Server::start(vec![latest(VERSION)]);
    let out = update(&exe, &server.base(), &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("up to date"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(server.paths(), ["/releases/latest"]);
}

#[test]
fn check_reports_a_newer_release_without_downloading() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    let before = std::fs::read(&exe).unwrap();
    let mut routes = vec![latest(NEWER)];
    routes.extend(release(NEWER, asset().unwrap_or("x"), &sha256(b"x"), b"x"));
    let server = Server::start(routes);
    let out = update(&exe, &server.base(), &["--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(stdout.contains(NEWER), "{stdout}");
    assert!(stdout.contains("available"), "{stdout}");
    assert_eq!(server.paths(), ["/releases/latest"]);
    assert_eq!(std::fs::read(&exe).unwrap(), before);
}

#[test]
fn check_says_up_to_date_when_it_is() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    let server = Server::start(vec![latest(VERSION)]);
    let out = update(&exe, &server.base(), &["--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("up to date"),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(server.paths(), ["/releases/latest"]);
}

/// The new release is a script answering `--version` with its version: what
/// the update checks before it swaps the binary in.
#[cfg(unix)]
#[test]
fn update_replaces_the_running_copy() {
    let Some(asset) = asset() else { return };
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    let script = format!("#!/bin/sh\necho {NEWER}\n");
    let mut routes = vec![latest(NEWER)];
    routes.extend(release(
        NEWER,
        asset,
        &sha256(script.as_bytes()),
        script.as_bytes(),
    ));
    let server = Server::start(routes);
    let out = update(&exe, &server.base(), &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(stdout.contains(NEWER), "{stdout}");
    assert!(stdout.contains("replaced"), "{stdout}");
    assert_eq!(
        server.paths(),
        [
            "/releases/latest".to_owned(),
            format!("/releases/download/v{NEWER}/SHA256SUMS"),
            format!("/releases/download/v{NEWER}/{asset}"),
        ]
    );
    let version = Command::new(&exe).arg("--version").output().unwrap();
    assert_eq!(text(&version.stdout).trim(), NEWER);
    assert_eq!(names(dir.path()), [EXE]);
}

#[test]
fn a_digest_mismatch_leaves_the_binary_as_it_was() {
    let Some(asset) = asset() else { return };
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    let before = std::fs::read(&exe).unwrap();
    let mut routes = vec![latest(NEWER)];
    routes.extend(release(NEWER, asset, &"0".repeat(64), b"not the release"));
    let server = Server::start(routes);
    let out = update(&exe, &server.base(), &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("checksum mismatch"), "{stderr}");
    assert_eq!(std::fs::read(&exe).unwrap(), before);
    assert_eq!(names(dir.path()), [EXE]);
}

#[test]
fn an_unreachable_server_is_one_line_naming_the_host() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    // A port nothing listens on.
    let addr = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let out = update(&exe, &format!("http://{addr}/releases"), &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert_eq!(stderr.trim_end().lines().count(), 1, "{stderr}");
    assert!(stderr.contains("127.0.0.1"), "{stderr}");
}

#[test]
fn a_desktop_sidecar_gets_the_desktop_hint_and_no_network() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "");
    let desktop = if cfg!(windows) {
        "whiphand-desktop.exe"
    } else {
        "whiphand-desktop"
    };
    std::fs::write(dir.path().join(desktop), b"").unwrap();
    let server = Server::start(vec![latest(NEWER)]);

    let out = update(&exe, &server.base(), &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("Update it with the desktop app."),
        "{stderr}"
    );

    let out = update(&exe, &server.base(), &["--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("Update it with the desktop app."),
        "{stdout}"
    );

    assert_eq!(server.accepts(), 0);
}

/// The update notice's background lookup is gated on stdout and stderr
/// being terminals: a standalone copy with every other gate open, its output
/// piped, connects nowhere and writes no state.
#[test]
fn piped_output_makes_no_update_check() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "bin");
    let home = dir.path().join("home");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&home).unwrap();
    let server = Server::start(vec![latest(NEWER)]);
    for args in [&["workflow-reference"][..], &["--version"]] {
        let mut cmd = Command::new(&exe);
        cmd.args(args)
            .env("WHIPHAND_RELEASES_URL", server.base())
            .env("WHIPHAND_CONFIG_HOME", &config)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .stdin(Stdio::null());
        for var in [
            "CI",
            "DO_NOT_TRACK",
            "WHIPHAND_NO_UPDATE_CHECK",
            "CARGO_TARGET_DIR",
            "APPDIR",
            "ALL_PROXY",
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "all_proxy",
            "https_proxy",
            "http_proxy",
        ] {
            cmd.env_remove(var);
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(!text(&out.stderr).contains(NEWER), "{}", text(&out.stderr));
    }
    assert_eq!(server.accepts(), 0);
    assert!(!config.join("update-check.json").exists());
    assert!(!home.join(".whiphand").join("update-check.json").exists());
}

#[test]
fn a_source_build_gets_the_rebuild_hint_and_no_network() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "target/release");
    let server = Server::start(vec![latest(NEWER)]);

    let out = update(&exe, &server.base(), &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("Rebuild it from source"), "{stderr}");

    let out = update(&exe, &server.base(), &["--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("Rebuild it from source"));

    assert_eq!(server.accepts(), 0);
}

/// `whiphand doctor` ends with a "Whiphand" section read from the cached
/// state alone: a seeded newer release shows, and no connection is made.
#[test]
fn doctor_shows_the_cached_release_without_the_network() {
    let dir = temp_dir();
    let exe = copy_binary(dir.path(), "bin");
    let home = dir.path().join("home");
    let config = dir.path().join("config");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let state = format!(r#"{{"checked_at":1,"latest":"{NEWER}","notified_at":1}}"#);
    std::fs::write(config.join("update-check.json"), &state).unwrap();
    let server = Server::start(vec![latest(NEWER)]);

    let mut cmd = Command::new(&exe);
    cmd.args(["doctor", "-C"])
        .arg(dir.path())
        .env("WHIPHAND_RELEASES_URL", server.base())
        .env("WHIPHAND_CONFIG_HOME", &config)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .stdin(Stdio::null());
    for var in [
        "CI",
        "DO_NOT_TRACK",
        "WHIPHAND_NO_UPDATE_CHECK",
        "CARGO_TARGET_DIR",
        "APPDIR",
        "ALL_PROXY",
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "all_proxy",
        "https_proxy",
        "http_proxy",
    ] {
        cmd.env_remove(var);
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let section = stdout
        .split("\nWhiphand\n")
        .nth(1)
        .unwrap_or_else(|| panic!("no Whiphand section: {stdout}"));
    assert!(
        section.contains(&format!("  version {VERSION}\n")),
        "{stdout}"
    );
    assert!(
        section.contains(&format!("  installed as standalone: {}", exe.display())),
        "{stdout}"
    );
    assert!(
        section.contains(&format!(
            "  updates: a newer release {NEWER} is out. Update it with `whiphand update`."
        )),
        "{stdout}"
    );
    assert_eq!(server.accepts(), 0);
    assert_eq!(
        std::fs::read_to_string(config.join("update-check.json")).unwrap(),
        state
    );
}
