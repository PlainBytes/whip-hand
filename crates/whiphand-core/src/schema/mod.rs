//! Workflow validation (`schema.ts`): misplaced fields on the raw document,
//! then shape, then cross-field semantics — each with the TS wording.

mod format;
mod json_schema;
mod semantics;
pub mod shape;

use std::sync::LazyLock;

use regex::Regex;

pub use format::{WorkflowFieldProblem, format_workflow_field_issues, format_workflow_issues};
pub use json_schema::{WORKFLOW_SCHEMA_URL, workflow_json_schema};
pub use semantics::{
    StepTreeLocation, is_forward_ref, locate_steps, unattended_problems,
    validate_workflow_semantics, validate_workflow_warnings,
};

use crate::raw::{Raw, parse_yaml};
use crate::types::Workflow;
use crate::zod::Ctx;

/// The newest workflow format this build reads: the highest `version:` a
/// workflow file may declare. A file without `version:` is version 1.
pub const WORKFLOW_FORMAT_VERSION: u32 = 1;

/// The one problem for a workflow written for a newer format than this build
/// reads, checked before anything else: such a file may use keys this build
/// does not know, and listing each of them would bury the actual fix.
pub(crate) fn newer_format_problem(raw: &Raw) -> Option<String> {
    let Some(Raw::Num(n)) = raw.get("version") else {
        return None;
    };
    // Only whole numbers in the safe-integer range; anything else is a shape error.
    if n.fract() != 0.0 || *n <= f64::from(WORKFLOW_FORMAT_VERSION) || *n > 9_007_199_254_740_991.0
    {
        return None;
    }
    Some(format!(
        "workflow: this file uses workflow format version {n}, but this Whiphand reads up to version {WORKFLOW_FORMAT_VERSION} — upgrade Whiphand to use it",
        n = *n as u64
    ))
}

/// A workflow that does not validate: every problem, one line each.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowError {
    pub problems: Vec<String>,
    /// Set when the text was not YAML at all; the problem text after the
    /// prefix is the parser's own and not a parity target.
    pub yaml: bool,
}

impl WorkflowError {
    pub fn new(problems: Vec<String>) -> Self {
        Self {
            problems,
            yaml: false,
        }
    }
}

impl std::fmt::Display for WorkflowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid workflow:\n  - {}", self.problems.join("\n  - "))
    }
}

impl std::error::Error for WorkflowError {}

/// Which kind owns each step field, for naming a field that sits on the wrong kind.
fn field_owner(key: &str) -> Option<&'static str> {
    Some(match key {
        "actor" | "runner" | "model" | "fallback_model" | "mode" | "writes" | "prompt"
        | "allow_paths" | "allow_commits" | "effort" | "mcp" | "plugins" | "context" | "tools"
        | "max_budget_usd" => "agent",
        "run" | "shell" | "expect_exit" | "timeout_ms" => "command",
        "title" | "instructions" | "capture" | "show_diff" | "attest" => "manual",
        "steps" | "until" | "max_iterations" | "on_exhausted" => "loop",
        "items" | "max_retries" | "replan" => "stages",
        _ => return None,
    })
}

fn owner_matches(owner: &str, kind: &str, key: &str) -> bool {
    // `steps:` is shared by `loop` and `stages`, `timeout_ms` by `command` and `agent`.
    if key == "steps" && (kind == "loop" || kind == "stages") {
        return true;
    }
    if key == "timeout_ms" && kind == "agent" {
        return true;
    }
    owner == kind || (owner == "manual" && kind == "approval")
}

fn check_misplaced_fields(raw: &Raw, problems: &mut Vec<String>) {
    let Some(obj) = raw.as_map() else { return };
    let declared = obj.get("kind").and_then(Raw::as_str);
    let kind = declared.unwrap_or("agent");
    let id = obj.get("id").and_then(Raw::as_str).unwrap_or("(unnamed)");
    for key in obj.keys() {
        let Some(owner) = field_owner(key) else {
            continue;
        };
        if owner_matches(owner, kind, key) {
            continue;
        }
        problems.push(match declared {
            None => format!(
                "step '{id}': has '{key}', which belongs to kind '{owner}' — add 'kind: {owner}'"
            ),
            Some(_) => format!(
                "step '{id}': kind '{kind}' has no '{key}' field (it belongs to kind '{owner}')"
            ),
        });
    }
    if let Some(children) = obj.get("steps").and_then(Raw::as_seq) {
        for child in children {
            check_misplaced_fields(child, problems);
        }
    }
}

pub(crate) const ROOT_KEYS: [&str; 11] = [
    "version",
    "name",
    "description",
    "inputs",
    "on_findings",
    "worktree",
    "mcp",
    "plugins",
    "context",
    "budget",
    "steps",
];

fn check_root_fields(raw: &Raw, problems: &mut Vec<String>) {
    let Some(obj) = raw.as_map() else { return };
    for key in obj.keys() {
        if !ROOT_KEYS.contains(&key) {
            problems.push(format!(
                "workflow: '{key}' belongs on a step, not on the workflow"
            ));
        }
    }
}

static REF_PROBLEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^step '([^']+)' (references[^\n\r\x{2028}\x{2029}]*)$").unwrap());
static UNTIL_PROBLEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^loop '([^']+)': (until[^\n\r\x{2028}\x{2029}]*)$").unwrap());
static CAPTURE_PROBLEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^step '([^']+)': (capture[^\n\r\x{2028}\x{2029}]*)$").unwrap());
static NAMED_PROBLEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:step|loop) '([^']+)':").unwrap());

/// The semantic problem shapes an editor field can point at.
fn classify_semantic_problem(problem: &str) -> WorkflowFieldProblem {
    let addressed = |caps: regex::Captures, field: &str| WorkflowFieldProblem {
        step_id: Some(caps[1].to_string()),
        field: Some(field.to_string()),
        phrase: caps[2].to_string(),
        message: problem.to_string(),
    };
    if let Some(caps) = REF_PROBLEM.captures(problem) {
        return addressed(caps, "inputs");
    }
    if let Some(caps) = UNTIL_PROBLEM.captures(problem) {
        return addressed(caps, "until");
    }
    if let Some(caps) = CAPTURE_PROBLEM.captures(problem) {
        return addressed(caps, "output");
    }
    if let Some(caps) = NAMED_PROBLEM.captures(problem) {
        return WorkflowFieldProblem {
            step_id: Some(caps[1].to_string()),
            ..WorkflowFieldProblem::plain(problem)
        };
    }
    WorkflowFieldProblem::plain(problem)
}

