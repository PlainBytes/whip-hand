//! The workflow's shape: the zod schemas in `schema.ts`, field by field in
//! declaration order — zod reports issues in that order, and so must this.

use std::sync::LazyLock;

use regex::Regex;

use crate::config::is_valid_actor_name;
use crate::js::Record;
use crate::raw::Raw;
use crate::types::*;
use crate::zod::{self, Bound, Code, Ctx, PathSeg};

use super::WORKFLOW_FORMAT_VERSION;

/// The step kinds, in the order the discriminated union lists them.
pub const STEP_KINDS: [&str; 6] = ["agent", "command", "manual", "approval", "loop", "stages"];

pub(crate) const ON_FINDINGS: [(&str, OnFindings); 3] = [
    ("report", OnFindings::Report),
    ("loop", OnFindings::Loop),
    ("interactive", OnFindings::Interactive),
];

/// An agent step's `mode:`.
pub(crate) const STEP_MODES: [(&str, StepMode); 2] = [
    ("interactive", StepMode::Interactive),
    ("headless", StepMode::Headless),
];

/// An agent step's `effort:`.
pub(crate) const EFFORT_LEVELS: [(&str, EffortLevel); 5] = [
    ("low", EffortLevel::Low),
    ("medium", EffortLevel::Medium),
    ("high", EffortLevel::High),
    ("xhigh", EffortLevel::Xhigh),
    ("max", EffortLevel::Max),
];

/// A gate's `capture:`.
pub(crate) const CAPTURES: [(&str, Capture); 2] =
    [("note", Capture::Note), ("review", Capture::Review)];

/// A gate's `default:`.
pub(crate) const MANUAL_DEFAULTS: [(&str, ManualDefault); 3] = [
    ("continue", ManualDefault::Continue),
    ("abort", ManualDefault::Abort),
    ("ask", ManualDefault::Ask),
];

/// `context.inputs:`.
pub(crate) const CONTEXT_INPUTS: [(&str, ContextInputs); 2] = [
    ("inline", ContextInputs::Inline),
    ("paths", ContextInputs::Paths),
];

/// `context.tests:`.
pub(crate) const CONTEXT_TESTS: [(&str, ContextTests); 3] = [
    ("tail", ContextTests::Tail),
    ("full", ContextTests::Full),
    ("none", ContextTests::None),
];

/// A remote MCP server's `type:`.
pub(crate) const MCP_REMOTE_KINDS: [(&str, McpRemoteKind); 2] =
    [("http", McpRemoteKind::Http), ("sse", McpRemoteKind::Sse)];

/// The keys each closed map allows, in the order its "unknown key" message lists them.
pub(crate) const WORKTREE_KEYS: [&str; 3] = ["base", "branch", "sync"];
pub(crate) const PLUGIN_KEYS: [&str; 2] = ["allow", "deny"];
pub(crate) const MCP_WORKFLOW_KEYS: [&str; 3] = ["servers", "allow", "deny"];
pub(crate) const MCP_STEP_KEYS: [&str; 2] = ["allow", "deny"];
pub(crate) const MCP_REMOTE_KEYS: [&str; 3] = ["type", "url", "headers"];
pub(crate) const MCP_STDIO_KEYS: [&str; 3] = ["command", "args", "env"];
pub(crate) const CONTEXT_KEYS: [&str; 3] = ["inputs", "diff", "tests"];
pub(crate) const CONTEXT_DIFF_KEYS: [&str; 1] = ["max_kb"];
pub(crate) const BUDGET_KEYS: [&str; 1] = ["usd"];

/// A required field that is present but blank is "is required", like a missing one.
fn required_text(cx: &mut Ctx, v: Option<&Raw>) -> Option<String> {
    let s = zod::string(cx, v)?;
    if zod::blank(&s) {
        cx.push(Code::Custom, "is required", true);
        return None;
    }
    Some(s)
}

/// A blank string on an optional field means absent.
fn optional_text(cx: &mut Ctx, v: Option<&Raw>) -> Option<Option<String>> {
    match v {
        None => Some(None),
        Some(Raw::Str(s)) if zod::blank(s) => Some(None),
        Some(_) => zod::string(cx, v).map(Some),
    }
}

