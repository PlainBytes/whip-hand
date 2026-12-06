//! `log-rows.ts`: the row format of `run.log`: what one event summarizes
//! to, and how a row is written as a line. Also the shared spellings of a
//! step's progress (`nested_prefix`, `progress_action_text`, `merge_usage`,
//! `usage_parts`) that the CLI renderer and the journal both use.
//!
//! Events arrive as the JS objects the engine emitted (see `jsval`), so the
//! summary reads them field by field the way the TS `switch` does.

use crate::degradations::degradation_line;
use crate::format::{format_bytes, format_tokens, format_usd, stage_label};
use crate::jsval::{JsObject, JsValue, ObjExt};

/// One line's budget, after which it is truncated with a marker.
pub const MAX_LOG_LINE_BYTES: usize = 8 * 1024;

const TRUNCATED_MARKER: &str = "…[truncated]";

/// Injected by command steps, never a workflow-declared secret, so never redacted.
const WHIPHAND_ENV_KEYS: &[&str] = &[
    "WHIPHAND_RUN_DIR",
    "WHIPHAND_WORKDIR",
    "WHIPHAND_RUN_ID",
    "WHIPHAND_RUN_SLUG",
    "WHIPHAND_RUN_NAME",
    "WHIPHAND_STEP_ID",
    "WHIPHAND_BIN",
];

/// A summarized event, before it gets its `seq` and `ts`.
#[derive(Clone, Debug, PartialEq)]
pub struct LogRow {
    pub kind: String,
    pub step_id: Option<String>,
    pub text: String,
    pub stream: Option<String>,
}

/// JS truthiness.
fn truthy(v: &JsValue) -> bool {
    match v {
        JsValue::Undefined | JsValue::Null => false,
        JsValue::Bool(b) => *b,
        JsValue::Num(n) => *n != 0.0 && !n.is_nan(),
        JsValue::Str(s) => !s.is_empty(),
        JsValue::Arr(_) | JsValue::Obj(_) => true,
    }
}

/// `${v}`.
fn s(v: &JsValue) -> String {
    v.to_js_string()
}

/// `v ?? fallback`, interpolated.
fn or(v: &JsValue, fallback: &str) -> String {
    if v.is_nullish() {
        fallback.to_string()
    } else {
        s(v)
    }
}

/// `<id>` prefixed with every loop (or stage) enclosing it, outermost first,
/// e.g. `human-review 2 › fix-cycle`. Empty of ancestors for a top-level loop.
pub fn nested_prefix(
    id: &str,
    parent_loop_id: &JsValue,
    parent_iteration: &JsValue,
    outer_loops: &JsValue,
    parent_stage: &JsValue,
) -> String {
    let mut ancestors: Vec<(String, String, Option<String>)> = outer_loops
        .as_arr()
        .unwrap_or(&[])
        .iter()
        .map(|l| {
            let stage = l.get("stage");
            (
                s(l.get("id")),
                s(l.get("iteration")),
                (!stage.is_undefined()).then(|| s(stage)),
            )
        })
        .collect();
    if !parent_loop_id.is_undefined() {
        ancestors.push((
            s(parent_loop_id),
            or(parent_iteration, "1"),
            (!parent_stage.is_undefined()).then(|| s(parent_stage)),
        ));
    }
    if ancestors.is_empty() {
        return id.to_string();
    }
    let labels: Vec<String> = ancestors
        .iter()
        .map(|(id, it, stage)| match stage {
            None => format!("{id} {it}"),
            Some(st) => format!("{id}/{st} {it}"),
        })
        .collect();
    format!("{} › {id}", labels.join(" › "))
}

fn loop_event_label(e: &JsObject) -> String {
    nested_prefix(
        &s(e.prop("loopId")),
        e.prop("parentLoopId"),
        e.prop("parentIteration"),
        e.prop("outerLoops"),
        e.prop("parentStage"),
    )
}