/// The result of validating a draft: `workflow` is set whenever the shape
/// check passed, even if semantics then added problems.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftValidation {
    pub workflow: Option<Workflow>,
    pub problems: Vec<String>,
    pub field_problems: Vec<WorkflowFieldProblem>,
}

/// One-stop validation for a workflow draft, however it was produced.
pub fn validate_workflow_draft(raw: &Raw) -> DraftValidation {
    if let Some(problem) = newer_format_problem(raw) {
        return DraftValidation {
            workflow: None,
            field_problems: vec![WorkflowFieldProblem::plain(&problem)],
            problems: vec![problem],
        };
    }
    let mut misplaced = Vec::new();
    check_root_fields(raw, &mut misplaced);
    if let Some(steps) = raw.get("steps").and_then(Raw::as_seq) {
        for step in steps {
            check_misplaced_fields(step, &mut misplaced);
        }
    }
    if !misplaced.is_empty() {
        let field_problems = misplaced
            .iter()
            .map(|m| WorkflowFieldProblem::plain(m))
            .collect();
        return DraftValidation {
            workflow: None,
            problems: misplaced,
            field_problems,
        };
    }

    let mut cx = Ctx::new();
    let parsed = shape::workflow(&mut cx, Some(raw));
    if !cx.issues.is_empty() {
        let field_problems = format_workflow_field_issues(raw, &cx.issues);
        let problems = field_problems.iter().map(|p| p.message.clone()).collect();
        return DraftValidation {
            workflow: None,
            problems,
            field_problems,
        };
    }
    let workflow = parsed.expect("no issues means the shape parsed");
    let problems = validate_workflow_semantics(&workflow);
    let field_problems = problems
        .iter()
        .map(|p| classify_semantic_problem(p))
        .collect();
    DraftValidation {
        workflow: Some(workflow),
        problems,
        field_problems,
    }
}

fn yaml_error(e: impl std::fmt::Display) -> WorkflowError {
    WorkflowError {
        problems: vec![format!("YAML parse error: {e}")],
        yaml: true,
    }
}

/// What `whiphand validate` reports for a workflow file's text: the problems
/// `validate_workflow_draft` finds (the same strings the agent's
/// `validateWorkflow` answers with), or the YAML parse error; and, for a
/// workflow whose shape parsed, its warnings. Machine-dependent checks
/// (runners, shell, frontend) are not here: they belong to a run.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowCheck {
    /// The workflow's `name:`, when its shape parsed.
    pub name: Option<String>,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

/// Checks a workflow file's text without running it.
pub fn check_workflow_text(yaml_text: &str) -> WorkflowCheck {
    let raw = match parse_yaml(yaml_text) {
        Ok(raw) => raw,
        Err(e) => {
            return WorkflowCheck {
                name: None,
                problems: yaml_error(e).problems,
                warnings: Vec::new(),
            };
        }
    };
    let result = validate_workflow_draft(&raw);
    let warnings = result
        .workflow
        .as_ref()
        .map(validate_workflow_warnings)
        .unwrap_or_default();
    WorkflowCheck {
        name: result.workflow.map(|w| w.name),
        problems: result.problems,
        warnings,
    }
}

/// Parses and validates a workflow file's text.
pub fn parse_workflow(yaml_text: &str) -> Result<Workflow, WorkflowError> {
    let raw = parse_yaml(yaml_text).map_err(yaml_error)?;
    let result = validate_workflow_draft(&raw);
    if !result.problems.is_empty() {
        return Err(WorkflowError::new(result.problems));
    }
    Ok(result.workflow.expect("no problems means a workflow"))
}

#[cfg(test)]
mod worktree_tests {
    use super::*;
    use crate::types::WorktreeSetting;

    fn doc(worktree: &str) -> String {
        format!(
            "name: w\ninputs:\n  base:\n    required: false\nworktree: {worktree}\nsteps:\n  - id: a\n    kind: command\n    run: echo a\n"
        )
    }

    fn problems(worktree: &str) -> Vec<String> {
        parse_workflow(&doc(worktree)).unwrap_err().problems
    }

    fn enabled(base: Option<&str>, branch: Option<&str>) -> Option<WorktreeSetting> {
        Some(WorktreeSetting::Enabled {
            base: base.map(Into::into),
            branch: branch.map(Into::into),
            sync: None,
        })
    }

    #[test]
    fn every_accepted_shape_parses() {
        let parse = |w: &str| parse_workflow(&doc(w)).unwrap().worktree;
        assert_eq!(parse("true"), enabled(None, None));
        assert_eq!(parse("false"), Some(WorktreeSetting::Disabled));
        assert_eq!(parse("{}"), enabled(None, None));
        assert_eq!(
            parse("{ sync: false }"),
            Some(WorktreeSetting::Enabled {
                base: None,
                branch: None,
                sync: Some(false),
            })
        );
        assert_eq!(
            parse("{ base: x, branch: y }"),
            enabled(Some("x"), Some("y"))
        );
        assert_eq!(
            parse("{ base: '{{ inputs.base }}', branch: 'f/{{ run.slug }}' }"),
            enabled(Some("{{ inputs.base }}"), Some("f/{{ run.slug }}"))
        );
        let absent = "name: w\nsteps:\n  - id: a\n    kind: command\n    run: echo a\n";
        assert_eq!(parse_workflow(absent).unwrap().worktree, None);
    }

    #[test]
    fn malformed_values_name_the_key() {
        for bad in [
            "3",
            "{ foo: 1 }",
            "{ base: '' }",
            "'yes'",
            "{ branch: 4 }",
            "{ sync: 'no' }",
        ] {
            let found = problems(bad);
            assert!(
                found.iter().all(|p| p.starts_with("workflow: worktree")),
                "{bad}: {found:?}"
            );
            assert!(!found.is_empty(), "{bad}");
        }
        assert!(
            problems("{ sync: 'no' }")[0].starts_with("workflow: worktree: sync "),
            "{:?}",
            problems("{ sync: 'no' }")
        );
        assert_eq!(
            problems("{ foo: 1 }"),
            vec!["workflow: worktree: unknown key 'foo' (allowed: base, branch, sync)"]
        );
    }

