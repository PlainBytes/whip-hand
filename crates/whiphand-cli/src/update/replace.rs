//! `whiphand update`'s swap: download a release's binary beside the running
//! one, check it against the release's `SHA256SUMS`, check that it runs and
//! says the expected version, and only then move it into place. Any failure
//! before the move leaves the installed binary as it was, byte for byte, and
//! takes the download with it.
//!
//! Only a [`Standalone`](super::install_kind::InstallKind::Standalone)
//! install is replaced: the caller classifies the binary first (classify
//! resolves symlinks, as [`install`] does) and calls this only for that kind.
//!
//! The files this code creates, all in the binary's own folder, so a rename
//! never crosses a filesystem:
//! - `.whiphand-update-<pid>-<n>` (`.exe` on Windows): the probe and the
//!   download, removed on every path out; one a crash left behind is swept
//!   by a later run once it is [`STALE_AFTER`] old.
//! - `<exe name>.old` (or `<exe name>.old-<pid>-<n>`), Windows only: the
//!   replaced binary, renamed aside because a running `.exe` can be renamed
//!   but not overwritten; removed right away if nothing runs it, else swept
//!   by a later run. `install.ps1` uses the same `whiphand.exe.old`.
//!
//! The sweep removes only those exact name shapes, and `.old` files only on
//! Windows (unix never makes one), so a user's own `whiphand.old` backup or
//! `.whiphand-update-notes` stays.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use semver::Version;
use sha2::{Digest, Sha256};
use ureq::Agent;

use super::release::{asset_digest, asset_url, current_asset, sums_url};

/// The prefix of every temporary file this code creates.
const TEMP_PREFIX: &str = ".whiphand-update-";

/// How old a temporary file must be before a later run sweeps it: older than
/// any run could still be using it (a download gives up after 5 minutes).
pub(crate) const STALE_AFTER: Duration = Duration::from_secs(15 * 60);

/// How long the new binary gets to answer `--version`.
const VERSION_TIMEOUT: Duration = Duration::from_secs(15);

/// How long its output may stay open once it has exited.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// Tries, and the pause between them, for moving the new `.exe` in on
/// Windows, where antivirus often holds a just-run binary for a moment.
const MOVE_IN_TRIES: u32 = 5;
const MOVE_IN_PAUSE: Duration = Duration::from_millis(250);

/// The most a `SHA256SUMS` or a binary may weigh.
const SUMS_LIMIT: u64 = 1 << 20;
const ASSET_LIMIT: u64 = 512 << 20;

/// What [`install`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// The file replaced: the binary itself, or what its symlink points at.
    pub(crate) replaced: PathBuf,
    /// The symlink the binary was run through, when it was one (its target,
    /// [`Outcome::replaced`], is what changed; the link is untouched).
    pub(crate) via_link: Option<PathBuf>,
    /// The version now installed.
    pub(crate) version: Version,
}