/// A tool call as one line of activity: `Read foo.ts`, or just `Bash`.
pub fn progress_action_text(progress: &JsObject) -> String {
    let target = progress.prop("target");
    if target.is_undefined() {
        s(progress.prop("tool"))
    } else {
        format!("{} {}", s(progress.prop("tool")), s(target))
    }
}

/// The token counters a claude `usage` report carries, all four optional.
pub const TOKEN_KEYS: [&str; 4] = [
    "inputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
    "outputTokens",
];

const USAGE_KEYS: [&str; 8] = [
    "turns",
    "costUsd",
    "premiumRequests",
    TOKEN_KEYS[0],
    TOKEN_KEYS[1],
    TOKEN_KEYS[2],
    TOKEN_KEYS[3],
    "modelUsage",
];

/// Every token the report counts, cached or not; None when it counts none.
pub fn total_tokens(usage: &JsObject) -> Option<f64> {
    TOKEN_KEYS
        .iter()
        .filter_map(|k| usage.prop(k).as_f64())
        .reduce(|a, b| a + b)
}

/// `{ ...base }` with every counter `usage` reported laid over it: a report
/// is a running total, so a present field replaces and an absent one leaves
/// the earlier value alone.
pub fn merge_usage(base: &JsObject, usage: &JsObject) -> JsObject {
    let mut next = base.clone();
    for key in USAGE_KEYS {
        let v = usage.prop(key);
        if !v.is_undefined() {
            next.set(key, v.clone());
        }
    }
    next
}

/// `base` without any usage counter: what a step's summary keeps of an
/// earlier execution of the same row once a new one reports (its last
/// action), so two attempts' figures never mix.
pub fn without_usage(base: &JsObject) -> JsObject {
    let mut next = base.clone();
    for key in USAGE_KEYS {
        next.remove(key);
    }
    next
}

/// The fields of one `modelUsage` entry, in the order they are written.
const MODEL_USAGE_KEYS: [&str; 5] = [
    TOKEN_KEYS[0],
    TOKEN_KEYS[1],
    TOKEN_KEYS[2],
    TOKEN_KEYS[3],
    "costUsd",
];

/// `a + b` for one counter: absent on both sides is absent, absent on one is
/// the other, and a value that is not a number gives way to `b`.
fn sum_counter(a: &JsValue, b: &JsValue) -> JsValue {
    match (a, b) {
        (JsValue::Undefined, _) => b.clone(),
        (_, JsValue::Undefined) => a.clone(),
        (JsValue::Num(x), JsValue::Num(y)) => JsValue::Num(x + y),
        _ => b.clone(),
    }
}

fn sum_fields(a: &JsObject, b: &JsObject, keys: &[&str]) -> JsObject {
    let mut out = JsObject::new();
    for key in keys {
        let v = sum_counter(a.prop(key), b.prop(key));
        if !v.is_undefined() {
            out.set(key, v);
        }
    }
    out
}

/// Two spawns' usage added up: every counter, and `modelUsage` per model and
/// per field. Only the usage counters are kept.
pub fn sum_usage(a: &JsObject, b: &JsObject) -> JsObject {
    let mut out = sum_fields(a, b, &USAGE_KEYS[..USAGE_KEYS.len() - 1]);
    let (am, bm) = (a.prop("modelUsage"), b.prop("modelUsage"));
    if let (Some(am), Some(bm)) = (am.as_obj(), bm.as_obj()) {
        let mut models = JsObject::new();
        for model in am.keys().chain(bm.keys().filter(|m| !am.contains_key(m))) {
            let one = |m: &JsObject| m.prop(model).as_obj().cloned().unwrap_or_default();
            models.set(model, sum_fields(&one(am), &one(bm), &MODEL_USAGE_KEYS));
        }
        out.set("modelUsage", models);
    } else {
        let v = sum_counter(am, bm);
        if !v.is_undefined() {
            out.set("modelUsage", v);
        }
    }
    out
}

