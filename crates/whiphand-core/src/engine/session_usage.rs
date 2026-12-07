//! An interactive session's token usage, read once the session has ended
//! from the runner's own record of it: an interactive runner prints nothing
//! whiphand can parse, so its spend is only on disk. Core reads the files;
//! adapters never do.
//!
//! - **claude** writes every session to
//!   `<config dir>/projects/<encoded cwd>/<session id>.jsonl` (the config
//!   dir is `$CLAUDE_CONFIG_DIR`, else `~/.claude`; the cwd is encoded by
//!   turning every character that is not an ASCII letter or digit into `-`),
//!   and a subagent's turns to `<session id>/subagents/agent-*.jsonl` beside
//!   it. Each assistant message carries `message.usage` and `message.model`;
//!   one message can be written as several records with the same
//!   `message.id`, so each id counts once. Only the four token totals are
//!   reported: no `modelUsage` and no cost. Those come from the step's
//!   harvest, which resumes the session, so claude restores its cost state
//!   and the harvest's `modelUsage` and cost cover the whole session (an
//!   earlier run's spend too, when the session was resumed from one).
//! - **copilot** (1.0.83 and later) writes `<home>/session-state/<session
//!   id>/events.jsonl` (`$COPILOT_HOME`, else `~/.copilot`); every exit ends
//!   it with a `session.shutdown` whose `modelMetrics` carry the session's
//!   tokens per model and whose `totalPremiumRequests` its premium requests,
//!   both totals across every resume of the session so far.
//! - **opencode**: not read.
//!
//! A session resumed from an earlier run or loop iteration has that
//! history in the same files, so `mark` notes where each file ends before
//! the session runs and `read` counts only what was written after it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::adapters::auth::home_dir;
use crate::engine::progress::parse_json_record;
use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::obj;

/// Where the runners keep their sessions.
#[derive(Clone, Debug)]
pub struct UsageHomes {
    pub home: String,
    pub claude_config_dir: Option<String>,
    pub copilot_home: Option<String>,
}