fn opt_bool(cx: &mut Ctx, v: Option<&Raw>) -> Option<Option<bool>> {
    zod::optional(cx, v, zod::boolean)
}

fn text_list(cx: &mut Ctx, v: Option<&Raw>) -> Option<Option<Vec<String>>> {
    zod::optional(cx, v, |cx, v| zod::array(cx, v, false, required_text))
}

/// `baseFields`: what every leaf step kind starts with.
struct Base {
    id: Option<String>,
    inputs: Option<Option<Vec<String>>>,
    verdict: Option<Option<bool>>,
    enabled: Option<Option<bool>>,
}

fn base(cx: &mut Ctx, m: &Record<Raw>) -> Base {
    Base {
        id: cx.key("id", |cx| required_text(cx, m.get("id"))),
        inputs: cx.key("inputs", |cx| text_list(cx, m.get("inputs"))),
        verdict: cx.key("verdict", |cx| opt_bool(cx, m.get("verdict"))),
        enabled: cx.key("enabled", |cx| opt_bool(cx, m.get("enabled"))),
    }
}

/// Runs one field validator under its key.
///
/// Read every workflow field through `field!` or `Ctx::key`: the JSON Schema
/// drift test (`json_schema_declares_exactly_the_keys_the_validator_reads`)
/// sees only those reads, so a field read with `m.get` or `cx.at` alone could
/// be accepted here and missing from schema/workflow.schema.json.
macro_rules! field {
    ($cx:expr, $m:expr, $key:literal, $f:expr) => {
        $cx.key($key, |cx| $f(cx, $m.get($key)))
    };
}

fn agent(cx: &mut Ctx, m: &Record<Raw>) -> Option<Step> {
    let b = base(cx, m);
    let actor = field!(cx, m, "actor", actor_name);
    let runner = field!(cx, m, "runner", optional_text);
    let model = field!(cx, m, "model", optional_text);
    let fallback_model = field!(cx, m, "fallback_model", optional_text);
    let mode = field!(cx, m, "mode", |cx, v| zod::enumeration(cx, v, &STEP_MODES));
    let writes = field!(cx, m, "writes", zod::boolean);
    let prompt = field!(cx, m, "prompt", required_text);
    let output = field!(cx, m, "output", required_text);
    let allow_paths = field!(cx, m, "allow_paths", text_list);
    let allow_commits = field!(cx, m, "allow_commits", opt_bool);
    let effort = field!(cx, m, "effort", |cx, v| zod::optional(cx, v, |cx, v| {
        zod::enumeration(cx, v, &EFFORT_LEVELS)
    }));
    let harvest_timeout_ms = field!(cx, m, "harvest_timeout_ms", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::uint(cx, v, Bound::Positive)
    ));
    let timeout_ms = field!(cx, m, "timeout_ms", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::uint(cx, v, Bound::Positive)
    ));
    let max_budget_usd = field!(cx, m, "max_budget_usd", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::number(cx, v, Bound::Positive)
    ));
    let mcp = field!(cx, m, "mcp", |cx, v| zod::optional(cx, v, |cx, v| {
        mcp_settings(cx, v, false)
    }));
    let plugins = field!(cx, m, "plugins", |cx, v| zod::optional(
        cx,
        v,
        plugin_settings
    ));
    let context = field!(cx, m, "context", |cx, v| zod::optional(
        cx,
        v,
        context_setting
    ));
    let tools = field!(cx, m, "tools", |cx, v| zod::optional(cx, v, |cx, v| {
        zod::array(cx, v, false, builtin_tool)
    }));
    if mode == Some(StepMode::Interactive) && matches!(timeout_ms, Some(Some(_))) {
        cx.key("timeout_ms", |cx| {
            cx.push(
                Code::Custom,
                "can't be set on an interactive step (harvest_timeout_ms bounds its harvest)",
                true,
            )
        });
    }
    if mode == Some(StepMode::Interactive)
        && let Some(Some(ContextSetting::Pack { diff, tests, .. })) = &context
    {
        for (key, set) in [("diff", diff.is_some()), ("tests", tests.is_some())] {
            if set {
                cx.key("context", |cx| {
                    cx.key(key, |cx| {
                        cx.push(
                            Code::Custom,
                            "can't be set on an interactive step (only inputs applies there)",
                            true,
                        )
                    })
                });
            }
        }
    }
    Some(Step::Agent(AgentStep {
        id: b.id?,
        inputs: b.inputs?,
        verdict: b.verdict?,
        enabled: b.enabled?,
        actor: actor?,
        runner: runner?,
        model: model?,
        fallback_model: fallback_model?,
        mode: mode?,
        writes: writes?,
        prompt: prompt?,
        output: output?,
        allow_paths: allow_paths?,
        allow_commits: allow_commits?,
        effort: effort?,
        harvest_timeout_ms: harvest_timeout_ms?,
        timeout_ms: timeout_ms?,
        max_budget_usd: max_budget_usd?,
        mcp: mcp?,
        plugins: plugins?,
        context: context?,
        tools: tools?,
    }))
}