/// One step execution's usage across its spawns (an interactive step's
/// session, then its harvest). A runner's reports are each its spawn's
/// running total, so a later report from the same spawn replaces the one
/// before it; a new spawn's reports add to everything earlier spawns of the
/// same execution spent. A new execution of the step (a retry, a resume, the
/// next loop iteration) starts a new `SpawnUsage`.
#[derive(Clone, Debug, Default)]
pub struct SpawnUsage {
    /// What the execution's finished spawns spent, added up.
    earlier: JsObject,
    /// The running total of the spawn in progress.
    this: JsObject,
}

impl SpawnUsage {
    /// Nothing reported yet in this execution: its first report replaces
    /// whatever an earlier execution of the same row left.
    pub fn is_empty(&self) -> bool {
        self.earlier.is_empty() && self.this.is_empty()
    }

    /// A new spawn begins: the one before it is done counting.
    pub fn next_spawn(&mut self) {
        if !self.this.is_empty() {
            self.earlier = sum_usage(&self.earlier, &self.this);
            self.this = JsObject::new();
        }
    }

    /// Folds one report of the spawn in progress and returns the execution's
    /// total so far, to lay over the step's summary with `merge_usage`.
    pub fn report(&mut self, usage: &JsObject) -> JsObject {
        self.this = merge_usage(&self.this, usage);
        if self.earlier.is_empty() {
            return self.this.clone();
        }
        sum_usage(&self.earlier, &self.this)
    }
}

/// The present counters as labelled parts, turns first.
pub fn usage_parts(usage: &JsObject, format_cost: impl Fn(&JsValue) -> String) -> Vec<String> {
    let mut parts = Vec::new();
    let turns = usage.prop("turns");
    if !turns.is_undefined() {
        parts.push(format!("{} turns", s(turns)));
    }
    let cost = usage.prop("costUsd");
    if !cost.is_undefined() {
        parts.push(format_cost(cost));
    }
    if let Some(tokens) = total_tokens(usage) {
        parts.push(format!("{} tokens", format_tokens(tokens)));
    }
    let premium = usage.prop("premiumRequests");
    if !premium.is_undefined() {
        parts.push(format!("{} premium requests", s(premium)));
    }
    parts
}

/// The labels of [`TOKEN_KEYS`] in a breakdown, in the same order.
const TOKEN_LABELS: [&str; 4] = ["input", "cache read", "cache write", "output"];

/// What an `N tokens` figure is made of, one line each: the four counts
/// (those reported), then each model's cost and tokens. Empty when the
/// usage counts no tokens and names no model, so a surface shows no
/// breakdown at all rather than an empty one.
pub fn usage_breakdown(usage: &JsObject) -> Vec<String> {
    let mut lines = Vec::new();
    let counts: Vec<String> = TOKEN_KEYS
        .iter()
        .zip(TOKEN_LABELS)
        .filter_map(|(key, label)| {
            let n = usage.prop(key).as_f64()?;
            Some(format!("{label} {}", format_tokens(n)))
        })
        .collect();
    if !counts.is_empty() {
        lines.push(counts.join(" · "));
    }
    if let Some(models) = usage.prop("modelUsage").as_obj() {
        for (model, one) in models.iter() {
            let Some(one) = one.as_obj() else { continue };
            let mut parts = vec![model.to_string()];
            if let Some(cost) = one.prop("costUsd").as_f64() {
                parts.push(format_usd(cost));
            }
            if let Some(tokens) = total_tokens(one) {
                parts.push(format!("{} tokens", format_tokens(tokens)));
            }
            if parts.len() > 1 {
                lines.push(parts.join(" · "));
            }
        }
    }
    lines
}

fn redacted_env_suffix(env: &JsValue) -> String {
    let keys: Vec<&str> = env
        .as_obj()
        .map(|o| {
            o.keys()
                .filter(|k| !WHIPHAND_ENV_KEYS.contains(k))
                .collect()
        })
        .unwrap_or_default();
    if keys.is_empty() {
        return String::new();
    }
    let listed: Vec<String> = keys.iter().map(|k| format!("{k}=<redacted>")).collect();
    format!(", env: {{{}}}", listed.join(", "))
}

