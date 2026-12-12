//! The once-a-day notice of a new release (#183).
//!
//! [`start`] runs before the command and [`finish`] after it (for the TUI,
//! after the terminal is restored). Nothing touches the network or writes a
//! file unless every gate in [`enabled`] holds. When the last lookup in
//! `<config home>/update-check.json` is a day old, `start` records a new
//! one there (so a lookup that fails, or never finishes because the command
//! exited first, still counts for the day) and a background thread asks
//! for the latest release (the `Check` profile). `finish` never waits for
//! it: if it has answered by then, `finish` caches the version; otherwise
//! the answer is lost and the next lookup is a day later. `finish` then
//! prints a two-line notice on stderr, at most once a day, when the cached
//! release is newer than this build. Only the main thread writes the file.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use semver::Version;
use serde_json::{Map, Value, json};
use whiphand_core::config_home::{Platform, resolve_config_home};
use whiphand_core::raw::{Raw, parse_yaml};

use super::CURRENT;
use super::http::{Profile, agent};
use super::install_kind::{DPKG_INFO_DIR, InstallKind, classify};
use super::release::{latest_version, releases_base};
use crate::io::err_raw;

/// The cache of the last lookup and notice, in the config home.
const STATE_FILE: &str = "update-check.json";
/// The off switch, in the config home: `check: false`.
const SETTINGS_FILE: &str = "updates.yaml";

const DAY: u64 = 24 * 60 * 60;

/// Commands that never check: they are the update itself, a diagnosis, a
/// step inside a workflow, a launcher, or help.
const QUIET_COMMANDS: &[&str] = &["update", "doctor", "check-stage", "desktop", "help"];

/// Fetches the latest release's version.
type Fetch = Arc<dyn Fn() -> Result<Version, String> + Send + Sync>;

/// Reads an environment variable.
type Env = Box<dyn Fn(&str) -> Option<String>>;

/// Everything the check reads from the process, so tests inject it.
pub(crate) struct Context {
    pub(crate) env: Env,
    pub(crate) stdin_tty: bool,
    pub(crate) stdout_tty: bool,
    pub(crate) stderr_tty: bool,
    /// Seconds since the Unix epoch; one reading serves the whole run.
    pub(crate) now: u64,
    pub(crate) home: Option<PathBuf>,
    /// Asked only once the cheaper gates hold.
    pub(crate) kind: Box<dyn Fn() -> InstallKind>,
    pub(crate) fetch: Fetch,
    pub(crate) current: Version,
}

impl Context {
    /// This process: its environment, terminals, clock, home and binary.
    pub(crate) fn host() -> Self {
        use std::io::IsTerminal;
        Context {
            env: Box::new(|name| std::env::var(name).ok()),
            stdin_tty: std::io::stdin().is_terminal(),
            stdout_tty: std::io::stdout().is_terminal(),
            stderr_tty: std::io::stderr().is_terminal(),
            now: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            home: std::env::home_dir(),
            kind: Box::new(|| match std::env::current_exe() {
                Ok(exe) => classify(
                    &exe,
                    &|name| std::env::var(name).ok(),
                    Path::new(DPKG_INFO_DIR),
                    &|path| path.is_file(),
                ),
                // Unknown: fail closed, as a source build never checks.
                Err(_) => InstallKind::SourceBuild,
            }),
            fetch: Arc::new(|| {
                let base = releases_base();
                latest_version(&agent(Profile::Check, &base), &base)
            }),
            current: Version::parse(CURRENT).expect("the crate version is semver"),
        }
    }
}

/// A run the check is on for: what [`finish`] needs.
pub(crate) struct Session {
    state_path: PathBuf,
    settings_path: PathBuf,
    now: u64,
    current: Version,
    kind: InstallKind,
    /// The background lookup's answer, once it has one.
    answer: Option<Receiver<Result<Version, String>>>,
    /// The background lookup, never joined outside tests.
    #[cfg_attr(not(test), expect(dead_code))]
    refresh: Option<JoinHandle<()>>,
}

impl Session {
    /// Waits for the background lookup (tests only: `finish` never waits).
    #[cfg(test)]
    fn join(&mut self) {
        if let Some(handle) = self.refresh.take() {
            handle.join().unwrap();
        }
    }
}