/// `actor:`: a well-formed name; blank means absent. Whether the config defines it is
/// asked when a run starts.
fn actor_name(cx: &mut Ctx, v: Option<&Raw>) -> Option<Option<String>> {
    let name = optional_text(cx, v)?;
    if name.as_deref().is_some_and(|n| !is_valid_actor_name(n)) {
        cx.push(Code::Custom, "must use letters, digits, '-' or '_'", true);
    }
    Some(name)
}

/// One `tools:` name.
fn builtin_tool(cx: &mut Ctx, v: Option<&Raw>) -> Option<BuiltinTool> {
    let options = BuiltinTool::ALL.map(|t| (t.as_str(), t));
    zod::enumeration(cx, v, &options)
}

/// `expect_exit: 0` and `expect_exit: [0, 1]` both normalize to an array.
fn expect_exit(cx: &mut Ctx, v: Option<&Raw>) -> Option<Vec<i64>> {
    zod::union2(
        cx,
        |cx| zod::int(cx, v, Bound::None).map(|n| vec![n]),
        |cx| zod::array(cx, v, true, |cx, v| zod::int(cx, v, Bound::None)),
    )
}

fn command(cx: &mut Ctx, m: &Record<Raw>) -> Option<Step> {
    let b = base(cx, m);
    let run = field!(cx, m, "run", required_text);
    let shell = field!(cx, m, "shell", optional_text);
    let cwd = field!(cx, m, "cwd", optional_text);
    let env = field!(cx, m, "env", |cx, v| zod::optional(cx, v, |cx, v| {
        zod::record(cx, v, |_| None, zod::string)
    }));
    let timeout_ms = field!(cx, m, "timeout_ms", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::uint(cx, v, Bound::Positive)
    ));
    let exit = field!(cx, m, "expect_exit", |cx, v| zod::optional(
        cx,
        v,
        expect_exit
    ));
    let output = field!(cx, m, "output", optional_text);
    Some(Step::Command(CommandStep {
        id: b.id?,
        inputs: b.inputs?,
        verdict: b.verdict?,
        enabled: b.enabled?,
        run: run?,
        shell: shell?,
        cwd: cwd?,
        env: env?,
        timeout_ms: timeout_ms?,
        expect_exit: exit?,
        output: output?,
    }))
}

fn manual(cx: &mut Ctx, m: &Record<Raw>) -> Option<ManualStep> {
    let b = base(cx, m);
    let title = field!(cx, m, "title", required_text);
    let instructions = field!(cx, m, "instructions", required_text);
    let capture = field!(cx, m, "capture", |cx, v| zod::optional(cx, v, |cx, v| {
        zod::enumeration(cx, v, &CAPTURES)
    }));
    let show_diff = field!(cx, m, "show_diff", opt_bool);
    let default = field!(cx, m, "default", |cx, v| zod::optional(cx, v, |cx, v| {
        zod::enumeration(cx, v, &MANUAL_DEFAULTS)
    }));
    let attest = field!(cx, m, "attest", text_list);
    let output = field!(cx, m, "output", optional_text);
    Some(ManualStep {
        id: b.id?,
        inputs: b.inputs?,
        verdict: b.verdict?,
        enabled: b.enabled?,
        title: title?,
        instructions: instructions?,
        capture: capture?,
        show_diff: show_diff?,
        default: default?,
        attest: attest?,
        output: output?,
    })
}