fn row(kind: &str, step_id: Option<&JsValue>, text: String) -> LogRow {
    LogRow {
        kind: kind.to_string(),
        step_id: step_id.filter(|v| !v.is_nullish()).map(s),
        text,
        stream: None,
    }
}

/// The human summary of one event, what `format_log_line` serializes.
/// `None` for an event type the TS union does not have.
pub fn summarize_event(event: &JsObject) -> Option<LogRow> {
    let ty = event.str_prop("type")?;
    let p = |k: &str| event.prop(k);
    let step = Some(p("stepId"));
    let r = match ty {
        "run:start" => {
            let mut parts = vec![format!("run started: workflow '{}'", s(p("workflow")))];
            if !p("name").is_undefined() {
                parts.push(format!("name '{}'", s(p("name"))));
            }
            if !p("source").is_undefined() {
                parts.push(format!("source {}", s(p("source"))));
            }
            if let Some(a) = p("attachments").as_arr().filter(|a| !a.is_empty()) {
                parts.push(format!("{} attachment(s)", a.len()));
            }
            row(ty, None, parts.join(", "))
        }
        "run:resume" => {
            let mut parts = vec![format!("run resumed: workflow '{}'", s(p("workflow")))];
            if !p("from").is_undefined() {
                let it = if p("iteration").is_undefined() {
                    String::new()
                } else {
                    format!(" iteration {}", s(p("iteration")))
                };
                parts.push(format!("from step '{}'{it}", s(p("from"))));
            }
            if !p("name").is_undefined() {
                parts.push(format!("name '{}'", s(p("name"))));
            }
            row(ty, None, parts.join(", "))
        }
        "step:start" => {
            let runner = if p("runner").is_undefined() {
                String::new()
            } else {
                format!(", runner={}", s(p("runner")))
            };
            let mode = if p("mode").is_undefined() {
                String::new()
            } else {
                format!(", mode={}", s(p("mode")))
            };
            row(
                ty,
                step,
                format!("step started ({}{runner}{mode})", s(p("kind"))),
            )
        }
        "step:skipped" => row(
            ty,
            step,
            "step skipped (reused from an earlier attempt)".into(),
        ),
        "step:spawn" => {
            let spec = p("spec");
            let argv = spec.get("argv").as_arr().unwrap_or(&[]);
            let prompt = argv.last().map_or(String::new(), |v| or(v, ""));
            let first = argv.first().map_or("?".to_string(), |v| or(v, "?"));
            let mode = if truthy(spec.get("interactive")) {
                "interactive"
            } else {
                "headless"
            };
            let text = format!(
                "spawn {first} ({mode}), {} arg(s), prompt {}{} [{}]",
                argv.len(),
                format_bytes(prompt.len() as f64),
                redacted_env_suffix(spec.get("env")),
                s(p("phase"))
            );
            row(ty, step, text)
        }
        "step:session" => row(
            ty,
            step,
            format!("session id captured: {}", s(p("sessionId"))),
        ),
        "step:artifact" => {
            let bytes = if p("bytes").is_undefined() {
                String::new()
            } else {
                format!(
                    " ({})",
                    format_bytes(p("bytes").as_f64().unwrap_or(f64::NAN))
                )
            };
            row(ty, step, format!("wrote artifact {}{bytes}", s(p("path"))))
        }
        "step:artifact-missing" => row(
            ty,
            step,
            format!("artifact {}: {}", s(p("reason")), s(p("path"))),
        ),
        "step:timeout" => row(ty, step, format!("timed out after {}ms", s(p("timeoutMs")))),
        "step:retry" => row(ty, step, format!("retrying (attempt {})", s(p("attempt")))),
        "step:log" => LogRow {
            kind: format!("{ty}:{}", s(p("stream"))),
            step_id: step.filter(|v| !v.is_nullish()).map(s),
            text: s(p("line")),
            stream: Some(s(p("stream"))),
        },
        "session:await" => {
            let text = if truthy(p("awaiting")) {
                format!("awaiting human ({})", or(p("reason"), "unknown"))
            } else {
                "no longer awaiting".into()
            };
            row(ty, step, text)
        }
        "session:ended" => row(ty, step, format!("session ended via {}", s(p("via")))),
        "step:pty-exit" => {
            let reason = if p("reason").is_undefined() {
                String::new()
            } else {
                format!(" ({})", s(p("reason")))
            };
            row(
                ty,
                step,
                format!("pty exited, code {}{reason}", s(p("exitCode"))),
            )
        }
        "run:env" => {
            let runners: Vec<String> = p("runners")
                .as_arr()
                .unwrap_or(&[])
                .iter()
                .map(|r| {
                    let suffix = if !r.get("version").is_undefined() {
                        format!("@{}", s(r.get("version")))
                    } else if truthy(r.get("installed")) {
                        String::new()
                    } else {
                        " (not installed)".into()
                    };
                    format!("{}{suffix}", s(r.get("id")))
                })
                .collect();
            let runners = runners.join(", ");
            let git = p("git");
            let git = if git.is_undefined() {
                String::new()
            } else {
                let sha16: Vec<u16> = s(git.get("sha")).encode_utf16().take(7).collect();
                let sha = String::from_utf16_lossy(&sha16);
                let state = if truthy(git.get("dirty")) {
                    "dirty"
                } else {
                    "clean"
                };
                format!(", git {sha} ({state})")
            };
            let shell = if p("shell").is_undefined() {
                String::new()
            } else {
                format!(", shell {}", s(p("shell")))
            };
            let runners = if runners.is_empty() {
                "none".to_string()
            } else {
                runners
            };
            row(
                ty,
                None,
                format!(
                    "whiphand {}, node {}, {}, runners: {runners}{git}{shell}",
                    s(p("whiphandVersion")),
                    s(p("nodeVersion")),
                    s(p("platform"))
                ),
            )
        }
        "step:tree-delta" => {
            let files = p("files");
            let count = files.as_arr().map_or(0, <[JsValue]>::len);
            let joined: Vec<String> = files.as_arr().unwrap_or(&[]).iter().map(s).collect();
            row(
                ty,
                step,
                format!("touched {count} file(s): {}", joined.join(", ")),
            )
        }
        "step:verdict" => row(ty, step, format!("verdict: {}", s(p("verdict")))),
        "step:done" => row(ty, step, format!("done, exit code {}", s(p("exitCode")))),
        "step:manual" => row(
            ty,
            step,
            format!("waiting on a human: {}", s(p("request").get("title"))),
        ),
        "step:manual-resolved" => {
            let error = p("error");
            let text = if error.is_undefined() {
                format!("human answered: {}", s(p("choice")))
            } else {
                format!(
                    "human answered: {}, not recorded: {}",
                    s(p("choice")),
                    s(error)
                )
            };
            row(ty, step, text)
        }
        "loop:start" => row(
            ty,
            None,
            format!(
                "loop '{}' started, up to {} iteration(s)",
                loop_event_label(event),
                s(p("maxIterations"))
            ),
        ),
        "loop:iteration" => row(
            ty,
            None,
            format!(
                "loop '{}' iteration {}/{}",
                loop_event_label(event),
                s(p("iteration")),
                s(p("maxIterations"))
            ),
        ),
        "loop:done" => {
            let outcome = if truthy(p("passed")) {
                "passed"
            } else {
                "did not pass"
            };
            row(
                ty,
                None,
                format!(
                    "loop '{}' {outcome} after {} iteration(s)",
                    loop_event_label(event),
                    s(p("iterations"))
                ),
            )
        }
        "stages:start" => row(
            ty,
            Some(p("id")),
            format!("stages started, {} stage(s)", s(p("total"))),
        ),
        "stages:item" => row(
            ty,
            Some(p("id")),
            format!(
                "{} (attempt {})",
                stage_label(&s(p("index")), &s(p("total")), &s(p("title"))),
                s(p("attempt"))
            ),
        ),
        "stages:accepted" => row(
            ty,
            Some(p("id")),
            format!("stage accepted: {}", s(p("stageId"))),
        ),
        "stages:exhausted" => row(
            ty,
            Some(p("id")),
            format!(
                "stage {} rejected {} time(s), handed to triage",
                s(p("stageId")),
                s(p("attempts"))
            ),
        ),
        "stages:done" => row(
            ty,
            Some(p("id")),
            format!("stages done, {} completed", s(p("completed"))),
        ),
        "guard:warning" => row(ty, step, s(p("message"))),
        "run:degraded" => {
            let step_id = p("stepId");
            let step_text = (!step_id.is_undefined()).then(|| s(step_id));
            row(
                ty,
                step,
                format!(
                    "degraded: {}",
                    degradation_line(&s(p("capability")), &s(p("reason")), step_text.as_deref())
                ),
            )
        }
        "run:done" => row(
            ty,
            None,
            format!(
                "run done: {}",
                if truthy(p("ok")) { "ok" } else { "failed" }
            ),
        ),
        "run:error" => row(ty, step, s(p("message"))),
        "run:cancelled" => row(ty, None, "run cancelled".into()),
        "step:progress" => {
            let progress = p("progress").as_obj().cloned().unwrap_or_default();
            match progress.str_prop("kind") {
                Some("tool") => row("step:progress:tool", step, progress_action_text(&progress)),
                Some("text") => row("step:progress:text", step, s(progress.prop("text"))),
                _ => row(
                    "step:progress:usage",
                    step,
                    usage_parts(&progress, |usd| format!("${}", s(usd))).join(", "),
                ),
            }
        }
        _ => return None,
    };
    Some(r)
}