/// An environment variable that is set and not empty.
fn env_dir(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl UsageHomes {
    pub fn live() -> Self {
        Self {
            home: home_dir(),
            claude_config_dir: env_dir("CLAUDE_CONFIG_DIR"),
            copilot_home: env_dir("COPILOT_HOME"),
        }
    }

    /// The home directory, `None` when there is none: a runner's folder is
    /// then unknown, never looked for relative to the current directory.
    fn home(&self) -> Option<&Path> {
        (!self.home.is_empty()).then(|| Path::new(&self.home))
    }

    fn claude_projects(&self) -> Option<PathBuf> {
        match &self.claude_config_dir {
            Some(d) => Some(Path::new(d).join("projects")),
            None => Some(self.home()?.join(".claude").join("projects")),
        }
    }

    fn copilot_events(&self, session_id: &str) -> Option<PathBuf> {
        let home = match &self.copilot_home {
            Some(d) => PathBuf::from(d),
            None => self.home()?.join(".copilot"),
        };
        Some(
            home.join("session-state")
                .join(session_id)
                .join("events.jsonl"),
        )
    }
}

/// How long each of a session's files was before the session ran.
#[derive(Clone, Debug, Default)]
pub struct SessionMark {
    sizes: Vec<(PathBuf, u64)>,
}

impl SessionMark {
    /// Where this session's part of `path` starts. A file shorter than it
    /// was has been replaced, so all of it is new.
    fn offset(&self, path: &Path, len: usize) -> usize {
        let at = self
            .sizes
            .iter()
            .find(|(p, _)| p == path)
            .map_or(0, |(_, n)| usize::try_from(*n).unwrap_or(usize::MAX));
        if at > len { 0 } else { at }
    }
}

/// The claude project folder name for `cwd`, as claude spells it: every
/// UTF-16 unit that is not an ASCII letter or digit becomes `-`. `None` past
/// 200 characters, where claude shortens the name with a hash of its own.
pub fn claude_project_name(cwd: &str) -> Option<String> {
    let mut out = String::new();
    for c in cwd.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            out.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    (out.len() <= 200).then_some(out)
}

/// The session's transcript: in the folder its cwd names, else in whichever
/// project folder holds it (a session id is unique, and a cwd claude saw
/// through a symlink or a long path is named differently).
fn claude_transcript(session_id: &str, cwd: &str, homes: &UsageHomes) -> Option<PathBuf> {
    let projects = homes.claude_projects()?;
    let file = format!("{session_id}.jsonl");
    if let Some(name) = claude_project_name(cwd) {
        let direct = projects.join(name).join(&file);
        if direct.is_file() {
            return Some(direct);
        }
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&projects)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

/// The transcript and its subagents' transcripts, in a stable order.
fn claude_files(transcript: &Path, session_id: &str) -> Vec<PathBuf> {
    let mut files = vec![transcript.to_path_buf()];
    let subagents = transcript.with_file_name(session_id).join("subagents");
    let mut more: Vec<PathBuf> = std::fs::read_dir(subagents)
        .map(|entries| {
            entries
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect()
        })
        .unwrap_or_default();
    more.sort();
    files.extend(more);
    files
}

/// The files `read` will look at for this runner's session, as they are now.
fn session_files(runner: &str, session_id: &str, cwd: &str, homes: &UsageHomes) -> Vec<PathBuf> {
    match runner {
        "claude" => claude_transcript(session_id, cwd, homes)
            .map(|t| claude_files(&t, session_id))
            .unwrap_or_default(),
        "copilot" => homes.copilot_events(session_id).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// Notes where the session's files end before it runs. Never fails: a file
/// that is not there yet starts at 0.
pub fn mark(runner: &str, session_id: &str, cwd: &str, homes: &UsageHomes) -> SessionMark {
    let sizes = session_files(runner, session_id, cwd, homes)
        .into_iter()
        .filter_map(|p| {
            let len = std::fs::metadata(&p).ok()?.len();
            Some((p, len))
        })
        .collect();
    SessionMark { sizes }
}

/// What the session spent since `mark`, as a `usage` progress report:
/// `Ok(None)` when it spent nothing, `Err(reason)` when that cannot be
/// known (a runner whose sessions are not read, a record that is missing,
/// unreadable or not JSON lines). Never anything worse than that.
pub fn read(
    runner: &str,
    session_id: &str,
    cwd: &str,
    homes: &UsageHomes,
    mark: &SessionMark,
) -> Result<Option<JsObject>, String> {
    if matches!(runner, "claude" | "copilot") && session_id.is_empty() {
        return Err("the session has no id to find its record by".into());
    }
    match runner {
        "claude" => read_claude(session_id, cwd, homes, mark),
        "copilot" => read_copilot(session_id, homes, mark),
        other => Err(format!("whiphand does not read {other}'s session usage")),
    }
}

/// Why nothing could be looked for: no `HOME` (`USERPROFILE` on Windows)
/// and no runner folder of its own set.
const NO_HOME: &str = "there is no home directory to find the session's record in";

fn read_file(path: &Path, what: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("{what} was not found"),
        kind => format!("{what} could not be read ({kind})"),
    })
}

/// The lines of `bytes` from `from` on, each with whether it parsed.
fn records_after(bytes: &[u8], from: usize) -> Vec<Option<JsObject>> {
    String::from_utf8_lossy(&bytes[from..])
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(parse_json_record)
        .collect()
}

/// A token count: a finite, non-negative whole number.
fn count(v: &JsValue) -> Option<f64> {
    v.as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0)
}

const TOKEN_FIELDS: [&str; 4] = [
    "inputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
    "outputTokens",
];

/// Per-model token counts as they are added up, in first-seen order.
#[derive(Default)]
struct Models(JsObject);

impl Models {
    fn add(&mut self, model: &str, field: &str, n: f64) {
        if self.0.prop(model).as_obj().is_none() {
            self.0.set(model, JsObject::new());
        }
        let one = self
            .0
            .get_mut(model)
            .and_then(JsValue::as_obj_mut)
            .expect("just set");
        let sum = one.prop(field).as_f64().unwrap_or(0.0) + n;
        one.set(field, sum);
    }

    /// The `usage` report: the four totals across models, then `modelUsage`
    /// with each model's fields in our order. `None` when nothing counted.
    fn report(self, premium_requests: Option<f64>) -> Option<JsObject> {
        let mut out = obj! { "kind" => "usage" };
        if let Some(p) = premium_requests {
            out.set("premiumRequests", p);
        }
        let mut models = JsObject::new();
        for (model, fields) in self.0.iter() {
            let Some(fields) = fields.as_obj() else {
                continue;
            };
            let mut one = JsObject::new();
            for f in TOKEN_FIELDS {
                if let Some(n) = fields.prop(f).as_f64() {
                    one.set(f, n);
                }
            }
            models.set(model, one);
        }
        for f in TOKEN_FIELDS {
            let present: Vec<f64> = models
                .iter()
                .filter_map(|(_, m)| m.get(f).as_f64())
                .collect();
            if !present.is_empty() {
                out.set(f, present.iter().sum::<f64>());
            }
        }
        if models.is_empty() {
            return premium_requests.map(|_| out);
        }
        out.set("modelUsage", models);
        Some(out)
    }
}

/// claude's model for a message it made up itself (an API error shown as a
/// reply), which carries zero usage.
const SYNTHETIC_MODEL: &str = "<synthetic>";

fn read_claude(
    session_id: &str,
    cwd: &str,
    homes: &UsageHomes,
    mark: &SessionMark,
) -> Result<Option<JsObject>, String> {
    let what = "claude's transcript of the session";
    if homes.claude_projects().is_none() {
        return Err(NO_HOME.into());
    }
    let transcript =
        claude_transcript(session_id, cwd, homes).ok_or_else(|| format!("{what} was not found"))?;
    let mut seen = HashSet::new();
    let mut models = Models::default();
    let (mut parsed, mut malformed) = (0usize, 0usize);
    for file in claude_files(&transcript, session_id) {
        let bytes = read_file(&file, what)?;
        for record in records_after(&bytes, mark.offset(&file, bytes.len())) {
            let Some(record) = record else {
                // A torn last line, or a record of a shape we do not know.
                malformed += 1;
                continue;
            };
            parsed += 1;
            if record.str_prop("type") != Some("assistant") {
                continue;
            }
            let Some(message) = record.prop("message").as_obj() else {
                continue;
            };
            let (Some(model), Some(usage)) =
                (message.str_prop("model"), message.prop("usage").as_obj())
            else {
                continue;
            };
            if model.is_empty() || model == SYNTHETIC_MODEL {
                continue;
            }
            if let Some(id) = message.str_prop("id")
                && !seen.insert(id.to_string())
            {
                continue;
            }
            for (ours, theirs) in TOKEN_FIELDS.iter().zip([
                "input_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
                "output_tokens",
            ]) {
                if let Some(n) = count(usage.prop(theirs)) {
                    models.add(model, ours, n);
                }
            }
        }
    }
    if parsed == 0 && malformed > 0 {
        return Err(format!("{what} is not JSON lines"));
    }
    // Totals only: the harvest's `modelUsage` already covers the session,
    // and a second one here would be added to it.
    Ok(models.report(None).map(|mut report| {
        report.remove("modelUsage");
        report
    }))
}

/// One `session.shutdown`'s totals: tokens per model, and premium requests.
fn copilot_totals(data: &JsObject) -> Result<(Models, Option<f64>), String> {
    let mut models = Models::default();
    let mut any = false;
    for (model, metrics) in data
        .prop("modelMetrics")
        .as_obj()
        .map(|m| m.iter().collect::<Vec<_>>())
        .unwrap_or_default()
    {
        let Some(details) = metrics.get("tokenDetails").as_obj() else {
            continue;
        };
        if model.is_empty() {
            continue;
        }
        any = true;
        for (ours, theirs) in
            TOKEN_FIELDS
                .iter()
                .zip(["input", "cache_read", "cache_write", "output"])
        {
            if let Some(n) = count(details.prop(theirs).get("tokenCount")) {
                models.add(model, ours, n);
            }
        }
    }
    if !any {
        return Err("copilot's usage summary of the session carries no token counts".into());
    }
    let premium = data
        .prop("totalPremiumRequests")
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0);
    Ok((models, premium))
}