/// The cached lookup and notice. Every field is optional, so a missing or
/// corrupt file is simply an empty state.
#[derive(Debug, Default, Clone, PartialEq)]
struct State {
    /// When a lookup last started, recorded before it runs, so a failed or
    /// unfinished one counts too.
    checked_at: Option<u64>,
    /// The latest release the last answered lookup saw.
    latest: Option<String>,
    /// When the notice was last printed.
    notified_at: Option<u64>,
}

impl State {
    fn read(path: &Path) -> State {
        let Ok(text) = std::fs::read_to_string(path) else {
            return State::default();
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
            return State::default();
        };
        let num = |key: &str| map.get(key).and_then(Value::as_u64);
        State {
            checked_at: num("checked_at"),
            latest: map.get("latest").and_then(Value::as_str).map(str::to_owned),
            notified_at: num("notified_at"),
        }
    }

    /// Writes the state atomically: a temp file beside it, named per process
    /// and call, then a rename. Failures are ignored; the next run tries
    /// again.
    fn write(&self, path: &Path) {
        let mut map = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                map.insert(key.to_owned(), value);
            }
        };
        put("checked_at", self.checked_at.map(Value::from));
        put("latest", self.latest.clone().map(Value::from));
        put("notified_at", self.notified_at.map(Value::from));
        let text = format!("{}\n", json!(map));
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let n = WRITES.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!("{STATE_FILE}.{}-{n}.tmp", std::process::id()));
        if std::fs::write(&tmp, text).is_err() || std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// Whether `at` is at least `span` ago (a time in the future counts as long
/// ago: a clock moved back must not silence the check for good).
fn older_than(at: Option<u64>, now: u64, span: u64) -> bool {
    at.is_none_or(|at| at > now || now - at >= span)
}

/// A variable that turns something off when set: anything but empty, `0`
/// or `false`.
fn truthy(value: Option<String>) -> bool {
    value.is_some_and(|v| {
        let v = v.trim();
        !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false"))
    })
}

/// Whether `updates.yaml` allows the check: no file, an empty one, or a
/// mapping whose `check` is absent or `true`. Anything else, an unreadable
/// or invalid file included, turns it off.
fn settings_allow(path: &Path) -> bool {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    match parse_yaml(&text) {
        Ok(Raw::Null) => true,
        Ok(doc @ Raw::Map(_)) => matches!(doc.get("check"), None | Some(Raw::Bool(true))),
        _ => false,
    }
}

/// Whether the command line is one that may check: a known command other
/// than [`QUIET_COMMANDS`] (or none, the TUI), and no help, version or
/// machine-readable output flag. The TUI (bare or `tui`) also needs stdin
/// to be a terminal.
fn command_allows(args: &[OsString], stdin_tty: bool) -> bool {
    let rest: Vec<String> = args
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let quiet_flag = |a: &String| {
        matches!(
            a.as_str(),
            "-h" | "--help" | "-V" | "--version" | "--json" | "--csv"
        ) || a.starts_with("--json=")
            || a.starts_with("--csv=")
    };
    if rest.iter().any(quiet_flag) {
        return false;
    }
    match rest.first() {
        None => stdin_tty,
        Some(command) if command == "tui" => stdin_tty,
        Some(command) => {
            !QUIET_COMMANDS.contains(&command.as_str())
                && crate::cli::build_cli()
                    .get_subcommands()
                    .any(|c| c.get_name() == command)
        }
    }
}

/// The config home, or `None` when there is no home to put it in.
fn config_home(ctx: &Context) -> Option<PathBuf> {
    let overridden = (ctx.env)("WHIPHAND_CONFIG_HOME").is_some_and(|d| !d.is_empty());
    let home = match &ctx.home {
        Some(home) if !home.as_os_str().is_empty() => home.clone(),
        _ if overridden => PathBuf::new(),
        _ => return None,
    };
    Some(resolve_config_home(
        |k| (ctx.env)(k),
        Platform::host(),
        &home,
    ))
}

/// Why the check is off for every command, whatever the terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Off {
    Ci,
    NoUpdateCheck,
    DoNotTrack,
    /// There is no home folder to keep the state in.
    NoHome,
    /// `updates.yaml` turns it off (or can't be read), at this path.
    Settings(PathBuf),
    SourceBuild,
}

impl std::fmt::Display for Off {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Off::Ci => f.write_str("CI is set"),
            Off::NoUpdateCheck => f.write_str("WHIPHAND_NO_UPDATE_CHECK is set"),
            Off::DoNotTrack => f.write_str("DO_NOT_TRACK is set"),
            Off::NoHome => f.write_str("no home folder"),
            Off::Settings(path) => {
                write!(f, "turned off by, or could not read, {}", path.display())
            }
            Off::SourceBuild => f.write_str("source build"),
        }
    }
}