fn loop_step(cx: &mut Ctx, m: &Record<Raw>) -> Option<Step> {
    let id = field!(cx, m, "id", required_text);
    let steps = field!(cx, m, "steps", |cx, v| zod::array(cx, v, true, step));
    let until = field!(cx, m, "until", required_text);
    let max_iterations = field!(cx, m, "max_iterations", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::uint(cx, v, Bound::Positive)
    ));
    let on_exhausted = field!(cx, m, "on_exhausted", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::enumeration(cx, v, &ON_FINDINGS)
    ));
    let enabled = field!(cx, m, "enabled", opt_bool);
    Some(Step::Loop(LoopStep {
        id: id?,
        steps: steps?,
        until: until?,
        max_iterations: max_iterations?,
        on_exhausted: on_exhausted?,
        enabled: enabled?,
    }))
}

fn stages_step(cx: &mut Ctx, m: &Record<Raw>) -> Option<Step> {
    let id = field!(cx, m, "id", required_text);
    let items = field!(cx, m, "items", required_text);
    let steps = field!(cx, m, "steps", |cx, v| zod::array(cx, v, true, step));
    let max_retries = field!(cx, m, "max_retries", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::uint(cx, v, Bound::NonNegative)
    ));
    let replan = field!(cx, m, "replan", optional_text);
    let enabled = field!(cx, m, "enabled", opt_bool);
    Some(Step::Stages(StagesStep {
        id: id?,
        items: items?,
        steps: steps?,
        max_retries: max_retries?,
        replan: replan?,
        enabled: enabled?,
    }))
}

