//! `engine/progress.ts`: a headless runner's structured stdout, one line at a
//! time, as a normalized progress report (`{ kind: 'tool' | 'text' |
//! 'usage', … }`, the JS object the event carries). Every parse is total: an
//! unrecognized, malformed or empty line yields None, because a runner
//! changing its output must degrade the display, never fail the run.

use crate::js::{is_js_whitespace, string_to_number};
use crate::jsval::{self, JsObject, JsValue, ObjExt};
use crate::obj;

/// A safety limit on a tool call's target, in UTF-16 units. Renderers show the
/// whole target; the short form is `log_rows::last_action_text`'s business.
pub const PROGRESS_TARGET_MAX: usize = 8 * 1024;

const TARGET_KEYS: [&str; 7] = [
    "file_path",
    "filePath",
    "path",
    "command",
    "pattern",
    "url",
    "query",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressFormat {
    ClaudeStreamJson,
    /// `claude -p --output-format json`, what a harvest prints: one `result`
    /// line and no assistant events, so its reply is only in that line.
    ClaudeJson,
    CopilotJsonl,
    OpencodeJson,
}

impl ProgressFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude-stream-json" => Some(Self::ClaudeStreamJson),
            "claude-json" => Some(Self::ClaudeJson),
            "copilot-jsonl" => Some(Self::CopilotJsonl),
            "opencode-json" => Some(Self::OpencodeJson),
            _ => None,
        }
    }
}

fn collapse(value: &str) -> String {
    let mut out = String::new();
    let mut in_ws = false;
    for c in value.chars() {
        if is_js_whitespace(c) {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(c);
            in_ws = false;
        }
    }
    out.trim_matches(is_js_whitespace).to_string()
}

fn truncate(value: &str) -> String {
    let clean = collapse(value);
    let units: Vec<u16> = clean.encode_utf16().collect();
    if units.len() <= PROGRESS_TARGET_MAX {
        return clean;
    }
    format!(
        "{}…",
        String::from_utf16_lossy(&units[..PROGRESS_TARGET_MAX - 1])
    )
}

/// One JSON-object line, or None for anything else.
pub fn parse_json_record(line: &str) -> Option<JsObject> {
    if line.trim_matches(is_js_whitespace).is_empty() {
        return None;
    }
    match jsval::parse(line).ok()? {
        JsValue::Obj(o) => Some(o),
        _ => None,
    }
}

fn record_or(v: &JsValue) -> JsObject {
    v.as_obj().cloned().unwrap_or_default()
}

fn target_of(input: &JsValue) -> Option<String> {
    let o = input.as_obj()?;
    TARGET_KEYS.iter().find_map(|k| match o.prop(k) {
        JsValue::Str(s) if !s.trim_matches(is_js_whitespace).is_empty() => Some(truncate(s)),
        _ => None,
    })
}

fn tool_progress(name: &JsValue, input: &JsValue) -> Option<JsObject> {
    let JsValue::Str(name) = name else {
        return None;
    };
    if name.is_empty() {
        return None;
    }
    Some(match target_of(input) {
        None => obj! { "kind" => "tool", "tool" => name.as_str() },
        Some(t) => obj! { "kind" => "tool", "tool" => name.as_str(), "target" => t },
    })
}

fn text_progress(value: &JsValue) -> Option<JsObject> {
    let JsValue::Str(s) = value else { return None };
    let t = s.trim_matches(is_js_whitespace);
    (!t.is_empty()).then(|| obj! { "kind" => "text", "text" => t })
}

fn number_or(v: &JsValue) -> JsValue {
    match v {
        JsValue::Num(n) if n.is_finite() => JsValue::Num(*n),
        _ => JsValue::Undefined,
    }
}

/// A token count: a finite, non-negative whole number, or absent.
fn count_or(v: &JsValue) -> JsValue {
    match v {
        JsValue::Num(n) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 => JsValue::Num(*n),
        _ => JsValue::Undefined,
    }
}

