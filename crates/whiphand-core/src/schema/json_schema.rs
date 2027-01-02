//! The workflow file's JSON Schema (draft-07), generated from the validator's
//! own tables so the two cannot drift: editors use it for completion, hover
//! text and errors. It mirrors the shape check in `shape.rs`, except that it
//! refuses keys a step's kind does not take (the CLI ignores them) so typos
//! show. Cross-field and cross-step rules (`semantics.rs`) stay with
//! `whiphand validate`.

use serde_json::{Map, Value, json};

use super::WORKFLOW_FORMAT_VERSION;
use super::shape::{
    BUDGET_KEYS, CAPTURES, CONTEXT_DIFF_KEYS, CONTEXT_INPUTS, CONTEXT_KEYS, CONTEXT_TESTS,
    EFFORT_LEVELS, MANUAL_DEFAULTS, MCP_REMOTE_KEYS, MCP_REMOTE_KINDS, MCP_STDIO_KEYS,
    MCP_STEP_KEYS, MCP_WORKFLOW_KEYS, NAME_PATTERN, ON_FINDINGS, PLUGIN_KEYS, STEP_KINDS,
    STEP_MODES, WORKTREE_KEYS,
};
use crate::types::BuiltinTool;

/// Where the schema is published; its `$id`, and the URL a workflow file's
/// `yaml-language-server` comment names.
pub const WORKFLOW_SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/PlainBytes/whip-hand/main/schema/workflow.schema.json";

/// zod's integer range: `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// JS's `trim() !== ''`: at least one non-whitespace character.
const NON_BLANK: &str = r"\S";