/// Premium requests come in fractions (0.33): a difference is rounded back
/// to what was recorded rather than carrying float noise into the manifest.
fn round_requests(n: f64) -> f64 {
    (n * 1e6).round() / 1e6
}

fn read_copilot(
    session_id: &str,
    homes: &UsageHomes,
    mark: &SessionMark,
) -> Result<Option<JsObject>, String> {
    let what = "copilot's record of the session";
    let path = homes.copilot_events(session_id).ok_or(NO_HOME)?;
    let bytes = read_file(&path, what)?;
    let from = mark.offset(&path, bytes.len());
    let last_shutdown = |records: Vec<Option<JsObject>>| -> (Option<JsObject>, usize, usize) {
        let mut last = None;
        let (mut parsed, mut malformed) = (0, 0);
        for record in records {
            let Some(record) = record else {
                malformed += 1;
                continue;
            };
            parsed += 1;
            if record.str_prop("type") == Some("session.shutdown")
                && let Some(data) = record.prop("data").as_obj()
            {
                last = Some(data.clone());
            }
        }
        (last, parsed, malformed)
    };
    let (before, ..) = last_shutdown(records_after(&bytes[..from], 0));
    let (after, parsed, malformed) = last_shutdown(records_after(&bytes, from));
    let Some(after) = after else {
        if parsed == 0 && malformed > 0 {
            return Err(format!("{what} is not JSON lines"));
        }
        return Err(format!("{what} has no usage summary for it"));
    };
    let (now, premium_now) = copilot_totals(&after)?;
    // The summary is the session's total across resumes: take off what an
    // earlier run of the same session had already spent.
    let (then, premium_then) = match before {
        Some(data) => copilot_totals(&data).unwrap_or_default(),
        None => (Models::default(), None),
    };
    let mut spent = Models::default();
    for (model, fields) in now.0.iter() {
        let Some(fields) = fields.as_obj() else {
            continue;
        };
        let earlier = then.0.prop(model);
        let mut used = false;
        for f in TOKEN_FIELDS {
            let Some(n) = fields.prop(f).as_f64() else {
                continue;
            };
            let d = n - earlier.get(f).as_f64().unwrap_or(0.0);
            if d < 0.0 {
                return Err(format!(
                    "{what} counts fewer tokens than before the session"
                ));
            }
            used |= d > 0.0;
            spent.add(model, f, d);
        }
        if !used {
            spent.0.remove(model);
        }
    }
    let premium = premium_now.map(|n| round_requests(n - premium_then.unwrap_or(0.0)));
    if premium.is_some_and(|p| p < 0.0) {
        return Err(format!(
            "{what} counts fewer premium requests than before the session"
        ));
    }
    Ok(spent.report(premium.filter(|p| *p > 0.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsval;

    fn homes(root: &Path) -> UsageHomes {
        UsageHomes {
            home: root.join("home").to_string_lossy().into_owned(),
            claude_config_dir: None,
            copilot_home: None,
        }
    }

    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/session-usage")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn compact(v: Result<Option<JsObject>, String>) -> Result<Option<String>, String> {
        v.map(|o| o.map(|o| jsval::stringify_compact(&JsValue::Obj(o))))
    }

    const SID: &str = "0b5c2a3e-1f6d-4c1a-9a7e-3d2f4b5c6d7e";
    const CWD: &str = "/work/my.repo";

    fn claude_transcript_path(root: &Path) -> PathBuf {
        root.join("home/.claude/projects/-work-my-repo")
            .join(format!("{SID}.jsonl"))
    }

    #[test]
    fn claude_names_a_project_folder_after_its_cwd() {
        assert_eq!(
            claude_project_name("/home/u/store/ab/wp-0").as_deref(),
            Some("-home-u-store-ab-wp-0")
        );
        assert_eq!(
            claude_project_name("/a/.whiphand/wt-1").as_deref(),
            Some("-a--whiphand-wt-1")
        );
        assert_eq!(
            claude_project_name(r"C:\Users\u\my_repo").as_deref(),
            Some("C--Users-u-my-repo")
        );
        // One `-` per UTF-16 unit, as claude's JavaScript counts them.
        assert_eq!(claude_project_name("/é/😀").as_deref(), Some("-----"));
        assert_eq!(claude_project_name(&"a".repeat(201)), None);
    }

    #[test]
    fn a_claude_transcript_counts_each_message_once() {
        let root = tempfile::tempdir().unwrap();
        let h = homes(root.path());
        put(
            &claude_transcript_path(root.path()),
            &fixture("claude.jsonl"),
        );
        put(
            &claude_transcript_path(root.path())
                .with_file_name(SID)
                .join("subagents/agent-a1.jsonl"),
            &fixture("claude-subagent.jsonl"),
        );
        let mark = mark("claude", SID, CWD, &h);
        // Marked after the files were written: nothing new yet.
        assert_eq!(compact(read("claude", SID, CWD, &h, &mark)), Ok(None));
        assert_eq!(
            compact(read("claude", SID, CWD, &h, &SessionMark::default())),
            Ok(Some(
                r#"{"kind":"usage","inputTokens":17,"cacheReadTokens":3000,"cacheWriteTokens":1200,"outputTokens":245}"#
                    .into()
            ))
        );
    }

    #[test]
    fn only_what_the_session_wrote_after_the_mark_counts() {
        let root = tempfile::tempdir().unwrap();
        let h = homes(root.path());
        let path = claude_transcript_path(root.path());
        let earlier = r#"{"type":"assistant","message":{"id":"msg_old","model":"m","usage":{"input_tokens":100,"output_tokens":100}}}"#;
        put(&path, &format!("{earlier}\n"));
        let mark = mark("claude", SID, CWD, &h);
        let later = r#"{"type":"assistant","message":{"id":"msg_new","model":"m","usage":{"input_tokens":1,"output_tokens":2}}}"#;
        put(&path, &format!("{earlier}\n{later}\n"));
        assert_eq!(
            compact(read("claude", SID, CWD, &h, &mark)),
            Ok(Some(
                r#"{"kind":"usage","inputTokens":1,"outputTokens":2}"#.into()
            ))
        );
    }

    #[test]
    fn a_transcript_under_another_project_folder_is_still_found() {
        let root = tempfile::tempdir().unwrap();
        let mut h = homes(root.path());
        h.claude_config_dir = Some(root.path().join("cfg").to_string_lossy().into_owned());
        put(
            &root
                .path()
                .join("cfg/projects/-private-work-my-repo")
                .join(format!("{SID}.jsonl")),
            r#"{"type":"assistant","message":{"id":"a","model":"m","usage":{"output_tokens":4}}}"#,
        );
        assert_eq!(
            compact(read("claude", SID, CWD, &h, &SessionMark::default())),
            Ok(Some(r#"{"kind":"usage","outputTokens":4}"#.into()))
        );
    }

    #[test]
    fn a_missing_or_broken_claude_transcript_is_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let h = homes(root.path());
        let none = SessionMark::default();
        assert_eq!(
            compact(read("claude", SID, CWD, &h, &none)),
            Err("claude's transcript of the session was not found".into())
        );
        put(
            &claude_transcript_path(root.path()),
            "not json\n{\"torn\":\n",
        );
        assert_eq!(
            compact(read("claude", SID, CWD, &h, &none)),
            Err("claude's transcript of the session is not JSON lines".into())
        );
        // A session that said nothing spent nothing.
        put(
            &claude_transcript_path(root.path()),
            "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
        );
        assert_eq!(compact(read("claude", SID, CWD, &h, &none)), Ok(None));
    }

    fn copilot_path(root: &Path) -> PathBuf {
        root.join("home/.copilot/session-state")
            .join(SID)
            .join("events.jsonl")
    }

    #[test]
    fn copilot_counts_what_its_shutdown_added_since_the_mark() {
        let root = tempfile::tempdir().unwrap();
        let h = homes(root.path());
        let text = fixture("copilot-events.jsonl");
        // The fixture is one run, then a resume: mark between the two.
        let cut = text.find("\"session.resume\"").unwrap();
        let cut = text[..cut].rfind('\n').unwrap() + 1;
        put(&copilot_path(root.path()), &text[..cut]);
        let mark = mark("copilot", SID, CWD, &h);
        put(&copilot_path(root.path()), &text);
        assert_eq!(
            compact(read("copilot", SID, CWD, &h, &mark)),
            Ok(Some(
                r#"{"kind":"usage","premiumRequests":0.66,"inputTokens":16,"cacheReadTokens":66000,"cacheWriteTokens":1000,"outputTokens":480,"modelUsage":{"claude-haiku-4.5":{"inputTokens":16,"cacheReadTokens":66000,"cacheWriteTokens":1000,"outputTokens":480}}}"#
                    .into()
            ))
        );
        // Unmarked, the whole session counts.
        assert_eq!(
            compact(read("copilot", SID, CWD, &h, &SessionMark::default())),
            Ok(Some(
                r#"{"kind":"usage","premiumRequests":0.99,"inputTokens":26,"cacheReadTokens":80000,"cacheWriteTokens":8000,"outputTokens":650,"modelUsage":{"claude-haiku-4.5":{"inputTokens":26,"cacheReadTokens":80000,"cacheWriteTokens":8000,"outputTokens":650}}}"#
                    .into()
            ))
        );
    }

    #[test]
    fn copilot_without_a_summary_or_its_tokens_is_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let h = homes(root.path());
        let none = SessionMark::default();
        assert_eq!(
            compact(read("copilot", SID, CWD, &h, &none)),
            Err("copilot's record of the session was not found".into())
        );
        put(
            &copilot_path(root.path()),
            "{\"type\":\"session.start\",\"data\":{}}\n",
        );
        assert_eq!(
            compact(read("copilot", SID, CWD, &h, &none)),
            Err("copilot's record of the session has no usage summary for it".into())
        );
        put(
            &copilot_path(root.path()),
            "{\"type\":\"session.shutdown\",\"data\":{\"totalPremiumRequests\":1,\"modelMetrics\":{\"m\":{\"usage\":{\"inputTokens\":5}}}}}\n",
        );
        assert_eq!(
            compact(read("copilot", SID, CWD, &h, &none)),
            Err("copilot's usage summary of the session carries no token counts".into())
        );
    }

    #[test]
    fn no_home_is_unavailable_rather_than_the_current_directory() {
        let h = UsageHomes {
            home: String::new(),
            claude_config_dir: None,
            copilot_home: None,
        };
        let none = SessionMark::default();
        for runner in ["claude", "copilot"] {
            assert_eq!(
                compact(read(runner, SID, CWD, &h, &none)),
                Err(NO_HOME.into()),
                "{runner}"
            );
            assert!(mark(runner, SID, CWD, &h).sizes.is_empty());
        }
    }

    #[test]
    fn opencode_sessions_are_not_read() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            compact(read(
                "opencode",
                "ses_1",
                CWD,
                &homes(root.path()),
                &SessionMark::default()
            )),
            Err("whiphand does not read opencode's session usage".into())
        );
    }
}