/// Sets `key` only when `value` is present, so an absent counter is no key at all.
fn set_present(out: &mut JsObject, key: &str, value: JsValue) {
    if !value.is_undefined() {
        out.set(key, value);
    }
}

/// The token counters of claude's `usage`, under our names. `cache_creation`
/// is what a cache write costs, so it is `cacheWriteTokens`.
fn claude_tokens(out: &mut JsObject, usage: &JsObject) {
    for (ours, theirs) in [
        ("inputTokens", "input_tokens"),
        ("cacheReadTokens", "cache_read_input_tokens"),
        ("cacheWriteTokens", "cache_creation_input_tokens"),
        ("outputTokens", "output_tokens"),
    ] {
        set_present(out, ours, count_or(usage.prop(theirs)));
    }
}

/// `modelUsage` per model, its camelCase fields renamed to match ours; a
/// model with nothing usable is left out, and so is an empty map.
fn claude_model_usage(value: &JsValue) -> JsValue {
    let Some(models) = value.as_obj() else {
        return JsValue::Undefined;
    };
    let mut out = JsObject::new();
    for (model, entry) in models.iter() {
        let Some(e) = entry.as_obj() else { continue };
        if model.is_empty() {
            continue;
        }
        let mut one = JsObject::new();
        for (ours, theirs) in [
            ("inputTokens", "inputTokens"),
            ("cacheReadTokens", "cacheReadInputTokens"),
            ("cacheWriteTokens", "cacheCreationInputTokens"),
            ("outputTokens", "outputTokens"),
        ] {
            set_present(&mut one, ours, count_or(e.prop(theirs)));
        }
        set_present(&mut one, "costUsd", number_or(e.prop("costUSD")));
        if !one.is_empty() {
            out.set(model, one);
        }
    }
    if out.is_empty() {
        JsValue::Undefined
    } else {
        JsValue::Obj(out)
    }
}

/// claude's `result` event (the last line of `stream-json`, the only one of
/// `json`): the spawn's whole spend.
fn claude_result_usage(event: &JsObject) -> JsObject {
    let mut out = obj! {
        "kind" => "usage", "turns" => number_or(event.prop("num_turns")),
        "costUsd" => number_or(event.prop("total_cost_usd")),
    };
    if let Some(usage) = event.prop("usage").as_obj() {
        claude_tokens(&mut out, usage);
    }
    set_present(
        &mut out,
        "modelUsage",
        claude_model_usage(event.prop("modelUsage")),
    );
    out
}

/// JS `Number(v)`.
fn to_number(v: &JsValue) -> f64 {
    match v {
        JsValue::Undefined => f64::NAN,
        JsValue::Null => 0.0,
        JsValue::Bool(b) => f64::from(u8::from(*b)),
        JsValue::Num(n) => *n,
        JsValue::Str(s) => string_to_number(s),
        JsValue::Arr(_) => string_to_number(&v.to_js_string()),
        JsValue::Obj(_) => f64::NAN,
    }
}

fn parse_claude(event: &JsObject) -> Option<JsObject> {
    match event.str_prop("type") {
        Some("assistant") => {
            let message = event.prop("message").as_obj()?;
            let content = message.prop("content").as_arr()?;
            for block in content {
                let Some(b) = block.as_obj() else { continue };
                if b.str_prop("type") == Some("tool_use") {
                    return tool_progress(b.prop("name"), b.prop("input"));
                }
                if b.str_prop("type") == Some("text")
                    && let Some(t) = text_progress(b.prop("text"))
                {
                    return Some(t);
                }
            }
            None
        }
        Some("result") => Some(claude_result_usage(event)),
        _ => None,
    }
}