fn names<T>(options: &[(&'static str, T)]) -> Vec<&'static str> {
    options.iter().map(|(name, _)| *name).collect()
}

fn described(mut v: Value, description: &str) -> Value {
    v.as_object_mut()
        .expect("a schema object")
        .insert("description".into(), description.into());
    v
}

/// A required text field: blank is "is required".
fn required_text(description: &str) -> Value {
    described(
        json!({ "type": "string", "minLength": 1, "pattern": NON_BLANK }),
        description,
    )
}

/// An optional text field: blank means absent.
fn optional_text(description: &str) -> Value {
    described(json!({ "type": "string" }), description)
}

fn boolean(description: &str) -> Value {
    described(json!({ "type": "boolean" }), description)
}

fn positive_int(description: &str) -> Value {
    described(
        json!({ "type": "integer", "exclusiveMinimum": 0, "maximum": MAX_SAFE_INTEGER }),
        description,
    )
}

fn positive_number(description: &str) -> Value {
    described(
        json!({ "type": "number", "exclusiveMinimum": 0 }),
        description,
    )
}

fn one_of_names(options: &[&str], description: &str) -> Value {
    described(json!({ "enum": options }), description)
}

/// A list of required text items.
fn text_list(description: &str) -> Value {
    described(
        json!({
            "type": "array",
            "items": { "type": "string", "minLength": 1, "pattern": NON_BLANK }
        }),
        description,
    )
}

/// A map of free-form string values.
fn string_map(description: &str) -> Value {
    described(
        json!({ "type": "object", "additionalProperties": { "type": "string" } }),
        description,
    )
}

/// A reference with hover text: draft-07 ignores a `$ref`'s siblings, so it
/// goes under `allOf`.
fn reference(definition: &str, description: &str) -> Value {
    described(
        json!({ "allOf": [{ "$ref": format!("#/definitions/{definition}") }] }),
        description,
    )
}

/// A closed object: exactly `properties`, with `required` among them.
fn closed(properties: Vec<(&str, Value)>, required: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("type".into(), "object".into());
    if !required.is_empty() {
        out.insert("required".into(), json!(required));
    }
    let props: Map<String, Value> = properties
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    out.insert("properties".into(), Value::Object(props));
    out.insert("additionalProperties".into(), false.into());
    out
}

/// A closed object whose keys must be exactly `keys`, in that order: the
/// validator's allowed-key list and the schema's properties are one list.
fn closed_keys(keys: &[&str], properties: Vec<(&str, Value)>, required: &[&str]) -> Value {
    assert_eq!(
        properties.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
        keys,
        "schema properties differ from the validator's allowed keys"
    );
    Value::Object(closed(properties, required))
}

/// `required: keys`, with each key also under `properties`, as ajv's strict
/// mode wants of a subschema that names keys.
fn has(keys: &[&str]) -> Value {
    let properties: Map<String, Value> = keys.iter().map(|k| (k.to_string(), json!({}))).collect();
    json!({ "required": keys, "properties": properties })
}

fn with(mut object: Value, key: &str, value: Value) -> Value {
    object
        .as_object_mut()
        .expect("a schema object")
        .insert(key.into(), value);
    object
}

fn allow_deny(keys: &[&str], extra: Vec<(&str, Value)>, description: &str) -> Value {
    let mut properties = extra;
    properties.push((
        "allow",
        text_list("Only these names are on; `[]` means none. Excludes `deny`."),
    ));
    properties.push((
        "deny",
        text_list("Every name but these is on. Excludes `allow`."),
    ));
    let object = closed_keys(keys, properties, &[]);
    let object = with(object, "not", has(&["allow", "deny"]));
    described(object, description)
}

fn mcp_server() -> Value {
    let remote = closed_keys(
        &MCP_REMOTE_KEYS,
        vec![
            (
                "type",
                one_of_names(&names(&MCP_REMOTE_KINDS), "The remote transport."),
            ),
            (
                "url",
                required_text("The server's URL; may hold `${NAME}` references."),
            ),
            (
                "headers",
                string_map("Request headers; values may hold `${NAME}` references."),
            ),
        ],
        &["type", "url"],
    );
    let stdio = closed_keys(
        &MCP_STDIO_KEYS,
        vec![
            ("command", required_text("The program to start.")),
            (
                "args",
                described(
                    json!({ "type": "array", "items": { "type": "string" } }),
                    "Its arguments; may hold `${NAME}` references.",
                ),
            ),
            (
                "env",
                string_map("Extra environment variables; values may hold `${NAME}` references."),
            ),
        ],
        &["command"],
    );
    json!({
        "description": "A server definition: stdio (`command`, `args`, `env`) or remote (`type`, `url`, `headers`). Either `type` or `url` selects the remote form.",
        "type": "object",
        "if": { "anyOf": [has(&["type"]), has(&["url"])] },
        "then": remote,
        "else": stdio,
    })
}

fn context() -> Value {
    let diff = json!({
        "description": "The working diff against HEAD, untracked files included: `true` (60 KB), `false` (default) or `{ max_kb }`.",
        "oneOf": [
            { "type": "boolean" },
            closed_keys(
                &CONTEXT_DIFF_KEYS,
                vec![("max_kb", positive_int("The diff's size cap, in KB."))],
                &["max_kb"],
            ),
        ],
    });
    let pack = closed_keys(
        &CONTEXT_KEYS,
        vec![
            (
                "inputs",
                one_of_names(
                    &names(&CONTEXT_INPUTS),
                    "`inline`: each input artifact's text (32 KB each); `paths` (default): their paths.",
                ),
            ),
            ("diff", diff),
            (
                "tests",
                one_of_names(
                    &names(&CONTEXT_TESTS),
                    "A command step's log among the inputs: `tail` (last 200 lines), `full` (32 KB), `none` (default).",
                ),
            ),
        ],
        &[],
    );
    json!({ "oneOf": [{ "const": "none" }, pack] })
}

fn worktree() -> Value {
    let object = closed_keys(
        &WORKTREE_KEYS,
        vec![
            (
                "base",
                described(
                    json!({ "type": "string", "minLength": 1 }),
                    "Git revision to branch from; default HEAD.",
                ),
            ),
            (
                "branch",
                described(
                    json!({ "type": "string", "minLength": 1 }),
                    "The new branch; default `whiphand/{{ run.slug }}`.",
                ),
            ),
            (
                "sync",
                boolean("Start from base's fetched upstream; default true."),
            ),
        ],
        &[],
    );
    json!({
        "description": "Run the whole workflow in a new git worktree on a new branch: `true` (all defaults), `false`, or `{ base, branch, sync }`.",
        "oneOf": [{ "type": "boolean" }, object],
    })
}

fn input_spec() -> Value {
    Value::Object(closed(
        vec![
            (
                "required",
                boolean("Whether a value must be given. Must always be written."),
            ),
            (
                "prompt",
                optional_text("The question shown when asking for the value."),
            ),
            ("default", optional_text("Value used when none is given.")),
            (
                "remember",
                boolean("Desktop only: prefill the field from the last run."),
            ),
            (
                "multiline",
                boolean("Desktop only: `false` shows a one-line box instead of a text area."),
            ),
        ],
        &["required"],
    ))
}

/// The `kind:` property of a kind's definition.
fn kind_property(kinds: &[&str]) -> Value {
    let kind = match kinds {
        [one] => json!({ "const": one }),
        _ => json!({ "enum": kinds }),
    };
    described(kind, "The step kind; absent means `agent`.")
}

/// The fields every leaf kind takes, after `kind`.
fn leaf_base(kinds: &[&str]) -> Vec<(&'static str, Value)> {
    vec![
        ("kind", kind_property(kinds)),
        (
            "id",
            required_text(
                "Unique across the whole file, nested steps included; it becomes a file name.",
            ),
        ),
        (
            "inputs",
            text_list(
                "Ids of earlier steps whose artifacts this step reads, or `attachments` / `stage`. A later step in an enclosing loop's body means its previous iteration.",
            ),
        ),
        (
            "verdict",
            boolean("`true`: the step reports PASS/FAIL instead of failing the run."),
        ),
        (
            "enabled",
            boolean("`false` parks the step: it never runs. Absent = enabled."),
        ),
    ]
}

fn timeout_ms(description: &str) -> Value {
    positive_int(description)
}

fn agent_step() -> Value {
    let mut properties = leaf_base(&["agent"]);
    properties.extend([
        (
            "actor",
            described(
                json!({ "type": "string", "pattern": NAME_PATTERN }),
                "A configured actor (`actors.<name>`) that supplies `runner`, `model` and `effort`.",
            ),
        ),
        (
            "runner",
            optional_text(
                "`claude`, `copilot` or `opencode`. Absent: the actor's, else `defaults.runner`.",
            ),
        ),
        (
            "model",
            optional_text(
                "Runner-specific model name. Absent: the actor's, else the runner default.",
            ),
        ),
        (
            "fallback_model",
            optional_text("Claude only: model used while `model` is busy or unavailable."),
        ),
        (
            "mode",
            one_of_names(
                &names(&STEP_MODES),
                "`interactive`: a live session with the human, then a headless harvest writes the artifact. `headless`: runs alone.",
            ),
        ),
        (
            "writes",
            boolean("`false`: file edits are denied except the step's own artifact. `true`: may edit the tree."),
        ),
        (
            "prompt",
            required_text("The task. Templated (`{{ inputs.* }}`, `{{ run.* }}`, `{{ loop.* }}`, `{{ stage.* }}`)."),
        ),
        ("output", required_text("Artifact file the agent writes, a relative path.")),
        (
            "allow_paths",
            text_list("Globs (templated) a `writes: true` step may change; any other change fails the step."),
        ),
        (
            "allow_commits",
            boolean("`true` lets the agent move HEAD (commit)."),
        ),
        (
            "effort",
            one_of_names(&names(&EFFORT_LEVELS), "The runner's reasoning effort."),
        ),
        (
            "harvest_timeout_ms",
            positive_int("An interactive step's harvest time limit. Default 300000."),
        ),
        (
            "timeout_ms",
            timeout_ms("Headless only: past it the runner is killed and the step fails."),
        ),
        (
            "max_budget_usd",
            positive_number("USD cap over all attempts of this step (retries, resumes)."),
        ),
        (
            "mcp",
            reference(
                "step_mcp",
                "`{ allow: [...] }` or `{ deny: [...] }`; replaces the workflow `mcp` policy for this step. No `servers` here.",
            ),
        ),
        (
            "plugins",
            reference(
                "plugins",
                "`{ allow: [...] }` or `{ deny: [...] }`; replaces the workflow `plugins` policy.",
            ),
        ),
        (
            "context",
            reference(
                "context",
                "`none` or `{ inputs, diff, tests }`; replaces the workflow `context` wholesale.",
            ),
        ),
        (
            "tools",
            described(
                json!({
                    "type": "array",
                    "items": { "enum": BuiltinTool::ALL.map(BuiltinTool::as_str) }
                }),
                "Built-in tools the runner offers, e.g. `[read, search, shell]`. Absent: runner defaults.",
            ),
        ),
    ]);
    let object = Value::Object(closed(
        properties,
        &["id", "mode", "writes", "prompt", "output"],
    ));
    // An interactive step refuses `timeout_ms` and a context pack's `diff` / `tests`.
    let object = with(
        object,
        "if",
        json!({ "properties": { "mode": { "const": "interactive" } }, "required": ["mode"] }),
    );
    let object = with(
        object,
        "then",
        json!({
            "not": has(&["timeout_ms"]),
            "properties": {
                "context": {
                    "not": {
                        "type": "object",
                        "anyOf": [has(&["diff"]), has(&["tests"])]
                    }
                }
            }
        }),
    );
    described(object, "Runs an LLM CLI.")
}

fn command_step() -> Value {
    let mut properties = leaf_base(&["command"]);
    properties.extend([
        (
            "run",
            required_text("One POSIX `/bin/sh` command line on every OS. `{{ x }}` becomes a shell variable reference: quote it."),
        ),
        (
            "shell",
            optional_text("Another shell, run with `-c`. `cmd`, `powershell` and `pwsh` are refused. Usually omit."),
        ),
        (
            "cwd",
            optional_text("Working directory (templated), relative to the run's execution tree."),
        ),
        (
            "env",
            string_map("Extra environment variables; values are templated."),
        ),
        (
            "timeout_ms",
            timeout_ms("On timeout the step fails the run. Default: none."),
        ),
        (
            "expect_exit",
            json!({
                "description": "Exit code or list of codes that count as success. Default `[0]`.",
                "oneOf": [
                    { "type": "integer", "minimum": -MAX_SAFE_INTEGER, "maximum": MAX_SAFE_INTEGER },
                    {
                        "type": "array",
                        "minItems": 1,
                        "items": { "type": "integer", "minimum": -MAX_SAFE_INTEGER, "maximum": MAX_SAFE_INTEGER }
                    }
                ]
            }),
        ),
        (
            "output",
            optional_text("File that receives the command's output and exit code."),
        ),
    ]);
    described(
        Value::Object(closed(properties, &["id", "run"])),
        "Runs a shell line.",
    )
}

fn gate_step() -> Value {
    let mut properties = leaf_base(&["manual", "approval"]);
    properties.extend([
        ("title", required_text("Templated.")),
        ("instructions", required_text("Templated.")),
        (
            "capture",
            one_of_names(
                &names(&CAPTURES),
                "`note`: free text, required to continue. `review`: overall and per-file comments, required to retry. Needs `output`.",
            ),
        ),
        (
            "show_diff",
            boolean("`true` shows the working tree's diff against HEAD."),
        ),
        (
            "default",
            one_of_names(
                &names(&MANUAL_DEFAULTS),
                "`continue` | `abort`: what `whiphand run --yes` answers. `ask`: only a human answers.",
            ),
        ),
        (
            "attest",
            text_list("Templated paths; on continue, each file's SHA-256 goes in `run.json`."),
        ),
        (
            "output",
            optional_text("File the answer (and captured text) is written to. Required with `capture`."),
        ),
    ]);
    described(
        Value::Object(closed(properties, &["id", "title", "instructions"])),
        "A human checkpoint: continue, retry (inside a loop) or abort.",
    )
}

fn body(description: &str) -> Value {
    described(
        json!({ "type": "array", "minItems": 1, "items": { "$ref": "#/definitions/step" } }),
        description,
    )
}

fn container_id() -> Value {
    required_text("Unique across the whole file, nested steps included; it becomes a file name.")
}

/// `on_exhausted:` takes ON_FINDINGS but `loop`, which `whiphand validate`
/// always refuses there (semantics.rs: "on_exhausted 'loop' is meaningless").
fn on_exhausted_names() -> Vec<&'static str> {
    names(&ON_FINDINGS)
        .into_iter()
        .filter(|name| *name != "loop")
        .collect()
}

fn loop_step() -> Value {
    let properties = vec![
        ("kind", kind_property(&["loop"])),
        ("id", container_id()),
        (
            "steps",
            body("Non-empty body; any kind but `stages`; loops may nest."),
        ),
        (
            "until",
            required_text(
                "Id of a direct body step (not a loop or stages) with `verdict: true`; when it passes the loop ends at once.",
            ),
        ),
        (
            "max_iterations",
            positive_int("Default: workspace `loop.max_iterations` (3)."),
        ),
        (
            "on_exhausted",
            one_of_names(
                &on_exhausted_names(),
                "`report` | `interactive`. Default: the resolved `on_findings`.",
            ),
        ),
        (
            "enabled",
            boolean("`false` parks the loop and its body. Absent = enabled."),
        ),
    ];
    described(
        Value::Object(closed(properties, &["id", "steps", "until"])),
        "Repeats its body until a step passes.",
    )
}

fn stages_step() -> Value {
    let properties = vec![
        ("kind", kind_property(&["stages"])),
        ("id", container_id()),
        (
            "items",
            required_text(
                "Glob (templated), re-evaluated before each stage; one stage per matching file.",
            ),
        ),
        ("steps", body("Non-empty body.")),
        (
            "max_retries",
            described(
                json!({ "type": "integer", "minimum": 0, "maximum": MAX_SAFE_INTEGER }),
                "Rejections allowed per stage. Default 2 (3 attempts).",
            ),
        ),
        (
            "replan",
            optional_text(
                "Earlier sibling `loop` id; a gate rejection goes back to it. Excludes `max_retries`.",
            ),
        ),
        (
            "enabled",
            boolean("`false` parks the step and its body. Absent = enabled."),
        ),
    ];
    described(
        Value::Object(closed(properties, &["id", "items", "steps"])),
        "Runs its body once per file matching a glob, one gated stage at a time.",
    )
}

/// The definition each `kind:` selects; `manual` and `approval` share one.
fn kind_definition(kind: &str) -> &'static str {
    match kind {
        "agent" => "agent_step",
        "command" => "command_step",
        "manual" | "approval" => "gate_step",
        "loop" => "loop_step",
        "stages" => "stages_step",
        _ => unreachable!("not a step kind: {kind}"),
    }
}

/// The `kind` dispatch: an `if`/`then`/`else` chain over the kinds, with
/// `agent` last since a step without `kind` is one.
fn step() -> Value {
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for kind in STEP_KINDS {
        if kind == "agent" {
            continue;
        }
        let definition = kind_definition(kind);
        match groups.iter_mut().find(|(d, _)| *d == definition) {
            Some((_, kinds)) => kinds.push(kind),
            None => groups.push((definition, vec![kind])),
        }
    }
    // `kind: agent` or no `kind`; an unknown kind gets only the `kind` enum's error.
    let mut chain = json!({
        "if": { "properties": { "kind": { "const": "agent" } } },
        "then": { "$ref": format!("#/definitions/{}", kind_definition("agent")) },
    });
    for (definition, kinds) in groups.into_iter().rev() {
        let kind = match kinds.as_slice() {
            [one] => json!({ "const": one }),
            _ => json!({ "enum": kinds }),
        };
        chain = json!({
            "if": { "properties": { "kind": kind }, "required": ["kind"] },
            "then": { "$ref": format!("#/definitions/{definition}") },
            "else": chain,
        });
    }
    let mut out = json!({
        "description": "A step. No `kind` means `agent`.",
        "type": "object",
        "properties": { "kind": one_of_names(&STEP_KINDS, "The step kind; absent means `agent`.") },
    });
    let object = out.as_object_mut().expect("a schema object");
    for (k, v) in chain.as_object().expect("a schema object") {
        object.insert(k.clone(), v.clone());
    }
    out
}

/// The workflow file's JSON Schema.
pub fn workflow_json_schema() -> Value {
    let root = vec![
        (
            "version",
            described(
                json!({ "type": "integer", "minimum": 1, "maximum": WORKFLOW_FORMAT_VERSION }),
                "Format version; absent = 1 (current). A newer one needs a newer Whiphand.",
            ),
        ),
        ("name", required_text("Shown in run lists.")),
        ("description", optional_text("One line of text.")),
        (
            "inputs",
            described(
                json!({
                    "type": "object",
                    "propertyNames": { "pattern": NAME_PATTERN },
                    "additionalProperties": { "$ref": "#/definitions/input" }
                }),
                "Values supplied at run start, by name (letters, digits, `-`, `_`). Use one as `{{ inputs.<name> }}`.",
            ),
        ),
        (
            "on_findings",
            one_of_names(
                &names(&ON_FINDINGS),
                "What a failing `verdict: true` step outside a loop does. Overrides the workspace's (default `report`).",
            ),
        ),
        ("worktree", worktree()),
        (
            "mcp",
            reference(
                "workflow_mcp",
                "Workflow-default MCP policy (`allow` or `deny`), plus server definitions.",
            ),
        ),
        (
            "plugins",
            reference(
                "plugins",
                "Workflow-default plugin policy (`allow` or `deny`).",
            ),
        ),
        (
            "context",
            reference("context", "Workflow-default context pack of agent steps."),
        ),
        (
            "budget",
            described(
                closed_keys(
                    &BUDGET_KEYS,
                    vec![(
                        "usd",
                        positive_number(
                            "A run whose recorded cost reaches it stops before its next agent spawn.",
                        ),
                    )],
                    &["usd"],
                ),
                "The run's cost limit.",
            ),
        ),
        ("steps", body("Non-empty list of steps.")),
    ];
    let workflow_mcp = allow_deny(
        &MCP_WORKFLOW_KEYS,
        vec![(
            "servers",
            described(
                json!({
                    "type": "object",
                    "propertyNames": { "pattern": NAME_PATTERN },
                    "additionalProperties": { "$ref": "#/definitions/mcp_server" }
                }),
                "Server name (letters, digits, `-`, `_`) → definition. A defined server is on only when a resolved `allow` names it.",
            ),
        )],
        "Which MCP servers agent steps may use: `allow` or `deny`, never both.",
    );
    let step_mcp = allow_deny(
        &MCP_STEP_KEYS,
        Vec::new(),
        "Which MCP servers this step may use: `allow` or `deny`, never both.",
    );
    let plugins = allow_deny(
        &PLUGIN_KEYS,
        Vec::new(),
        "Which plugins agent steps may use: `allow` or `deny`, never both.",
    );

    let mut schema = Map::new();
    schema.insert(
        "$schema".into(),
        "http://json-schema.org/draft-07/schema#".into(),
    );
    schema.insert("$id".into(), WORKFLOW_SCHEMA_URL.into());
    schema.insert("title".into(), "Whiphand workflow".into());
    schema.insert(
        "description".into(),
        "A Whiphand workflow file. `whiphand validate` checks what this schema cannot: references between steps, unique ids and placeholders.".into(),
    );
    for (k, v) in closed(root, &["name", "steps"]) {
        schema.insert(k, v);
    }
    let definitions: Map<String, Value> = [
        ("step", step()),
        ("agent_step", agent_step()),
        ("command_step", command_step()),
        ("gate_step", gate_step()),
        ("loop_step", loop_step()),
        ("stages_step", stages_step()),
        ("input", input_spec()),
        ("workflow_mcp", workflow_mcp),
        ("step_mcp", step_mcp),
        ("mcp_server", mcp_server()),
        ("plugins", plugins),
        ("context", context()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    schema.insert("definitions".into(), Value::Object(definitions));
    Value::Object(schema)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::super::{ROOT_KEYS, field_owner, owner_matches, shape};
    use super::*;
    use crate::raw::{Raw, parse_yaml};
    use crate::zod::{Ctx, PathSeg};

    fn schema_file() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("schema")
            .join("workflow.schema.json")
    }

    #[test]
    fn json_schema_file_is_current() {
        let text = serde_json::to_string_pretty(&workflow_json_schema()).unwrap() + "\n";
        let file = schema_file();
        if std::env::var_os("WHIPHAND_UPDATE_GOLDEN").is_some() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, text).unwrap();
            return;
        }
        let committed = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(
            committed == text,
            "schema/workflow.schema.json is stale — run: WHIPHAND_UPDATE_GOLDEN=1 cargo test -p whiphand-core json_schema"
        );
    }

    #[test]
    fn json_schema_id_is_the_published_url() {
        let schema = workflow_json_schema();
        assert_eq!(schema["$id"], WORKFLOW_SCHEMA_URL);
        assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
    }

    #[test]
    fn json_schema_root_keys_are_the_validators() {
        let schema = workflow_json_schema();
        let keys: Vec<&str> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ROOT_KEYS);
        assert_eq!(schema["additionalProperties"], false);
    }

    /// Each kind's properties in the schema, by kind.
    fn kind_properties(kind: &str) -> Vec<String> {
        let schema = workflow_json_schema();
        schema["definitions"][kind_definition(kind)]["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    /// Step fields `field_owner` leaves unowned: the ones every kind (`kind`,
    /// `id`, `enabled`) or every leaf kind (`inputs`, `verdict`) takes,
    /// `output` (agent, command and gates), and single-kind fields it does not
    /// list yet (`cwd`, `env`, `default`, `harvest_timeout_ms`), so a misplaced
    /// one is not reported. Kept exact: a new kind-specific field must be given
    /// an owner, and one given an owner must leave this list.
    const UNOWNED_STEP_FIELDS: [&str; 10] = [
        "kind",
        "id",
        "inputs",
        "verdict",
        "enabled",
        "output",
        "cwd",
        "env",
        "default",
        "harvest_timeout_ms",
    ];

    /// Both ways: every key the schema lists on a kind is owned by that kind
    /// or is a known unowned field, and every kind `field_owner` gives a key
    /// lists it.
    #[test]
    fn json_schema_kind_fields_agree_with_field_owner() {
        let all: BTreeSet<String> = STEP_KINDS.iter().flat_map(|k| kind_properties(k)).collect();
        for kind in STEP_KINDS {
            let props = kind_properties(kind);
            for key in &props {
                if let Some(owner) = field_owner(key) {
                    assert!(
                        owner_matches(owner, kind, key),
                        "the schema puts '{key}' on kind '{kind}', but field_owner gives it to '{owner}'"
                    );
                }
            }
            for key in &all {
                if let Some(owner) = field_owner(key)
                    && owner_matches(owner, kind, key)
                {
                    assert!(
                        props.contains(key),
                        "field_owner gives '{key}' to kind '{kind}', but the schema does not list it there"
                    );
                }
            }
        }
        let unowned: BTreeSet<&str> = all
            .iter()
            .map(String::as_str)
            .filter(|key| field_owner(key).is_none())
            .collect();
        assert_eq!(
            unowned,
            BTreeSet::from(UNOWNED_STEP_FIELDS),
            "step fields without a field_owner entry changed: give a new kind-specific field an owner"
        );
    }

    /// Every property the schema lists on a kind is one the validator reads:
    /// a value no field accepts draws an issue at that key.
    #[test]
    fn json_schema_kind_fields_are_read_by_the_validator() {
        let bad = parse_yaml("[[1]]").unwrap();
        for kind in STEP_KINDS {
            for key in kind_properties(kind) {
                if key == "kind" {
                    continue;
                }
                let mut raw = parse_yaml(&format!("kind: {kind}")).unwrap();
                if let Raw::Map(m) = &mut raw {
                    m.insert(key.clone(), bad.clone());
                }
                let mut cx = Ctx::new();
                let _ = shape::step(&mut cx, Some(&raw));
                assert!(
                    cx.issues
                        .iter()
                        .any(|i| i.path.first() == Some(&PathSeg::Key(key.clone()))),
                    "kind '{kind}': the validator does not read '{key}'"
                );
            }
        }
    }

    #[test]
    fn json_schema_enums_are_the_validators() {
        let schema = workflow_json_schema();
        let d = &schema["definitions"];
        assert_eq!(
            d["agent_step"]["properties"]["mode"]["enum"],
            json!(names(&STEP_MODES))
        );
        assert_eq!(
            d["agent_step"]["properties"]["tools"]["items"]["enum"],
            json!(["read", "search", "edit", "shell", "web", "task"])
        );
        assert_eq!(
            schema["properties"]["on_findings"]["enum"],
            json!(["report", "loop", "interactive"])
        );
        assert_eq!(d["step"]["properties"]["kind"]["enum"], json!(STEP_KINDS));
    }

    #[test]
    fn json_schema_on_exhausted_is_on_findings_without_loop() {
        let schema = workflow_json_schema();
        let want: Vec<&str> = ON_FINDINGS
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| *name != "loop")
            .collect();
        assert_eq!(want, ["report", "interactive"]);
        assert_eq!(
            schema["definitions"]["loop_step"]["properties"]["on_exhausted"]["enum"],
            json!(want)
        );
        // `whiphand validate` refuses `on_exhausted: loop`, as the schema does.
        let problems = crate::schema::parse_workflow(
            "name: w\nsteps:\n  - id: l\n    kind: loop\n    until: c\n    on_exhausted: loop\n    steps:\n      - { id: c, kind: command, run: x, verdict: true }\n",
        )
        .unwrap_err()
        .problems;
        assert!(
            problems.iter().any(|p| p.contains("on_exhausted 'loop'")),
            "{problems:?}"
        );
    }

    /// Workflows that between them reach every part of the validator: every
    /// step kind, and every form of `worktree`, `context`, `context.diff` and
    /// MCP server. The validator asks for a key whether or not it is set, so
    /// what matters is reaching each object, not setting each field.
    const MAXIMAL_DRAFTS: [&str; 3] = [
        r#"
version: 1
name: w
description: d
inputs:
  topic: { required: true, prompt: p, default: x, remember: true, multiline: false }
on_findings: report
worktree: { base: main, branch: b, sync: true }
mcp:
  servers:
    local: { command: c, args: [a], env: { K: v } }
    far: { type: http, url: "https://x", headers: { H: v } }
  allow: [local]
plugins: { deny: [p] }
context: { inputs: inline, diff: { max_kb: 10 }, tests: tail }
budget: { usd: 1 }
steps:
  - id: a
    inputs: [x]
    verdict: false
    enabled: true
    actor: reviewer
    runner: claude
    model: m
    fallback_model: f
    mode: headless
    writes: true
    prompt: p
    output: o.md
    allow_paths: [src]
    allow_commits: true
    effort: high
    harvest_timeout_ms: 1
    timeout_ms: 1
    max_budget_usd: 1
    mcp: { allow: [local] }
    plugins: { allow: [p] }
    context: { inputs: paths, diff: { max_kb: 5 }, tests: full }
    tools: [read]
  - { id: c, kind: command, run: x, shell: sh, cwd: d, env: { K: v }, timeout_ms: 1, expect_exit: [0], output: o }
  - { id: m, kind: manual, title: t, instructions: i, capture: note, show_diff: true, default: ask, attest: [f], output: o }
  - { id: ap, kind: approval, title: t, instructions: i }
  - id: l
    kind: loop
    until: c2
    max_iterations: 2
    on_exhausted: report
    enabled: true
    steps:
      - { id: c2, kind: command, run: x, verdict: true }
      - id: l2
        kind: loop
        until: c3
        steps:
          - { id: c3, kind: command, run: x, verdict: true }
  - id: s
    kind: stages
    items: "*.md"
    max_retries: 1
    replan: l
    enabled: true
    steps:
      - { id: g, kind: approval, title: t, instructions: i }
"#,
        r#"
name: w
worktree: true
context: none
steps:
  - { id: a, runner: claude, mode: headless, writes: false, prompt: p, output: o, context: { diff: true } }
"#,
        r#"
name: w
worktree: false
context: { diff: false }
steps:
  - { id: a, runner: claude, mode: interactive, writes: false, prompt: p, output: o, context: none }
"#,
    ];

    /// Paths below a step body belong to the steps there, checked on their own.
    fn outside_step_bodies(paths: BTreeSet<String>, root: &str) -> BTreeSet<String> {
        paths
            .into_iter()
            .filter(|p| !p.starts_with("steps[]"))
            .map(|p| format!("{root}: {p}"))
            .collect()
    }

    /// Every step object in a body, nested ones included.
    fn all_steps<'a>(steps: Option<&'a Raw>, out: &mut Vec<&'a Raw>) {
        let Some(Raw::Seq(items)) = steps else {
            return;
        };
        for step in items {
            out.push(step);
            all_steps(step.as_map().and_then(|m| m.get("steps")), out);
        }
    }

    /// The key paths the validator reads, as `<root>: <path>`, where root is
    /// `workflow` or a step kind and a step's paths are relative to it.
    fn validator_paths() -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for draft in MAXIMAL_DRAFTS {
            let raw = parse_yaml(draft).unwrap();
            let mut cx = Ctx::recording();
            let parsed = shape::workflow(&mut cx, Some(&raw));
            assert!(
                parsed.is_some() && cx.issues.is_empty(),
                "a draft has issues: {:?}",
                cx.issues
            );
            out.extend(outside_step_bodies(cx.seen.unwrap().paths, "workflow"));
            let mut steps = Vec::new();
            all_steps(raw.as_map().and_then(|m| m.get("steps")), &mut steps);
            for step in steps {
                let kind = step
                    .as_map()
                    .and_then(|m| m.get("kind"))
                    .and_then(Raw::as_str)
                    .unwrap_or("agent");
                let mut cx = Ctx::recording();
                let _ = shape::step(&mut cx, Some(step));
                assert!(cx.issues.is_empty(), "{:?}", cx.issues);
                out.extend(outside_step_bodies(cx.seen.unwrap().paths, kind));
            }
        }
        out
    }

    fn join(prefix: &str, key: &str) -> String {
        if prefix.is_empty() {
            key.to_string()
        } else {
            format!("{prefix}.{key}")
        }
    }

    /// Every property path under `node`, written as the recorder writes them;
    /// a `$ref` to `step` stops the walk, as each kind is walked on its own.
    fn walk(node: &Value, prefix: &str, definitions: &Value, out: &mut BTreeSet<String>) {
        let Some(object) = node.as_object() else {
            return;
        };
        if let Some(target) = object.get("$ref").and_then(Value::as_str) {
            let name = target
                .strip_prefix("#/definitions/")
                .expect("a local definition");
            if name != "step" {
                walk(&definitions[name], prefix, definitions, out);
            }
        }
        if let Some(properties) = object.get("properties").and_then(Value::as_object) {
            for (key, sub) in properties {
                let path = join(prefix, key);
                out.insert(path.clone());
                walk(sub, &path, definitions, out);
            }
        }
        if let Some(entry) = object.get("additionalProperties").filter(|v| v.is_object()) {
            let path = join(prefix, "<name>");
            out.insert(path.clone());
            walk(entry, &path, definitions, out);
        }
        if let Some(items) = object.get("items") {
            walk(items, &format!("{prefix}[]"), definitions, out);
        }
        for key in ["allOf", "anyOf", "oneOf"] {
            for sub in object
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                walk(sub, prefix, definitions, out);
            }
        }
        for key in ["if", "then", "else"] {
            if let Some(sub) = object.get(key) {
                walk(sub, prefix, definitions, out);
            }
        }
    }

    /// The schema's property paths, rooted as [`validator_paths`] roots them.
    /// A step's `kind` is left out: the validator dispatches on it without
    /// reading it as a field, and `json_schema_enums_are_the_validators` pins it.
    fn schema_paths() -> BTreeSet<String> {
        let schema = workflow_json_schema();
        let definitions = &schema["definitions"];
        let mut out = BTreeSet::new();
        let mut root = BTreeSet::new();
        walk(&schema, "", definitions, &mut root);
        out.extend(root.into_iter().map(|p| format!("workflow: {p}")));
        for kind in STEP_KINDS {
            let mut paths = BTreeSet::new();
            walk(
                &definitions[kind_definition(kind)],
                "",
                definitions,
                &mut paths,
            );
            paths.remove("kind");
            out.extend(paths.into_iter().map(|p| format!("{kind}: {p}")));
        }
        out
    }

    /// The schema declares exactly the keys the validator reads, per step kind,
    /// at every depth: inputs, MCP servers, context packs and the rest.
    #[test]
    fn json_schema_declares_exactly_the_keys_the_validator_reads() {
        let read = validator_paths();
        let declared = schema_paths();
        let undeclared: Vec<&String> = read.difference(&declared).collect();
        let unread: Vec<&String> = declared.difference(&read).collect();
        assert!(
            undeclared.is_empty() && unread.is_empty(),
            "the validator reads keys the schema lacks: {undeclared:?}\n\
             the schema declares keys no draft makes the validator read \
             (drop them, or extend MAXIMAL_DRAFTS): {unread:?}"
        );
    }

    #[test]
    fn the_key_recorder_is_off_by_default_and_changes_no_issue() {
        let raw = parse_yaml("name: ''\ninputs: { 'a b': {} }\nsteps: [{ kind: x }, { id: 1 }]\n")
            .unwrap();
        let mut plain = Ctx::new();
        let _ = shape::workflow(&mut plain, Some(&raw));
        assert!(plain.seen.is_none());
        let mut recording = Ctx::recording();
        let _ = shape::workflow(&mut recording, Some(&raw));
        assert!(!plain.issues.is_empty());
        assert_eq!(plain.issues, recording.issues);
    }
}