/// Replace the binary at `exe` (`std::env::current_exe()`) with release
/// `version`'s build for this platform from `base`, downloaded with
/// `agent` (the `Download` profile).
///
/// Assumes the caller has classified `exe` as `Standalone`. When `exe` is a
/// symlink, its target is replaced, not the link, and the outcome says so.
pub(crate) fn install(
    agent: &Agent,
    base: &str,
    version: &Version,
    exe: &Path,
) -> Result<Outcome, String> {
    let asset = current_asset().ok_or_else(|| {
        format!(
            "no release build for {}/{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    install_asset(agent, base, version, asset, exe, VERSION_TIMEOUT)
}

/// [`install`] for a given asset and `--version` time limit.
fn install_asset(
    agent: &Agent,
    base: &str,
    version: &Version,
    asset: &str,
    exe: &Path,
    version_timeout: Duration,
) -> Result<Outcome, String> {
    let (target, via_link) = resolve_target(exe)?;
    let (dir, name) = split(&target)?;
    sweep(dir, name, SystemTime::now(), cfg!(windows));
    probe_writable(dir, &target)?;

    let sums_url = sums_url(base, version);
    let sums = fetch_text(agent, &sums_url)?;
    let expected = asset_digest(&sums, asset).map_err(|e| format!("{e} ({sums_url})"))?;

    let url = asset_url(base, version, asset);
    let mut temp = Temp::create(dir)?;
    let actual = download(agent, &url, temp.file())?;
    if actual != expected {
        return Err(format!(
            "checksum mismatch for {asset}: SHA256SUMS lists {expected}, the download \
             hashes to {actual}; nothing was replaced"
        ));
    }
    let new = temp.close();
    make_executable(new.path(), &target)?;
    check_version(new.path(), version, version_timeout)?;
    swap(new.path(), &target)?;
    new.keep();
    Ok(Outcome {
        replaced: target,
        via_link,
        version: version.clone(),
    })
}

/// The file to replace: `exe`, or the file its symlink resolves to (with the
/// link), so the swap happens beside the real binary.
fn resolve_target(exe: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    let is_link = fs::symlink_metadata(exe).is_ok_and(|m| m.file_type().is_symlink());
    if !is_link {
        return Ok((exe.to_path_buf(), None));
    }
    let target = fs::canonicalize(exe)
        .map_err(|e| format!("cannot resolve the symlink {}: {e}", exe.display()))?;
    Ok((target, Some(exe.to_path_buf())))
}

/// The folder and file name of `target`.
fn split(target: &Path) -> Result<(&Path, &OsStr), String> {
    match (target.parent(), target.file_name()) {
        (Some(dir), Some(name)) => {
            let dir = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            };
            Ok((dir, name))
        }
        _ => Err(format!("{} is not a file path", target.display())),
    }
}

/// A fresh `.whiphand-update-<pid>-<n>` path in `dir`.
fn temp_path(dir: &Path) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(
        "{TEMP_PREFIX}{}-{n}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ))
}

/// `<name>.old` in `dir`.
fn old_path(dir: &Path, name: &OsStr) -> PathBuf {
    let mut old = name.to_owned();
    old.push(".old");
    dir.join(old)
}

/// Remove what earlier runs left in `dir`: temporary files
/// (`.whiphand-update-<digits>-<digits>`, `.exe` or not) [`STALE_AFTER`] old,
/// since a younger one may be another run's download, and, with
/// `aside_files` (Windows, the only place [`swap_aside`] runs), `<name>.old`
/// and `<name>.old-<digits>-<digits>`. No other name is touched. Anything
/// that won't go (a `.old` a running whiphand still holds) is left for next
/// time. Returns the paths removed.
fn sweep(dir: &Path, name: &OsStr, now: SystemTime, aside_files: bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let old = old_path(Path::new(""), name);
    let old = old.as_os_str().to_string_lossy().into_owned();
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let ours = if is_temp_name(&file_name) {
            meta.modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|age| age >= STALE_AFTER)
        } else {
            aside_files && is_aside_name(&file_name, &old)
        };
        if ours && fs::remove_file(entry.path()).is_ok() {
            removed.push(entry.path());
        }
    }
    removed
}

/// `.whiphand-update-<digits>-<digits>`, with or without `.exe`.
fn is_temp_name(name: &str) -> bool {
    name.strip_prefix(TEMP_PREFIX)
        .is_some_and(|rest| is_number_pair(rest.strip_suffix(".exe").unwrap_or(rest)))
}

/// `<old>` itself or `<old>-<digits>-<digits>`.
fn is_aside_name(name: &str, old: &str) -> bool {
    match name.strip_prefix(old) {
        Some("") => true,
        Some(rest) => rest.strip_prefix('-').is_some_and(is_number_pair),
        None => false,
    }
}

/// `<digits>-<digits>`.
fn is_number_pair(text: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    text.split_once('-')
        .is_some_and(|(a, b)| digits(a) && digits(b))
}

/// Create and remove a file in `dir`, so a folder this user can't write
/// fails before anything is downloaded.
fn probe_writable(dir: &Path, target: &Path) -> Result<(), String> {
    let probe = temp_path(dir);
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!(
            "cannot write to {} ({e}), so {} cannot be replaced there; {}",
            dir.display(),
            target.display(),
            if cfg!(windows) {
                "run whiphand update from an elevated terminal, or reinstall with \
                 install.ps1 into a folder you own"
            } else {
                "run whiphand update as a user who can write there (e.g. with sudo), or \
                 reinstall with install.sh into a folder you own"
            }
        )),
    }
}

/// `url`'s body as text.
fn fetch_text(agent: &Agent, url: &str) -> Result<String, String> {
    agent
        .get(url)
        .call()
        .map_err(|e| format!("could not download {url}: {e}"))?
        .body_mut()
        .with_config()
        .limit(SUMS_LIMIT)
        .read_to_string()
        .map_err(|e| format!("could not read {url}: {e}"))
}