    #[test]
    fn placeholders_unavailable_before_step_one_are_refused() {
        assert_eq!(
            problems("{ branch: 'x-{{ loop.iteration }}' }"),
            vec![
                "workflow: worktree.branch uses '{{ loop.iteration }}', which is not available before the first step"
            ]
        );
        assert_eq!(
            problems("{ branch: '{{ run.dir }}' }"),
            vec![
                "workflow: worktree.branch uses '{{ run.dir }}', which is not available before the first step"
            ]
        );
        assert_eq!(
            problems("{ base: '{{ stage.id }}' }"),
            vec![
                "workflow: worktree.base uses '{{ stage.id }}', which is not available before the first step"
            ]
        );
        assert_eq!(problems("{ base: '{{ run.nope }}' }").len(), 1);
        assert_eq!(
            problems("{ branch: '{{ inputs.undeclared }}' }"),
            vec![
                "workflow: worktree.branch uses '{{ inputs.undeclared }}', which the workflow does not declare under inputs"
            ]
        );
        for ok in [
            "{ branch: 'f/{{ run.slug }}' }",
            "{ base: '{{ inputs.base }}' }",
        ] {
            assert!(parse_workflow(&doc(ok)).is_ok(), "{ok}");
        }
    }

    #[test]
    fn the_root_key_is_not_misplaced() {
        assert!(
            !problems("3")
                .iter()
                .any(|p| p.contains("belongs on a step"))
        );
    }
}

#[cfg(test)]
mod restriction_tests {
    use super::*;
    use crate::types::{McpRemoteKind, McpServerDef, Restriction, Step};

    const STEP: &str = "  - id: a\n    kind: command\n    run: echo a\n";

    fn wf(head: &str) -> String {
        format!("name: w\n{head}steps:\n{STEP}")
    }

    fn agent_wf(head: &str, step_extra: &str) -> String {
        format!(
            "name: w\n{head}steps:\n  - id: a\n    runner: claude\n    mode: headless\n    writes: false\n    prompt: p\n    output: o\n{step_extra}"
        )
    }

    fn problems(doc: &str) -> Vec<String> {
        parse_workflow(doc).unwrap_err().problems
    }