/// `text`'s structural hazards, a newline and the escape character itself,
/// each expanded to a fixed two-character token in one pass.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out
}

/// `<ISO ts>  <seq>  <kind>  <stepId|->  <text>\n`, two-space separated,
/// with an over-long line cut at a byte budget and marked.
pub fn format_log_line(seq: u64, ts: &str, row: &LogRow) -> String {
    let prefix = format!(
        "{ts}  {seq}  {}  {}  ",
        row.kind,
        row.step_id.as_deref().unwrap_or("-")
    );
    let mut text = escape_text(&row.text);
    let budget = MAX_LOG_LINE_BYTES as i64 - prefix.len() as i64;
    if budget > 0 && text.len() as i64 > budget {
        let keep = (budget - TRUNCATED_MARKER.len() as i64).max(0) as usize;
        // TextDecoder over a cut mid-character: the partial sequence becomes U+FFFD.
        let kept = String::from_utf8_lossy(&text.as_bytes()[..keep]).into_owned();
        text = format!("{kept}{TRUNCATED_MARKER}");
    }
    format!("{prefix}{text}\n")
}

/// `escape_text` undone: each two-character token back to its character, in
/// one left-to-right pass, so `\\n` reads as a backslash then `n`.
fn unescape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('\\')) => {
                chars.next();
                out.push('\\');
            }
            ('\\', Some('n')) => {
                chars.next();
                out.push('\n');
            }
            (c, _) => out.push(c),
        }
    }
    out
}