/// Stream `url` into `file`, returning its lowercase hex SHA-256. An empty
/// body is an error.
fn download(agent: &Agent, url: &str, file: &mut File) -> Result<String, String> {
    let mut res = agent
        .get(url)
        .call()
        .map_err(|e| format!("could not download {url}: {e}"))?;
    let mut reader = res.body_mut().with_config().limit(ASSET_LIMIT).reader();
    let read_err = |e: io::Error| format!("could not download {url}: {e}");
    let (digest, len) = hash_copy(&mut reader, file).map_err(read_err)?;
    if len == 0 {
        return Err(format!("{url} was empty; nothing was replaced"));
    }
    Ok(digest)
}

/// Copy `from` into `to` (then flush it to disk), hashing as it goes:
/// (lowercase hex SHA-256, bytes copied).
fn hash_copy(from: &mut dyn Read, to: &mut File) -> io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut len = 0u64;
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        to.write_all(&buf[..n])?;
        len += n as u64;
    }
    to.sync_all()?;
    let digest = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((digest, len))
}

/// A temporary file in the binary's folder, removed on drop unless kept.
struct Temp {
    path: PathBuf,
    file: Option<File>,
}

impl Temp {
    fn create(dir: &Path) -> Result<Self, String> {
        let path = temp_path(dir);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
        Ok(Temp {
            path,
            file: Some(file),
        })
    }

    fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("the temp file is open")
    }

    /// Close the file (a file open for writing can't be run on Linux).
    fn close(mut self) -> Self {
        self.file = None;
        self
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// The file was moved into place: nothing to remove.
    fn keep(mut self) {
        self.path = PathBuf::new();
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        self.file = None;
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// On unix, give `path` the permission bits of the binary it will replace
/// (0755 if there is none), plus the owner's execute bit; the owner is left
/// as it is. Nothing to do on Windows.
fn make_executable(path: &Path, replaces: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(replaces).map_or(0o755, |m| m.permissions().mode() & 0o777);
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o100))
            .map_err(|e| format!("cannot make {} executable: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = (path, replaces);
    Ok(())
}

/// Run `path --version` and require it to exit 0 within `timeout` and to
/// print `version` (as a word, with or without a `v`).
fn check_version(path: &Path, version: &Version, timeout: Duration) -> Result<(), String> {
    let fail = |why: String| {
        format!("the downloaded binary {why}, so it was not installed (expected version {version})")
    };
    let mut child = spawn_version(path).map_err(|e| fail(format!("would not start ({e})")))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    // Read on a thread that reports back, so a child (or something it
    // started) that keeps stdout open can't hold the update up.
    let (sent, output) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = sent.send(out);
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail(format!(
                    "did not answer --version within {}s",
                    timeout.as_secs_f32()
                )));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(fail(format!("could not be waited for ({e})"))),
        }
    };
    if !status.success() {
        return Err(fail(format!("failed --version ({status})")));
    }
    let Ok(out) = output.recv_timeout(OUTPUT_GRACE) else {
        return Err(fail("exited but kept its --version output open".to_owned()));
    };
    let out = String::from_utf8_lossy(&out);
    let want = version.to_string();
    let says = out
        .split_whitespace()
        .any(|word| word.strip_prefix('v').unwrap_or(word) == want);
    if !says {
        return Err(fail(format!("answered --version with {:?}", out.trim())));
    }
    Ok(())
}

/// Start `path --version`. On Linux an exec can briefly fail as "text file
/// busy" while another thread's fork still holds the just-closed write
/// handle, so that is retried.
fn spawn_version(path: &Path) -> io::Result<std::process::Child> {
    let mut tries = 0;
    loop {
        let res = Command::new(path)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        match res {
            Err(e) if is_text_busy(&e) && tries < 20 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            res => return res,
        }
    }
}

/// `ETXTBSY` (26 on Linux and macOS; on Windows 26 means something else).
#[cfg(unix)]
fn is_text_busy(e: &io::Error) -> bool {
    e.raw_os_error() == Some(26)
}

#[cfg(not(unix))]
fn is_text_busy(_: &io::Error) -> bool {
    false
}