/// The discriminated union on `kind`; a step object with no `kind` key is an agent step.
pub fn step(cx: &mut Ctx, v: Option<&Raw>) -> Option<Step> {
    let m = zod::object(cx, v)?;
    let kind = match m.get("kind") {
        None => "agent",
        Some(Raw::Str(k)) if STEP_KINDS.contains(&k.as_str()) => k.as_str(),
        Some(_) => {
            let options = STEP_KINDS.to_vec();
            let message = format!(
                "Invalid discriminator value. Expected {}",
                options
                    .iter()
                    .map(|o| format!("'{o}'"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            cx.at(PathSeg::Key("kind".into()), |cx| {
                cx.push(
                    Code::InvalidUnion {
                        discriminator_options: Some(options),
                    },
                    message,
                    false,
                )
            });
            return None;
        }
    };
    match kind {
        "agent" => agent(cx, m),
        "command" => command(cx, m),
        "manual" => manual(cx, m).map(Step::Manual),
        "approval" => manual(cx, m).map(Step::Approval),
        "loop" => loop_step(cx, m),
        _ => stages_step(cx, m),
    }
}

/// The only form a `{{ inputs.x }}` placeholder can reference; MCP server names follow it too.
pub(crate) const NAME_PATTERN: &str = r"^[A-Za-z0-9_-]+$";

static INPUT_NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(NAME_PATTERN).unwrap());

fn input_name_problem(name: &str) -> Option<String> {
    if zod::blank(name) {
        Some("input name is required".into())
    } else if !INPUT_NAME_RE.is_match(name) {
        Some(format!(
            "input name '{name}' must use letters, digits, '-' or '_'"
        ))
    } else {
        None
    }
}

fn workflow_input(cx: &mut Ctx, v: Option<&Raw>) -> Option<WorkflowInput> {
    let m = zod::object(cx, v)?;
    let required = field!(cx, m, "required", zod::boolean);
    let prompt = field!(cx, m, "prompt", optional_text);
    let default = field!(cx, m, "default", optional_text);
    let remember = field!(cx, m, "remember", opt_bool);
    let multiline = field!(cx, m, "multiline", opt_bool);
    Some(WorkflowInput {
        required: required?,
        prompt: prompt?,
        default: default?,
        remember: remember?,
        multiline: multiline?,
    })
}

/// `worktree:` — `true`, `false`, or a map of only `base`, `branch` and `sync`.
fn worktree_setting(cx: &mut Ctx, v: Option<&Raw>) -> Option<WorktreeSetting> {
    match v {
        Some(Raw::Bool(true)) => Some(WorktreeSetting::Enabled {
            base: None,
            branch: None,
            sync: None,
        }),
        Some(Raw::Bool(false)) => Some(WorktreeSetting::Disabled),
        Some(Raw::Map(m)) => {
            let mut ok = true;
            for key in m.keys() {
                if !WORKTREE_KEYS.contains(&key) {
                    cx.push(
                        Code::Custom,
                        format!(
                            "unknown key '{key}' (allowed: {})",
                            WORKTREE_KEYS.join(", ")
                        ),
                        true,
                    );
                    ok = false;
                }
            }
            let base = field!(cx, m, "base", |cx, v| zod::optional(
                cx,
                v,
                zod::string_min1
            ));
            let branch = field!(cx, m, "branch", |cx, v| zod::optional(
                cx,
                v,
                zod::string_min1
            ));
            let sync = field!(cx, m, "sync", opt_bool);
            if !ok {
                return None;
            }
            Some(WorktreeSetting::Enabled {
                base: base?,
                branch: branch?,
                sync: sync?,
            })
        }
        _ => {
            let received = v.map_or("undefined", Raw::zod_type_name);
            cx.push(
                Code::InvalidType,
                format!("Invalid input: expected boolean or object, received {received}"),
                false,
            );
            None
        }
    }
}

/// Reports every key of `m` outside `allowed`; false when there was one.
fn only_keys(cx: &mut Ctx, m: &Record<Raw>, allowed: &[&str]) -> bool {
    let mut ok = true;
    for key in m.keys() {
        if !allowed.contains(&key) {
            cx.push(
                Code::Custom,
                format!("has unknown key '{key}' (allowed: {})", allowed.join(", ")),
                true,
            );
            ok = false;
        }
    }
    ok
}

/// A name list for `allow:` / `deny:`; empty is valid.
fn name_list(cx: &mut Ctx, v: Option<&Raw>) -> Option<Vec<String>> {
    zod::array(cx, v, false, required_text)
}

/// The `allow` / `deny` pair of an `mcp:` or `plugins:` block: at most one of them.
/// `Some(None)` is neither; `None` is a problem, already reported.
fn restriction(cx: &mut Ctx, m: &Record<Raw>) -> Option<Option<Restriction>> {
    let allow = field!(cx, m, "allow", |cx, v| zod::optional(cx, v, name_list));
    let deny = field!(cx, m, "deny", |cx, v| zod::optional(cx, v, name_list));
    if m.get("allow").is_some() && m.get("deny").is_some() {
        cx.push(Code::Custom, "can't have both allow and deny", true);
        return None;
    }
    match (allow?, deny?) {
        (Some(a), _) => Some(Some(Restriction::Allow(a))),
        (_, Some(d)) => Some(Some(Restriction::Deny(d))),
        _ => Some(None),
    }
}

/// `plugins:` — only `allow` or `deny`.
fn plugin_settings(cx: &mut Ctx, v: Option<&Raw>) -> Option<PluginSettings> {
    let m = zod::object(cx, v)?;
    let keys_ok = only_keys(cx, m, &PLUGIN_KEYS);
    let restriction = restriction(cx, m);
    if !keys_ok {
        return None;
    }
    Some(PluginSettings {
        restriction: restriction?,
    })
}

/// `mcp:` — `servers` (workflow level only) plus `allow` or `deny`.
fn mcp_settings(cx: &mut Ctx, v: Option<&Raw>, workflow_level: bool) -> Option<McpSettings> {
    let m = zod::object(cx, v)?;
    let mut keys_ok = true;
    if workflow_level {
        keys_ok = only_keys(cx, m, &MCP_WORKFLOW_KEYS);
    } else {
        for key in m.keys() {
            if MCP_STEP_KEYS.contains(&key) {
                continue;
            }
            let message = match key {
                "servers" => "can't define servers; define them at workflow level and name them in allow or deny"
                    .to_string(),
                _ => format!(
                    "has unknown key '{key}' (allowed: {})",
                    MCP_STEP_KEYS.join(", ")
                ),
            };
            if key == "servers" {
                cx.key(key, |cx| cx.push(Code::Custom, message, true));
            } else {
                cx.push(Code::Custom, message, true);
            }
            keys_ok = false;
        }
    }
    let servers = if workflow_level {
        field!(cx, m, "servers", |cx, v| zod::optional(cx, v, |cx, v| {
            zod::record(cx, v, input_name_problem_server, mcp_server_def)
        }))
    } else {
        Some(None)
    };
    let restriction = restriction(cx, m);
    if !keys_ok {
        return None;
    }
    Some(McpSettings {
        servers: servers?,
        restriction: restriction?,
    })
}

fn input_name_problem_server(name: &str) -> Option<String> {
    if zod::blank(name) {
        Some("server name is required".into())
    } else if !INPUT_NAME_RE.is_match(name) {
        Some(format!(
            "server name '{name}' must use letters, digits, '-' or '_'"
        ))
    } else {
        None
    }
}

/// A string that may hold `${NAME}` references, refused when one is malformed.
fn reference_text(cx: &mut Ctx, v: Option<&Raw>) -> Option<String> {
    let s = zod::string(cx, v)?;
    if let Some(problem) = crate::secrets::reference_problem(&s) {
        cx.push(Code::Custom, problem, true);
        return None;
    }
    Some(s)
}

fn reference_map(cx: &mut Ctx, v: Option<&Raw>) -> Option<Record<String>> {
    zod::record(cx, v, |_| None, reference_text)
}

/// A server definition: the stdio form (`command`, `args`, `env`) or the remote form
/// (`type: http | sse`, `url`, `headers`). Either `type` or `url` selects the remote form.
fn mcp_server_def(cx: &mut Ctx, v: Option<&Raw>) -> Option<McpServerDef> {
    let m = zod::object(cx, v)?;
    if m.get("type").is_some() || m.get("url").is_some() {
        let keys_ok = only_keys(cx, m, &MCP_REMOTE_KEYS);
        let kind = field!(cx, m, "type", |cx, v| zod::enumeration(
            cx,
            v,
            &MCP_REMOTE_KINDS
        ));
        let url = field!(cx, m, "url", |cx: &mut Ctx, v| {
            let url = required_text(cx, v)?;
            match crate::secrets::reference_problem(&url) {
                Some(problem) => {
                    cx.push(Code::Custom, problem, true);
                    None
                }
                None => Some(url),
            }
        });
        let headers = field!(cx, m, "headers", |cx, v| zod::optional(
            cx,
            v,
            reference_map
        ));
        if !keys_ok {
            return None;
        }
        Some(McpServerDef::Remote {
            kind: kind?,
            url: url?,
            headers: headers?,
        })
    } else {
        let keys_ok = only_keys(cx, m, &MCP_STDIO_KEYS);
        let command = field!(cx, m, "command", required_text);
        let args = field!(cx, m, "args", |cx, v| zod::optional(cx, v, |cx, v| {
            zod::array(cx, v, false, reference_text)
        }));
        let env = field!(cx, m, "env", |cx, v| zod::optional(cx, v, reference_map));
        if !keys_ok {
            return None;
        }
        Some(McpServerDef::Stdio {
            command: command?,
            args: args?,
            env: env?,
        })
    }
}

/// `context:` — `none`, or a map of only `inputs`, `diff` and `tests`.
fn context_setting(cx: &mut Ctx, v: Option<&Raw>) -> Option<ContextSetting> {
    match v {
        Some(Raw::Str(s)) if s == "none" => Some(ContextSetting::None),
        Some(Raw::Map(m)) => {
            let keys_ok = only_keys(cx, m, &CONTEXT_KEYS);
            let inputs = field!(cx, m, "inputs", |cx, v| zod::optional(cx, v, |cx, v| {
                zod::enumeration(cx, v, &CONTEXT_INPUTS)
            }));
            let diff = field!(cx, m, "diff", |cx, v| zod::optional(cx, v, context_diff));
            let tests = field!(cx, m, "tests", |cx, v| zod::optional(cx, v, |cx, v| {
                zod::enumeration(cx, v, &CONTEXT_TESTS)
            }));
            if !keys_ok {
                return None;
            }
            Some(ContextSetting::Pack {
                inputs: inputs?,
                diff: diff?,
                tests: tests?,
            })
        }
        _ => {
            let received = v.map_or("undefined", Raw::zod_type_name);
            cx.push(
                Code::InvalidType,
                format!("Invalid input: expected 'none' or object, received {received}"),
                false,
            );
            None
        }
    }
}

/// `context.diff:` — `true`, `false`, or `{ max_kb: <positive int> }`.
fn context_diff(cx: &mut Ctx, v: Option<&Raw>) -> Option<ContextDiff> {
    match v {
        Some(Raw::Bool(true)) => Some(ContextDiff::On { max_kb: None }),
        Some(Raw::Bool(false)) => Some(ContextDiff::Off),
        Some(Raw::Map(m)) => {
            let keys_ok = only_keys(cx, m, &CONTEXT_DIFF_KEYS);
            let max_kb = field!(cx, m, "max_kb", |cx, v| zod::uint(cx, v, Bound::Positive));
            if !keys_ok {
                return None;
            }
            Some(ContextDiff::On {
                max_kb: Some(max_kb?),
            })
        }
        _ => {
            let received = v.map_or("undefined", Raw::zod_type_name);
            cx.push(
                Code::InvalidType,
                format!("Invalid input: expected boolean or object, received {received}"),
                false,
            );
            None
        }
    }
}

/// `workflowSchema`.
pub fn workflow(cx: &mut Ctx, v: Option<&Raw>) -> Option<Workflow> {
    let m = zod::object(cx, v)?;
    let version = field!(cx, m, "version", |cx, v| zod::optional(
        cx,
        v,
        format_version
    ));
    let name = field!(cx, m, "name", required_text);
    let description = field!(cx, m, "description", optional_text);
    let inputs = field!(cx, m, "inputs", |cx, v| zod::optional(cx, v, |cx, v| {
        zod::record(cx, v, input_name_problem, workflow_input)
    }));
    let on_findings = field!(cx, m, "on_findings", |cx, v| zod::optional(
        cx,
        v,
        |cx, v| zod::enumeration(cx, v, &ON_FINDINGS)
    ));
    let worktree = field!(cx, m, "worktree", |cx, v| zod::optional(
        cx,
        v,
        worktree_setting
    ));
    let mcp = field!(cx, m, "mcp", |cx, v| zod::optional(cx, v, |cx, v| {
        mcp_settings(cx, v, true)
    }));
    let plugins = field!(cx, m, "plugins", |cx, v| zod::optional(
        cx,
        v,
        plugin_settings
    ));
    let context = field!(cx, m, "context", |cx, v| zod::optional(
        cx,
        v,
        context_setting
    ));
    let budget = field!(cx, m, "budget", |cx, v| zod::optional(cx, v, run_budget));
    let steps = field!(cx, m, "steps", |cx, v| zod::array(cx, v, true, step));
    Some(Workflow {
        version: version?,
        name: name?,
        description: description?,
        inputs: inputs?,
        on_findings: on_findings?,
        worktree: worktree?,
        mcp: mcp?,
        plugins: plugins?,
        context: context?,
        budget: budget?,
        steps: steps?,
    })
}

/// `version:` — a positive integer no higher than [`WORKFLOW_FORMAT_VERSION`].
/// `validate_workflow_draft` turns a higher one into the upgrade error before
/// this runs; the bound here covers callers that check the shape alone.
fn format_version(cx: &mut Ctx, v: Option<&Raw>) -> Option<u32> {
    let n = zod::uint(cx, v, Bound::Positive)?;
    if n > u64::from(WORKFLOW_FORMAT_VERSION) {
        cx.push(
            Code::TooBig,
            format!("Too big: expected int to be <={WORKFLOW_FORMAT_VERSION}"),
            true,
        );
        return None;
    }
    Some(n as u32)
}

/// `budget:` — `{ usd: <positive number> }`.
fn run_budget(cx: &mut Ctx, v: Option<&Raw>) -> Option<RunBudget> {
    let m = zod::object(cx, v)?;
    let keys_ok = only_keys(cx, m, &BUDGET_KEYS);
    let usd = field!(cx, m, "usd", |cx, v| zod::number(cx, v, Bound::Positive));
    if !keys_ok {
        return None;
    }
    Some(RunBudget { usd: usd? })
}
