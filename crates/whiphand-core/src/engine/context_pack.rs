//! The context pack (`context:`, docs/design.md "Context packs"): what an agent
//! step gets in its prompt up front, so its first turn can start the work
//! instead of fetching its input artifacts, the working diff and the test log.
//!
//! The runner builds it just before the step starts. It holds facts only: the
//! artifacts the step names in `inputs:`, the diff, a command step's log —
//! never another step's reasoning beyond what that step wrote as its artifact.
//! No AI is involved and git is called a fixed number of times (the four calls
//! of `diff::working_diff_files`); a git failure becomes a note in the pack,
//! never a failed step. Every cut is stated in the pack, with where the rest is.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::engine::diff::{
    DiffFileEntry, DiffStatus, MAX_DIFF_FILES, WorkingDiff, working_diff_files,
};
use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::obj;
use crate::path_form::to_workspace;
use crate::run_ctx::RunCtx;
use crate::template::{artifact_line, input_artifacts, verdict_label};
use crate::types::{ATTACHMENTS_REF, ContextDiff, ContextInputs, ContextTests, EffectiveContext};

/// The most of one input artifact, or of a test log, the pack carries.
pub const ARTIFACT_CAP: usize = 32 * 1024;
/// The diff cap of `diff: true`, in KB.
pub const DEFAULT_DIFF_KB: u64 = 60;
/// The lines of a test log `tests: tail` carries.
pub const TAIL_LINES: usize = 200;
/// How far back from a log's end `tail` reads: 200 lines seldom need more.
const TAIL_WINDOW: u64 = 256 * 1024;

/// A built pack: the text that follows the step's prompt, and what it cut.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextPack {
    pub text: String,
    pub truncated: Vec<Truncation>,
    /// Why the diff asked for is not in the pack (the pack says so too).
    pub degraded: Option<String>,
}

/// One part the pack holds less of than there is.
#[derive(Clone, Debug, PartialEq)]
pub struct Truncation {
    /// `input:<id>`, `diff` or `tests:<id>`.
    pub part: String,
    pub original_bytes: u64,
    pub kept_bytes: u64,
}

impl ContextPack {
    /// What `step:start` records of the pack: `{ bytes, truncated? }`.
    pub fn summary(&self) -> JsObject {
        let mut o = obj! { "bytes" => self.text.len() as u64 };
        if !self.truncated.is_empty() {
            let cuts = self
                .truncated
                .iter()
                .map(|t| {
                    JsValue::Obj(obj! {
                        "part" => t.part.as_str(),
                        "originalBytes" => t.original_bytes,
                        "keptBytes" => t.kept_bytes,
                    })
                })
                .collect();
            o.set("truncated", JsValue::Arr(cuts));
        }
        o
    }
}

/// The working diff as gathered, or why there is none.
#[derive(Clone, Debug, PartialEq)]
pub enum DiffPart {
    Diff(WorkingDiff),
    Unavailable(String),
    /// Not gathered: the run is a dry run.
    DryRun,
}

/// The pack for one execution of an agent step. `inputs` are the step's inputs as
/// its prompt lists them; `logs` the ids of command steps that capture their output,
/// whose artifacts `tests:` applies to.
/// A dry run does not gather the diff: `git add` into the throwaway index still
/// writes objects into the repository, and a dry run changes nothing.
pub async fn build(
    ctx: &RunCtx,
    inputs: &[String],
    context: EffectiveContext,
    logs: &HashSet<String>,
    dry_run: bool,
) -> ContextPack {
    let diff = match context.diff {
        ContextDiff::Off => None,
        ContextDiff::On { .. } if dry_run => Some(DiffPart::DryRun),
        ContextDiff::On { .. } => Some(gather_diff(Path::new(&ctx.workdir)).await),
    };
    render(ctx, inputs, context, logs, diff)
}

/// The execution tree's working diff against HEAD, untracked files included and
/// `.whiphand/` left out.
pub async fn gather_diff(workdir: &Path) -> DiffPart {
    match working_diff_files(workdir, MAX_DIFF_FILES).await {
        Ok(Some(diff)) => DiffPart::Diff(diff),
        Ok(None) => DiffPart::Unavailable("the execution tree is not a git repository".into()),
        Err(reason) => DiffPart::Unavailable(format!("git could not list the changes: {reason}")),
    }
}