/// Move `new` over `target`: one atomic rename on unix (a running binary
/// keeps its old inode), then the folder synced, where the filesystem can,
/// so the rename survives a power cut; rename-aside on Windows, where a running `.exe` can't be
/// replaced.
fn swap(new: &Path, target: &Path) -> Result<(), String> {
    let (dir, name) = split(target)?;
    if cfg!(windows) {
        return swap_aside(&RealFs, new, target, &aside_path(dir, name));
    }
    fs::rename(new, target)
        .map_err(|e| format!("cannot move the new binary to {}: {e}", target.display()))?;
    // Best effort: the rename has happened, so the update did too. Some
    // filesystems (FUSE, 9p, vboxsf) can't sync a folder at all, and
    // reporting a failure there would have the user retry an update that
    // already worked.
    let _ = File::open(dir).and_then(|d| d.sync_all());
    Ok(())
}

/// Where the current binary goes aside: `<name>.old`, unless one is still
/// there (the sweep could not remove it: something runs it), then a unique
/// `<name>.old-<pid>-<n>`.
fn aside_path(dir: &Path, name: &OsStr) -> PathBuf {
    let old = old_path(dir, name);
    if fs::symlink_metadata(&old).is_err() {
        return old;
    }
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let mut unique = old.into_os_string();
    unique.push(format!(
        "-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(unique)
}

/// The file operations [`swap_aside`] needs, so its rollback can be tested
/// with failures a real filesystem won't produce on demand.
trait SwapFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    fn pause(&self, how_long: Duration);
}

struct RealFs;

impl SwapFs for RealFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
    fn pause(&self, how_long: Duration) {
        std::thread::sleep(how_long);
    }
}