/// One `run.log` line read back: the row and the stamp it was written with.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedLogLine {
    pub seq: u64,
    pub ts: String,
    pub row: LogRow,
}

/// The inverse of [`format_log_line`] (`parseLogLine` in the desktop's
/// `log-rows.ts`). `None` for a line without the fixed prefix: a corrupt or
/// foreign line is skipped, never an error. A `step:log:<stream>` kind comes
/// back as `step:log` with its stream, as the TS reader returns it.
pub fn parse_log_line(line: &str) -> Option<ParsedLogLine> {
    let line = line.strip_suffix('\n').unwrap_or(line);
    let mut parts = line.split("  ");
    let ts = parts.next()?;
    let seq_raw = parts.next()?;
    let raw_kind = parts.next()?;
    let step_raw = parts.next()?;
    let text = parts.collect::<Vec<_>>().join("  ");
    // `Number(seqRaw)`: blank is 0, anything else must be a whole number.
    let seq_raw = seq_raw.trim();
    let seq = if seq_raw.is_empty() {
        0
    } else {
        let n: f64 = seq_raw.parse().ok()?;
        if !n.is_finite() || n < 0.0 {
            return None;
        }
        n as u64
    };
    let (kind, stream) = match raw_kind.strip_prefix("step:log:") {
        Some(stream @ ("stdout" | "stderr")) => ("step:log".to_string(), Some(stream.to_string())),
        _ => (raw_kind.to_string(), None),
    };
    Some(ParsedLogLine {
        seq,
        ts: ts.to_string(),
        row: LogRow {
            kind,
            step_id: (step_raw != "-").then(|| step_raw.to_string()),
            text: unescape_text(&text),
            stream,
        },
    })
}