/// The gates that hold for every command, in the order [`enabled`] asks
/// them: the environment, the home, `updates.yaml`, the install kind. On
/// success, the config home and the install kind.
fn policy(ctx: &Context) -> Result<(PathBuf, InstallKind), Off> {
    if (ctx.env)("CI").is_some() {
        return Err(Off::Ci);
    }
    if (ctx.env)("WHIPHAND_NO_UPDATE_CHECK").is_some() {
        return Err(Off::NoUpdateCheck);
    }
    if truthy((ctx.env)("DO_NOT_TRACK")) {
        return Err(Off::DoNotTrack);
    }
    let home = config_home(ctx).ok_or(Off::NoHome)?;
    let settings = home.join(SETTINGS_FILE);
    if !settings_allow(&settings) {
        return Err(Off::Settings(settings));
    }
    let kind = (ctx.kind)();
    if kind == InstallKind::SourceBuild {
        return Err(Off::SourceBuild);
    }
    Ok((home, kind))
}

/// Every gate: when it returns `None`, nothing is read beyond the settings
/// file, nothing is written and no connection is made.
fn enabled(ctx: &Context, args: &[OsString]) -> Option<(PathBuf, InstallKind)> {
    if !ctx.stdout_tty || !ctx.stderr_tty {
        return None;
    }
    if !command_allows(args, ctx.stdin_tty) {
        return None;
    }
    policy(ctx).ok()
}

/// How `kind` reads in `whiphand doctor`.
fn kind_name(kind: InstallKind) -> &'static str {
    match kind {
        InstallKind::Desktop => "desktop app",
        InstallKind::AptCli => "whiphand-cli .deb",
        InstallKind::Winget => "winget",
        InstallKind::SourceBuild => "source build",
        InstallKind::Standalone => "standalone",
    }
}

/// The UTC date of `secs` since the epoch, `YYYY-MM-DD`.
fn date(secs: u64) -> String {
    let iso = whiphand_core::time::to_iso(secs as f64 * 1000.0);
    iso[..10].to_owned()
}

/// `whiphand doctor`'s trailing "Whiphand" section: this version, how it was
/// installed and where, and the update status from the cached state alone
/// (never the network). The terminal and command gates are left out: they
/// depend on how a command is run, not on this copy, and doctor's own
/// output may be piped. `exe` is this binary, when it can be found.
pub(crate) fn doctor_section(ctx: &Context, exe: Option<&Path>) -> String {
    let (kind, status) = match policy(ctx) {
        Ok((home, kind)) => (kind, cached_status(ctx, &home, kind)),
        Err(off) => ((ctx.kind)(), format!("update check off ({off})")),
    };
    let exe = exe.map_or_else(|| "(path unknown)".to_owned(), |p| p.display().to_string());
    format!(
        "Whiphand\n  version {}\n  installed as {}: {exe}\n  updates: {status}",
        ctx.current,
        kind_name(kind),
    )
}

/// The update status the state file in `home` gives.
fn cached_status(ctx: &Context, home: &Path, kind: InstallKind) -> String {
    let state = State::read(&home.join(STATE_FILE));
    let Some(checked_at) = state.checked_at else {
        return "no check yet".to_owned();
    };
    match state.latest.as_deref().and_then(|v| Version::parse(v).ok()) {
        Some(latest) if latest > ctx.current => {
            format!("a newer release {latest} is out. {}", kind.hint())
        }
        Some(_) => format!("up to date (checked {})", date(checked_at)),
        None => format!("no answer yet (last tried {})", date(checked_at)),
    }
}

/// Before the command: decides whether this run checks, and starts the
/// lookup in the background when the cached one is a day old.
pub(crate) fn start(ctx: Context, args: &[OsString]) -> Option<Session> {
    let (home, kind) = enabled(&ctx, args)?;
    let state_path = home.join(STATE_FILE);
    let now = ctx.now;
    let mut state = State::read(&state_path);
    let (mut answer, mut refresh) = (None, None);
    if older_than(state.checked_at, now, DAY) {
        state.checked_at = Some(now);
        state.write(&state_path);
        let (tx, rx) = channel();
        let fetch = ctx.fetch.clone();
        refresh = std::thread::Builder::new()
            .name("whiphand-update-check".into())
            .spawn(move || {
                let _ = tx.send(fetch());
            })
            .ok();
        answer = refresh.as_ref().map(|_| rx);
    }
    Some(Session {
        settings_path: home.join(SETTINGS_FILE),
        state_path,
        now,
        current: ctx.current,
        kind,
        answer,
        refresh,
    })
}