/// The pack's text from what was gathered. Reads the input artifacts and logs
/// itself; a file it cannot read is named, never fatal.
pub fn render(
    ctx: &RunCtx,
    inputs: &[String],
    context: EffectiveContext,
    logs: &HashSet<String>,
    diff: Option<DiffPart>,
) -> ContextPack {
    let mut pack = ContextPack::default();
    let mut sections: Vec<String> = Vec::new();
    let mut included: Vec<String> = Vec::new();
    // A missing artifact is refused when the prompt is built (`agent_prompt`).
    let artifacts: Vec<(String, String)> = input_artifacts(inputs, ctx)
        .into_iter()
        .filter_map(|(id, path)| path.map(|p| (id, p)))
        .collect();
    let is_attachment = |id: &str| id.starts_with(&format!("{ATTACHMENTS_REF}/"));
    let is_log =
        |id: &str| context.tests != ContextTests::None && !is_attachment(id) && logs.contains(id);

    match context.inputs {
        ContextInputs::Paths => {
            // A log `tests:` carries is in its own section, not a file to read first.
            let lines: Vec<String> = artifacts
                .iter()
                .filter(|(id, _)| !is_log(id))
                .map(|(id, path)| artifact_line(id, path, ctx))
                .collect();
            if !lines.is_empty() {
                sections.push(format!(
                    "## Input artifacts (read these files first)\n{}",
                    lines.join("\n")
                ));
            }
        }
        ContextInputs::Inline => {
            let inline: Vec<&(String, String)> =
                artifacts.iter().filter(|(id, _)| !is_log(id)).collect();
            if let Some((section, ids)) = inline_inputs(&inline, ctx, &mut pack.truncated) {
                sections.push(section);
                if !ids.is_empty() {
                    included.push(format!("the input artifacts {}", ids.join(", ")));
                }
            }
        }
    }

    if let Some(diff) = diff {
        let max_kb = match context.diff {
            ContextDiff::On { max_kb } => max_kb.unwrap_or(DEFAULT_DIFF_KB),
            ContextDiff::Off => DEFAULT_DIFF_KB,
        };
        match diff {
            DiffPart::Diff(d) => {
                let (section, what) = diff_section(&d, max_kb, &mut pack.truncated);
                sections.push(section);
                included.push(what);
            }
            DiffPart::Unavailable(reason) => {
                sections.push(format!(
                    "## Working diff\n\nNot included: {reason}. Run `git status` and `git diff HEAD` yourself if you need it."
                ));
                pack.degraded = Some(reason);
            }
            DiffPart::DryRun => sections.push(
                "## Working diff\n\nNot gathered in a dry run; a real run puts it here.".into(),
            ),
        }
    }

    if context.tests != ContextTests::None {
        for (id, path) in artifacts.iter().filter(|(id, _)| is_log(id)) {
            if let Some((section, what)) =
                test_section(id, path, context.tests, ctx, &mut pack.truncated)
            {
                sections.push(section);
                included.push(what);
            }
        }
    }

    if !included.is_empty() {
        sections.push(format!(
            "Already included above: {}; do not re-fetch these.",
            included.join("; ")
        ));
    }
    pack.text = sections.join("\n\n");
    pack
}

/// `## Input artifacts` with each text artifact's content; non-text and unreadable
/// files stay as paths. Returns the ids inlined.
fn inline_inputs(
    artifacts: &[&(String, String)],
    ctx: &RunCtx,
    truncated: &mut Vec<Truncation>,
) -> Option<(String, Vec<String>)> {
    if artifacts.is_empty() {
        return None;
    }
    let mut blocks = Vec::new();
    let mut ids = Vec::new();
    let mut as_paths = Vec::new();
    for (id, path) in artifacts {
        let shown = to_workspace(path, &ctx.workdir);
        match read_head(Path::new(path), ARTIFACT_CAP) {
            Ok(Head::Text { text, total }) => {
                let kept = text.len() as u64;
                let from = if kept < total {
                    truncated.push(Truncation {
                        part: format!("input:{id}"),
                        original_bytes: total,
                        kept_bytes: kept,
                    });
                    format!(
                        "The first {} of `{shown}` ({} in all); read the file for the rest:",
                        size(kept),
                        size(total)
                    )
                } else {
                    format!("From `{shown}`:")
                };
                blocks.push(format!(
                    "### {id}{}\n\n{from}\n\n{}",
                    verdict_label(id, ctx),
                    fence(&text, "")
                ));
                ids.push(id.clone());
            }
            Ok(Head::Binary) => as_paths.push(format!("- {id}: {shown} (not text)")),
            Err(e) => as_paths.push(format!("- {id}: {shown} (could not be read: {e})")),
        }
    }
    let mut section = String::from("## Input artifacts");
    if !blocks.is_empty() {
        section.push_str("\n\n");
        section.push_str(&blocks.join("\n\n"));
    }
    if !as_paths.is_empty() {
        section.push_str("\n\nNot included here; read these files yourself:\n");
        section.push_str(&as_paths.join("\n"));
    }
    Some((section, ids))
}