/// A line for a row that has no event behind it (the `log:truncated` note).
pub fn format_note_line(seq: u64, ts: &str, kind: &str, text: &str) -> String {
    format_log_line(
        seq,
        ts,
        &LogRow {
            kind: kind.into(),
            step_id: None,
            text: text.into(),
            stream: None,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::obj;

    #[test]
    fn spawn_summary_redacts_env() {
        let ev = obj! {
            "type" => "step:spawn", "stepId" => "a", "phase" => "main",
            "spec" => obj! {
                "argv" => vec![JsValue::from("claude"), JsValue::from("x".repeat(2000))],
                "interactive" => false,
                "env" => obj! { "WHIPHAND_RUN_ID" => "r", "TOKEN" => "s" },
            },
        };
        let r = summarize_event(&ev).unwrap();
        assert_eq!(
            r.text,
            "spawn claude (headless), 2 arg(s), prompt 2 KB, env: {TOKEN=<redacted>} [main]"
        );
    }

    #[test]
    fn usage_folds_and_shows_tokens_only_when_reported() {
        let base = obj! { "turns" => 2u32, "costUsd" => 0.5, "lastAction" => "Read a" };
        let report = obj! {
            "kind" => "usage", "turns" => 3u32, "inputTokens" => 2u32, "cacheReadTokens" => 9444u32,
            "cacheWriteTokens" => 21154u32, "outputTokens" => 4u32,
            "modelUsage" => obj! { "m" => obj! { "inputTokens" => 2u32 } },
        };
        let merged = merge_usage(&base, &report);
        assert_eq!(
            crate::jsval::stringify_compact(&merged.clone().into()),
            r#"{"turns":3,"costUsd":0.5,"lastAction":"Read a","inputTokens":2,"cacheReadTokens":9444,"cacheWriteTokens":21154,"outputTokens":4,"modelUsage":{"m":{"inputTokens":2}}}"#
        );
        let parts = |u: &JsObject| usage_parts(u, |usd| format!("${}", s(usd))).join(", ");
        assert_eq!(parts(&merged), "3 turns, $0.5, 30.6k tokens");
        // A report without tokens renders exactly as it always has.
        assert_eq!(parts(&base), "2 turns, $0.5");
        let ev = obj! { "type" => "step:progress", "stepId" => "a", "progress" => report };
        assert_eq!(summarize_event(&ev).unwrap().text, "3 turns, 30.6k tokens");
    }

    #[test]
    fn a_breakdown_lists_the_counts_reported_then_each_model() {
        let usage = obj! {
            "costUsd" => 0.42, "inputTokens" => 12u32, "cacheReadTokens" => 30_604u32,
            "outputTokens" => 1_234u32,
            "modelUsage" => obj! {
                "claude-opus-4-5" => obj! { "inputTokens" => 10u32, "outputTokens" => 1_200u32, "costUsd" => 0.4 },
                "claude-haiku-4-5" => obj! { "cacheReadTokens" => 30_604u32 },
                "empty" => obj! {},
            },
        };
        assert_eq!(
            usage_breakdown(&usage),
            [
                "input 12 · cache read 30.6k · output 1.2k",
                "claude-opus-4-5 · $0.40 · 1.2k tokens",
                "claude-haiku-4-5 · 30.6k tokens",
            ]
        );
        // Copilot's counters, or an older run's, have nothing to break down.
        let copilot = obj! { "turns" => 3u32, "premiumRequests" => 1u32 };
        assert!(usage_breakdown(&copilot).is_empty());
    }

    #[test]
    fn nested_loop_label() {
        let ev = obj! {
            "type" => "loop:iteration", "loopId" => "fix", "iteration" => 2u32, "maxIterations" => 3u32,
            "parentLoopId" => "review", "parentIteration" => 2u32,
        };
        assert_eq!(
            summarize_event(&ev).unwrap().text,
            "loop 'review 2 › fix' iteration 2/3"
        );
    }

    #[test]
    fn long_line_is_cut_on_bytes() {
        let r = LogRow {
            kind: "step:log:stdout".into(),
            step_id: Some("a".into()),
            text: "é".repeat(9000),
            stream: None,
        };
        let line = format_log_line(1, "2024-01-01T00:00:00.000Z", &r);
        // A cut through a character decodes to U+FFFD, which can run a byte
        // or two past the budget, exactly as TextDecoder does in TS.
        assert!(line.len() <= MAX_LOG_LINE_BYTES + 3);
        assert!(line.ends_with("…[truncated]\n"));
    }

    #[test]
    fn escapes() {
        assert_eq!(escape_text("a\\n\nb"), "a\\\\n\\nb");
    }

    #[test]
    fn parse_log_line_undoes_format_log_line() {
        let rows = [
            LogRow {
                kind: "step:start".into(),
                step_id: Some("plan".into()),
                text: "start agent".into(),
                stream: None,
            },
            LogRow {
                kind: "run:done".into(),
                step_id: None,
                text: "run done: ok".into(),
                stream: None,
            },
            LogRow {
                kind: "step:progress:text".into(),
                step_id: Some("a".into()),
                text: "two  spaces\nand a\\n literal".into(),
                stream: None,
            },
            LogRow {
                kind: "step:progress:tool".into(),
                step_id: Some("a".into()),
                text: String::new(),
                stream: None,
            },
        ];
        for (i, row) in rows.iter().enumerate() {
            let line = format_log_line(i as u64 + 1, "2024-01-01T00:00:00.000Z", row);
            let back = parse_log_line(&line).unwrap();
            assert_eq!(back.seq, i as u64 + 1);
            assert_eq!(back.ts, "2024-01-01T00:00:00.000Z");
            assert_eq!(&back.row, row);
        }
    }

    #[test]
    fn parse_log_line_splits_the_stream_out_of_a_step_log_kind() {
        let row = LogRow {
            kind: "step:log:stderr".into(),
            step_id: Some("b".into()),
            text: "oops".into(),
            stream: Some("stderr".into()),
        };
        let back = parse_log_line(&format_log_line(7, "t", &row)).unwrap();
        assert_eq!(back.row.kind, "step:log");
        assert_eq!(back.row.stream.as_deref(), Some("stderr"));
        assert_eq!(back.row.text, "oops");
    }

    #[test]
    fn parse_log_line_skips_what_it_cannot_read() {
        assert_eq!(parse_log_line(""), None);
        assert_eq!(parse_log_line("garbage"), None);
        assert_eq!(parse_log_line("t  x  kind  -  text"), None);
        let r = parse_log_line("t  3  log:truncated  -").unwrap();
        assert_eq!((r.seq, r.row.text.as_str(), r.row.step_id), (3, "", None));
    }

    #[test]
    fn unescapes_in_one_pass() {
        for text in ["a\\n\nb", "\\", "\\\\n", "plain", "trailing\\"] {
            assert_eq!(unescape_text(&escape_text(text)), text);
        }
    }
}