/// Caches the background lookup's version if it has answered by now,
/// without waiting for it. A failure needs nothing: `start` already
/// recorded the lookup.
fn record_answer(session: &Session) {
    let Some(Ok(Ok(latest))) = session.answer.as_ref().map(Receiver::try_recv) else {
        return;
    };
    let mut state = State::read(&session.state_path);
    state.latest = Some(latest.to_string());
    state.write(&session.state_path);
}

/// Records the lookup's answer, if any, then the notice to print now, if
/// one is due, recording it as printed.
fn notice(session: &Session) -> Option<String> {
    record_answer(session);
    let mut state = State::read(&session.state_path);
    let latest = Version::parse(state.latest.as_deref()?).ok()?;
    if latest <= session.current || !older_than(state.notified_at, session.now, DAY) {
        return None;
    }
    state.notified_at = Some(session.now);
    state.write(&session.state_path);
    Some(format!(
        "whiphand {latest} is out (this is {}). {}\n\
         To stop these notices, set `check: false` in {} or DO_NOT_TRACK=1.\n",
        session.current,
        session.kind.hint(),
        session.settings_path.display(),
    ))
}

/// After the command: prints the notice when one is due. Never waits for
/// the background lookup.
pub(crate) fn finish(session: Option<Session>) {
    if let Some(text) = session.as_ref().and_then(notice) {
        err_raw(&text);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::update::http::agent_with_proxy;
    use crate::update::test_server::{TestServer, response};

    const NOW: u64 = 1_800_000_000;

    struct Rig {
        dir: tempfile::TempDir,
        env: HashMap<String, String>,
        stdin_tty: bool,
        stdout_tty: bool,
        stderr_tty: bool,
        now: u64,
        home: Option<PathBuf>,
        kind: InstallKind,
        server: TestServer,
    }

    impl Rig {
        /// Every gate open, a standalone install, the home in a temp dir and
        /// the releases at a counting server whose latest is `latest`.
        fn new(latest: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let location = format!("/releases/tag/v{latest}");
            let server = TestServer::start(vec![(
                "/releases/latest",
                response(302, &[("Location", &location)], ""),
            )]);
            Rig {
                home: Some(dir.path().to_owned()),
                dir,
                env: HashMap::new(),
                stdin_tty: true,
                stdout_tty: true,
                stderr_tty: true,
                now: NOW,
                kind: InstallKind::Standalone,
                server,
            }
        }

        fn config_home(&self) -> PathBuf {
            self.dir.path().join(".whiphand")
        }

        fn state_path(&self) -> PathBuf {
            self.config_home().join(STATE_FILE)
        }

        fn settings(&self, text: &str) {
            std::fs::create_dir_all(self.config_home()).unwrap();
            std::fs::write(self.config_home().join(SETTINGS_FILE), text).unwrap();
        }

        fn state(&self) -> State {
            State::read(&self.state_path())
        }

        fn context(&self) -> Context {
            let env = self.env.clone();
            let kind = self.kind;
            let base = self.server.url("/releases");
            Context {
                env: Box::new(move |k| env.get(k).cloned()),
                stdin_tty: self.stdin_tty,
                stdout_tty: self.stdout_tty,
                stderr_tty: self.stderr_tty,
                now: self.now,
                home: self.home.clone(),
                kind: Box::new(move || kind),
                fetch: Arc::new(move || {
                    latest_version(&agent_with_proxy(Profile::Check, &base, None), &base)
                }),
                current: Version::parse("1.0.0").unwrap(),
            }
        }

        /// One run of `args`: start, wait for the lookup, finish; the
        /// notice it printed, if any.
        fn run(&self, args: &[&str]) -> Option<String> {
            let mut session = self.start(args)?;
            session.join();
            notice(&session)
        }

        fn start(&self, args: &[&str]) -> Option<Session> {
            let args: Vec<OsString> = std::iter::once("whiphand")
                .chain(args.iter().copied())
                .map(OsString::from)
                .collect();
            start(self.context(), &args)
        }

        /// Asserts the run with `args` is gated off: no session, no
        /// connection, nothing written.
        fn assert_off(&self, args: &[&str]) {
            assert!(self.start(args).is_none(), "{args:?} should be off");
            self.assert_untouched(&format!("{args:?}"));
        }

        /// No connection was made and nothing but a test's own settings
        /// file is in the config home (the folder is not even created).
        fn assert_untouched(&self, what: &str) {
            assert_eq!(self.server.accepts(), 0, "{what}");
            let written: Vec<String> = std::fs::read_dir(self.config_home())
                .map(|entries| {
                    entries
                        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                        .filter(|name| name != SETTINGS_FILE)
                        .collect()
                })
                .unwrap_or_default();
            assert!(written.is_empty(), "{what}: {written:?}");
        }

        /// No connection was made and only the state file a test seeded
        /// is in the config home.
        fn assert_untouched_but_state(&self) {
            assert_eq!(self.server.accepts(), 0);
            let names: Vec<String> = std::fs::read_dir(self.config_home())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(names, [STATE_FILE]);
        }

        fn assert_on(&self, args: &[&str]) {
            assert!(self.start(args).is_some(), "{args:?} should be on");
        }
    }

    #[test]
    fn all_gates_open_checks_and_writes_the_state() {
        let rig = Rig::new("2.0.0");
        let mut session = rig.start(&["run", "x"]).unwrap();
        session.join();
        assert_eq!(rig.server.paths(), ["/releases/latest"]);
        notice(&session);
        let state = rig.state();
        assert_eq!(state.checked_at, Some(NOW));
        assert_eq!(state.latest.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn terminals_gate_the_check() {
        let mut rig = Rig::new("2.0.0");
        rig.stdout_tty = false;
        rig.assert_off(&["run", "x"]);
        rig.stdout_tty = true;
        rig.stderr_tty = false;
        rig.assert_off(&["run", "x"]);
        // stdin matters only to the TUI.
        rig.stderr_tty = true;
        rig.stdin_tty = false;
        rig.assert_off(&[]);
        rig.assert_off(&["tui"]);
        rig.assert_on(&["run", "x"]);
    }

    #[test]
    fn env_vars_gate_the_check() {
        for (name, value) in [
            ("CI", "true"),
            ("CI", ""),
            ("WHIPHAND_NO_UPDATE_CHECK", "1"),
            ("WHIPHAND_NO_UPDATE_CHECK", ""),
            ("DO_NOT_TRACK", "1"),
            ("DO_NOT_TRACK", "true"),
            ("DO_NOT_TRACK", "yes"),
        ] {
            let mut rig = Rig::new("2.0.0");
            rig.env.insert(name.into(), value.into());
            rig.assert_off(&["run", "x"]);
        }
        for value in ["", "0", "false", "FALSE"] {
            let mut rig = Rig::new("2.0.0");
            rig.env.insert("DO_NOT_TRACK".into(), value.into());
            rig.assert_on(&["run", "x"]);
        }
    }

    #[test]
    fn the_settings_file_gates_the_check() {
        for text in [
            "check: false\n",
            "check: no\n",
            "check: 'yes'\n",
            "check: [\n",
            "- check\n",
            "just text\n",
        ] {
            let rig = Rig::new("2.0.0");
            rig.settings(text);
            rig.assert_off(&["run", "x"]);
        }
        for text in ["check: true\n", "", "# nothing\n", "other: 1\n"] {
            let rig = Rig::new("2.0.0");
            rig.settings(text);
            rig.assert_on(&["run", "x"]);
        }
    }

    #[test]
    fn an_unreadable_settings_file_is_off() {
        let rig = Rig::new("2.0.0");
        std::fs::create_dir_all(rig.config_home().join(SETTINGS_FILE)).unwrap();
        rig.assert_off(&["run", "x"]);
    }

    #[test]
    fn the_config_home_override_is_used() {
        let mut rig = Rig::new("2.0.0");
        let other = rig.dir.path().join("elsewhere");
        rig.env.insert(
            "WHIPHAND_CONFIG_HOME".into(),
            other.to_string_lossy().into(),
        );
        rig.home = None;
        rig.run(&["run", "x"]);
        assert!(other.join(STATE_FILE).is_file());
        assert!(!rig.state_path().exists());
    }

    #[test]
    fn no_home_is_off() {
        let mut rig = Rig::new("2.0.0");
        rig.home = None;
        rig.assert_off(&["run", "x"]);
        assert_eq!(std::fs::read_dir(rig.dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_source_build_is_off_and_other_kinds_are_on() {
        let mut rig = Rig::new("2.0.0");
        rig.kind = InstallKind::SourceBuild;
        rig.assert_off(&["run", "x"]);
        for kind in [
            InstallKind::Desktop,
            InstallKind::AptCli,
            InstallKind::Winget,
            InstallKind::Standalone,
        ] {
            rig.kind = kind;
            rig.assert_on(&["run", "x"]);
        }
    }

    #[test]
    fn commands_gate_the_check() {
        let rig = Rig::new("2.0.0");
        for args in [
            &["update"][..],
            &["update", "--check"],
            &["doctor"],
            &["check-stage", "--collect"],
            &["desktop"],
            &["help"],
            &["help", "run"],
            &["-V"],
            &["--version"],
            &["-h"],
            &["--help"],
            &["run", "--help"],
            &["run", "x", "--json"],
            &["run", "x", "--", "--json"],
            &["run", "x", "--json=true"],
            &["report", "--csv"],
            &["report", "--csv=yes"],
            &["--json", "run", "x"],
            &["-C", ".", "run", "x"],
            &["--no-such-flag"],
            &["no-such-command"],
        ] {
            assert!(rig.start(args).is_none(), "{args:?} should be off");
        }
        rig.assert_untouched("quiet commands");
        for args in [
            &[][..],
            &["tui"],
            &["run", "x"],
            &["validate", "x"],
            &["report"],
        ] {
            assert!(command_allows(
                &std::iter::once("whiphand")
                    .chain(args.iter().copied())
                    .map(OsString::from)
                    .collect::<Vec<_>>(),
                true,
            ));
        }
    }

    #[test]
    fn the_lookup_runs_at_most_once_a_day() {
        let mut rig = Rig::new("2.0.0");
        rig.run(&["run", "x"]);
        rig.now = NOW + DAY - 1;
        rig.run(&["run", "x"]);
        assert_eq!(rig.server.accepts(), 1);
        rig.now = NOW + DAY;
        rig.run(&["run", "x"]);
        assert_eq!(rig.server.accepts(), 2);
        assert_eq!(rig.state().checked_at, Some(NOW + DAY));
    }

    #[test]
    fn a_failed_lookup_is_recorded_and_not_retried_that_day() {
        let mut rig = Rig::new("2.0.0");
        // An earlier answer, a day old, survives the failure.
        State {
            checked_at: Some(NOW - DAY),
            latest: Some("1.5.0".into()),
            ..State::default()
        }
        .write(&rig.state_path());
        rig.server = TestServer::start(vec![]);
        rig.run(&["run", "x"]);
        assert_eq!(rig.server.accepts(), 1);
        let state = rig.state();
        assert_eq!(state.checked_at, Some(NOW));
        assert_eq!(state.latest.as_deref(), Some("1.5.0"));
        rig.now = NOW + 60;
        rig.run(&["run", "x"]);
        assert_eq!(rig.server.accepts(), 1);
    }

    #[test]
    fn an_unfinished_lookup_holds_off_the_next_for_a_day() {
        let mut rig = Rig::new("2.0.0");
        // The command "exits" before the lookup answers: finish is never
        // called, as `process::exit` would cut the thread off.
        let session = rig.start(&["run", "x"]).unwrap();
        let state = rig.state();
        assert_eq!(state.checked_at, Some(NOW));
        assert_eq!(state.latest, None);
        drop(session);
        let accepts = |rig: &Rig| {
            // The dropped run's thread may still be connecting.
            std::thread::sleep(std::time::Duration::from_millis(200));
            rig.server.accepts()
        };
        let first = accepts(&rig);
        assert!(first <= 1);
        for later in [60 * 60 + 1, 12 * 60 * 60, DAY - 1] {
            rig.now = NOW + later;
            assert!(rig.start(&["run", "x"]).unwrap().refresh.is_none());
        }
        assert_eq!(accepts(&rig), first);
        rig.now = NOW + DAY;
        assert!(rig.run(&["run", "x"]).is_some());
        assert_eq!(accepts(&rig), first + 1);
    }

    #[test]
    fn finish_caches_an_answer_that_arrived_and_never_waits() {
        let rig = Rig::new("2.0.0");
        // A lookup that never answers: finish must return at once and
        // cache nothing.
        let (tx, rx) = channel::<Result<Version, String>>();
        let session = Session {
            state_path: rig.state_path(),
            settings_path: rig.config_home().join(SETTINGS_FILE),
            now: NOW,
            current: Version::parse("1.0.0").unwrap(),
            kind: InstallKind::Standalone,
            answer: Some(rx),
            refresh: None,
        };
        let started = std::time::Instant::now();
        assert_eq!(notice(&session), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(rig.state().latest, None);
        // Once it has answered, the next look caches and announces it.
        tx.send(Ok(Version::parse("3.0.0").unwrap())).unwrap();
        let text = notice(&session).unwrap();
        assert!(text.contains("3.0.0"), "{text}");
        assert_eq!(rig.state().latest.as_deref(), Some("3.0.0"));
    }

    #[test]
    fn temp_files_are_named_per_call() {
        let rig = Rig::new("2.0.0");
        // Many writers at once: each renames its own complete file.
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let path = rig.state_path();
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        State {
                            checked_at: Some(i),
                            ..State::default()
                        }
                        .write(&path);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        assert!(rig.state().checked_at.is_some());
        let names: Vec<_> = std::fs::read_dir(rig.config_home()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn the_notice_is_printed_once_a_day() {
        let mut rig = Rig::new("2.0.0");
        // The first run caches the answer and prints it, since the lookup
        // finished first here.
        let text = rig.run(&["run", "x"]).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(
            text.contains("whiphand 2.0.0 is out (this is 1.0.0)"),
            "{text}"
        );
        assert!(text.contains("Update it with `whiphand update`."), "{text}");
        assert!(text.contains("check: false"), "{text}");
        assert!(
            text.contains(&rig.config_home().join(SETTINGS_FILE).display().to_string()),
            "{text}"
        );
        assert!(text.contains("DO_NOT_TRACK=1"), "{text}");
        assert_eq!(rig.state().notified_at, Some(NOW));

        rig.now = NOW + DAY - 1;
        assert_eq!(rig.run(&["run", "x"]), None);
        rig.now = NOW + DAY;
        assert!(rig.run(&["tui"]).is_some());
    }

    #[test]
    fn the_notice_names_the_install_kinds_update() {
        let mut rig = Rig::new("2.0.0");
        rig.kind = InstallKind::Winget;
        let text = rig.run(&[]).unwrap();
        assert!(text.contains(&InstallKind::Winget.hint()), "{text}");
    }

    #[test]
    fn no_notice_unless_the_release_is_newer() {
        for latest in ["1.0.0", "0.9.0"] {
            let rig = Rig::new(latest);
            assert_eq!(rig.run(&["run", "x"]), None);
            assert_eq!(rig.state().notified_at, None);
        }
    }

    #[test]
    fn a_corrupt_state_file_is_an_empty_state() {
        for text in [
            "{not json",
            "[]",
            "\"x\"",
            r#"{"checked_at":"soon","latest":3}"#,
        ] {
            let rig = Rig::new("2.0.0");
            std::fs::create_dir_all(rig.config_home()).unwrap();
            std::fs::write(rig.state_path(), text).unwrap();
            assert!(rig.run(&["run", "x"]).is_some(), "{text}");
            assert_eq!(rig.server.accepts(), 1, "{text}");
            assert_eq!(rig.state().latest.as_deref(), Some("2.0.0"));
        }
    }

    #[test]
    fn a_corrupt_cached_version_prints_nothing() {
        let rig = Rig::new("2.0.0");
        State {
            checked_at: Some(NOW),
            latest: Some("not.a.version".into()),
            ..State::default()
        }
        .write(&rig.state_path());
        assert_eq!(rig.run(&["run", "x"]), None);
        assert_eq!(rig.server.accepts(), 0);
    }

    #[test]
    fn times_in_the_future_count_as_long_ago() {
        let rig = Rig::new("2.0.0");
        State {
            checked_at: Some(NOW + DAY * 10),
            notified_at: Some(NOW + DAY * 10),
            latest: Some("2.0.0".into()),
        }
        .write(&rig.state_path());
        assert!(rig.run(&["run", "x"]).is_some());
        assert_eq!(rig.server.accepts(), 1);
    }

    #[test]
    fn the_state_is_written_atomically() {
        let rig = Rig::new("2.0.0");
        rig.run(&["run", "x"]);
        let mut names: Vec<String> = std::fs::read_dir(rig.config_home())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, [STATE_FILE]);
        let text = std::fs::read_to_string(rig.state_path()).unwrap();
        assert!(serde_json::from_str::<Value>(&text).is_ok(), "{text}");
    }

    /// `doctor_section`'s update status line for `rig`.
    fn doctor_status(rig: &Rig) -> String {
        let text = doctor_section(&rig.context(), Some(Path::new("/opt/x/whiphand")));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert_eq!(lines[0], "Whiphand");
        assert_eq!(lines[1], "  version 1.0.0");
        lines[3]
            .strip_prefix("  updates: ")
            .unwrap_or_else(|| panic!("{text}"))
            .to_owned()
    }

    #[test]
    fn doctor_names_the_version_kind_and_path() {
        let mut rig = Rig::new("2.0.0");
        rig.kind = InstallKind::Winget;
        let text = doctor_section(&rig.context(), Some(Path::new("/opt/x/whiphand")));
        assert!(
            text.contains("\n  installed as winget: /opt/x/whiphand\n"),
            "{text}"
        );
        let text = doctor_section(&rig.context(), None);
        assert!(
            text.contains("installed as winget: (path unknown)"),
            "{text}"
        );
    }

    #[test]
    fn doctor_shows_a_newer_cached_release_with_the_kinds_hint() {
        let mut rig = Rig::new("2.0.0");
        rig.kind = InstallKind::AptCli;
        State {
            checked_at: Some(NOW),
            latest: Some("2.0.0".into()),
            notified_at: Some(NOW),
        }
        .write(&rig.state_path());
        assert_eq!(
            doctor_status(&rig),
            format!(
                "a newer release 2.0.0 is out. {}",
                InstallKind::AptCli.hint()
            )
        );
        rig.assert_untouched_but_state();
    }

    #[test]
    fn doctor_says_up_to_date_with_the_check_date() {
        for latest in ["1.0.0", "0.9.0"] {
            let rig = Rig::new("2.0.0");
            State {
                // NOW is 2027-01-15T08:00:00Z.
                checked_at: Some(NOW - 3 * DAY),
                latest: Some(latest.into()),
                notified_at: None,
            }
            .write(&rig.state_path());
            assert_eq!(doctor_status(&rig), "up to date (checked 2027-01-12)");
            rig.assert_untouched_but_state();
        }
    }

    #[test]
    fn doctor_says_when_there_is_no_check_or_no_answer_yet() {
        let rig = Rig::new("2.0.0");
        assert_eq!(doctor_status(&rig), "no check yet");
        rig.assert_untouched("no state");
        State {
            checked_at: Some(NOW),
            latest: None,
            notified_at: None,
        }
        .write(&rig.state_path());
        assert_eq!(doctor_status(&rig), "no answer yet (last tried 2027-01-15)");
        rig.assert_untouched_but_state();
    }

    #[test]
    fn doctor_gives_the_reason_the_check_is_off() {
        for (name, value, reason) in [
            ("CI", "true", "CI is set"),
            (
                "WHIPHAND_NO_UPDATE_CHECK",
                "1",
                "WHIPHAND_NO_UPDATE_CHECK is set",
            ),
            ("DO_NOT_TRACK", "1", "DO_NOT_TRACK is set"),
        ] {
            let mut rig = Rig::new("2.0.0");
            rig.env.insert(name.into(), value.into());
            assert_eq!(doctor_status(&rig), format!("update check off ({reason})"));
            rig.assert_untouched(name);
        }

        let rig = Rig::new("2.0.0");
        rig.settings("check: false\n");
        let path = rig.config_home().join(SETTINGS_FILE);
        assert_eq!(
            doctor_status(&rig),
            format!(
                "update check off (turned off by, or could not read, {})",
                path.display()
            )
        );
        rig.assert_untouched("updates.yaml");

        let mut rig = Rig::new("2.0.0");
        rig.kind = InstallKind::SourceBuild;
        assert_eq!(doctor_status(&rig), "update check off (source build)");
        let text = doctor_section(&rig.context(), None);
        assert!(text.contains("installed as source build"), "{text}");
        rig.assert_untouched("source build");

        let mut rig = Rig::new("2.0.0");
        rig.home = None;
        assert_eq!(doctor_status(&rig), "update check off (no home folder)");
    }

    #[test]
    fn doctor_ignores_the_terminals() {
        let mut rig = Rig::new("2.0.0");
        rig.stdin_tty = false;
        rig.stdout_tty = false;
        rig.stderr_tty = false;
        assert_eq!(doctor_status(&rig), "no check yet");
    }
}