fn parse_copilot(event: &JsObject) -> Option<JsObject> {
    let data = record_or(event.prop("data"));
    match event.str_prop("type") {
        Some("tool.execution_start") => {
            tool_progress(data.prop("toolName"), data.prop("arguments"))
        }
        Some("assistant.message") => text_progress(data.prop("content")),
        Some("assistant.turn_end") => {
            let index = to_number(data.prop("turnId"));
            (index.fract() == 0.0 && index.is_finite() && index >= 0.0)
                .then(|| obj! { "kind" => "usage", "turns" => index + 1.0 })
        }
        Some("result") => {
            let usage = record_or(event.prop("usage"));
            Some(
                obj! { "kind" => "usage", "premiumRequests" => number_or(usage.prop("premiumRequests")) },
            )
        }
        _ => None,
    }
}

/// opencode reports no cumulative summary, so its parser keeps running
/// totals across one spawn's lines. Turns are counted on `step_start`: 2.0's
/// `run` stops forwarding step events once the prompt request returns, so
/// the last turn's `step_finish` (and its cost) is usually never printed.
#[derive(Default)]
struct OpencodeTotals {
    turns: f64,
    cost_usd: f64,
    saw_cost: bool,
}

impl OpencodeTotals {
    fn usage(&self) -> JsObject {
        let mut out = obj! { "kind" => "usage", "turns" => self.turns };
        if self.saw_cost {
            out.set("costUsd", self.cost_usd);
        }
        out
    }

    fn parse(&mut self, event: &JsObject) -> Option<JsObject> {
        match event.str_prop("type") {
            Some("step_start") => {
                self.turns += 1.0;
                Some(self.usage())
            }
            Some("tool_use") => {
                let part = record_or(event.prop("part"));
                tool_progress(
                    part.prop("tool"),
                    record_or(part.prop("state")).prop("input"),
                )
            }
            Some("text") => text_progress(record_or(event.prop("part")).prop("text")),
            Some("step_finish") => {
                let part = record_or(event.prop("part"));
                if let JsValue::Num(c) = number_or(part.prop("cost")) {
                    self.saw_cost = true;
                    self.cost_usd += c;
                }
                Some(self.usage())
            }
            _ => None,
        }
    }
}

/// One parser per spawn, so opencode's totals never leak into the next spawn.
pub struct ProgressParser {
    format: ProgressFormat,
    opencode: OpencodeTotals,
}

impl ProgressParser {
    pub fn new(format: ProgressFormat) -> Self {
        Self {
            format,
            opencode: OpencodeTotals::default(),
        }
    }

    pub fn parse(&mut self, line: &str) -> Option<JsObject> {
        let event = parse_json_record(line)?;
        match self.format {
            ProgressFormat::ClaudeStreamJson | ProgressFormat::ClaudeJson => parse_claude(&event),
            ProgressFormat::CopilotJsonl => parse_copilot(&event),
            ProgressFormat::OpencodeJson => self.opencode.parse(&event),
        }
    }
}

/// A non-blank string value, whitespace collapsed.
fn message_of(value: &JsValue) -> Option<String> {
    match value {
        JsValue::Str(s) if !s.trim_matches(is_js_whitespace).is_empty() => Some(collapse(s)),
        _ => None,
    }
}

/// The reason a runner gave for failing, when a structured line carries one:
/// claude's `result` with `is_error` (its `result` is then the error text, else the
/// first of its `errors`, as when it stopped at `--max-budget-usd`),
/// opencode's `error` event, copilot's `session.error` (quota, auth, model)
/// or a `session.shutdown` that ended in an error.
pub fn progress_error_message(format: ProgressFormat, line: &str) -> Option<String> {
    match format {
        ProgressFormat::ClaudeStreamJson | ProgressFormat::ClaudeJson => {
            let event = parse_json_record(line)?;
            if event.str_prop("type") != Some("result")
                || event.prop("is_error") != &JsValue::Bool(true)
            {
                return None;
            }
            message_of(event.prop("result")).or_else(|| {
                let errors = event.prop("errors").as_arr()?;
                errors.iter().find_map(message_of)
            })
        }
        ProgressFormat::CopilotJsonl => {
            let event = parse_json_record(line)?;
            let data = record_or(event.prop("data"));
            match event.str_prop("type") {
                Some("session.error") => message_of(data.prop("message")),
                Some("session.shutdown") if data.str_prop("shutdownType") == Some("error") => {
                    message_of(data.prop("errorReason"))
                }
                _ => None,
            }
        }
        ProgressFormat::OpencodeJson => {
            let event = parse_json_record(line)?;
            if event.str_prop("type") != Some("error") {
                return None;
            }
            let error = record_or(event.prop("error"));
            let from_data = record_or(error.prop("data")).prop("message").clone();
            let message = [
                from_data,
                error.prop("message").clone(),
                error.prop("name").clone(),
            ]
            .into_iter()
            .find(|v| !v.is_nullish())?;
            message_of(&message)
        }
    }
}