/// Rename `target` to `old`, then `new` to `target` (up to
/// [`MOVE_IN_TRIES`] times, [`MOVE_IN_PAUSE`] apart); if that never works,
/// rename `old` back. `old` is then removed if it can be (a running
/// `.exe` can't: a later sweep takes it). A missing `target` just gets `new`.
fn swap_aside(fs: &dyn SwapFs, new: &Path, target: &Path, old: &Path) -> Result<(), String> {
    let moved_aside = match fs.rename(target, old) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => {
            return Err(format!(
                "cannot move {} aside to {}: {e}; nothing was replaced",
                target.display(),
                old.display()
            ));
        }
    };
    let mut moved_in = fs.rename(new, target);
    for _ in 1..MOVE_IN_TRIES {
        if moved_in.is_ok() {
            break;
        }
        fs.pause(MOVE_IN_PAUSE);
        moved_in = fs.rename(new, target);
    }
    if let Err(e) = moved_in {
        if !moved_aside {
            return Err(format!(
                "cannot move the new binary to {}: {e}",
                target.display()
            ));
        }
        return match fs.rename(old, target) {
            Ok(()) => Err(format!(
                "cannot move the new binary to {}: {e}; the old one was put back",
                target.display()
            )),
            Err(back) => Err(format!(
                "cannot move the new binary to {}: {e}, nor put the old one back ({back}); \
                 it is at {}: rename it to {}",
                target.display(),
                old.display(),
                target.display()
            )),
        };
    }
    if moved_aside {
        let _ = fs.remove(old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::http::{Profile, agent_with_proxy};
    use crate::update::test_server::{TestServer, response};
    use std::cell::{Cell, RefCell};

    const ASSET: &str = "whiphand-test-asset";
    const ORIGINAL: &str = "the original binary\n";

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    /// A folder with a binary named like the real one, holding [`ORIGINAL`].
    fn installed() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir
            .path()
            .join(format!("whiphand{}", std::env::consts::EXE_SUFFIX));
        fs::write(&exe, ORIGINAL).unwrap();
        (dir, exe)
    }

    /// A server for release 0.22.0 at `/releases` with `sums` and `binary`.
    fn release(sums: &str, binary: &[u8]) -> TestServer {
        let binary = String::from_utf8(binary.to_vec()).unwrap();
        TestServer::start(vec![
            (
                "/releases/download/v0.22.0/SHA256SUMS",
                response(200, &[], sums),
            ),
            (
                "/releases/download/v0.22.0/whiphand-test-asset",
                response(200, &[], &binary),
            ),
        ])
    }

    fn run(server: &TestServer, exe: &Path) -> Result<Outcome, String> {
        run_with(server, exe, Duration::from_secs(10))
    }

    fn run_with(server: &TestServer, exe: &Path, timeout: Duration) -> Result<Outcome, String> {
        let base = server.url("/releases");
        let agent = agent_with_proxy(Profile::Download, &base, None);
        install_asset(&agent, &base, &v("0.22.0"), ASSET, exe, timeout)
    }

    /// The folder's file names, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn exe_name() -> String {
        format!("whiphand{}", std::env::consts::EXE_SUFFIX)
    }

    /// A shell script standing in for a release binary.
    #[cfg(unix)]
    fn script(body: &str) -> Vec<u8> {
        format!("#!/bin/sh\n{body}\n").into_bytes()
    }

    #[cfg(unix)]
    #[test]
    fn a_good_update_replaces_the_binary() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, exe) = installed();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let binary = script("echo 'whiphand 0.22.0'");
        let server = release(&format!("{}  {ASSET}\n", hex(&binary)), &binary);
        let outcome = run(&server, &exe).unwrap();
        assert_eq!(
            outcome,
            Outcome {
                replaced: exe.clone(),
                via_link: None,
                version: v("0.22.0"),
            }
        );
        assert_eq!(fs::read(&exe).unwrap(), binary);
        assert_eq!(
            fs::metadata(&exe).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(names(dir.path()), [exe_name()]);
        assert_eq!(
            server.paths(),
            [
                "/releases/download/v0.22.0/SHA256SUMS",
                "/releases/download/v0.22.0/whiphand-test-asset"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_new_binary_keeps_the_old_ones_mode() {
        use std::os::unix::fs::PermissionsExt;
        for (before, after) in [(0o700, 0o700), (0o750, 0o750), (0o644, 0o744)] {
            let (_dir, exe) = installed();
            fs::set_permissions(&exe, fs::Permissions::from_mode(before)).unwrap();
            let binary = script("echo 'whiphand 0.22.0'");
            let server = release(&format!("{}  {ASSET}\n", hex(&binary)), &binary);
            run(&server, &exe).unwrap();
            let mode = fs::metadata(&exe).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, after, "{before:o}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn output_held_open_after_exit_does_not_hang() {
        let (dir, exe) = installed();
        // The background sleep keeps stdout open after the script exits.
        let binary = script("sleep 20 &\necho 'whiphand 0.22.0'");
        let server = release(&format!("{}  {ASSET}\n", hex(&binary)), &binary);
        let start = Instant::now();
        let err = run(&server, &exe).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(err.contains("kept its --version output open"), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
        assert_eq!(names(dir.path()), [exe_name()]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_binary_has_its_target_replaced() {
        let (dir, exe) = installed();
        let bin = tempfile::tempdir().unwrap();
        let link = bin.path().join("whiphand");
        std::os::unix::fs::symlink(&exe, &link).unwrap();
        let binary = script("echo 'whiphand v0.22.0'");
        let server = release(&format!("{} *{ASSET}\n", hex(&binary)), &binary);
        let outcome = run(&server, &link).unwrap();
        let real = fs::canonicalize(&exe).unwrap();
        assert_eq!(outcome.replaced, real);
        assert_eq!(outcome.via_link, Some(link.clone()));
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&exe).unwrap(), binary);
        assert_eq!(names(dir.path()), ["whiphand"]);
        assert_eq!(names(bin.path()), ["whiphand"]);
    }

    #[test]
    fn a_digest_mismatch_leaves_the_original() {
        let (dir, exe) = installed();
        let binary = b"not what was signed";
        let expected = hex(b"something else");
        let server = release(&format!("{expected}  {ASSET}\n"), binary);
        let err = run(&server, &exe).unwrap_err();
        assert!(
            err.starts_with("checksum mismatch for whiphand-test-asset"),
            "{err}"
        );
        assert!(err.contains(&expected), "{err}");
        assert!(err.contains(&hex(binary)), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
        assert_eq!(names(dir.path()), [exe_name()]);
    }

    #[test]
    fn a_missing_sums_line_downloads_nothing() {
        let (dir, exe) = installed();
        let server = release(&format!("{}  whiphand-other\n", hex(b"x")), b"x");
        let err = run(&server, &exe).unwrap_err();
        assert!(
            err.starts_with("SHA256SUMS lists no whiphand-test-asset"),
            "{err}"
        );
        assert_eq!(server.paths(), ["/releases/download/v0.22.0/SHA256SUMS"]);
        assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
        assert_eq!(names(dir.path()), [exe_name()]);
    }

    #[test]
    fn a_missing_sums_file_is_an_error() {
        let (dir, exe) = installed();
        let server = TestServer::start(vec![]);
        let err = run(&server, &exe).unwrap_err();
        assert!(err.starts_with("could not download"), "{err}");
        assert!(err.contains("SHA256SUMS"), "{err}");
        assert_eq!(names(dir.path()), [exe_name()]);
    }

    #[test]
    fn an_empty_download_is_an_error() {
        let (dir, exe) = installed();
        let server = release(&format!("{}  {ASSET}\n", hex(b"")), b"");
        let err = run(&server, &exe).unwrap_err();
        assert!(err.ends_with("was empty; nothing was replaced"), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
        assert_eq!(names(dir.path()), [exe_name()]);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_version_check_keeps_the_original() {
        for (body, why) in [
            ("echo 'whiphand 0.22.0'; exit 3", "failed --version"),
            (
                "echo 'whiphand 0.21.0'",
                "answered --version with \"whiphand 0.21.0\"",
            ),
            ("echo 'whiphand 0.22.0-rc.1'", "answered --version"),
        ] {
            let (dir, exe) = installed();
            let binary = script(body);
            let server = release(&format!("{}  {ASSET}\n", hex(&binary)), &binary);
            let err = run(&server, &exe).unwrap_err();
            assert!(err.contains(why), "{body}: {err}");
            assert!(
                err.contains("was not installed (expected version 0.22.0)"),
                "{err}"
            );
            assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
            assert_eq!(names(dir.path()), [exe_name()]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_hanging_version_check_times_out() {
        let (dir, exe) = installed();
        let binary = script("exec sleep 30");
        let server = release(&format!("{}  {ASSET}\n", hex(&binary)), &binary);
        let start = Instant::now();
        let err = run_with(&server, &exe, Duration::from_millis(300)).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(err.contains("did not answer --version within"), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
        assert_eq!(names(dir.path()), [exe_name()]);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_fails_before_downloading() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, exe) = installed();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes anyway: then there is nothing to test.
        let as_root = File::create(dir.path().join("probe")).is_ok();
        if !as_root {
            let server = release("", b"");
            let err = run(&server, &exe).unwrap_err();
            assert!(err.starts_with("cannot write to"), "{err}");
            assert!(err.contains("sudo"), "{err}");
            assert_eq!(server.accepts(), 0);
            assert_eq!(fs::read_to_string(&exe).unwrap(), ORIGINAL);
        }
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Files in a fresh folder, each `age` old as of `now`.
    fn folder_with(files: &[(&str, Duration)], now: SystemTime) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, age) in files {
            File::create(dir.path().join(name))
                .unwrap()
                .set_modified(now - *age)
                .unwrap();
        }
        dir
    }

    fn swept(dir: &Path, name: &str, now: SystemTime, aside_files: bool) -> Vec<String> {
        let mut removed: Vec<String> = sweep(dir, OsStr::new(name), now, aside_files)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        removed.sort();
        removed
    }

    const STALE: Duration = Duration::from_secs(16 * 60);
    const YOUNG: Duration = Duration::from_secs(60);

    /// Names close to the ones this code makes, which a user may well have.
    const LOOK_ALIKES: &[&str] = &[
        ".whiphand-update-notes",
        ".whiphand-update-1",
        ".whiphand-update-1-",
        ".whiphand-update--1",
        ".whiphand-update-1-2.bak",
        ".whiphand-update-1-2.exe.bak",
        ".whiphand-update-a-2",
        ".whiphand.new",
        "whiphand.exe.old-backup",
        "whiphand.exe.old-1",
        "whiphand.exe.old-1-2-3",
        "whiphand.exe.older",
        "whiphand.exe.old.bak",
        "other.exe.old",
        "whiphand.old",
        "whiphand.old-1-2",
    ];

    #[test]
    fn the_sweep_removes_only_stale_leftovers_on_windows() {
        let now = SystemTime::now();
        let dir = folder_with(
            &[
                (".whiphand-update-1-0", STALE),
                (".whiphand-update-2-0.exe", STALE),
                (".whiphand-update-3-0.exe", YOUNG),
                ("whiphand.exe.old", YOUNG),
                ("whiphand.exe.old-12-3", YOUNG),
                ("whiphand.exe", STALE),
            ],
            now,
        );
        fs::create_dir(dir.path().join(".whiphand-update-4-0")).unwrap();
        assert_eq!(
            swept(dir.path(), "whiphand.exe", now, true),
            [
                ".whiphand-update-1-0",
                ".whiphand-update-2-0.exe",
                "whiphand.exe.old",
                "whiphand.exe.old-12-3"
            ]
        );
        assert_eq!(
            names(dir.path()),
            [
                ".whiphand-update-3-0.exe",
                ".whiphand-update-4-0",
                "whiphand.exe"
            ]
        );
    }

    #[test]
    fn the_sweep_keeps_old_files_on_unix() {
        let now = SystemTime::now();
        let dir = folder_with(
            &[
                (".whiphand-update-1-0", STALE),
                ("whiphand.old", STALE),
                ("whiphand.old-12-3", STALE),
                ("whiphand", STALE),
            ],
            now,
        );
        assert_eq!(
            swept(dir.path(), "whiphand", now, false),
            [".whiphand-update-1-0"]
        );
        assert_eq!(
            names(dir.path()),
            ["whiphand", "whiphand.old", "whiphand.old-12-3"]
        );
    }

    #[test]
    fn look_alike_user_files_survive_the_sweep() {
        let now = SystemTime::now();
        for (name, aside_files) in [("whiphand.exe", true), ("whiphand", false)] {
            let files: Vec<(&str, Duration)> = LOOK_ALIKES.iter().map(|n| (*n, STALE)).collect();
            let dir = folder_with(&files, now);
            assert_eq!(
                swept(dir.path(), name, now, aside_files),
                Vec::<String>::new(),
                "{name}"
            );
            assert_eq!(names(dir.path()).len(), LOOK_ALIKES.len());
        }
    }

    #[test]
    fn an_update_sweeps_leftovers_first() {
        let (dir, exe) = installed();
        let stale = dir.path().join(".whiphand-update-99-0");
        File::create(&stale)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        let old = old_path(dir.path(), exe.file_name().unwrap());
        fs::write(&old, "old").unwrap();
        for name in LOOK_ALIKES {
            fs::write(dir.path().join(name), "mine").unwrap();
        }
        // It then fails on the missing sums line; the sweep has happened.
        let server = release("", b"");
        run(&server, &exe).unwrap_err();
        let mut want: Vec<String> = LOOK_ALIKES.iter().map(|n| (*n).to_owned()).collect();
        want.push(exe_name());
        // Only Windows makes (and so sweeps) a `.old`.
        if cfg!(not(windows)) {
            want.push(old.file_name().unwrap().to_string_lossy().into_owned());
        }
        want.sort();
        want.dedup();
        assert_eq!(names(dir.path()), want);
    }

    #[test]
    fn the_aside_name_is_unique_while_an_old_one_stays() {
        let dir = tempfile::tempdir().unwrap();
        let name = OsStr::new("whiphand.exe");
        let first = aside_path(dir.path(), name);
        assert_eq!(first, dir.path().join("whiphand.exe.old"));
        fs::write(&first, "locked").unwrap();
        let second = aside_path(dir.path(), name);
        let second = second.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            second.starts_with(&format!("whiphand.exe.old-{}-", std::process::id())),
            "{second}"
        );
        assert!(is_aside_name(&second, "whiphand.exe.old"), "{second}");
    }

    #[test]
    fn temp_names_are_what_the_sweep_matches() {
        let dir = Path::new("d");
        for _ in 0..2 {
            let path = temp_path(dir);
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            assert!(is_temp_name(&name), "{name}");
        }
    }

    /// A [`SwapFs`] on a real folder that fails chosen renames a number of
    /// times (`u32::MAX`: always) and records every call.
    struct FlakyFs {
        fail: Vec<(PathBuf, PathBuf, Cell<u32>)>,
        fail_remove: bool,
        calls: RefCell<Vec<String>>,
    }

    impl SwapFs for FlakyFs {
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
            self.calls
                .borrow_mut()
                .push(format!("rename {} {}", name(from), name(to)));
            if let Some((_, _, left)) = self.fail.iter().find(|(f, t, _)| f == from && t == to)
                && left.get() > 0
            {
                if left.get() != ALWAYS {
                    left.set(left.get() - 1);
                }
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
            }
            fs::rename(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            self.calls.borrow_mut().push(format!("remove {name}"));
            if self.fail_remove {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "in use"));
            }
            fs::remove_file(path)
        }
        fn pause(&self, how_long: Duration) {
            self.calls
                .borrow_mut()
                .push(format!("pause {}ms", how_long.as_millis()));
        }
    }

    struct Swap {
        _dir: tempfile::TempDir,
        new: PathBuf,
        target: PathBuf,
        old: PathBuf,
    }

    fn swap_files() -> Swap {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        let (new, target, old) = (p("new.exe"), p("whiphand.exe"), p("whiphand.exe.old"));
        fs::write(&new, "new").unwrap();
        fs::write(&target, "current").unwrap();
        Swap {
            _dir: dir,
            new,
            target,
            old,
        }
    }

    fn flaky(fail: Vec<(&Path, &Path, u32)>, fail_remove: bool) -> FlakyFs {
        FlakyFs {
            fail: fail
                .into_iter()
                .map(|(f, t, n)| (f.to_path_buf(), t.to_path_buf(), Cell::new(n)))
                .collect(),
            fail_remove,
            calls: RefCell::new(Vec::new()),
        }
    }

    const ALWAYS: u32 = u32::MAX;

    #[test]
    fn swap_aside_moves_the_old_one_out_and_removes_it() {
        let s = swap_files();
        let fs_ = flaky(vec![], false);
        swap_aside(&fs_, &s.new, &s.target, &s.old).unwrap();
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "new");
        assert!(!s.old.exists() && !s.new.exists());
        assert_eq!(
            *fs_.calls.borrow(),
            [
                "rename whiphand.exe whiphand.exe.old",
                "rename new.exe whiphand.exe",
                "remove whiphand.exe.old"
            ]
        );
    }

    #[test]
    fn swap_aside_leaves_a_locked_old_one_for_the_sweep() {
        let s = swap_files();
        swap_aside(&flaky(vec![], true), &s.new, &s.target, &s.old).unwrap();
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "new");
        assert_eq!(fs::read_to_string(&s.old).unwrap(), "current");
    }

    #[test]
    fn swap_aside_retries_a_briefly_locked_move_in() {
        let s = swap_files();
        let fs_ = flaky(vec![(&s.new, &s.target, 2)], false);
        swap_aside(&fs_, &s.new, &s.target, &s.old).unwrap();
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "new");
        assert!(!s.old.exists() && !s.new.exists());
        assert_eq!(
            *fs_.calls.borrow(),
            [
                "rename whiphand.exe whiphand.exe.old",
                "rename new.exe whiphand.exe",
                "pause 250ms",
                "rename new.exe whiphand.exe",
                "pause 250ms",
                "rename new.exe whiphand.exe",
                "remove whiphand.exe.old"
            ]
        );
    }

    #[test]
    fn swap_aside_rolls_back_when_the_new_one_wont_move() {
        let s = swap_files();
        let fs_ = flaky(vec![(&s.new, &s.target, ALWAYS)], false);
        let err = swap_aside(&fs_, &s.new, &s.target, &s.old).unwrap_err();
        assert!(err.ends_with("the old one was put back"), "{err}");
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "current");
        assert!(!s.old.exists());
        let mut want = vec!["rename whiphand.exe whiphand.exe.old".to_owned()];
        for i in 0..MOVE_IN_TRIES {
            if i > 0 {
                want.push("pause 250ms".to_owned());
            }
            want.push("rename new.exe whiphand.exe".to_owned());
        }
        want.push("rename whiphand.exe.old whiphand.exe".to_owned());
        assert_eq!(*fs_.calls.borrow(), want);
    }

    #[test]
    fn swap_aside_names_the_old_one_when_rollback_fails() {
        let s = swap_files();
        let fs_ = flaky(
            vec![(&s.new, &s.target, ALWAYS), (&s.old, &s.target, ALWAYS)],
            false,
        );
        let err = swap_aside(&fs_, &s.new, &s.target, &s.old).unwrap_err();
        assert!(err.contains(&s.old.display().to_string()), "{err}");
        assert_eq!(fs::read_to_string(&s.old).unwrap(), "current");
    }

    #[test]
    fn swap_aside_touches_nothing_when_the_current_one_wont_move() {
        let s = swap_files();
        let fs_ = flaky(vec![(&s.target, &s.old, ALWAYS)], false);
        let err = swap_aside(&fs_, &s.new, &s.target, &s.old).unwrap_err();
        assert!(err.ends_with("nothing was replaced"), "{err}");
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "current");
        assert_eq!(fs_.calls.borrow().len(), 1);
    }

    #[test]
    fn swap_aside_installs_where_nothing_was() {
        let s = swap_files();
        fs::remove_file(&s.target).unwrap();
        let fs_ = flaky(vec![], false);
        swap_aside(&fs_, &s.new, &s.target, &s.old).unwrap();
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "new");
        assert_eq!(fs_.calls.borrow().len(), 2);
    }

    #[test]
    fn swap_replaces_the_target() {
        let s = swap_files();
        swap(&s.new, &s.target).unwrap();
        assert_eq!(fs::read_to_string(&s.target).unwrap(), "new");
        assert!(!s.old.exists() && !s.new.exists());
    }
}