    #[test]
    fn every_new_field_parses() {
        let doc = agent_wf(
            "mcp:\n  servers:\n    docs: { type: http, url: 'https://example.test/mcp', headers: { A: b } }\n    pw: { command: npx, args: ['@playwright/mcp@1.2.3'], env: { K: v } }\n    bare: { command: tool }\n  allow: [github]\nplugins:\n  deny: [superpowers]\n",
            "    mcp: { allow: [docs, pw] }\n    plugins: { allow: [] }\n",
        );
        let w = parse_workflow(&doc).unwrap();
        let mcp = w.mcp.unwrap();
        assert_eq!(
            mcp.restriction,
            Some(Restriction::Allow(vec!["github".into()]))
        );
        let servers = mcp.servers.unwrap();
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["docs", "pw", "bare"]);
        assert!(matches!(
            servers.get("docs"),
            Some(McpServerDef::Remote {
                kind: McpRemoteKind::Http,
                headers: Some(_),
                ..
            })
        ));
        assert!(matches!(
            servers.get("pw"),
            Some(McpServerDef::Stdio { args: Some(a), env: Some(_), .. }) if a == &["@playwright/mcp@1.2.3"]
        ));
        assert!(matches!(
            servers.get("bare"),
            Some(McpServerDef::Stdio {
                args: None,
                env: None,
                ..
            })
        ));
        assert_eq!(
            w.plugins.unwrap().restriction,
            Some(Restriction::Deny(vec!["superpowers".into()]))
        );
        let Step::Agent(a) = &w.steps[0] else {
            panic!()
        };
        let step_mcp = a.mcp.as_ref().unwrap();
        assert_eq!(step_mcp.servers, None);
        assert_eq!(
            step_mcp.restriction,
            Some(Restriction::Allow(vec!["docs".into(), "pw".into()]))
        );
        // `allow: []` is an empty allowlist, not an absent one.
        assert_eq!(
            a.plugins.as_ref().unwrap().restriction,
            Some(Restriction::Allow(vec![]))
        );
    }

    #[test]
    fn empty_deny_and_bare_blocks_parse() {
        let w = parse_workflow(&wf("mcp: { deny: [] }\nplugins: {}\n")).unwrap();
        assert_eq!(w.mcp.unwrap().restriction, Some(Restriction::Deny(vec![])));
        assert_eq!(w.plugins.unwrap().restriction, None);
    }

    #[test]
    fn absent_fields_stay_absent() {
        let w = parse_workflow(&wf("")).unwrap();
        assert!(w.mcp.is_none() && w.plugins.is_none());
    }

    #[test]
    fn allow_with_deny_is_one_problem_at_the_block() {
        assert_eq!(
            problems(&wf("mcp: { allow: [a], deny: [b] }\n")),
            vec!["workflow: mcp can't have both allow and deny"]
        );
        assert_eq!(
            problems(&wf("plugins: { allow: [a], deny: [b] }\n")),
            vec!["workflow: plugins can't have both allow and deny"]
        );
        let doc = agent_wf("", "    mcp: { allow: [a], deny: [b] }\n");
        assert_eq!(
            problems(&doc),
            vec!["step 'a': mcp can't have both allow and deny"]
        );
        let doc = agent_wf("", "    plugins: { allow: [a], deny: [b] }\n");
        assert_eq!(
            problems(&doc),
            vec!["step 'a': plugins can't have both allow and deny"]
        );
    }

    #[test]
    fn issues_carry_the_raw_paths() {
        use crate::zod::{Ctx, PathSeg};
        let paths = |doc: &str| {
            let raw = crate::raw::parse_yaml(doc).unwrap();
            let mut cx = Ctx::new();
            let _ = shape::workflow(&mut cx, Some(&raw));
            cx.issues
                .iter()
                .map(|i| {
                    i.path
                        .iter()
                        .map(PathSeg::display)
                        .collect::<Vec<_>>()
                        .join(".")
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&wf("mcp: { allow: [a], deny: [b] }\n")), ["mcp"]);
        assert_eq!(
            paths(&agent_wf("", "    mcp: { allow: [a], deny: [b] }\n")),
            ["steps.0.mcp"]
        );
        assert_eq!(
            paths(&agent_wf("", "    plugins: { allow: [a], deny: [b] }\n")),
            ["steps.0.plugins"]
        );
    }

    #[test]
    fn blank_names_are_refused() {
        let found = problems(&wf("mcp: { allow: ['', b] }\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("mcp.allow.0"), "{found:?}");
        assert_eq!(problems(&wf("plugins: { deny: ['  '] }\n")).len(), 1);
    }

    #[test]
    fn servers_on_a_step_are_refused() {
        let doc = agent_wf("", "    mcp:\n      servers:\n        x: { command: c }\n");
        let found = problems(&doc);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("step 'a': mcp.servers"), "{found:?}");
        assert!(found[0].contains("workflow level"), "{found:?}");
    }

    #[test]
    fn unknown_keys_name_the_allowed_ones() {
        let found = problems(&wf("mcp:\n  servers:\n    x: { command: c, cwd: /tmp }\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("unknown key 'cwd' (allowed: command, args, env)"),
            "{found:?}"
        );
        let found = problems(&wf(
            "mcp:\n  servers:\n    x: { type: sse, url: u, command: c }\n",
        ));
        assert!(
            found[0].contains("unknown key 'command' (allowed: type, url, headers)"),
            "{found:?}"
        );
        let found = problems(&wf("plugins: { nope: 1 }\n"));
        assert!(
            found[0].contains("unknown key 'nope' (allowed: allow, deny)"),
            "{found:?}"
        );
        let found = problems(&wf("mcp: { nope: 1 }\n"));
        assert!(
            found[0].contains("(allowed: servers, allow, deny)"),
            "{found:?}"
        );
    }

    #[test]
    fn server_definitions_need_their_required_field() {
        let found = problems(&wf("mcp:\n  servers:\n    x: { args: [a] }\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("mcp.servers.x.command"), "{found:?}");
        let found = problems(&wf("mcp:\n  servers:\n    x: { type: http }\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("mcp.servers.x.url"), "{found:?}");
        let found = problems(&wf("mcp:\n  servers:\n    x: { url: u }\n"));
        assert!(
            found.iter().any(|p| p.contains("mcp.servers.x.type")),
            "{found:?}"
        );
        let found = problems(&wf("mcp:\n  servers:\n    x: { type: ws, url: u }\n"));
        assert!(
            found.iter().any(|p| p.contains("mcp.servers.x.type")),
            "{found:?}"
        );
        assert_eq!(problems(&wf("mcp:\n  servers:\n    x: 3\n")).len(), 1);
    }

    #[test]
    fn server_names_follow_the_input_name_rule() {
        let found = problems(&wf("mcp:\n  servers:\n    'bad name': { command: c }\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("letters, digits"), "{found:?}");
    }

    #[test]
    fn actor_takes_any_well_formed_name_and_only_on_agent_steps() {
        let step = |keys: &str| {
            check_workflow_text(&format!(
                "name: w\nsteps:\n  - {{ id: a, {keys} mode: headless, writes: false, prompt: p, output: o }}\n"
            ))
            .problems
        };
        assert_eq!(step("actor: nobody-defines_This1,"), Vec::<String>::new());
        assert_eq!(
            step("actor: 'two words',"),
            ["step 'a': Actor must use letters, digits, '-' or '_'"]
        );
        let misplaced = check_workflow_text(
            "name: w\nsteps:\n  - { id: c, kind: command, run: x, actor: reviewer }\n",
        )
        .problems;
        assert_eq!(
            misplaced,
            ["step 'c': kind 'command' has no 'actor' field (it belongs to kind 'agent')"]
        );
    }

    #[test]
    fn root_and_misplaced_keys() {
        let found = problems(
            "name: w\nsteps:\n  - id: a\n    kind: command\n    run: x\n    mcp: { allow: [] }\n",
        );
        assert!(
            found
                .iter()
                .any(|p| p.contains("kind 'command' has no 'mcp'")),
            "{found:?}"
        );
    }
}

#[cfg(test)]
mod check_tests {
    use super::*;

    #[test]
    fn a_valid_workflow_names_itself_and_has_no_problems() {
        let check =
            check_workflow_text("name: x\nsteps:\n  - id: a\n    kind: command\n    run: echo a\n");
        assert_eq!(check.name.as_deref(), Some("x"));
        assert!(check.problems.is_empty(), "{:?}", check.problems);
    }

    #[test]
    fn a_yaml_syntax_error_is_a_problem_not_a_panic() {
        let check = check_workflow_text("name: [unclosed\n");
        assert_eq!(check.name, None);
        assert_eq!(check.problems.len(), 1);
        assert!(check.problems[0].starts_with("YAML parse error: "));
    }

    #[test]
    fn problems_are_the_draft_validations_own_strings() {
        let text = "name: x\nsteps:\n  - id: a\n    kind: command\n    run: echo a\n  - id: a\n    kind: command\n    run: echo b\n";
        let check = check_workflow_text(text);
        let draft = validate_workflow_draft(&parse_yaml(text).unwrap());
        assert_eq!(check.problems, draft.problems);
        assert!(!check.problems.is_empty());
    }

    #[test]
    fn warnings_come_with_a_workflow_that_parsed() {
        let check = check_workflow_text(
            "name: x\nsteps:\n  - id: sign\n    kind: approval\n    title: \"Ship it?\"\n    instructions: \"Look.\"\n    capture: review\n    output: feedback.md\n",
        );
        assert!(check.problems.is_empty(), "{:?}", check.problems);
        assert!(
            check.warnings.iter().any(|w| w.contains("outside a loop")),
            "{:?}",
            check.warnings
        );
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;
    use crate::types::{
        AgentStep, ContextDiff, ContextInputs, ContextSetting, ContextTests, EffectiveContext,
        Step, effective_context,
    };

    fn doc(head: &str, mode: &str, step_extra: &str) -> String {
        format!(
            "name: w\n{head}steps:\n  - id: a\n    runner: claude\n    mode: {mode}\n    writes: false\n    prompt: p\n    output: o\n{step_extra}"
        )
    }

    fn headless(head: &str, step_extra: &str) -> String {
        doc(head, "headless", step_extra)
    }

    fn problems(text: &str) -> Vec<String> {
        parse_workflow(text).unwrap_err().problems
    }

    fn agent(w: &Workflow) -> &AgentStep {
        let Step::Agent(a) = &w.steps[0] else {
            panic!("not an agent step")
        };
        a
    }

    fn pack(
        inputs: Option<ContextInputs>,
        diff: Option<ContextDiff>,
        tests: Option<ContextTests>,
    ) -> Option<ContextSetting> {
        Some(ContextSetting::Pack {
            inputs,
            diff,
            tests,
        })
    }

    #[test]
    fn every_accepted_shape_parses() {
        let workflow_level = |c: &str| {
            parse_workflow(&headless(&format!("context: {c}\n"), ""))
                .unwrap()
                .context
        };
        let step_level = |c: &str| {
            agent(&parse_workflow(&headless("", &format!("    context: {c}\n"))).unwrap())
                .context
                .clone()
        };
        for parse in [&workflow_level as &dyn Fn(&str) -> _, &step_level] {
            assert_eq!(parse("none"), Some(ContextSetting::None));
            assert_eq!(parse("{}"), pack(None, None, None));
            assert_eq!(
                parse("{ inputs: inline, diff: true, tests: tail }"),
                pack(
                    Some(ContextInputs::Inline),
                    Some(ContextDiff::On { max_kb: None }),
                    Some(ContextTests::Tail)
                )
            );
            assert_eq!(
                parse("{ inputs: paths, diff: false, tests: none }"),
                pack(
                    Some(ContextInputs::Paths),
                    Some(ContextDiff::Off),
                    Some(ContextTests::None)
                )
            );
            assert_eq!(
                parse("{ diff: { max_kb: 64 }, tests: full }"),
                pack(
                    None,
                    Some(ContextDiff::On { max_kb: Some(64) }),
                    Some(ContextTests::Full)
                )
            );
        }
    }

    #[test]
    fn absent_stays_absent() {
        let w = parse_workflow(&headless("", "")).unwrap();
        assert_eq!(w.context, None);
        assert_eq!(agent(&w).context, None);
        assert_eq!(effective_context(&w, agent(&w)), None);
    }

    #[test]
    fn bad_values_are_refused_at_their_key() {
        assert_eq!(
            problems(&headless("context: { inputs: inline, nope: 1 }\n", "")),
            vec!["workflow: context has unknown key 'nope' (allowed: inputs, diff, tests)"]
        );
        assert_eq!(
            problems(&headless("", "    context: { diff: { max_kb: 0 } }\n")),
            vec!["step 'a': context.diff.max_kb must be greater than 0"]
        );
        assert_eq!(
            problems(&headless("context: { diff: { max_kb: -4 } }\n", "")),
            vec!["workflow: context.diff.max_kb must be greater than 0"]
        );
        assert_eq!(
            problems(&headless(
                "",
                "    context: { diff: { max_kb: 8, x: 1 } }\n"
            )),
            vec!["step 'a': context.diff has unknown key 'x' (allowed: max_kb)"]
        );
        assert_eq!(
            problems(&headless("", "    context: { diff: {} }\n")),
            vec!["step 'a': context.diff.max_kb is required"]
        );
        for bad in [
            "{ inputs: all }",
            "{ tests: head }",
            "{ diff: 'yes' }",
            "{ diff: { max_kb: 1.5 } }",
            "all",
            "true",
            "[inline]",
        ] {
            let found = problems(&headless("", &format!("    context: {bad}\n")));
            assert_eq!(found.len(), 1, "{bad}: {found:?}");
            assert!(
                found[0].starts_with("step 'a': context"),
                "{bad}: {found:?}"
            );
        }
    }

    #[test]
    fn diff_and_tests_are_refused_on_an_interactive_step() {
        let interactive =
            |c: &str| problems(&doc("", "interactive", &format!("    context: {c}\n")));
        let message = |key: &str| {
            format!(
                "step 'a': context.{key} can't be set on an interactive step (only inputs applies there)"
            )
        };
        assert_eq!(interactive("{ diff: true }"), vec![message("diff")]);
        assert_eq!(interactive("{ tests: none }"), vec![message("tests")]);
        assert_eq!(
            interactive("{ inputs: inline, diff: false, tests: tail }"),
            vec![message("diff"), message("tests")]
        );
        for ok in ["none", "{ inputs: inline }", "{}"] {
            let text = doc("", "interactive", &format!("    context: {ok}\n"));
            assert!(parse_workflow(&text).is_ok(), "{ok}");
        }
        // A workflow default naming them is fine: an interactive step drops them.
        let text = doc("context: { diff: true, tests: tail }\n", "interactive", "");
        assert!(parse_workflow(&text).is_ok());
    }

    #[test]
    fn only_agent_steps_take_context() {
        let found = problems(
            "name: w\nsteps:\n  - id: c\n    kind: command\n    run: x\n    context: none\n",
        );
        assert_eq!(
            found,
            vec!["step 'c': kind 'command' has no 'context' field (it belongs to kind 'agent')"]
        );
        let found = problems(
            "name: w\nsteps:\n  - id: g\n    kind: approval\n    title: t\n    instructions: i\n    context: none\n",
        );
        assert_eq!(
            found,
            vec!["step 'g': kind 'approval' has no 'context' field (it belongs to kind 'agent')"]
        );
        let found = problems(
            "name: w\nsteps:\n  - id: l\n    kind: loop\n    until: c\n    context: none\n    steps:\n      - id: c\n        kind: command\n        run: x\n        verdict: true\n",
        );
        assert_eq!(
            found,
            vec!["step 'l': kind 'loop' has no 'context' field (it belongs to kind 'agent')"]
        );
        let found = problems(
            "name: w\nsteps:\n  - id: s\n    kind: stages\n    items: '*.md'\n    context: none\n    steps:\n      - id: c\n        kind: command\n        run: x\n",
        );
        assert_eq!(
            found,
            vec!["step 's': kind 'stages' has no 'context' field (it belongs to kind 'agent')"]
        );
    }

    #[test]
    fn effective_context_honours_replace_semantics() {
        let effective = |head: &str, mode: &str, step_extra: &str| {
            let w = parse_workflow(&doc(head, mode, step_extra)).unwrap();
            effective_context(&w, agent(&w))
        };
        let full = Some(EffectiveContext {
            inputs: ContextInputs::Inline,
            diff: ContextDiff::On { max_kb: None },
            tests: ContextTests::Tail,
        });
        let default = "context: { inputs: inline, diff: true, tests: tail }\n";
        // The workflow default applies to a step without its own.
        assert_eq!(effective(default, "headless", ""), full);
        // A step's mapping replaces it wholesale: unnamed keys fall back to their defaults.
        assert_eq!(
            effective(
                default,
                "headless",
                "    context: { diff: { max_kb: 64 } }\n"
            ),
            Some(EffectiveContext {
                inputs: ContextInputs::Paths,
                diff: ContextDiff::On { max_kb: Some(64) },
                tests: ContextTests::None,
            })
        );
        // `none` turns the default off.
        assert_eq!(effective(default, "headless", "    context: none\n"), None);
        // A step can turn a pack on with no workflow default.
        assert_eq!(
            effective("", "headless", "    context: { inputs: inline }\n"),
            Some(EffectiveContext {
                inputs: ContextInputs::Inline,
                diff: ContextDiff::Off,
                tests: ContextTests::None,
            })
        );
        // Every key at its default packs nothing: today's prompt.
        assert_eq!(effective("context: {}\n", "headless", ""), None);
        assert_eq!(
            effective(
                "context: { inputs: paths, diff: false, tests: none }\n",
                "headless",
                ""
            ),
            None
        );
        // An interactive step takes only `inputs` from the workflow default.
        assert_eq!(
            effective(default, "interactive", ""),
            Some(EffectiveContext {
                inputs: ContextInputs::Inline,
                diff: ContextDiff::Off,
                tests: ContextTests::None,
            })
        );
        assert_eq!(
            effective("context: { diff: true }\n", "interactive", ""),
            None
        );
    }

    #[test]
    fn context_round_trips_through_the_snapshot_object() {
        use crate::engine::workflow_js::workflow_to_js;
        use crate::yaml_emit::stringify_yaml;
        let text = headless(
            "context:\n  inputs: inline\n  diff:\n    max_kb: 64\n  tests: tail\n",
            "    context: none\n",
        );
        let w = parse_workflow(&text).unwrap();
        let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
        assert_eq!(again, w);
        let text = headless("", "    context: { diff: true, inputs: paths }\n");
        let w = parse_workflow(&text).unwrap();
        let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
        assert_eq!(again, w);
    }
}

#[cfg(test)]
mod tools_tests {
    use super::*;
    use crate::types::{AgentStep, BuiltinTool, Step};

    fn doc(step_extra: &str) -> String {
        format!(
            "name: w\nsteps:\n  - id: a\n    runner: claude\n    mode: headless\n    writes: false\n    prompt: p\n    output: o\n{step_extra}"
        )
    }

    fn agent(w: &Workflow) -> &AgentStep {
        let Step::Agent(a) = &w.steps[0] else {
            panic!("not an agent step")
        };
        a
    }

    fn tools(extra: &str) -> Option<Vec<BuiltinTool>> {
        agent(&parse_workflow(&doc(extra)).unwrap()).tools.clone()
    }

    fn problems(text: &str) -> Vec<String> {
        parse_workflow(text).unwrap_err().problems
    }

    #[test]
    fn every_name_parses_in_the_order_written() {
        assert_eq!(tools(""), None);
        assert_eq!(tools("    tools: []\n"), Some(vec![]));
        assert_eq!(
            tools("    tools: [shell, read, search, edit, web, task]\n"),
            Some(vec![
                BuiltinTool::Shell,
                BuiltinTool::Read,
                BuiltinTool::Search,
                BuiltinTool::Edit,
                BuiltinTool::Web,
                BuiltinTool::Task,
            ])
        );
    }

    #[test]
    fn an_unknown_name_is_refused_at_its_index() {
        assert_eq!(
            problems(&doc("    tools: [read, Bash]\n")),
            vec![
                r#"step 'a': tools Invalid option: expected one of "read"|"search"|"edit"|"shell"|"web"|"task""#
            ]
        );
        for bad in ["read", "{ read: true }", "[1]"] {
            let found = problems(&doc(&format!("    tools: {bad}\n")));
            assert_eq!(found.len(), 1, "{bad}: {found:?}");
            assert!(found[0].starts_with("step 'a': tools"), "{bad}: {found:?}");
        }
    }

    #[test]
    fn only_agent_steps_take_tools_and_the_workflow_does_not() {
        assert_eq!(
            problems(
                "name: w\nsteps:\n  - id: c\n    kind: command\n    run: x\n    tools: [read]\n"
            ),
            vec!["step 'c': kind 'command' has no 'tools' field (it belongs to kind 'agent')"]
        );
        assert_eq!(
            problems(&format!("tools: [read]\n{}", doc(""))),
            vec!["workflow: 'tools' belongs on a step, not on the workflow"]
        );
    }

    #[test]
    fn tools_round_trip_through_the_snapshot_object() {
        use crate::engine::workflow_js::workflow_to_js;
        use crate::yaml_emit::stringify_yaml;
        for extra in ["    tools: [search, read, shell]\n", "    tools: []\n", ""] {
            let w = parse_workflow(&doc(extra)).unwrap();
            let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
            assert_eq!(again, w, "{extra}");
        }
    }
}

#[cfg(test)]
mod limits_tests {
    use super::*;
    use crate::types::{AgentStep, Step};

    fn doc(mode: &str, step_extra: &str) -> String {
        format!(
            "name: w\nsteps:\n  - id: a\n    runner: claude\n    mode: {mode}\n    writes: false\n    prompt: p\n    output: o\n{step_extra}"
        )
    }

    fn agent(text: &str) -> AgentStep {
        let w = parse_workflow(text).unwrap();
        let Step::Agent(a) = &w.steps[0] else {
            panic!("not an agent step")
        };
        a.clone()
    }

    fn problems(text: &str) -> Vec<String> {
        parse_workflow(text).unwrap_err().problems
    }

    #[test]
    fn both_limits_parse_and_are_absent_by_default() {
        let a = agent(&doc("headless", ""));
        assert_eq!((a.timeout_ms, a.max_budget_usd), (None, None));
        let a = agent(&doc(
            "headless",
            "    timeout_ms: 600000\n    max_budget_usd: 1.5\n",
        ));
        assert_eq!((a.timeout_ms, a.max_budget_usd), (Some(600_000), Some(1.5)));
        // A budget is allowed on an interactive step: its harvest gets what is left.
        let a = agent(&doc("interactive", "    max_budget_usd: 2\n"));
        assert_eq!(a.max_budget_usd, Some(2.0));
    }

    #[test]
    fn bad_values_are_refused() {
        for (extra, want) in [
            (
                "    timeout_ms: 0\n",
                "step 'a': Timeout (ms) must be greater than 0",
            ),
            (
                "    timeout_ms: 1.5\n",
                "step 'a': Timeout (ms) Invalid input: expected int, received number",
            ),
            (
                "    max_budget_usd: 0\n",
                "step 'a': Max budget (USD) must be greater than 0",
            ),
            (
                "    max_budget_usd: -1\n",
                "step 'a': Max budget (USD) must be greater than 0",
            ),
        ] {
            assert_eq!(problems(&doc("headless", extra)), vec![want], "{extra}");
        }
        let found = problems(&doc("headless", "    max_budget_usd: lots\n"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("step 'a': Max budget (USD)"),
            "{found:?}"
        );
    }

    #[test]
    fn an_interactive_step_refuses_a_timeout() {
        assert_eq!(
            problems(&doc("interactive", "    timeout_ms: 1000\n")),
            vec![
                "step 'a': Timeout (ms) can't be set on an interactive step (harvest_timeout_ms bounds its harvest)"
            ]
        );
    }

    #[test]
    fn timeout_ms_is_shared_with_command_steps_but_the_budget_is_not() {
        let w = parse_workflow(
            "name: w\nsteps:\n  - id: c\n    kind: command\n    run: x\n    timeout_ms: 5\n",
        )
        .unwrap();
        assert_eq!(w.steps.len(), 1);
        assert_eq!(
            problems(
                "name: w\nsteps:\n  - id: c\n    kind: command\n    run: x\n    max_budget_usd: 1\n"
            ),
            vec![
                "step 'c': kind 'command' has no 'max_budget_usd' field (it belongs to kind 'agent')"
            ]
        );
        assert_eq!(
            problems(
                "name: w\nsteps:\n  - id: m\n    kind: manual\n    title: t\n    instructions: i\n    timeout_ms: 5\n"
            ),
            vec![
                "step 'm': kind 'manual' has no 'timeout_ms' field (it belongs to kind 'command')"
            ]
        );
    }

    #[test]
    fn limits_round_trip_through_the_snapshot_object() {
        use crate::engine::workflow_js::workflow_to_js;
        use crate::yaml_emit::stringify_yaml;
        for (mode, extra) in [
            (
                "headless",
                "    timeout_ms: 90000\n    max_budget_usd: 0.25\n",
            ),
            ("interactive", "    max_budget_usd: 3\n"),
            ("headless", ""),
        ] {
            let w = parse_workflow(&doc(mode, extra)).unwrap();
            let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
            assert_eq!(again, w, "{extra}");
        }
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    use crate::types::RunBudget;

    const STEP: &str = "steps:\n  - { id: a, runner: claude, mode: headless, writes: false, prompt: p, output: o }\n";

    fn problems(text: &str) -> Vec<String> {
        parse_workflow(text).unwrap_err().problems
    }

    #[test]
    fn a_run_budget_parses_and_is_absent_by_default() {
        let w = parse_workflow(&format!("name: w\n{STEP}")).unwrap();
        assert_eq!(w.budget, None);
        let w = parse_workflow(&format!("name: w\nbudget: {{ usd: 2.5 }}\n{STEP}")).unwrap();
        assert_eq!(w.budget, Some(RunBudget { usd: 2.5 }));
    }

    #[test]
    fn a_bad_run_budget_is_refused() {
        for (budget, want) in [
            ("{ usd: 0 }", "workflow: budget.usd must be greater than 0"),
            ("{ usd: -1 }", "workflow: budget.usd must be greater than 0"),
            (
                "{ usd: 1, cap: 2 }",
                "workflow: budget has unknown key 'cap' (allowed: usd)",
            ),
        ] {
            assert_eq!(
                problems(&format!("name: w\nbudget: {budget}\n{STEP}")),
                vec![want],
                "{budget}"
            );
        }
        for budget in ["{}", "3", "{ usd: lots }"] {
            let found = problems(&format!("name: w\nbudget: {budget}\n{STEP}"));
            assert_eq!(found.len(), 1, "{budget}: {found:?}");
            assert!(found[0].starts_with("workflow: budget"), "{found:?}");
        }
    }

    #[test]
    fn a_run_budget_round_trips_through_the_snapshot_object() {
        use crate::engine::workflow_js::workflow_to_js;
        use crate::yaml_emit::stringify_yaml;
        for extra in ["budget: { usd: 0.75 }\n", ""] {
            let w = parse_workflow(&format!("name: w\n{extra}{STEP}")).unwrap();
            let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
            assert_eq!(again, w, "{extra}");
        }
    }
}

#[cfg(test)]
mod fallback_model_tests {
    use super::*;
    use crate::types::{AgentStep, Step};

    fn doc(step_extra: &str) -> String {
        format!(
            "name: w\nsteps:\n  - id: a\n    runner: claude\n    mode: headless\n    writes: false\n    prompt: p\n    output: o\n{step_extra}"
        )
    }

    fn agent(w: &Workflow) -> &AgentStep {
        let Step::Agent(a) = &w.steps[0] else {
            panic!("not an agent step")
        };
        a
    }

    fn fallback(extra: &str) -> Option<String> {
        agent(&parse_workflow(&doc(extra)).unwrap())
            .fallback_model
            .clone()
    }

    fn problems(text: &str) -> Vec<String> {
        parse_workflow(text).unwrap_err().problems
    }

    #[test]
    fn a_model_name_parses_and_blank_means_absent_like_model() {
        assert_eq!(fallback(""), None);
        assert_eq!(fallback("    fallback_model: \"  \"\n"), None);
        assert_eq!(
            fallback("    model: opus\n    fallback_model: sonnet\n"),
            Some("sonnet".into())
        );
    }

    #[test]
    fn a_fallback_model_that_is_not_text_is_refused_like_model() {
        for bad in ["[sonnet]", "{ name: sonnet }", "3"] {
            let model = problems(&doc(&format!("    model: {bad}\n")));
            let found = problems(&doc(&format!("    fallback_model: {bad}\n")));
            assert_eq!(found.len(), 1, "{bad}: {found:?}");
            assert_eq!(
                found[0],
                model[0].replacen("model", "fallback_model", 1),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_agent_steps_take_a_fallback_model_and_the_workflow_does_not() {
        assert_eq!(
            problems(
                "name: w\nsteps:\n  - id: c\n    kind: command\n    run: x\n    fallback_model: sonnet\n"
            ),
            vec![
                "step 'c': kind 'command' has no 'fallback_model' field (it belongs to kind 'agent')"
            ]
        );
        assert_eq!(
            problems(&format!("fallback_model: sonnet\n{}", doc(""))),
            vec!["workflow: 'fallback_model' belongs on a step, not on the workflow"]
        );
    }

    #[test]
    fn a_fallback_model_round_trips_through_the_snapshot_object() {
        use crate::engine::workflow_js::workflow_to_js;
        use crate::yaml_emit::stringify_yaml;
        for extra in ["    model: opus\n    fallback_model: sonnet\n", ""] {
            let w = parse_workflow(&doc(extra)).unwrap();
            let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
            assert_eq!(again, w, "{extra}");
        }
    }
}

#[cfg(test)]
mod gate_default_tests {
    use super::*;
    use crate::types::{ManualDefault, Step};

    fn doc(kind: &str, extra: &str) -> String {
        format!(
            "name: w\nsteps:\n  - id: g\n    kind: {kind}\n    title: t\n    instructions: i\n{extra}"
        )
    }

    fn default_of(text: &str) -> Option<ManualDefault> {
        match &parse_workflow(text).unwrap().steps[0] {
            Step::Manual(m) | Step::Approval(m) => m.default,
            _ => panic!("not a gate"),
        }
    }

    #[test]
    fn every_default_parses_on_both_gate_kinds() {
        for kind in ["manual", "approval"] {
            assert_eq!(default_of(&doc(kind, "")), None);
            for (word, want) in [
                ("continue", ManualDefault::Continue),
                ("abort", ManualDefault::Abort),
                ("ask", ManualDefault::Ask),
            ] {
                assert_eq!(
                    default_of(&doc(kind, &format!("    default: {word}\n"))),
                    Some(want),
                    "{kind} {word}"
                );
            }
        }
    }

    #[test]
    fn an_unknown_default_is_refused_naming_every_value() {
        assert_eq!(
            parse_workflow(&doc("approval", "    default: maybe\n"))
                .unwrap_err()
                .problems,
            vec![r#"step 'g': default Invalid option: expected one of "continue"|"abort"|"ask""#]
        );
    }

    #[test]
    fn an_ask_default_round_trips_through_the_snapshot_object() {
        use crate::engine::workflow_js::workflow_to_js;
        use crate::yaml_emit::stringify_yaml;
        for extra in ["    default: ask\n", "    default: abort\n", ""] {
            let w = parse_workflow(&doc("approval", extra)).unwrap();
            let again = parse_workflow(&stringify_yaml(&workflow_to_js(&w))).unwrap();
            assert_eq!(again, w, "{extra}");
        }
    }

    #[test]
    fn ask_is_an_explicit_default_for_a_stage_gate_under_yes() {
        let staged = |extra: &str| {
            parse_workflow(&format!(
                "name: w\nsteps:\n  - id: build\n    kind: stages\n    items: \"plans/*.md\"\n    steps:\n      - id: run\n        kind: command\n        run: \"true\"\n      - id: accept\n        kind: approval\n        title: t\n        instructions: i\n{extra}"
            ))
            .unwrap()
        };
        assert_eq!(unattended_problems(&staged("")).len(), 1);
        assert!(unattended_problems(&staged("        default: ask\n")).is_empty());
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;
    use crate::engine::workflow_js::workflow_to_js;
    use crate::yaml_emit::stringify_yaml;

    const STEP: &str = "steps:\n  - id: a\n    kind: command\n    run: echo a\n";
    const UPGRADE: &str = "workflow: this file uses workflow format version 2, but this Whiphand reads up to version 1 — upgrade Whiphand to use it";

    #[test]
    fn the_current_version_is_one() {
        assert_eq!(WORKFLOW_FORMAT_VERSION, 1);
        assert_eq!(crate::WORKFLOW_FORMAT_VERSION, WORKFLOW_FORMAT_VERSION);
    }

    #[test]
    fn a_workflow_without_a_version_parses_as_before() {
        let w = parse_workflow(&format!("name: w\n{STEP}")).unwrap();
        assert_eq!(w.version, None);
        // The run snapshot of such a workflow gains no `version:` key.
        let snapshot = stringify_yaml(&workflow_to_js(&w));
        assert!(!snapshot.contains("version"), "{snapshot}");
        assert_eq!(parse_workflow(&snapshot).unwrap(), w);
        let check = check_workflow_text(&format!("name: w\n{STEP}"));
        assert!(
            check.problems.is_empty() && check.warnings.is_empty(),
            "{check:?}"
        );
    }

    #[test]
    fn version_one_parses_and_round_trips() {
        let text = format!("version: 1\nname: w\n{STEP}");
        let w = parse_workflow(&text).unwrap();
        assert_eq!(w.version, Some(1));
        let without = parse_workflow(&format!("name: w\n{STEP}")).unwrap();
        assert_eq!(
            Workflow {
                version: None,
                ..w.clone()
            },
            without
        );
        let snapshot = stringify_yaml(&workflow_to_js(&w));
        assert!(snapshot.starts_with("version: 1\n"), "{snapshot}");
        assert_eq!(parse_workflow(&snapshot).unwrap(), w);
        let check = check_workflow_text(&text);
        assert!(
            check.problems.is_empty() && check.warnings.is_empty(),
            "{check:?}"
        );
    }

    #[test]
    fn a_newer_version_gives_only_the_upgrade_error() {
        // Unknown root and step keys from the newer format, and a step that would
        // otherwise fail its shape: none of it is reported.
        for text in [
            format!("version: 2\nname: w\n{STEP}"),
            "version: 2\nname: w\nfuture_root: x\nsteps:\n  - id: a\n    kind: teleport\n    tools: [x]\n    run: echo a\n".to_string(),
            "version: 2\n".to_string(),
        ] {
            assert_eq!(parse_workflow(&text).unwrap_err().problems, vec![UPGRADE], "{text}");
            let check = check_workflow_text(&text);
            assert_eq!(check.problems, vec![UPGRADE], "{text}");
            assert!(check.warnings.is_empty() && check.name.is_none());
            let draft = validate_workflow_draft(&parse_yaml(&text).unwrap());
            assert_eq!(draft.problems, vec![UPGRADE]);
            assert_eq!(draft.field_problems, vec![WorkflowFieldProblem::plain(UPGRADE)]);
            assert_eq!(draft.workflow, None);
        }
        let problems = parse_workflow(&format!("version: 7\nname: w\n{STEP}"))
            .unwrap_err()
            .problems;
        assert_eq!(problems, vec![UPGRADE.replace("version 2", "version 7")]);
    }

    #[test]
    fn a_malformed_version_is_a_shape_error() {
        for version in ["0", "-1", "'1'", "1.5", "true", "[1]", "null", "1e300"] {
            let found = parse_workflow(&format!("version: {version}\nname: w\n{STEP}"))
                .unwrap_err()
                .problems;
            assert_eq!(found.len(), 1, "{version}: {found:?}");
            assert!(
                found[0].starts_with("workflow: version"),
                "{version}: {found:?}"
            );
            assert!(!found[0].contains("upgrade"), "{version}: {found:?}");
        }
    }

    #[test]
    fn the_shape_alone_refuses_a_newer_version() {
        // `updateWorkflow` checks the shape without `validate_workflow_draft`.
        let raw = parse_yaml(&format!("version: 2\nname: w\n{STEP}")).unwrap();
        let mut cx = Ctx::new();
        assert_eq!(shape::workflow(&mut cx, Some(&raw)), None);
        assert_eq!(cx.issues.len(), 1);
    }
}