/// Whether a claude spawn stopped because it reached `--max-budget-usd`: its `result`
/// has the subtype `error_max_budget_usd` (claude 2.1.337). No other runner caps spend.
pub fn stopped_at_budget(format: ProgressFormat, line: &str) -> bool {
    matches!(
        format,
        ProgressFormat::ClaudeStreamJson | ProgressFormat::ClaudeJson
    ) && parse_json_record(line).is_some_and(|e| {
        e.str_prop("type") == Some("result")
            && e.str_prop("subtype") == Some("error_max_budget_usd")
    })
}

/// What a `claude-json` spawn replied, from its `result` when that is not an
/// error (an error is `progress_error_message`'s). A harvest's reply is the
/// only explanation of a run that exits 0 but writes no artifact, so it is
/// logged; `stream-json` already showed the same text as `text` progress.
pub fn progress_reply_text(format: ProgressFormat, line: &str) -> Option<String> {
    if format != ProgressFormat::ClaudeJson {
        return None;
    }
    let event = parse_json_record(line)?;
    if event.str_prop("type") != Some("result") || event.prop("is_error") == &JsValue::Bool(true) {
        return None;
    }
    match event.prop("result") {
        JsValue::Str(s) if !s.trim_matches(is_js_whitespace).is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// The reason a runner gave for failing on stderr: copilot reports what
/// stops it before any structured output (an unavailable `--model`, a
/// missing login) as one `Error: …` line.
pub fn stderr_error_message(format: ProgressFormat, line: &str) -> Option<String> {
    if format != ProgressFormat::CopilotJsonl {
        return None;
    }
    let rest = line
        .trim_start_matches(is_js_whitespace)
        .strip_prefix("Error:")?;
    message_of(&JsValue::Str(rest.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(line: &str) -> Option<String> {
        ProgressParser::new(ProgressFormat::ClaudeStreamJson)
            .parse(line)
            .map(|p| jsval::stringify_compact(&p.into()))
    }

    #[test]
    fn a_claude_result_carries_its_tokens_and_per_model_usage() {
        let line = r#"{"type":"result","num_turns":1,"total_cost_usd":0.0043,"usage":{"input_tokens":2,"cache_creation_input_tokens":21154,"cache_read_input_tokens":9444,"output_tokens":4,"server_tool_use":{"web_search_requests":0}},"modelUsage":{"claude-haiku-4-5":{"inputTokens":2,"outputTokens":4,"cacheReadInputTokens":9444,"cacheCreationInputTokens":21154,"webSearchRequests":0,"costUSD":0.0043,"contextWindow":200000}}}"#;
        assert_eq!(
            claude(line).as_deref(),
            Some(
                r#"{"kind":"usage","turns":1,"costUsd":0.0043,"inputTokens":2,"cacheReadTokens":9444,"cacheWriteTokens":21154,"outputTokens":4,"modelUsage":{"claude-haiku-4-5":{"inputTokens":2,"cacheReadTokens":9444,"cacheWriteTokens":21154,"outputTokens":4,"costUsd":0.0043}}}"#
            )
        );
    }

    #[test]
    fn malformed_claude_usage_leaves_its_fields_out() {
        for (line, want) in [
            // No usage at all: what a result has always parsed to.
            (
                r#"{"type":"result","num_turns":3,"total_cost_usd":0.0358}"#,
                r#"{"kind":"usage","turns":3,"costUsd":0.0358}"#,
            ),
            (
                r#"{"type":"result","num_turns":3,"usage":"lots","modelUsage":[1]}"#,
                r#"{"kind":"usage","turns":3}"#,
            ),
            (
                r#"{"type":"result","usage":{"input_tokens":"2","cache_read_input_tokens":-1,"cache_creation_input_tokens":1.5,"output_tokens":null}}"#,
                r#"{"kind":"usage"}"#,
            ),
            (
                r#"{"type":"result","usage":{"input_tokens":2,"output_tokens":true}}"#,
                r#"{"kind":"usage","inputTokens":2}"#,
            ),
            (
                r#"{"type":"result","modelUsage":{"a":null,"b":{"inputTokens":"x","costUSD":"1"},"":{"inputTokens":1},"c":{"outputTokens":7}}}"#,
                r#"{"kind":"usage","modelUsage":{"c":{"outputTokens":7}}}"#,
            ),
            (
                r#"{"type":"result","modelUsage":{"a":{}}}"#,
                r#"{"kind":"usage"}"#,
            ),
        ] {
            assert_eq!(claude(line).as_deref(), Some(want), "{line}");
        }
    }

    #[test]
    fn a_claude_error_result_is_both_usage_and_the_reason() {
        let f = ProgressFormat::ClaudeStreamJson;
        let failed = r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error:\n 529 overloaded","num_turns":1,"total_cost_usd":0}"#;
        assert_eq!(
            progress_error_message(f, failed).as_deref(),
            Some("API Error: 529 overloaded")
        );
        assert_eq!(
            claude(failed).as_deref(),
            Some(r#"{"kind":"usage","turns":1,"costUsd":0}"#)
        );
        for quiet in [
            r#"{"type":"result","is_error":false,"result":"done"}"#,
            r#"{"type":"result","is_error":"true","result":"x"}"#,
            r#"{"type":"result","is_error":true,"result":"  "}"#,
            r#"{"type":"assistant","is_error":true,"result":"x"}"#,
        ] {
            assert_eq!(progress_error_message(f, quiet), None, "{quiet}");
        }
    }

    #[test]
    fn a_claude_budget_stop_is_recognised_and_explained() {
        // As claude 2.1.337 printed it for `--max-budget-usd 0.0001` (trimmed).
        let line = r#"{"type":"result","subtype":"error_max_budget_usd","is_error":true,"num_turns":1,"total_cost_usd":0.0014472,"terminal_reason":"budget_exhausted","errors":["Reached maximum budget ($0.0001)"]}"#;
        for f in [ProgressFormat::ClaudeStreamJson, ProgressFormat::ClaudeJson] {
            assert!(stopped_at_budget(f, line));
            assert_eq!(
                progress_error_message(f, line).as_deref(),
                Some("Reached maximum budget ($0.0001)")
            );
        }
        assert_eq!(
            claude(line).as_deref(),
            Some(r#"{"kind":"usage","turns":1,"costUsd":0.0014472}"#)
        );
        let other = r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#;
        assert!(!stopped_at_budget(ProgressFormat::ClaudeStreamJson, other));
        assert!(!stopped_at_budget(ProgressFormat::OpencodeJson, line));
    }

    #[test]
    fn only_a_claude_json_result_hands_back_its_reply() {
        let ok = r#"{"type":"result","is_error":false,"result":"I could not write it.\nSorry.","num_turns":1}"#;
        assert_eq!(
            progress_reply_text(ProgressFormat::ClaudeJson, ok).as_deref(),
            Some("I could not write it.\nSorry.")
        );
        assert_eq!(
            progress_reply_text(ProgressFormat::ClaudeStreamJson, ok),
            None
        );
        for quiet in [
            r#"{"type":"result","is_error":true,"result":"API Error"}"#,
            r#"{"type":"result","result":"  "}"#,
            r#"{"type":"result","result":3}"#,
            r#"{"type":"assistant","result":"x"}"#,
            "not json",
        ] {
            assert_eq!(
                progress_reply_text(ProgressFormat::ClaudeJson, quiet),
                None,
                "{quiet}"
            );
        }
        assert_eq!(
            ProgressParser::new(ProgressFormat::ClaudeJson)
                .parse(ok)
                .map(|p| jsval::stringify_compact(&p.into()))
                .as_deref(),
            Some(r#"{"kind":"usage","turns":1}"#)
        );
    }

    #[test]
    fn copilot_errors_come_from_session_error_and_failed_shutdowns() {
        let f = ProgressFormat::CopilotJsonl;
        let quota = r#"{"type":"session.error","data":{"errorType":"quota","message":"You have exceeded your monthly quota (Request ID: E316)"}}"#;
        assert_eq!(
            progress_error_message(f, quota).as_deref(),
            Some("You have exceeded your monthly quota (Request ID: E316)")
        );
        let crash = r#"{"type":"session.shutdown","data":{"shutdownType":"error","errorReason":"boom\n  twice"}}"#;
        assert_eq!(
            progress_error_message(f, crash).as_deref(),
            Some("boom twice")
        );
        for quiet in [
            r#"{"type":"session.shutdown","data":{"shutdownType":"routine","errorReason":"x"}}"#,
            r#"{"type":"session.error","data":{"message":"  "}}"#,
            r#"{"type":"session.error","data":"oops"}"#,
            r#"{"type":"session.warning","data":{"message":"w"}}"#,
            "not json",
        ] {
            assert_eq!(progress_error_message(f, quiet), None, "{quiet}");
        }
        assert_eq!(
            progress_error_message(ProgressFormat::ClaudeStreamJson, quota),
            None
        );
    }

    fn bash_target(command: &str) -> String {
        let line = serde_json::json!({
            "type": "assistant",
            "message": { "content": [
                { "type": "tool_use", "name": "Bash", "input": { "command": command } },
            ] },
        });
        let progress = ProgressParser::new(ProgressFormat::ClaudeStreamJson)
            .parse(&line.to_string())
            .unwrap();
        progress.str_prop("target").unwrap().to_string()
    }

    #[test]
    fn a_long_tool_target_is_carried_whole() {
        for len in [121, PROGRESS_TARGET_MAX] {
            let command = "x".repeat(len);
            assert_eq!(bash_target(&command), command);
        }
    }

    #[test]
    fn a_target_over_the_safety_limit_is_cut_to_it() {
        let target = bash_target(&"x".repeat(PROGRESS_TARGET_MAX + 1));
        assert_eq!(target.encode_utf16().count(), PROGRESS_TARGET_MAX);
        assert_eq!(target, format!("{}…", "x".repeat(PROGRESS_TARGET_MAX - 1)));
    }

    #[test]
    fn a_tool_target_stays_one_row() {
        let command = format!("  echo a\n\n\techo   {}\r\n", "b".repeat(200));
        assert_eq!(
            bash_target(&command),
            format!("echo a echo {}", "b".repeat(200))
        );
    }

    #[test]
    fn copilot_stderr_errors_are_its_error_lines_only() {
        let f = ProgressFormat::CopilotJsonl;
        assert_eq!(
            stderr_error_message(
                f,
                r#"Error: Model "gpt-x" from --model flag is not available."#
            )
            .as_deref(),
            Some(r#"Model "gpt-x" from --model flag is not available."#)
        );
        assert_eq!(stderr_error_message(f, "Error:   "), None);
        assert_eq!(stderr_error_message(f, "warning: Error: nested"), None);
        assert_eq!(
            stderr_error_message(ProgressFormat::OpencodeJson, "Error: x"),
            None
        );
    }
}