/// `## Working diff`: the patches in git's order up to `max_kb`, then every file
/// left out with its line counts and the command that shows it.
fn diff_section(d: &WorkingDiff, max_kb: u64, truncated: &mut Vec<Truncation>) -> (String, String) {
    const SCOPE: &str = "against HEAD, untracked files included, `.whiphand/` left out";
    if d.files.is_empty() && d.files_truncated.is_none() {
        return (
            format!("## Working diff\n\nThe working tree has no changes ({SCOPE})."),
            "the working diff (empty)".into(),
        );
    }
    let cap = usize::try_from(max_kb.saturating_mul(1024)).unwrap_or(usize::MAX);
    let mut patches = String::new();
    let mut over_cap: Vec<&DiffFileEntry> = Vec::new();
    let mut not_shown: Vec<&DiffFileEntry> = Vec::new();
    let mut binary: Vec<&DiffFileEntry> = Vec::new();
    let mut total_bytes: u64 = 0;
    for f in &d.files {
        match &f.patch {
            _ if f.binary => binary.push(f),
            None => not_shown.push(f),
            Some(p) => {
                total_bytes += p.len() as u64;
                if over_cap.is_empty() && patches.len() + p.len() <= cap {
                    patches.push_str(p);
                } else {
                    over_cap.push(f);
                }
            }
        }
    }
    let adds: u64 = d.files.iter().map(|f| f.additions).sum();
    let dels: u64 = d.files.iter().map(|f| f.deletions).sum();
    let count = d.files.len() + d.files_truncated.unwrap_or(0);
    let mut out = format!(
        "## Working diff\n\n`git diff HEAD` of the working tree ({SCOPE}): {count} file{}, +{adds} -{dels}.",
        if count == 1 { "" } else { "s" }
    );
    if !patches.is_empty() {
        out.push_str("\n\n");
        out.push_str(&fence(&patches, "diff"));
    }
    let listing = |files: &[&DiffFileEntry]| -> String {
        files
            .iter()
            .map(|f| {
                format!(
                    "- {} (+{} -{}): `{}`",
                    f.path,
                    f.additions,
                    f.deletions,
                    fetch_command(f)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    if !over_cap.is_empty() {
        out.push_str(&format!(
            "\n\nNot shown, past the {max_kb} KB cap; see each with its command:\n{}",
            listing(&over_cap)
        ));
    }
    if !not_shown.is_empty() {
        out.push_str(&format!(
            "\n\nNot shown, too large to list here; see each with its command:\n{}",
            listing(&not_shown)
        ));
    }
    if !binary.is_empty() {
        let lines: Vec<String> = binary
            .iter()
            .map(|f| format!("- {} (binary)", f.path))
            .collect();
        out.push_str(&format!("\n\nBinary, not shown:\n{}", lines.join("\n")));
    }
    if let Some(n) = d.files_truncated {
        out.push_str(&format!(
            "\n\n{n} more changed file{} not listed; see them with `git status --porcelain`.",
            if n == 1 { " is" } else { "s are" }
        ));
    }
    let cut = !over_cap.is_empty() || !not_shown.is_empty() || d.files_truncated.is_some();
    if cut {
        truncated.push(Truncation {
            part: "diff".into(),
            original_bytes: total_bytes,
            kept_bytes: patches.len() as u64,
        });
    }
    let what = if cut {
        "the working diff (but for the files listed as not shown)"
    } else {
        "the working diff"
    };
    (out, what.into())
}

/// The git command that shows one file's change on its own. A new file may be
/// untracked, which `git diff HEAD` does not show, so it is diffed against nothing.
fn fetch_command(f: &DiffFileEntry) -> String {
    let path = sh_quote(&f.path);
    match (f.status, &f.old_path) {
        (DiffStatus::Added, _) => format!("git diff --no-index -- /dev/null {path}"),
        (DiffStatus::Renamed, Some(old)) => {
            format!("git diff HEAD -M -- {} {path}", sh_quote(old))
        }
        _ => format!("git diff HEAD -- {path}"),
    }
}

/// `## Test log: <id>`: a command step's captured output, its verdict and exit code.
/// None when the log cannot be read: no test output, no section.
fn test_section(
    id: &str,
    path: &str,
    mode: ContextTests,
    ctx: &RunCtx,
    truncated: &mut Vec<Truncation>,
) -> Option<(String, String)> {
    let window = match mode {
        ContextTests::Tail => TAIL_WINDOW,
        _ => ARTIFACT_CAP as u64,
    };
    let (mut text, total) = read_tail(Path::new(path), window).ok()?;
    if mode == ContextTests::Tail {
        text = last_lines(&text, TAIL_LINES).to_string();
    }
    let capped = text.len() > ARTIFACT_CAP;
    if capped {
        text = tail_cap(&text, ARTIFACT_CAP).to_string();
    }
    let kept = text.len() as u64;
    let shown = to_workspace(path, &ctx.workdir);
    let mut facts = Vec::new();
    if let Some(v) = ctx.verdicts.get(id) {
        facts.push(format!("VERDICT: {}", v.to_uppercase()));
    }
    match ending(&text) {
        Some(Ending::Exit(code)) => facts.push(format!("exit code {code}")),
        Some(Ending::TimedOut) => facts.push("timed out".into()),
        None => {}
    }
    let label = if facts.is_empty() {
        String::new()
    } else {
        format!(" ({})", facts.join(", "))
    };
    let whole = kept >= total;
    if !whole {
        truncated.push(Truncation {
            part: format!("tests:{id}"),
            original_bytes: total,
            kept_bytes: kept,
        });
    }
    let (from, what) = match (mode, whole) {
        (_, true) => (
            format!("The whole of `{shown}`:"),
            format!("the test log {id}"),
        ),
        (ContextTests::Tail, false) if !capped => (
            format!(
                "The last {TAIL_LINES} lines of `{shown}` ({} in all):",
                size(total)
            ),
            format!("the last {TAIL_LINES} lines of the test log {id}"),
        ),
        (_, false) => (
            format!(
                "The last {} of `{shown}` ({} in all):",
                size(kept),
                size(total)
            ),
            format!("the end of the test log {id}"),
        ),
    };
    Some((
        format!(
            "## Test log: {id}{label}\n\n{from}\n\n{}",
            fence(&text, "text")
        ),
        what,
    ))
}

/// How a command step's capture ended, read from its footer alone: the log's last
/// non-empty line (`command::capture_footer`, or the timed-out note). An
/// `(exit code: N)` the command printed itself earlier in the log is not its footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    Exit(i64),
    TimedOut,
}

fn ending(log: &str) -> Option<Ending> {
    let last = log.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    if last.starts_with("(timed out after ") && last.ends_with(')') {
        return Some(Ending::TimedOut);
    }
    last.strip_prefix("(exit code: ")?
        .strip_suffix(')')?
        .parse()
        .ok()
        .map(Ending::Exit)
}

enum Head {
    /// The file's start, cut to the cap at a line end when it was longer.
    Text { text: String, total: u64 },
    /// Not UTF-8 text, or it holds a NUL: an image, an archive.
    Binary,
}

/// The first `cap` bytes of a file, when it is text.
fn read_head(path: &Path, cap: usize) -> std::io::Result<Head> {
    let mut file = std::fs::File::open(path)?;
    let total = file.metadata()?.len();
    let mut buf = Vec::new();
    // A few bytes past the cap tell a cut character from bad UTF-8.
    file.by_ref().take(cap as u64 + 4).read_to_end(&mut buf)?;
    if buf.contains(&0) {
        return Ok(Head::Binary);
    }
    let text = match std::str::from_utf8(&buf) {
        Ok(t) => t,
        // Only a character cut by the read itself is fine.
        Err(e) if e.error_len().is_none() && (buf.len() as u64) < total => {
            std::str::from_utf8(&buf[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return Ok(Head::Binary),
    };
    if text.len() as u64 >= total && text.len() <= cap {
        return Ok(Head::Text {
            text: text.to_string(),
            total,
        });
    }
    Ok(Head::Text {
        text: head_cap(text, cap).to_string(),
        total,
    })
}

/// The last `window` bytes of a file, from a line start, and its size.
fn read_tail(path: &Path, window: u64) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let total = file.metadata()?.len();
    let start = total.saturating_sub(window);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        // The window began mid-line: drop that partial line.
        text = match text.find('\n') {
            Some(i) => text[i + 1..].to_string(),
            None => text,
        };
    }
    Ok((text, total))
}

/// At most `cap` bytes from the start, ending at a line end when there is one.
fn head_cap(text: &str, cap: usize) -> &str {
    if text.len() <= cap {
        return text;
    }
    let mut end = cap;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match text[..end].rfind('\n') {
        Some(i) if i > 0 => &text[..=i],
        _ => &text[..end],
    }
}

/// At most `cap` bytes from the end, starting at a line start when there is one.
fn tail_cap(text: &str, cap: usize) -> &str {
    if text.len() <= cap {
        return text;
    }
    let mut start = text.len() - cap;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    match text[start..].find('\n') {
        Some(i) if start + i + 1 < text.len() => &text[start + i + 1..],
        _ => &text[start..],
    }
}

/// The last `n` lines of `text`.
fn last_lines(text: &str, n: usize) -> &str {
    let body = text.strip_suffix('\n').unwrap_or(text);
    match body.match_indices('\n').rev().nth(n.saturating_sub(1)) {
        Some((i, _)) if n > 0 => &text[i + 1..],
        _ => text,
    }
}

/// A fenced block that `text` cannot close early: one backtick more than its
/// longest run, and never fewer than three.
fn fence(text: &str, info: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let marks = "`".repeat((longest + 1).max(3));
    let nl = if text.ends_with('\n') { "" } else { "\n" };
    format!("{marks}{info}\n{text}{nl}{marks}")
}

/// A path as one shell word. A path never holds a NUL, the one thing that cannot be quoted.
fn sh_quote(s: &str) -> String {
    crate::path_form::sh_quote(s).unwrap_or_else(|_| s.to_string())
}

/// `512 bytes`, `32 KB`, `1.5 MB`.
fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    if bytes < 1024 * 1024 {
        return format!("{} KB", bytes.div_ceil(1024));
    }
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::diff::DiffFileEntry;
    use crate::types::AgentStep;

    struct Rig {
        dir: tempfile::TempDir,
        ctx: RunCtx,
    }

    impl Rig {
        fn new() -> Rig {
            let dir = tempfile::tempdir().unwrap();
            let ws = dir.path().to_string_lossy().into_owned();
            let run_dir = dir.path().join(".whiphand/runs/r1");
            std::fs::create_dir_all(&run_dir).unwrap();
            let ctx = RunCtx {
                workspace: ws.clone(),
                workdir: ws,
                run_id: "r1".into(),
                run_dir: run_dir.to_string_lossy().into_owned(),
                run_slug: "r1".into(),
                ..RunCtx::default()
            };
            Rig { dir, ctx }
        }

        /// Records `id`'s artifact with these bytes.
        fn artifact(&mut self, id: &str, bytes: &[u8]) {
            let path = self
                .dir
                .path()
                .join(".whiphand/runs/r1")
                .join(format!("{id}.md"));
            std::fs::write(&path, bytes).unwrap();
            self.ctx
                .artifacts
                .insert(id.into(), path.to_string_lossy().into_owned());
        }

        fn attach(&mut self, name: &str, bytes: &[u8]) {
            let path = self.dir.path().join(".whiphand/runs/r1").join(name);
            std::fs::write(&path, bytes).unwrap();
            self.ctx
                .attachments
                .get_or_insert_with(Vec::new)
                .push(path.to_string_lossy().into_owned());
        }
    }

    fn ctx_of(inputs: ContextInputs, diff: ContextDiff, tests: ContextTests) -> EffectiveContext {
        EffectiveContext {
            inputs,
            diff,
            tests,
        }
    }

    const INLINE: EffectiveContext = EffectiveContext {
        inputs: ContextInputs::Inline,
        diff: ContextDiff::Off,
        tests: ContextTests::None,
    };

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn no_logs() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn paths_keep_the_plain_input_list() {
        let mut rig = Rig::new();
        rig.artifact("plan", b"the plan");
        rig.ctx.verdicts.insert("plan".into(), "fail".into());
        let c = ctx_of(ContextInputs::Paths, ContextDiff::Off, ContextTests::None);
        let pack = render(&rig.ctx, &ids(&["plan"]), c, &no_logs(), None);
        assert_eq!(
            pack.text,
            "## Input artifacts (read these files first)\n- plan: .whiphand/runs/r1/plan.md (VERDICT: FAIL)"
        );
        assert!(pack.truncated.is_empty());
    }

    #[test]
    fn inline_puts_each_artifact_under_its_id_and_verdict() {
        let mut rig = Rig::new();
        rig.artifact("plan", b"# Plan\n\nDo it.\n");
        rig.artifact("review", b"```\ncode\n```\n");
        rig.ctx.verdicts.insert("review".into(), "fail".into());
        let pack = render(
            &rig.ctx,
            &ids(&["plan", "review"]),
            INLINE,
            &no_logs(),
            None,
        );
        assert_eq!(
            pack.text,
            "## Input artifacts\n\n\
             ### plan\n\nFrom `.whiphand/runs/r1/plan.md`:\n\n```\n# Plan\n\nDo it.\n```\n\n\
             ### review (VERDICT: FAIL)\n\nFrom `.whiphand/runs/r1/review.md`:\n\n````\n```\ncode\n```\n````\n\n\
             Already included above: the input artifacts plan, review; do not re-fetch these."
        );
        assert_eq!(
            pack.summary().prop("bytes").as_f64(),
            Some(pack.text.len() as f64)
        );
        assert!(pack.summary().prop("truncated").is_undefined());
    }

    #[test]
    fn an_artifact_past_the_cap_is_cut_at_a_line_and_keeps_its_path() {
        let mut rig = Rig::new();
        let line = "x".repeat(99) + "\n";
        rig.artifact("big", line.repeat(500).as_bytes()); // 50,000 bytes
        let pack = render(&rig.ctx, &ids(&["big"]), INLINE, &no_logs(), None);
        assert!(
            pack.text.contains(
                "The first 32 KB of `.whiphand/runs/r1/big.md` (49 KB in all); read the file for the rest:"
            ),
            "{}",
            pack.text
        );
        let kept = (ARTIFACT_CAP / 100 * 100) as u64;
        assert_eq!(
            pack.truncated,
            vec![Truncation {
                part: "input:big".into(),
                original_bytes: 50_000,
                kept_bytes: kept,
            }]
        );
        let cuts = pack.summary();
        let first = cuts.prop("truncated").as_arr().unwrap()[0]
            .as_obj()
            .unwrap()
            .clone();
        assert_eq!(first.str_prop("part"), Some("input:big"));
        assert_eq!(first.prop("originalBytes").as_f64(), Some(50_000.0));
    }

    #[test]
    fn non_text_attachments_stay_as_paths() {
        let mut rig = Rig::new();
        rig.attach("shot.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        rig.attach("notes.txt", b"plain notes\n");
        let pack = render(&rig.ctx, &ids(&[ATTACHMENTS_REF]), INLINE, &no_logs(), None);
        assert!(
            pack.text.contains("### attachments/notes.txt\n"),
            "{}",
            pack.text
        );
        assert!(pack.text.contains("plain notes"), "{}", pack.text);
        assert!(
            pack.text.contains(
                "Not included here; read these files yourself:\n- attachments/shot.png: .whiphand/runs/r1/shot.png (not text)"
            ),
            "{}",
            pack.text
        );
        assert!(pack.text.ends_with("Already included above: the input artifacts attachments/notes.txt; do not re-fetch these."));
    }

    fn entry(path: &str, status: DiffStatus, patch: Option<String>) -> DiffFileEntry {
        DiffFileEntry {
            path: path.into(),
            old_path: None,
            status,
            additions: 3,
            deletions: 1,
            binary: false,
            patch,
            truncated: None,
        }
    }

    fn patch_of(path: &str, bytes: usize) -> String {
        let head = format!("diff --git a/{path} b/{path}\n");
        format!("{head}{}\n", "+".repeat(bytes - head.len() - 1))
    }

    #[test]
    fn the_diff_past_its_cap_lists_every_file_left_out() {
        let rig = Rig::new();
        let mut binary = entry("logo.png", DiffStatus::Added, None);
        binary.binary = true;
        let diff = WorkingDiff {
            files: vec![
                entry(
                    "src/a.rs",
                    DiffStatus::Modified,
                    Some(patch_of("src/a.rs", 700)),
                ),
                entry(
                    "src/b c.rs",
                    DiffStatus::Modified,
                    Some(patch_of("src/b c.rs", 700)),
                ),
                entry("new.txt", DiffStatus::Added, Some(patch_of("new.txt", 100))),
                binary,
            ],
            files_truncated: None,
            patches_omitted: None,
        };
        let c = ctx_of(
            ContextInputs::Paths,
            ContextDiff::On { max_kb: Some(1) },
            ContextTests::None,
        );
        let pack = render(&rig.ctx, &[], c, &no_logs(), Some(DiffPart::Diff(diff)));
        let text = &pack.text;
        assert!(text.starts_with("## Working diff\n\n`git diff HEAD` of the working tree (against HEAD, untracked files included, `.whiphand/` left out): 4 files, +12 -4.\n\n```diff\ndiff --git a/src/a.rs b/src/a.rs\n"), "{text}");
        assert!(!text.contains("diff --git a/src/b c.rs"), "{text}");
        // The first file that does not fit ends the patches: the smaller one after it is listed too.
        assert!(
            text.contains(
                "Not shown, past the 1 KB cap; see each with its command:\n\
             - src/b c.rs (+3 -1): `git diff HEAD -- 'src/b c.rs'`\n\
             - new.txt (+3 -1): `git diff --no-index -- /dev/null new.txt`"
            ),
            "{text}"
        );
        assert!(
            text.contains("Binary, not shown:\n- logo.png (binary)"),
            "{text}"
        );
        assert!(text.ends_with(
            "Already included above: the working diff (but for the files listed as not shown); do not re-fetch these."
        ), "{text}");
        assert_eq!(
            pack.truncated,
            vec![Truncation {
                part: "diff".into(),
                original_bytes: 1500,
                kept_bytes: 700
            }]
        );
        assert_eq!(pack.degraded, None);
    }

    #[test]
    fn an_empty_diff_says_so_and_a_failed_one_degrades_to_a_note() {
        let rig = Rig::new();
        let c = ctx_of(
            ContextInputs::Paths,
            ContextDiff::On { max_kb: None },
            ContextTests::None,
        );
        let pack = render(
            &rig.ctx,
            &[],
            c,
            &no_logs(),
            Some(DiffPart::Diff(WorkingDiff::default())),
        );
        assert!(
            pack.text
                .starts_with("## Working diff\n\nThe working tree has no changes"),
            "{}",
            pack.text
        );
        assert!(
            pack.text.ends_with(
                "Already included above: the working diff (empty); do not re-fetch these."
            )
        );
        let pack = render(
            &rig.ctx,
            &[],
            c,
            &no_logs(),
            Some(DiffPart::Unavailable("git broke".into())),
        );
        assert_eq!(
            pack.text,
            "## Working diff\n\nNot included: git broke. Run `git status` and `git diff HEAD` yourself if you need it."
        );
        assert_eq!(pack.degraded.as_deref(), Some("git broke"));
    }

    fn log_of(lines: usize, exit: i32) -> String {
        let mut s = String::from("$ npm test\n# step 'tests'\n\n");
        for i in 1..=lines {
            s.push_str(&format!("line {i}\n"));
        }
        s.push_str(&crate::engine::command::capture_footer(exit));
        s
    }

    #[test]
    fn tests_tail_carries_the_verdict_exit_code_and_last_200_lines() {
        let mut rig = Rig::new();
        rig.artifact("plan", b"plan\n");
        rig.artifact("tests", log_of(300, 1).as_bytes());
        rig.ctx.verdicts.insert("tests".into(), "fail".into());
        let logs: HashSet<String> = ["tests".to_string()].into();
        let c = ctx_of(ContextInputs::Inline, ContextDiff::Off, ContextTests::Tail);
        let pack = render(&rig.ctx, &ids(&["plan", "tests"]), c, &logs, None);
        let text = &pack.text;
        // The log is not inlined twice: it is the test section's, not an input's.
        assert!(!text.contains("### tests"), "{text}");
        assert!(text.contains("## Test log: tests (VERDICT: FAIL, exit code 1)\n\nThe last 200 lines of `.whiphand/runs/r1/tests.md`"), "{text}");
        // 200 lines: the footer's blank line and `(exit code: 1)` are the last two.
        assert!(text.contains("```text\nline 103\n"), "{text}");
        assert!(!text.contains("line 102\n"), "{text}");
        assert!(text.ends_with("(exit code: 1)\n```\n\nAlready included above: the input artifacts plan; the last 200 lines of the test log tests; do not re-fetch these."), "{text}");
        assert_eq!(pack.truncated.len(), 1);
        assert_eq!(pack.truncated[0].part, "tests:tests");
    }

    #[test]
    fn tests_full_carries_a_short_log_whole_and_a_missing_log_not_at_all() {
        let mut rig = Rig::new();
        rig.artifact("tests", log_of(3, 0).as_bytes());
        let logs: HashSet<String> = ["tests".to_string()].into();
        let c = ctx_of(ContextInputs::Paths, ContextDiff::Off, ContextTests::Full);
        let pack = render(&rig.ctx, &ids(&["tests"]), c, &logs, None);
        assert!(pack.text.contains("## Test log: tests (exit code 0)\n\nThe whole of `.whiphand/runs/r1/tests.md`:\n\n```text\n$ npm test\n"), "{}", pack.text);
        assert!(pack.truncated.is_empty());
        // A log that was never written: no section, nothing claimed.
        std::fs::remove_file(rig.ctx.artifacts.get("tests").unwrap()).unwrap();
        let pack = render(&rig.ctx, &ids(&["tests"]), c, &logs, None);
        assert!(!pack.text.contains("## Test log"), "{}", pack.text);
        assert!(
            !pack.text.contains("Already included above"),
            "{}",
            pack.text
        );
    }

    #[test]
    fn only_the_footer_gives_the_exit_code() {
        let mut rig = Rig::new();
        let logs: HashSet<String> = ["tests".to_string()].into();
        let c = ctx_of(ContextInputs::Paths, ContextDiff::Off, ContextTests::Tail);
        // Timed out: the footer is the note, and the command's own `(exit code: 0)` is output.
        rig.artifact(
            "tests",
            b"$ t\n# step 'tests'\n\nok\n(exit code: 0)\n\n(timed out after 500ms)\n",
        );
        let pack = render(&rig.ctx, &ids(&["tests"]), c, &logs, None);
        assert!(
            pack.text.contains("## Test log: tests (timed out)\n"),
            "{}",
            pack.text
        );
        assert!(!pack.text.contains("exit code 0"), "{}", pack.text);
        // No footer at all (the capture was cut short): no exit code claimed.
        rig.artifact(
            "tests",
            b"$ t\n# step 'tests'\n\n(exit code: 3)\nstill running\n",
        );
        rig.ctx.verdicts.insert("tests".into(), "fail".into());
        let pack = render(&rig.ctx, &ids(&["tests"]), c, &logs, None);
        assert!(
            pack.text.contains("## Test log: tests (VERDICT: FAIL)\n"),
            "{}",
            pack.text
        );
    }

    #[test]
    fn with_paths_a_log_the_pack_carries_is_not_also_listed() {
        let mut rig = Rig::new();
        rig.artifact("plan", b"plan\n");
        rig.artifact("tests", log_of(3, 0).as_bytes());
        let logs: HashSet<String> = ["tests".to_string()].into();
        let c = ctx_of(ContextInputs::Paths, ContextDiff::Off, ContextTests::Tail);
        let pack = render(&rig.ctx, &ids(&["plan", "tests"]), c, &logs, None);
        assert!(
            pack.text.starts_with(
                "## Input artifacts (read these files first)\n- plan: .whiphand/runs/r1/plan.md\n\n## Test log: tests (exit code 0)"
            ),
            "{}",
            pack.text
        );
    }

    #[test]
    fn with_tests_none_a_log_is_an_ordinary_input() {
        let mut rig = Rig::new();
        rig.artifact("tests", log_of(3, 0).as_bytes());
        let logs: HashSet<String> = ["tests".to_string()].into();
        let pack = render(&rig.ctx, &ids(&["tests"]), INLINE, &logs, None);
        assert!(
            pack.text.starts_with("## Input artifacts\n\n### tests\n"),
            "{}",
            pack.text
        );
    }

    fn agent(inputs: &[&str]) -> AgentStep {
        let mut s =
            crate::adapters::common::test_support::step("claude", crate::types::StepMode::Headless);
        s.id = "review".into();
        s.prompt = "Review {{ run.id }}.".into();
        s.inputs = Some(ids(inputs));
        s
    }

    #[test]
    fn without_a_pack_the_prompt_is_exactly_the_old_one() {
        let mut rig = Rig::new();
        rig.artifact("plan", b"{{ run.id }} stays text\n");
        let step = agent(&["plan"]);
        let old = crate::template::build_prompt(&step.prompt, &ids(&["plan"]), &rig.ctx).unwrap();
        assert_eq!(crate::template::agent_prompt(&step, &rig.ctx).unwrap(), old);
        assert_eq!(
            old,
            "Review r1.\n\n## Input artifacts (read these files first)\n- plan: .whiphand/runs/r1/plan.md"
        );

        let pack = render(&rig.ctx, &ids(&["plan"]), INLINE, &no_logs(), None);
        rig.ctx
            .context_packs
            .insert("review".into(), pack.text.clone());
        let prompt = crate::template::agent_prompt(&step, &rig.ctx).unwrap();
        assert_eq!(prompt, format!("Review r1.\n\n{}", pack.text));
        // The pack is not a template: an artifact's placeholder is left alone.
        assert!(prompt.contains("{{ run.id }} stays text"), "{prompt}");
        // An input without an artifact is refused as before.
        let err = crate::template::agent_prompt(&agent(&["nope"]), &rig.ctx).unwrap_err();
        assert_eq!(err.0, "no artifact recorded for step 'nope'");
    }

    #[test]
    fn caps_cut_at_line_and_character_boundaries() {
        assert_eq!(head_cap("ab\ncd\nef", 7), "ab\ncd\n");
        assert_eq!(head_cap("abcdef", 4), "abcd");
        assert_eq!(head_cap("aé", 2), "a");
        assert_eq!(tail_cap("ab\ncd\nef", 5), "ef");
        assert_eq!(last_lines("a\nb\nc\n", 2), "b\nc\n");
        assert_eq!(last_lines("a\nb", 5), "a\nb");
        assert_eq!(ending("x\n(exit code: 2)\n"), Some(Ending::Exit(2)));
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(size(32 * 1024), "32 KB");
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[tokio::test]
    async fn the_git_diff_has_untracked_files_and_no_whiphand_files() {
        let rig = Rig::new();
        let dir = rig.dir.path();
        git(dir, &["init", "-q"]);
        git(dir, &["config", "user.name", "T"]);
        git(dir, &["config", "user.email", "t@example.com"]);
        std::fs::write(dir.join("kept.txt"), "one\n").unwrap();
        std::fs::write(dir.join("big.txt"), "a\n").unwrap();
        git(dir, &["add", "kept.txt", "big.txt"]);
        git(dir, &["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("kept.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("big.txt"), "b\n".repeat(2000)).unwrap();
        std::fs::write(dir.join("fresh.txt"), "new file\n").unwrap();
        std::fs::write(dir.join(".whiphand/runs/r1/plan.md"), "secret plan\n").unwrap();

        let c = ctx_of(
            ContextInputs::Paths,
            ContextDiff::On { max_kb: Some(1) },
            ContextTests::None,
        );
        let pack = build(&rig.ctx, &[], c, &no_logs(), false).await;
        let text = &pack.text;
        assert!(text.contains(": 3 files, +2002 -1."), "{text}");
        assert!(!text.contains(".whiphand/runs"), "{text}");
        assert!(!text.contains("secret plan"), "{text}");
        // git orders the files by path: big.txt overflows the 1 KB cap, so it and
        // everything after it are listed with their commands.
        assert!(
            text.contains(
                "Not shown, past the 1 KB cap; see each with its command:\n\
             - big.txt (+2000 -1): `git diff HEAD -- big.txt`\n\
             - fresh.txt (+1 -0): `git diff --no-index -- /dev/null fresh.txt`\n\
             - kept.txt (+1 -0): `git diff HEAD -- kept.txt`"
            ),
            "{text}"
        );
        assert_eq!(pack.truncated[0].part, "diff");
        assert_eq!(pack.truncated[0].kept_bytes, 0);

        let c = ctx_of(
            ContextInputs::Paths,
            ContextDiff::On { max_kb: None },
            ContextTests::None,
        );
        let pack = build(&rig.ctx, &[], c, &no_logs(), false).await;
        assert!(pack.text.contains("+new file\n"), "{}", pack.text);
        assert!(
            pack.text.contains("diff --git a/kept.txt b/kept.txt\n"),
            "{}",
            pack.text
        );
        assert!(pack.truncated.is_empty());
        assert!(
            pack.text
                .ends_with("Already included above: the working diff; do not re-fetch these.")
        );
    }

    #[tokio::test]
    async fn outside_a_repository_the_diff_is_a_note() {
        let rig = Rig::new();
        let c = ctx_of(
            ContextInputs::Paths,
            ContextDiff::On { max_kb: None },
            ContextTests::None,
        );
        let pack = build(&rig.ctx, &[], c, &no_logs(), false).await;
        assert!(
            pack.text
                .contains("Not included: the execution tree is not a git repository."),
            "{}",
            pack.text
        );
        assert!(pack.degraded.is_some());
    }
}
