//! `engine/runner.ts`: running a workflow. Every step kind, loops, stages
//! with their retries and triage, the git guard around agent and command
//! steps, resume's skip-and-replay, and every event in the order and shape
//! the TS runner emits it (events.ndjson records them byte for byte).
//!
//! One run is one task: the engine awaits each spawn in turn, and lines a
//! spawn prints are turned into events on the way, through the same `emit`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::adapters::claude::budget_text;
use crate::adapters::{
    Adapter, validate_workflow_frontend, validate_workflow_runners, validate_workflow_shell,
};
use crate::config::WorkspaceConfig;
use crate::engine::actors::resolve_actors;
use crate::engine::artifacts::{
    artifact_path, assert_artifact, create_run_dir, ensure_artifact_dir,
};
use crate::engine::attachments::{
    AttachmentSource, PlannedAttachment, copy_attachments, validate_attachments,
};
use crate::engine::auto_name::auto_name_run;
use crate::engine::command::{self, capture_footer, capture_header, command_spec};
use crate::engine::context_pack::{self, ContextPack};
use crate::engine::enabled::{dropped_ref_sentence, dropped_refs, prune_disabled};
use crate::engine::frames::{execution_fields, frame_identity, identity_key, loop_refs_js};
use crate::engine::frontend::Frontend;
use crate::engine::guidance::headless_prompt;
use crate::engine::manual::{ManualExtras, build_manual_request, note_artifact, review_artifact};
use crate::engine::progress::{
    ProgressParser, parse_json_record, progress_error_message, progress_reply_text,
    stderr_error_message, stopped_at_budget,
};
use crate::engine::restrictions;
use crate::engine::resume::{
    BUDGET_EXHAUSTED, DoneExecution, RUN_AND_STEP_BUDGET, ResumePlan, STEP_BUDGET, stage_budget_key,
};
use crate::engine::run_overrides::{RunRestrictionOverrides, apply_restriction_overrides};
use crate::engine::session_usage::{self, SessionMark, UsageHomes};
use crate::engine::spec::{self, redact_spawn_event, write_spec_files};
use crate::engine::stages::{DEFAULT_STAGE_RETRIES, discover_stages, next_stage, odd_stage_names};
use crate::engine::step_files::{
    AWAIT_STATE, COPILOT_MCP_CONFIG, END_MARKER, MCP_CONFIG, SESSION_CAPTURE, clear_spawn_files,
    clear_step_file,
};
use crate::engine::verdict::{
    VERDICT_INSTRUCTION, parse_verdict, verdict_from_choice, verdict_from_exit,
};
use crate::engine::workflow_js::workflow_to_js;
use crate::engine::worktree::{
    self, Preflight, WorktreeRecord, WorktreeRequest, record_to_event, record_to_js,
};
use crate::event_paths::event_paths_to_workspace;
use crate::js::{Record, is_blank};
use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::node_path;
use crate::obj;
use crate::path_form::{same_path, to_workspace};
use crate::process::git::{
    GitResult, diff_snapshots, head_position, head_sha, paths_from_status_lines, paths_outside,
    snapshot_tree,
};
use crate::process::launch::ChildStream;
use crate::process::shell::{ShellResult, resolve_shell};
use crate::process_id::node_platform;
use crate::run_ctx::RunCtx;
use crate::schema::{StepTreeLocation, is_forward_ref, locate_steps};
use crate::steps::{disabled_ids, flatten_steps};
use crate::storage::data_dir;
use crate::store::journal::{JournalInit, JournalOptions, RunJournal, SeedStep};
use crate::store::markers::{WORKFLOW_SNAPSHOT_NAME, read_run_name, run_slug_for, set_run_name};
use crate::store::retention::prune_runs;
use crate::store::runs::get_run;
use crate::template::{
    Frame, LoopFrame, Stage, StageFrame, TemplateScope, nearest_loop, nearest_stage,
    render_template,
};
use crate::types::{
    ATTACHMENTS_REF, AgentStep, CommandStep, ContextInputs, ManualStep, OnFindings, STAGE_REF,
    Scope, Step, StepMode, Workflow, effective_context,
};
use crate::work_dir::{repo_dir, subdir_from_manifest, validate_subdir};
use crate::yaml_emit::stringify_yaml;

/// The crate version, which `scripts/version.mjs` keeps equal to the TS `CORE_VERSION`.
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
/// What `run:env` says for `nodeVersion`: the Rust engine runs no Node.
pub const NODE_VERSION: &str = "n/a";

pub struct RunOptions {
    pub workflow: Workflow,
    pub workdir: String,
    pub inputs: Record<String>,
    pub config: WorkspaceConfig,
    pub workflow_source: Option<Scope>,
    pub dry_run: bool,
    pub max_iterations: Option<u64>,
    /// Overrides `runs.max_retained` for this run's prune (`Some(None)` keeps everything).
    pub max_retained_runs: Option<Option<u64>>,
    pub resume: Option<ResumePlan>,
    pub name: Option<String>,
    pub attachments: Vec<AttachmentSource>,
    pub cancel: CancellationToken,
    /// The per-run `worktree` override: `Some(true)` forces a worktree on, `Some(false)` off,
    /// `None` defers to the workflow.
    pub worktree: Option<bool>,
    /// Run in the worktree this earlier run recorded, instead of creating one. The workflow's
    /// own `worktree:` key is ignored.
    pub continue_in: Option<String>,
    /// The work directory: a workspace-relative folder steps run in and git is asked about,
    /// for a workspace whose root is not the repository. `None` is the workspace itself. A
    /// resumed or continued run keeps the one it started with.
    pub subdir: Option<String>,
    /// `(capability, reason)` the frontend already knows.
    pub degradations: Vec<(String, String)>,
    /// The `whiphand` CLI steps see as `{{ run.whiphand }}` / `WHIPHAND_BIN`, native;
    /// a frontend passes `whiphand_bin::resolve()`. `None` when there is none.
    pub whiphand_bin: Option<String>,
    /// This run's overrides of the workflow's `mcp:` / `plugins:` restrictions. They are
    /// patched onto `workflow` before it is validated, so the patched one is what runs and
    /// what the run's `workflow.yaml` holds, and are recorded in the manifest
    /// (`restrictionOverrides`). On a resume they add to the recorded ones and rewrite the
    /// snapshot. `None`, or nothing set, changes nothing.
    pub restriction_overrides: Option<RunRestrictionOverrides>,
}

#[derive(Clone, Debug, Default)]
pub struct RunResult {
    pub ok: bool,
    pub run_id: String,
    pub run_dir: String,
    pub artifacts: Record<String>,
    pub verdict: Option<String>,
    pub cancelled: bool,
}

/// Why a run could not be started or finished normally.
#[derive(Clone, Debug)]
pub enum RunError {
    /// Refused before anything ran (`WorkflowError` in TS).
    Workflow(Vec<String>),
    /// The attached files were refused (`AttachmentError`).
    Attachment(Vec<String>),
    /// An unexpected failure after the run started, already recorded as `run:error`.
    Failed(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Workflow(p) => write!(f, "invalid workflow:\n  - {}", p.join("\n  - ")),
            RunError::Attachment(p) => f.write_str(&p.join("\n")),
            RunError::Failed(m) => f.write_str(m),
        }
    }
}

/// What one step produced. `Continue` carried on; `VerdictFail` and
/// `StageExhausted` are signals for the caller; `Done` stops the run.
enum Outcome {
    Continue,
    VerdictFail,
    StageExhausted,
    Done(RunResult),
}

type Step2<'s> = Pin<Box<dyn Future<Output = Result<Outcome, String>> + 's>>;

/// A step whose promise about the tree only git can keep.
fn is_guarded_step(step: &Step) -> bool {
    matches!(step, Step::Agent(a) if !a.writes || a.allow_paths.as_ref().is_some_and(|p| !p.is_empty()))
}

fn carries_verdict(step: &Step, frame: Option<&Frame>) -> bool {
    if step.is_container() {
        return false;
    }
    step.verdict() || (step.as_manual().is_some() && matches!(frame, Some(Frame::Stage(_))))
}

fn body_before<'a>(body: &'a [Step], id: &str) -> Vec<&'a Step> {
    let flat: Vec<&Step> = flatten_steps(body).into_iter().map(|f| f.step).collect();
    match flat.iter().position(|s| s.id() == id) {
        None => Vec::new(),
        Some(i) => flat[..i].to_vec(),
    }
}

fn stage_retry_target<'a>(body: &'a [Step], gate_id: &str) -> Option<&'a AgentStep> {
    body_before(body, gate_id)
        .into_iter()
        .filter_map(|s| match s {
            Step::Agent(a) if a.writes => Some(a),
            _ => None,
        })
        .next_back()
}

fn stage_findings_id(body: &[Step], gate_id: &str) -> Option<String> {
    body_before(body, gate_id)
        .into_iter()
        .rfind(|s| !s.is_container() && s.as_manual().is_none() && s.verdict())
        .map(|s| s.id().to_string())
}

fn loop_target_index(steps: &[Step], verdict_idx: usize) -> Option<usize> {
    (0..verdict_idx)
        .rev()
        .find(|&i| matches!(&steps[i], Step::Agent(a) if a.writes))
}

fn resolve_inputs(
    workflow: &Workflow,
    given: &Record<String>,
) -> Result<Record<String>, Vec<String>> {
    let mut problems = Vec::new();
    let mut resolved = given.clone();
    for (key, def) in workflow.inputs.iter().flat_map(|i| i.iter()) {
        if resolved.get(key).is_none()
            && let Some(d) = &def.default
        {
            resolved.insert(key.to_string(), d.clone());
        }
        if resolved.get(key).is_none() {
            if def.required {
                problems.push(format!("missing required input '{key}'"));
            } else {
                // An optional input left out, with no default, is blank: a
                // step can still name it (`[ -n "{{ inputs.x }}" ]`) and skip.
                resolved.insert(key.to_string(), String::new());
            }
        }
    }
    if problems.is_empty() {
        Ok(resolved)
    } else {
        Err(problems)
    }
}

/// What one stage attempt has learned that its gate must be told.
#[derive(Default)]
struct StageNotes {
    exhausted: Vec<(String, String, u64)>,
    entry_snapshot: Option<String>,
}

fn stage_frame_key(f: &StageFrame) -> String {
    let outer = crate::engine::frames::ancestor_loops(Some(&Frame::Stage(f.clone())));
    format!(
        "{}@{}#{}|{}",
        f.id,
        f.stage.id,
        f.attempt,
        crate::jsval::stringify_compact(&loop_refs_js(&outer))
    )
}

/// What the git guard saw before a step: the execution tree, and in a
/// worktree run the main checkout as well.
struct TreeBefore {
    tree: String,
    main: Option<String>,
}

struct State {
    ctx: RunCtx,
    verdict: Option<&'static str>,
    extra_findings: Vec<(String, Vec<String>)>,
    extra_notes: Vec<(String, Vec<String>)>,
    loops_used: u64,
    /// The last iteration each loop execution ran, by identity key: a replan round
    /// numbers on from it.
    loop_last_iteration: HashMap<String, u64>,
    /// The last attempt each stage ran, by stage budget key: a stage built again after
    /// a replan numbers on from it.
    stage_last_attempt: HashMap<String, u64>,
    /// Stages (by stage budget key) a human rejected and a replan reworked.
    replanned_stages: HashSet<String>,
    /// The identity key of the loop a replan round is running. If it is exhausted, it
    /// reports `VerdictFail` to the replan instead of failing the run itself.
    replan_loop: Option<String>,
    stage_notes: HashMap<String, StageNotes>,
    skippable: HashMap<String, DoneExecution>,
    warned_no_git: bool,
    /// The worktree this run created, for `run:start`.
    created_worktree: Option<WorktreeRecord>,
    /// Steps whose last priced spawn was capped by the run budget's remainder: it was
    /// the smaller one, tied with the step's, or the step has no budget. A runner stop
    /// at that cap exhausts the run budget (and, on a tie, the step's too: `over_budget`
    /// names both then). It decides the stop's label only; a resume's
    /// `grant_extra_budget` raises whatever is exhausted, whatever the label.
    run_capped: HashSet<String>,
    /// Why that worktree did not start from the synced upstream, emitted after `run:start`.
    worktree_fallback: Option<String>,
}

struct Run<'a, F: Frontend> {
    opts: &'a RunOptions,
    frontend: &'a F,
    journal: RunJournal,
    /// Home of `.whiphand/`: run dirs, config and workflows. The execution
    /// tree is `tree()`.
    workspace: String,
    /// The run's work directory: the workspace, or the folder below it the run chose.
    /// A worktree run's main checkout.
    repo_dir: String,
    run_id: String,
    run_dir: String,
    workflow: &'a Workflow,
    effective: Workflow,
    locations: HashMap<String, StepTreeLocation>,
    on_findings: OnFindings,
    shell: ShellResult,
    signal: CancellationToken,
    lease_lost: Arc<Mutex<Option<String>>>,
    run_ended: Cell<bool>,
    run_env: RefCell<Option<tokio::sync::oneshot::Receiver<JsObject>>>,
    /// What the whole run may record spending, in USD (`budgetUsd` in the manifest): the
    /// workflow's `budget.usd` (or `--max-cost`, which replaces it), a resume's recorded
    /// one (raised by `--extra-budget`). `None`: no run budget, nothing checked.
    run_budget: Option<f64>,
    /// Session ids this resume minted, as `(step id, session id)`.
    minted_sessions: Vec<(String, String)>,
    /// A spawn whose cost counts $0 toward the run budget has been reported.
    unknown_cost_noted: Cell<bool>,
    st: RefCell<State>,
}

fn set_vec(list: &mut Vec<(String, Vec<String>)>, key: &str, value: Vec<String>) {
    match list.iter_mut().find(|(k, _)| k == key) {
        Some(slot) => slot.1 = value,
        None => list.push((key.to_string(), value)),
    }
}

fn get_vec(list: &[(String, Vec<String>)], key: &str) -> Vec<String> {
    list.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

/// The refusals a worktree run can make before it has a run directory.
async fn preflight_worktree(
    request: WorktreeRequest,
    inputs: &Record<String>,
    workspace: &str,
) -> Result<(WorktreeRequest, Preflight), RunError> {
    // The run's id and slug do not exist yet; the real base is rendered, and checked
    // again, once they do.
    let scope = TemplateScope {
        inputs: inputs.clone(),
        run_id: "run".into(),
        run_slug: "run".into(),
        ..TemplateScope::default()
    };
    let base = render_template(&request.base, &scope)
        .map_err(|e| RunError::Workflow(vec![format!("worktree: base: {e}")]))?;
    let pf = worktree::preflight(Path::new(workspace), &base)
        .await
        .map_err(|m| RunError::Workflow(vec![m]))?;
    Ok((request, pf))
}

/// The record a run continued in `source`'s worktree gets, or why it cannot be used. Whether
/// another run is in it is asked later, under the claim lock.
/// The worktree `source` recorded, and the work directory it ran in.
async fn continue_record(
    workspace: &str,
    config: &WorkspaceConfig,
    source: &str,
) -> Result<(WorktreeRecord, Option<String>), RunError> {
    let refuse = |m: String| RunError::Workflow(vec![m]);
    let run =
        get_run(workspace, config, source).ok_or_else(|| refuse(format!("no run '{source}'")))?;
    let Some(mut record) = worktree::record_from_manifest(&run.obj) else {
        return Err(refuse(format!("run '{source}' has no worktree")));
    };
    if let Err(reason) = worktree::check(&record).await {
        return Err(refuse(format!(
            "run '{source}' ran in worktree {}, which cannot be used ({reason}); start a fresh run",
            record.path
        )));
    }
    record.continued_from = Some(source.to_string());
    Ok((record, subdir_from_manifest(&run.obj)))
}

/// Runs a workflow to its end, or continues a stopped one (`opts.resume`).
pub async fn run_workflow<F: Frontend>(
    opts: &RunOptions,
    frontend: &F,
) -> Result<RunResult, RunError> {
    let overrides = opts
        .restriction_overrides
        .as_ref()
        .filter(|o| !o.is_empty());
    let config = &opts.config;
    // Before anything reads a step's runner: the run, its snapshot and its journal see
    // only resolved steps.
    let mut workflow = resolve_actors(&opts.workflow, config).map_err(RunError::Workflow)?;
    if let Some(overrides) = overrides {
        apply_restriction_overrides(workflow.to_mut(), overrides).map_err(RunError::Workflow)?;
    }
    let workflow: &Workflow = &workflow;
    let disabled = disabled_ids(&workflow.steps);
    let effective = prune_disabled(workflow);
    let locations = locate_steps(&effective.steps);
    if effective.steps.is_empty() {
        return Err(RunError::Workflow(vec![
            "the workflow has no enabled steps".into(),
        ]));
    }
    for f in flatten_steps(&effective.steps) {
        if let Step::Loop(l) = f.step
            && !l.steps.iter().any(|s| s.id() == l.until)
        {
            return Err(RunError::Workflow(vec![format!(
                "loop '{}': until step '{}' is disabled, so the loop can never end",
                l.id, l.until
            )]));
        }
    }
    let shell = resolve_shell();
    let mut problems = validate_workflow_runners(&effective);
    if !opts.dry_run {
        problems.extend(validate_workflow_frontend(
            &effective,
            frontend.can_run_manual(),
        ));
        problems.extend(validate_workflow_shell(&effective, &shell));
    }
    if !problems.is_empty() {
        return Err(RunError::Workflow(problems));
    }
    let inputs = resolve_inputs(workflow, &opts.inputs).map_err(RunError::Workflow)?;
    if opts.resume.is_some() && !opts.attachments.is_empty() {
        return Err(RunError::Workflow(vec![
            "a resumed run keeps the files it was started with; it cannot attach new ones".into(),
        ]));
    }
    let attachments: Vec<PlannedAttachment> = if opts.resume.is_none() {
        validate_attachments(&opts.attachments, &effective, config.runs.max_attachment_mb)
            .map_err(RunError::Attachment)?
    } else {
        Vec::new()
    };
    let on_findings = workflow.on_findings.unwrap_or(config.on_findings);
    if on_findings == OnFindings::Loop {
        for (idx, step) in effective.steps.iter().enumerate() {
            if !step.is_container()
                && step.verdict()
                && loop_target_index(&effective.steps, idx).is_none()
            {
                return Err(RunError::Workflow(vec![format!(
                    "on_findings 'loop' requires a writes:true step before verdict step '{}'",
                    step.id()
                )]));
            }
        }
    }
    let workdir = node_path::resolve(&opts.workdir);
    let asked_subdir = validate_subdir(&workdir, opts.subdir.as_deref())
        .map_err(|e| RunError::Workflow(vec![e]))?;
    let mut subdir = asked_subdir.clone();
    if let Some(plan) = &opts.resume {
        subdir = subdir_from_manifest(&plan.manifest);
        if opts.subdir.is_some() && asked_subdir != subdir {
            return Err(RunError::Workflow(vec![
                "a resumed run keeps the work directory it started in".into(),
            ]));
        }
    }
    let mut requested: Option<(WorktreeRequest, Preflight)> = None;
    let mut continued: Option<WorktreeRecord> = None;
    let mut continued_subdir: Option<Option<String>> = None;
    if let Some(source) = &opts.continue_in {
        if opts.worktree.is_some() {
            return Err(RunError::Workflow(vec![
                "a run continued in another run's worktree cannot also ask for its own".into(),
            ]));
        }
        if opts.resume.is_some() {
            return Err(RunError::Workflow(vec![
                "a resumed run keeps the working tree it started in".into(),
            ]));
        }
        let (record, source_subdir) = continue_record(&workdir, config, source).await?;
        if opts.subdir.is_some() && asked_subdir != source_subdir {
            return Err(RunError::Workflow(vec![
                "a run continued in another run's worktree keeps that run's work directory".into(),
            ]));
        }
        continued = Some(record);
        continued_subdir = Some(source_subdir);
    }
    if let Some(source_subdir) = continued_subdir {
        subdir = source_subdir;
    }
    let repo = repo_dir(&workdir, subdir.as_deref());
    let mut tree = continued
        .as_ref()
        .map_or_else(|| repo.clone(), WorktreeRecord::native_tree);
    match &opts.resume {
        None => {
            if continued.is_some() {
                // The worktree exists already: nothing to create.
            } else if let Some(request) = worktree::resolve_request(workflow, opts.worktree) {
                requested = Some(preflight_worktree(request, &inputs, &repo).await?);
            }
        }
        Some(plan) => {
            if opts.worktree.is_some() {
                return Err(RunError::Workflow(vec![
                    "a resumed run keeps the working tree it started in".into(),
                ]));
            }
            if let Some(record) = &plan.worktree {
                if worktree::check(record).await.is_err() {
                    return Err(RunError::Workflow(vec![format!(
                        "run '{}' ran in worktree {}, which no longer exists (or is not on branch '{}'); start a fresh run",
                        plan.run_id, record.path, record.branch
                    )]));
                }
                tree = record.native_tree();
            } else if plan.ran_in_place {
                // The run opted out of its worktree and a step ran in the work directory:
                // it resumes there.
            } else if let Some(request) = worktree::resolve_request(workflow, None) {
                // A run that failed while creating its worktree: creation runs again.
                requested = Some(preflight_worktree(request, &inputs, &repo).await?);
            }
        }
    }
    // A worktree that already exists is claimed by this run's first `running` manifest, which
    // names it: check it is free and write that manifest under one lock, with no `.await`
    // between (see `ClaimLock`).
    let shared = match &opts.resume {
        None => continued.as_ref().map(|r| (r, None)),
        Some(plan) => plan
            .worktree
            .as_ref()
            .map(|r| (r, Some(plan.run_id.as_str()))),
    };
    let claim = match shared {
        Some((record, except)) => {
            let lock = worktree::lock_claims(&data_dir(&workdir, config))
                .map_err(|e| RunError::Failed(e.to_string()))?;
            if !Path::new(&record.native_tree()).is_dir() {
                return Err(RunError::Workflow(vec![format!(
                    "worktree {} no longer exists; start a fresh run",
                    record.path
                )]));
            }
            if let Some(other) = worktree::busy_run(&workdir, config, &record.path, except) {
                return Err(RunError::Workflow(vec![format!(
                    "worktree {} is in use by run '{other}'",
                    record.path
                )]));
            }
            Some(lock)
        }
        None => None,
    };
    let (run_id, run_dir) = match &opts.resume {
        None => create_run_dir(&workdir, config).map_err(|e| RunError::Failed(e.to_string()))?,
        Some(plan) => (plan.run_id.clone(), plan.run_dir.clone()),
    };
    if opts.resume.is_none()
        && let Some(name) = &opts.name
    {
        let _ = set_run_name(Path::new(&run_dir), Some(name));
    }
    let run_name = read_run_name(Path::new(&run_dir));
    // A resume keeps its snapshot unless it brings overrides, which every later resume
    // must find in it.
    if opts.resume.is_none() || overrides.is_some() {
        // Owner-only: a credential written directly in the workflow is still in it. A
        // redacted copy would leave a resumed run without the real definition.
        crate::durable_fs::write_file_private_atomic(
            Path::new(&node_path::join(&[&run_dir, WORKFLOW_SNAPSHOT_NAME])),
            stringify_yaml(&workflow_to_js(workflow)).as_bytes(),
        )
        .map_err(|e| RunError::Failed(e.to_string()))?;
    }
    let mut ctx = RunCtx {
        workspace: workdir.clone(),
        workdir: tree,
        run_id: run_id.clone(),
        run_dir: run_dir.clone(),
        shell: match &shell {
            ShellResult::Ok(p) => Some(p.clone()),
            ShellResult::Missing { .. } => None,
        },
        run_name: run_name.clone(),
        run_slug: run_slug_for(&run_id, run_name.as_deref()),
        session_ids: opts
            .resume
            .as_ref()
            .map(|r| r.session_ids.clone())
            .unwrap_or_default(),
        artifacts: opts
            .resume
            .as_ref()
            .map(|r| r.artifacts.clone())
            .unwrap_or_default(),
        attempts: opts
            .resume
            .as_ref()
            .map(|r| r.attempts.clone())
            .unwrap_or_default(),
        verdicts: Record::new(),
        restrictions: restrictions::resolve_all(&effective),
        applied: Record::new(),
        context_packs: Record::new(),
        budgets: Record::new(),
        inputs: inputs.clone(),
        loop_frame: None,
        frame: None,
        resumed_step_ids: opts.resume.as_ref().map(|r| r.resumed_step_ids.clone()),
        attachments: None,
        whiphand_bin: opts.whiphand_bin.clone(),
    };
    let attachment_paths: Vec<String> = match &opts.resume {
        None => attachments
            .iter()
            .map(|a| node_path::join(&[&run_dir, &a.path]))
            .collect(),
        Some(plan) => plan.attachments.clone(),
    };
    if !attachment_paths.is_empty() {
        ctx.attachments = Some(attachment_paths);
    }
    // Ids a resume mints are not in the manifest it reopens; `run_steps` records them.
    let mut minted: Vec<(String, String)> = Vec::new();
    for f in flatten_steps(&effective.steps) {
        let Step::Agent(a) = f.step else { continue };
        if a.mode != StepMode::Interactive || ctx.session_ids.contains_key(&a.id) {
            continue;
        }
        if Adapter::get(a.runner_id()).is_some_and(|ad| ad.capabilities().session_id_injection) {
            let sid = crate::random::uuid_v4();
            if opts.resume.is_some() {
                minted.push((a.id.clone(), sid.clone()));
            }
            ctx.session_ids.insert(a.id.clone(), sid);
        }
    }

    let signal = opts.cancel.child_token();
    let lease_lost: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let journal_opts = JournalOptions {
        on_lease_lost: Some({
            let lease_lost = lease_lost.clone();
            let signal = signal.clone();
            Arc::new(move |reason: String| {
                *lease_lost.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
                signal.cancel();
            })
        }),
        ..JournalOptions::default()
    };
    let session_ids_js: JsObject = ctx
        .session_ids
        .iter()
        .map(|(k, v)| (k.to_string(), JsValue::from(v)))
        .collect();
    let journal = match &opts.resume {
        None => RunJournal::create(
            JournalInit {
                run_dir: run_dir.clone().into(),
                run_id: run_id.clone(),
                workflow: workflow.name.clone(),
                workdir: workdir.clone(),
                subdir: subdir.clone(),
                dry_run: opts.dry_run,
                workflow_source: opts.workflow_source.map(|s| s.as_str().to_string()),
                inputs: inputs
                    .iter()
                    .map(|(k, v)| (k.to_string(), JsValue::from(v)))
                    .collect(),
                attachments: attachments.iter().map(PlannedAttachment::record).collect(),
                session_ids: session_ids_js,
                worktree: continued
                    .as_ref()
                    .filter(|_| !opts.dry_run)
                    .map(record_to_js),
                steps: flatten_steps(&workflow.steps)
                    .iter()
                    .map(|f| {
                        let agent = match f.step {
                            Step::Agent(a) => Some(a),
                            _ => None,
                        };
                        SeedStep {
                            id: f.step.id().into(),
                            kind: f.step.kind().into(),
                            loop_id: f.loop_id.map(str::to_string),
                            stages_id: f.stages_id.map(str::to_string),
                            runner: agent.and_then(|a| a.runner.clone()),
                            model: agent.and_then(|a| a.model.clone()),
                            mode: agent.map(|a| a.mode.as_str().to_string()),
                            disabled: disabled.contains(f.step.id()),
                        }
                    })
                    .collect(),
            },
            journal_opts,
        ),
        Some(plan) => RunJournal::reopen(
            Path::new(&run_dir),
            &plan.manifest,
            Some(&workdir),
            journal_opts,
        ),
    };
    drop(claim);
    let run_budget = match &opts.resume {
        None => workflow.budget.map(|b| b.usd),
        Some(plan) => plan.manifest.num_prop("budgetUsd"),
    };
    if opts.resume.is_none()
        && let Some(usd) = run_budget
    {
        journal.note_budget(usd);
    }
    if let Some(overrides) = overrides {
        let mut recorded = opts.resume.as_ref().map_or_else(Default::default, |plan| {
            RunRestrictionOverrides::from_js(plan.manifest.prop("restrictionOverrides"))
        });
        recorded.merge(overrides);
        journal.note_restriction_overrides(recorded.to_js());
    }

    let run = Run {
        opts,
        frontend,
        journal,
        workspace: workdir.clone(),
        repo_dir: repo,
        run_id: run_id.clone(),
        run_dir: run_dir.clone(),
        workflow,
        effective,
        locations,
        on_findings,
        shell,
        signal,
        lease_lost,
        run_ended: Cell::new(false),
        run_env: RefCell::new(None),
        run_budget,
        minted_sessions: minted,
        unknown_cost_noted: Cell::new(false),
        st: RefCell::new(State {
            ctx,
            verdict: None,
            extra_findings: Vec::new(),
            extra_notes: Vec::new(),
            loops_used: 0,
            loop_last_iteration: HashMap::new(),
            stage_last_attempt: HashMap::new(),
            replanned_stages: HashSet::new(),
            replan_loop: None,
            stage_notes: HashMap::new(),
            skippable: opts
                .resume
                .as_ref()
                .map(|r| r.done.clone())
                .unwrap_or_default(),
            warned_no_git: false,
            created_worktree: continued.clone(),
            run_capped: HashSet::new(),
            worktree_fallback: None,
        }),
    };
    let result = run.start(&attachments, requested.as_ref()).await;
    let result = match result {
        Ok(r) => Ok(r),
        Err(message) => {
            run.emit(obj! { "type" => "run:error", "message" => message.as_str() });
            run.emit(obj! { "type" => "run:done", "runId" => run.run_id.as_str(), "ok" => false });
            Err(RunError::Failed(message))
        }
    };
    run.teardown().await;
    result
}

impl<F: Frontend> Run<'_, F> {
    fn aborted(&self) -> bool {
        self.signal.is_cancelled()
    }

    /// The one place an event takes its emitted form.
    fn emit(&self, raw: JsObject) {
        if let Some(rx) = self.run_env.borrow_mut().as_mut()
            && let Ok(env) = rx.try_recv()
            && !self.run_ended.get()
        {
            self.emit_now(env);
        }
        self.emit_now(raw);
    }

    fn emit_now(&self, raw: JsObject) {
        let e = event_paths_to_workspace(&redact_spawn_event(raw), &self.workspace);
        if e.str_prop("type") == Some("run:done") {
            self.run_ended.set(true);
        }
        let (seq, ts) = self.journal.record(&e);
        self.frontend.on_event(&e, seq, &ts);
    }

    /// The execution tree: where steps run and whose git working tree is
    /// guarded and diffed. Read live, not copied: it can be repointed after
    /// the `Run` is built.
    fn tree(&self) -> String {
        self.st.borrow().ctx.workdir.clone()
    }

    fn ctx(&self) -> RunCtx {
        self.st.borrow().ctx.clone()
    }

    fn artifacts(&self) -> Record<String> {
        self.st.borrow().ctx.artifacts.clone()
    }

    fn result(&self, ok: bool) -> RunResult {
        RunResult {
            ok,
            run_id: self.run_id.clone(),
            run_dir: self.run_dir.clone(),
            artifacts: self.artifacts(),
            verdict: None,
            cancelled: false,
        }
    }

    fn fail(&self, message: &str, step_id: Option<&str>) -> Outcome {
        self.fail_for(message, step_id, None)
    }

    /// A failure with a `reason` the manifest keeps (`error.reason`), for a resume or a
    /// frontend to tell a budget stop from any other: `budget-exhausted`, `step-budget`.
    fn fail_for(&self, message: &str, step_id: Option<&str>, reason: Option<&str>) -> Outcome {
        self.emit(obj! { "type" => "run:error", "stepId" => step_id, "message" => message, "reason" => reason });
        self.emit(obj! { "type" => "run:done", "runId" => self.run_id.as_str(), "ok" => false });
        Outcome::Done(self.result(false))
    }

    fn cancelled(&self) -> Outcome {
        let reason = self
            .lease_lost
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(r) = reason {
            return self.fail(&r, None);
        }
        self.emit(obj! { "type" => "run:cancelled", "runId" => self.run_id.as_str() });
        self.emit(obj! { "type" => "run:done", "runId" => self.run_id.as_str(), "ok" => false });
        Outcome::Done(RunResult {
            cancelled: true,
            ..self.result(false)
        })
    }

    fn end_with(&self, ok: bool) -> RunResult {
        self.emit(obj! { "type" => "run:done", "runId" => self.run_id.as_str(), "ok" => ok });
        RunResult {
            verdict: self.st.borrow().verdict.map(str::to_string),
            ..self.result(ok)
        }
    }

    fn write_files_or_fail(&self, spec: &JsObject, step_id: &str) -> Option<Outcome> {
        write_spec_files(spec)
            .err()
            .map(|m| self.fail(&m, Some(step_id)))
    }

    async fn start(
        &self,
        attachments: &[PlannedAttachment],
        requested: Option<&(WorktreeRequest, Preflight)>,
    ) -> Result<RunResult, String> {
        if !self.opts.dry_run {
            copy_attachments(&self.run_dir, attachments).map_err(|e| e.to_string())?;
        }
        let config = &self.opts.config;
        if self.opts.resume.is_none()
            && self.st.borrow().ctx.run_name.is_none()
            && !self.opts.dry_run
            && config.runs.auto_name
        {
            let ctx = self.ctx();
            if let Some(name) = auto_name_run(
                &ctx,
                &self.workflow.name,
                &config.defaults.runner,
                self.frontend,
                &self.signal,
            )
            .await
            {
                let mut st = self.st.borrow_mut();
                st.ctx.run_slug = run_slug_for(&self.run_id, Some(&name));
                st.ctx.run_name = Some(name);
            }
        }
        if let Some((request, pf)) = requested
            && !self.opts.dry_run
        {
            self.create_worktree(request, pf).await?;
        }
        self.run_steps(attachments).await
    }

    /// Creates the run's worktree and repoints the execution tree at it.
    async fn create_worktree(
        &self,
        request: &WorktreeRequest,
        pf: &Preflight,
    ) -> Result<(), String> {
        let scope = self.ctx().scope();
        let render = |field: &str, tpl: &str| {
            render_template(tpl, &scope).map_err(|e| format!("worktree: {field}: {e}"))
        };
        let branch = render("branch", &request.branch)?;
        let base = render("base", &request.base)?;
        let created = worktree::create(
            Path::new(&self.repo_dir),
            Path::new(&data_dir(&self.workspace, &self.opts.config)),
            &self.run_id,
            &scope.run_slug,
            &branch,
            &base,
            request.sync,
            pf,
        )
        .await?;
        let record = created.record;
        self.journal.note_worktree(record_to_js(&record));
        let mut st = self.st.borrow_mut();
        st.ctx.workdir = record.native_tree();
        st.created_worktree = Some(record);
        st.worktree_fallback = created.fallback;
        Ok(())
    }

    async fn teardown(&self) {
        self.journal.close();
        if !self.opts.dry_run {
            match snapshot_tree(Path::new(&self.tree())).await {
                GitResult::Ok(tree) => self.journal.note_stopped_tree(&tree),
                GitResult::Unavailable(reason) if !self.journal.lost_lease() => self.emit_now(obj! {
                    "type" => "run:degraded", "capability" => "stopped-tree", "reason" => reason,
                }),
                _ => {}
            }
        }
        let _ = self.journal.flush();
        let max = self
            .opts
            .max_retained_runs
            .unwrap_or(self.opts.config.runs.max_retained);
        let pruned = prune_runs(&self.workspace, &self.opts.config, max);
        if !self.journal.lost_lease() {
            for (run_id, reason) in pruned.failed {
                self.emit_now(obj! {
                    "type" => "run:degraded", "capability" => "retention",
                    "reason" => format!("could not prune {run_id}: {reason}"),
                });
            }
            let _ = self.journal.flush();
        }
    }

    fn start_run_env(&self) {
        let runner_ids: Vec<String> = {
            let mut ids: Vec<String> = Vec::new();
            for f in flatten_steps(&self.workflow.steps) {
                if let Step::Agent(a) = f.step
                    && let Some(runner) = &a.runner
                    && !ids.contains(runner)
                {
                    ids.push(runner.clone());
                }
            }
            ids
        };
        let tree = self.tree();
        let run_id = self.run_id.clone();
        let shell = match &self.shell {
            ShellResult::Ok(p) => Some(p.clone()),
            ShellResult::Missing { .. } => None,
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self.run_env.borrow_mut() = Some(rx);
        tokio::spawn(async move {
            let dir = Path::new(&tree);
            let (head, snapshot) = tokio::join!(head_sha(dir), snapshot_tree(dir));
            let mut runners = Vec::new();
            for id in runner_ids {
                let entry = match Adapter::get(&id) {
                    Some(a) => {
                        let d = a.detect().await;
                        let mut o = obj! { "id" => id.as_str(), "installed" => d.installed };
                        if let Some(v) = d.version {
                            o.set("version", v);
                        }
                        o
                    }
                    None => obj! { "id" => id.as_str(), "installed" => false },
                };
                runners.push(JsValue::Obj(entry));
            }
            let mut env = obj! {
                "type" => "run:env", "runId" => run_id, "whiphandVersion" => CORE_VERSION,
                "nodeVersion" => NODE_VERSION, "platform" => node_platform(), "runners" => runners,
            };
            if let GitResult::Ok(sha) = head {
                let dirty = matches!(&snapshot, GitResult::Ok(t) if !t.is_empty());
                env.set("git", obj! { "sha" => sha, "dirty" => dirty });
            }
            if let Some(s) = shell {
                env.set("shell", s);
            }
            let _ = tx.send(env);
        });
    }

    async fn run_steps(&self, attachments: &[PlannedAttachment]) -> Result<RunResult, String> {
        let name = self.st.borrow().ctx.run_name.clone();
        let mut start = match &self.opts.resume {
            None => obj! {
                "type" => "run:start", "runId" => self.run_id.as_str(), "workflow" => self.workflow.name.as_str(),
                "source" => self.opts.workflow_source.map(|s| s.as_str()),
            },
            Some(_) => obj! {
                "type" => "run:resume", "runId" => self.run_id.as_str(), "workflow" => self.workflow.name.as_str(),
            },
        };
        if let Some(n) = &name {
            start.set("name", n.as_str());
        }
        match &self.opts.resume {
            None => {
                if let Some(record) = &self.st.borrow().created_worktree {
                    start.set("worktree", record_to_event(record));
                }
                if !attachments.is_empty() {
                    let list: Vec<JsValue> = attachments
                        .iter()
                        .map(|a| JsValue::Obj(obj! { "name" => a.name.as_str(), "size" => a.size }))
                        .collect();
                    start.set("attachments", list);
                }
            }
            Some(plan) => {
                if let Some((from, iteration)) = &plan.restart_at {
                    start.set("from", from.as_str());
                    if let Some(i) = iteration {
                        start.set("iteration", *i);
                    }
                }
            }
        }
        self.emit(start);
        for (step_id, sid) in &self.minted_sessions {
            self.emit(obj! { "type" => "step:session", "stepId" => step_id.as_str(), "sessionId" => sid.as_str() });
        }
        for sentence in dropped_ref_sentence(&dropped_refs(self.workflow)) {
            self.emit(obj! { "type" => "guard:warning", "message" => sentence });
        }
        for (capability, reason) in &self.opts.degradations {
            self.emit(obj! { "type" => "run:degraded", "capability" => capability.as_str(), "reason" => reason.as_str() });
        }
        let fallback = self.st.borrow_mut().worktree_fallback.take();
        if let Some(reason) = fallback {
            self.emit(obj! { "type" => "run:degraded", "capability" => "worktree-sync", "reason" => reason });
        }
        if !self.opts.dry_run {
            self.start_run_env();
        }

        let steps = &self.effective.steps;
        let mut i = 0;
        while i < steps.len() {
            if self.aborted() {
                return Ok(self.cancelled_result());
            }
            let step = &steps[i];
            let outcome = self.execute_step(step, None).await?;
            match outcome {
                Outcome::VerdictFail => {
                    let loops_used = self.st.borrow().loops_used;
                    if self.on_findings == OnFindings::Loop
                        && loops_used < self.opts.config.loop_.max_iterations
                    {
                        self.st.borrow_mut().loops_used += 1;
                        let target_idx = loop_target_index(steps, i).expect("checked at start");
                        let target = steps[target_idx].id().to_string();
                        let attempt = {
                            let mut st = self.st.borrow_mut();
                            let mut ids = get_vec(&st.extra_findings, &target);
                            if !ids.contains(&step.id().to_string()) {
                                ids.push(step.id().to_string());
                            }
                            set_vec(&mut st.extra_findings, &target, ids);
                            st.ctx.attempts.get(&target).map_or(0, Vec::len) + 1
                        };
                        self.emit(obj! { "type" => "step:retry", "stepId" => target.as_str(), "attempt" => attempt as u64 });
                        i = target_idx;
                        continue;
                    }
                    if self.on_findings == OnFindings::Interactive
                        && let Some(Outcome::Done(r)) = self.run_triage(step, None).await?
                    {
                        return Ok(r);
                    }
                    return Ok(self.end_with(false));
                }
                Outcome::StageExhausted => {
                    return Err(format!(
                        "step '{}': a stage exhaustion escaped its stage",
                        step.id()
                    ));
                }
                Outcome::Done(r) => return Ok(r),
                Outcome::Continue => {}
            }
            i += 1;
        }
        let verdict = self.st.borrow().verdict;
        Ok(self.end_with(verdict != Some("fail")))
    }

    fn cancelled_result(&self) -> RunResult {
        match self.cancelled() {
            Outcome::Done(r) => r,
            _ => unreachable!(),
        }
    }

    // ---------------------------------------------------------------------
    // The git guard
    // ---------------------------------------------------------------------

    async fn guard_before(
        &self,
        step: &Step,
    ) -> (Option<TreeBefore>, Option<Option<String>>, Option<String>) {
        if !matches!(step, Step::Agent(_) | Step::Command(_)) {
            return (None, None, None);
        }
        let tree = self.tree();
        let dir = Path::new(&tree);
        match snapshot_tree(dir).await {
            GitResult::Ok(tree) => {
                let tree = TreeBefore {
                    tree,
                    main: self.main_checkout_before(step).await,
                };
                let agent_held = matches!(step, Step::Agent(a) if a.allow_commits != Some(true));
                if !agent_held {
                    return (Some(tree), None, None);
                }
                match head_position(dir).await {
                    GitResult::Ok(sha) => (Some(tree), Some(sha), None),
                    GitResult::Unavailable(reason) => {
                        self.emit(obj! {
                            "type" => "run:degraded", "capability" => "git-guard", "stepId" => step.id(), "reason" => reason,
                        });
                        (Some(tree), None, None)
                    }
                    GitResult::NotARepo => (Some(tree), None, None),
                }
            }
            GitResult::NotARepo => {
                let warn =
                    matches!(step, Step::Agent(a) if !a.writes) && !self.st.borrow().warned_no_git;
                if warn {
                    self.st.borrow_mut().warned_no_git = true;
                    self.emit(obj! {
                        "type" => "run:degraded", "capability" => "git-guard", "stepId" => step.id(),
                        "reason" => "not a git repository: read-only tree assertion disabled",
                    });
                }
                (None, None, None)
            }
            GitResult::Unavailable(reason) => {
                if is_guarded_step(step) {
                    return (
                        None,
                        None,
                        Some(format!(
                            "step '{}' cannot run without its git write-guard, and git is unavailable: {reason}",
                            step.id()
                        )),
                    );
                }
                self.emit(obj! {
                    "type" => "run:degraded", "capability" => "git-guard", "stepId" => step.id(), "reason" => reason,
                });
                (None, None, None)
            }
        }
    }

    /// In a worktree run, the main checkout as a step found it: a step that
    /// reaches past its worktree (an absolute path into the checkout the run
    /// was started from) changes files no tree guard would otherwise see.
    async fn main_checkout_before(&self, step: &Step) -> Option<String> {
        if same_path(&self.repo_dir, &self.tree()) {
            return None;
        }
        match snapshot_tree(Path::new(&self.repo_dir)).await {
            GitResult::Ok(snapshot) => Some(snapshot),
            GitResult::NotARepo => None,
            GitResult::Unavailable(reason) => {
                self.emit(obj! {
                    "type" => "run:degraded", "capability" => "git-guard", "stepId" => step.id(),
                    "reason" => format!("the main checkout is not guarded: {reason}"),
                });
                None
            }
        }
    }

    async fn check_head(&self, step: &AgentStep, head: Option<Option<String>>) -> Option<String> {
        let before = head?;
        let now = head_position(Path::new(&self.tree())).await;
        let now = match now {
            GitResult::Ok(sha) => sha,
            GitResult::Unavailable(reason) => {
                return Some(format!(
                    "could not verify HEAD after step '{}': {reason}",
                    step.id
                ));
            }
            GitResult::NotARepo => {
                return Some(format!(
                    "could not verify HEAD after step '{}': the workspace is no longer a git repository",
                    step.id
                ));
            }
        };
        if now == before {
            return None;
        }
        let short = |s: &Option<String>| match s {
            None => "(no commits)".to_string(),
            Some(sha) => sha.chars().take(12).collect(),
        };
        Some(format!(
            "step '{}' moved HEAD from {} to {}; the workflow commits, so an agent step must not — set `allow_commits: true` on the step if this agent is meant to commit",
            step.id,
            short(&before),
            short(&now)
        ))
    }

    /// The shared post-step tail: the tree guard, the artifact check, the verdict.
    async fn finish_step(
        &self,
        step: &Step,
        before: Option<TreeBefore>,
        verdict_override: Option<&'static str>,
        harvest_reply: Option<&str>,
    ) -> Result<Outcome, String> {
        let id = step.id();
        if let Some(before) = before {
            let tree = match snapshot_tree(Path::new(&self.tree())).await {
                GitResult::Ok(t) => t,
                GitResult::Unavailable(r) => {
                    return Ok(self.fail(
                        &format!("could not verify the working tree after step '{id}': {r}"),
                        Some(id),
                    ));
                }
                GitResult::NotARepo => {
                    return Ok(self.fail(
                        &format!("could not verify the working tree after step '{id}': the workspace is no longer a git repository"),
                        Some(id),
                    ));
                }
            };
            let changed = diff_snapshots(&before.tree, &tree);
            if !changed.is_empty() {
                let files: Vec<JsValue> = paths_from_status_lines(&changed)
                    .into_iter()
                    .map(JsValue::from)
                    .collect();
                self.emit(obj! { "type" => "step:tree-delta", "stepId" => id, "files" => files });
            }
            if let Step::Agent(a) = step {
                if !a.writes && !changed.is_empty() {
                    return Ok(self.fail(
                        &format!(
                            "read-only step '{id}' modified the tree: {}",
                            changed.join(", ")
                        ),
                        Some(id),
                    ));
                }
                if a.writes
                    && let Some(globs) = a.allow_paths.as_ref().filter(|g| !g.is_empty())
                {
                    let scope = self.ctx().scope();
                    let rendered: Result<Vec<String>, _> =
                        globs.iter().map(|g| render_template(g, &scope)).collect();
                    let rendered = rendered.map_err(|e| e.0)?;
                    let outside = paths_outside(&paths_from_status_lines(&changed), &rendered);
                    if !outside.is_empty() {
                        return Ok(self.fail(
                            &format!(
                                "step '{id}' wrote outside allow_paths: {}",
                                outside.join(", ")
                            ),
                            Some(id),
                        ));
                    }
                }
            }
            if let Some(main) = &before.main
                && let GitResult::Ok(now) = snapshot_tree(Path::new(&self.repo_dir)).await
            {
                let changed = diff_snapshots(main, &now);
                if !changed.is_empty() {
                    return Ok(self.fail(
                        &format!(
                            "step '{id}' changed the main checkout instead of the run's worktree: {}",
                            paths_from_status_lines(&changed).join(", ")
                        ),
                        Some(id),
                    ));
                }
            }
        }
        let artifact = self.st.borrow().ctx.artifacts.get(id).cloned();
        if let Some(path) = &artifact {
            if let Err(e) = assert_artifact(path, &to_workspace(path, &self.workspace)) {
                self.emit(obj! {
                    "type" => "step:artifact-missing", "stepId" => id, "path" => path.as_str(), "reason" => e.reason,
                });
                return Ok(self.fail(&with_reply(e.message, harvest_reply), Some(id)));
            }
            let mut event =
                obj! { "type" => "step:artifact", "stepId" => id, "path" => path.as_str() };
            if let Ok(m) = std::fs::metadata(path) {
                event.set("bytes", m.len());
            }
            self.emit(event);
        }
        let frame = self.st.borrow().ctx.frame.clone();
        if !carries_verdict(step, frame.as_ref()) {
            return Ok(Outcome::Continue);
        }
        let v = match verdict_override {
            Some(v) => v,
            None => {
                let Some(path) = &artifact else {
                    return Ok(self.fail(
                        &format!("step '{id}' has no artifact to read a verdict from"),
                        Some(id),
                    ));
                };
                let text = std::fs::read(path)
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default();
                match parse_verdict(&text) {
                    Some(v) => v,
                    None => {
                        return Ok(self.fail(
                            &format!("step '{id}' artifact is missing a VERDICT line"),
                            Some(id),
                        ));
                    }
                }
            }
        };
        {
            let mut st = self.st.borrow_mut();
            if step.verdict() {
                st.verdict = Some(v);
            }
            st.ctx.verdicts.insert(id.to_string(), v.to_string());
        }
        self.emit(obj! { "type" => "step:verdict", "stepId" => id, "verdict" => v });
        Ok(if v == "fail" {
            Outcome::VerdictFail
        } else {
            Outcome::Continue
        })
    }

    fn record_artifact(&self, step_id: &str, path: &str) {
        let mut st = self.st.borrow_mut();
        st.ctx
            .artifacts
            .insert(step_id.to_string(), path.to_string());
        let mut list = st.ctx.attempts.get(step_id).cloned().unwrap_or_default();
        list.push(path.to_string());
        st.ctx.attempts.insert(step_id.to_string(), list);
        st.ctx.verdicts.remove(step_id);
    }

    /// Drops a forward reference into a loop still on its first iteration,
    /// and `attachments` when the run has none.
    fn scope_inputs(
        &self,
        step_id: &str,
        inputs: &Option<Vec<String>>,
        frame: Option<&Frame>,
    ) -> Option<Vec<String>> {
        let list = inputs.as_ref()?;
        let st = self.st.borrow();
        let kept: Vec<String> = list
            .iter()
            .filter(|id| {
                if id.as_str() == ATTACHMENTS_REF {
                    return st.ctx.attachments.as_ref().is_some_and(|a| !a.is_empty());
                }
                if frame.is_some() && is_forward_ref(&self.locations, step_id, id) {
                    let loop_id = self
                        .locations
                        .get(id.as_str())
                        .and_then(|l| l.parent_loop_id.clone());
                    let mut owner = frame;
                    while let Some(f) = owner {
                        match f {
                            Frame::Loop(l) if Some(&l.id) == loop_id.as_ref() => break,
                            Frame::Loop(l) => owner = l.parent.as_deref(),
                            Frame::Stage(s) => owner = s.parent.as_deref(),
                        }
                    }
                    if let Some(Frame::Loop(l)) = owner
                        && l.iteration == 1
                    {
                        return false;
                    }
                }
                frame.is_none() || st.ctx.artifacts.contains_key(id.as_str())
            })
            .cloned()
            .collect();
        Some(kept)
    }

    /// `inlined`: the step's context pack carries its inputs' contents, so the
    /// findings are pointed to below rather than sent for.
    fn with_findings(&self, mut step: AgentStep, inlined: bool) -> AgentStep {
        let st = self.st.borrow();
        let finding_ids = get_vec(&st.extra_findings, &step.id);
        let notes = get_vec(&st.extra_notes, &step.id);
        if finding_ids.is_empty() && notes.is_empty() {
            return step;
        }
        let mut lines: Vec<String> = finding_ids
            .iter()
            .map(|id| {
                if inlined {
                    return format!(
                        "A previous review found problems. Its findings are included below as '{id}'; address every one of them."
                    );
                }
                let path = st.ctx.artifacts.get(id).cloned().unwrap_or_default();
                format!(
                    "A previous review found problems. Read the findings at {} and address every one of them.",
                    to_workspace(&path, &self.tree())
                )
            })
            .collect();
        lines.extend(notes);
        step.prompt = format!("{}\n\n{}", step.prompt, lines.join("\n"));
        if !finding_ids.is_empty() {
            let mut inputs = step.inputs.clone().unwrap_or_default();
            for id in finding_ids {
                if !inputs.contains(&id) {
                    inputs.push(id);
                }
            }
            step.inputs = Some(inputs);
        }
        step
    }

    /// Every headless spawn's line handler: progress for a structured stream's
    /// stdout, `step:log` for every other line.
    fn line_sink<'s>(
        &'s self,
        step_id: &'s str,
        spec: &JsObject,
        notes: &'s SpawnNotes,
    ) -> crate::process::launch::LineSink<'s> {
        let format = spec::progress_format(spec);
        let mut parser = format.map(ProgressParser::new);
        Box::new(move |line: &str, stream: ChildStream| {
            if format.is_some() && stream == ChildStream::Stdout && is_blank(line) {
                return;
            }
            // Only JSON is the runner's structure: any other stdout line is
            // plain output and logged as such, never dropped.
            if let (Some(p), Some(fmt)) = (parser.as_mut(), format)
                && stream == ChildStream::Stdout
                && parse_json_record(line).is_some()
            {
                // A claude `result` can be several things at once: the spawn's
                // usage, and either the reason it failed or what it replied.
                if let Some(progress) = p.parse(line) {
                    self.emit(obj! { "type" => "step:progress", "stepId" => step_id, "progress" => progress });
                }
                if let Some(error) = progress_error_message(fmt, line) {
                    *notes.error.borrow_mut() = Some(error.clone());
                    self.emit(obj! { "type" => "step:log", "stepId" => step_id, "stream" => "stderr", "line" => error });
                }
                if stopped_at_budget(fmt, line) {
                    notes.budget_stop.set(true);
                }
                if let Some(reply) = progress_reply_text(fmt, line) {
                    for l in reply.lines() {
                        self.emit(obj! { "type" => "step:log", "stepId" => step_id, "stream" => "stdout", "line" => l });
                    }
                    *notes.reply.borrow_mut() = Some(reply);
                }
                return;
            }
            let name = if stream == ChildStream::Stdout {
                "stdout"
            } else {
                if let Some(error) = format.and_then(|fmt| stderr_error_message(fmt, line)) {
                    *notes.error.borrow_mut() = Some(error);
                }
                "stderr"
            };
            self.emit(obj! { "type" => "step:log", "stepId" => step_id, "stream" => name, "line" => line });
        })
    }

    /// A headless spawn with the run's cancellation, an optional timeout, and
    /// (for a runner that lingers after writing its artifact) completion on the
    /// artifact appearing. Returns `(exit, timed_out, completed)`.
    async fn spawn_with(
        &self,
        spec: &JsObject,
        step_id: &str,
        timeout: Option<Duration>,
        artifact: Option<&str>,
        notes: &SpawnNotes,
    ) -> Result<(i32, bool, bool), String> {
        let token = self.signal.child_token();
        let watch = if spec::completes_when_artifact_written(spec) {
            artifact.map(str::to_string)
        } else {
            None
        };
        let before = watch.as_deref().and_then(stat_of);
        let sink = self.line_sink(step_id, spec, notes);
        let fut = self
            .frontend
            .spawn_headless(spec, token.clone(), Some(sink));
        tokio::pin!(fut);
        let timer = async {
            match timeout {
                Some(d) => tokio::time::sleep(d).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(timer);
        let watcher = async {
            match &watch {
                None => std::future::pending::<()>().await,
                Some(path) => loop {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if let Some(now) = stat_of(path) {
                        let changed = before.is_none_or(|b| b != now);
                        if changed && now.0 > 0 {
                            return;
                        }
                    }
                },
            }
        };
        tokio::pin!(watcher);
        let (mut timed_out, mut completed) = (false, false);
        let code = loop {
            tokio::select! {
                r = &mut fut => break r?,
                () = &mut timer, if !timed_out && !completed => { timed_out = true; token.cancel(); }
                () = &mut watcher, if !completed && !timed_out => { completed = true; token.cancel(); }
            }
        };
        Ok((code, timed_out, completed))
    }

    // ---------------------------------------------------------------------
    // Per-kind execution
    // ---------------------------------------------------------------------

    fn prepare_interactive(
        &self,
        adapter: Adapter,
        step: &AgentStep,
    ) -> Result<Result<JsObject, Outcome>, String> {
        clear_step_file(&self.run_dir, &step.id, END_MARKER);
        clear_step_file(&self.run_dir, &step.id, AWAIT_STATE);
        clear_spawn_files(&self.run_dir, &step.id);
        if adapter.capabilities().session_id_capture {
            clear_step_file(&self.run_dir, &step.id, SESSION_CAPTURE);
        }
        let spec = adapter.interactive(step, &self.ctx())?;
        Ok(match self.write_files_or_fail(&spec, &step.id) {
            Some(failed) => Err(failed),
            None => Ok(spec),
        })
    }

    /// Meets a step's resolved MCP and plugin policy with the runner's listing and records
    /// the result on the context for the adapter. Only steps whose policy restricts
    /// something touch the listing; the others leave the context alone. Today only claude
    /// enforces; the other runners follow in their own stages.
    async fn apply_restrictions(&self, adapter: Adapter, step: &AgentStep) -> Result<(), String> {
        use crate::adapters::harness_catalog::{list_mcp_servers, list_plugins};
        use crate::config_home::host_config_home;
        use crate::engine::restrictions::{
            AppliedRestrictions, McpPolicy, PluginPolicy, copilot_mcp, copilot_tool_servers,
            expand_mcp_references, materialize_mcp, opencode_mcp, plugins_to_disable,
        };
        use crate::secret_store::SecretStore;
        if !matches!(
            adapter,
            Adapter::Claude | Adapter::Copilot | Adapter::Opencode
        ) {
            return Ok(());
        }
        let Some(mut policy) = self.st.borrow().ctx.restrictions.get(&step.id).cloned() else {
            return Ok(());
        };
        policy.mcp = expand_mcp_references(
            &step.id,
            &policy.mcp,
            || SecretStore::for_workspace(Path::new(&self.workspace), &host_config_home()).load(),
            &|name| std::env::var(name).ok(),
        )?;
        let tree = self.tree();
        let mut applied = AppliedRestrictions::default();
        if adapter == Adapter::Copilot {
            // Read once, for the MCP flags and for a `tools:` list under any policy but an
            // allow (which names its servers itself).
            let needs_listing = policy.mcp != McpPolicy::Unrestricted
                || (step.tools.is_some() && !matches!(policy.mcp, McpPolicy::Allow(_)));
            let listing = if needs_listing {
                Some(list_mcp_servers(adapter, &tree).await)
            } else {
                None
            };
            // Unrestricted MCP gives no flags (`copilot_mcp` answers `None`).
            if let Some(listing) = &listing
                && let Some((flags, degraded)) = copilot_mcp(&step.id, &policy.mcp, listing)?
            {
                applied.copilot_mcp = Some(flags);
                applied.degradations.extend(degraded);
            }
            if policy.plugins != PluginPolicy::Unrestricted {
                applied.degradations.push(
                    "plugin policy not applied: copilot has no per-session way to switch an installed plugin off, so every installed plugin stays on"
                        .to_string(),
                );
            }
            if step.tools.is_some() {
                match copilot_tool_servers(&policy.mcp, listing.as_ref()) {
                    Ok(servers) => applied.copilot_tool_servers = servers,
                    Err(reason) => applied.tools_unenforced = Some(reason),
                }
            }
        } else if adapter == Adapter::Opencode {
            if policy.mcp != McpPolicy::Unrestricted {
                let listing = list_mcp_servers(adapter, &tree).await;
                if let Some((entries, degraded)) = opencode_mcp(&step.id, &policy.mcp, &listing)? {
                    applied.opencode_mcp = Some(entries);
                    applied.degradations.extend(degraded);
                }
            }
            if policy.plugins != PluginPolicy::Unrestricted {
                applied.degradations.push(
                    "plugin policy not applied: opencode has no per-session way to switch a configured plugin off, so every configured plugin stays on"
                        .to_string(),
                );
            }
        } else if let McpPolicy::Deny(names) = &policy.mcp {
            applied.denied_mcp = names.clone();
        } else if policy.mcp != McpPolicy::Unrestricted {
            let listing = list_mcp_servers(adapter, &tree).await;
            applied.mcp = materialize_mcp(&step.id, &policy.mcp, &listing)?;
        }
        if adapter == Adapter::Claude && policy.plugins != PluginPolicy::Unrestricted {
            let listing = list_plugins(adapter, &tree).await;
            applied.disabled_plugins = plugins_to_disable(&step.id, &policy.plugins, &listing)?;
        }
        if let Some(reason) = applied.degradation_reason() {
            self.emit(obj! {
                "type" => "run:degraded", "capability" => "agent-restrictions",
                "stepId" => step.id.as_str(), "reason" => reason,
            });
        }
        if let Some(reason) = &applied.tools_unenforced {
            self.emit(obj! {
                "type" => "run:degraded", "capability" => "tools",
                "stepId" => step.id.as_str(), "reason" => reason.as_str(),
            });
        }
        let mut st = self.st.borrow_mut();
        if applied.is_empty() {
            st.ctx.applied.remove(&step.id);
        } else {
            st.ctx.applied.insert(step.id.clone(), applied);
        }
        Ok(())
    }

    /// Builds the context pack (`context:`) of this execution of `step`, when it has
    /// one, for its prompt to carry (`RunCtx::context_packs`). Its inputs are the ones
    /// `execute_agent` gives the prompt: scoped to the frame, plus review findings.
    async fn prepare_context_pack(
        &self,
        step: &AgentStep,
        frame: Option<&Frame>,
    ) -> Option<ContextPack> {
        let Some(context) = effective_context(&self.effective, step) else {
            self.st.borrow_mut().ctx.context_packs.remove(&step.id);
            return None;
        };
        let mut scoped = step.clone();
        scoped.inputs = self.scope_inputs(&step.id, &step.inputs, frame);
        let inputs = self.with_findings(scoped, false).inputs.unwrap_or_default();
        let logs: HashSet<String> = flatten_steps(&self.effective.steps)
            .into_iter()
            .filter_map(|f| match f.step {
                Step::Command(c) if c.output.is_some() => Some(c.id.clone()),
                _ => None,
            })
            .collect();
        let pack =
            context_pack::build(&self.ctx(), &inputs, context, &logs, self.opts.dry_run).await;
        self.st
            .borrow_mut()
            .ctx
            .context_packs
            .insert(step.id.clone(), pack.text.clone());
        Some(pack)
    }

    async fn execute_agent(
        &self,
        step: &AgentStep,
        frame: Option<&Frame>,
    ) -> Result<Outcome, String> {
        let adapter = Adapter::get(step.runner_id()).expect("validated at start");
        if let Err(msg) = self.apply_restrictions(adapter, step).await {
            return Ok(self.fail(&msg, Some(&step.id)));
        }
        if let Some(reason) = budget_degradation(adapter, step) {
            self.emit(obj! {
                "type" => "run:degraded", "capability" => "budget",
                "stepId" => step.id.as_str(), "reason" => reason,
            });
        }
        if let Some(reason) = fallback_model_degradation(adapter, step) {
            self.emit(obj! {
                "type" => "run:degraded", "capability" => "fallback-model",
                "stepId" => step.id.as_str(), "reason" => reason,
            });
        }
        let artifact = artifact_path(&self.run_dir, &step.output, frame);
        self.record_artifact(&step.id, &artifact);
        ensure_artifact_dir(&artifact).map_err(|e| e.to_string())?;

        let mut eff = step.clone();
        eff.inputs = self.scope_inputs(&step.id, &step.inputs, frame);
        let pack = self.st.borrow().ctx.context_packs.get(&step.id).cloned();
        let inlined = pack.is_some()
            && effective_context(&self.effective, step)
                .is_some_and(|c| c.inputs == ContextInputs::Inline);
        let mut eff = self.with_findings(eff, inlined);
        let write_line = format!(
            "Write your '{}' artifact to: {}",
            step.output,
            to_workspace(&artifact, &self.tree())
        );
        if let Some(pack) = pack {
            // The prompt ends with what to produce: the pack goes between the task and
            // the verdict and artifact instructions. It is appended unrendered
            // (`agent_prompt`), so they travel with it.
            let mut closing = vec![pack];
            if eff.verdict == Some(true) {
                closing.push(VERDICT_INSTRUCTION.to_string());
            }
            if step.mode == StepMode::Headless {
                eff.prompt = headless_prompt(&step.id, step.writes, &self.ctx(), &eff.prompt);
                closing.push(write_line);
            }
            closing.retain(|part| !part.is_empty());
            self.st
                .borrow_mut()
                .ctx
                .context_packs
                .insert(step.id.clone(), closing.join("\n\n"));
        } else {
            if eff.verdict == Some(true) {
                eff.prompt = format!("{}\n\n{VERDICT_INSTRUCTION}", eff.prompt);
            }
            if step.mode == StepMode::Headless {
                eff.prompt = format!(
                    "{}\n\n{write_line}",
                    headless_prompt(&step.id, step.writes, &self.ctx(), &eff.prompt),
                );
            }
        }

        if self.opts.dry_run {
            if let Some(failed) = self.price_spawn(step) {
                return Ok(failed);
            }
            self.note_unknown_cost(adapter, step);
            let ctx = self.ctx();
            let main = if step.mode == StepMode::Interactive {
                adapter.interactive(&eff, &ctx)?
            } else {
                adapter.headless(&eff, &ctx)?
            };
            self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => main, "phase" => "main" });
            if step.mode == StepMode::Interactive {
                let mut harvest_ctx = ctx.clone();
                if adapter.capabilities().session_id_capture
                    && !ctx.session_ids.contains_key(&step.id)
                {
                    harvest_ctx
                        .session_ids
                        .insert(step.id.clone(), "<captured at runtime>".into());
                }
                let h = adapter.harvest(&eff, &harvest_ctx)?;
                self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => h, "phase" => "harvest" });
            }
            self.emit(
                obj! { "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => 0u32 },
            );
            return Ok(Outcome::Continue);
        }

        let as_step = Step::Agent(step.clone());
        let (before, head, failure) = self.guard_before(&as_step).await;
        if let Some(f) = failure {
            return Ok(self.fail(&f, Some(&step.id)));
        }

        // What the harvest said back, for a failure it does not explain itself.
        let mut harvest_reply = None;
        if step.mode == StepMode::Interactive {
            // Nothing left to spend: fail before a human puts work into the session.
            if let Some(failed) = self.price_spawn(step) {
                return Ok(failed);
            }
            self.note_unknown_cost(adapter, step);
            let main = match self.prepare_interactive(adapter, &eff)? {
                Ok(spec) => spec,
                Err(failed) => return Ok(failed),
            };
            let usage_mark = self.session_usage_mark(step, &main);
            self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => main.clone(), "phase" => "main" });
            let session_exit = self
                .frontend
                .run_interactive(&main, self.signal.child_token(), Box::new(|e| self.emit(e)))
                .await?;
            if !self.aborted() {
                self.record_session_usage(step, &main, &usage_mark);
            }
            let capture_fresh =
                adapter.capabilities().session_id_capture && !self.ctx().is_resumed(&step.id);
            if self.aborted() || session_exit != 0 {
                if capture_fresh {
                    self.record_capture(adapter, &eff).await;
                }
                if self.aborted() {
                    return Ok(self.cancelled());
                }
                return Ok(self.fail(
                    &format!(
                        "interactive step '{}' session exited with code {session_exit}",
                        step.id
                    ),
                    Some(&step.id),
                ));
            }
            if capture_fresh && self.record_capture(adapter, &eff).await.is_none() {
                return Ok(self.fail(
                    &format!(
                        "could not determine the {} session id for step '{}'; the artifact cannot be harvested",
                        step.runner_id(), step.id
                    ),
                    Some(&step.id),
                ));
            }
            // The harvest gets what the session (and earlier attempts) left.
            if let Some(failed) = self.price_spawn(step) {
                return Ok(failed);
            }
            let h_spec = adapter.harvest(&eff, &self.ctx())?;
            if let Some(failed) = self.write_files_or_fail(&h_spec, &step.id) {
                return Ok(failed);
            }
            self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => h_spec.clone(), "phase" => "harvest" });
            let timeout_ms = step.harvest_timeout_ms.unwrap_or(300_000);
            let notes = SpawnNotes::default();
            let (exit, timed_out, completed) = self
                .spawn_with(
                    &h_spec,
                    &step.id,
                    Some(Duration::from_millis(timeout_ms)),
                    Some(&artifact),
                    &notes,
                )
                .await?;
            if !completed && timed_out {
                return Ok(self.fail(
                    &format!(
                        "harvest for step '{}' timed out after {timeout_ms}ms",
                        step.id
                    ),
                    Some(&step.id),
                ));
            }
            if self.aborted() {
                return Ok(self.cancelled());
            }
            self.emit(obj! {
                "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => if completed { 0 } else { i64::from(exit) },
            });
            if let Some(failed) = self.over_budget(step, notes.budget_stop.get()) {
                return Ok(failed);
            }
            if !completed && exit != 0 {
                let base = format!("harvest for step '{}' exited with code {exit}", step.id);
                return Ok(self.fail(&with_last_error(base, &notes.error), Some(&step.id)));
            }
            harvest_reply = notes.reply.into_inner();
        } else {
            if let Some(failed) = self.price_spawn(step) {
                return Ok(failed);
            }
            self.note_unknown_cost(adapter, step);
            let spec = adapter.headless(&eff, &self.ctx())?;
            if let Some(failed) = self.write_files_or_fail(&spec, &step.id) {
                return Ok(failed);
            }
            self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => spec.clone(), "phase" => "main" });
            let notes = SpawnNotes::default();
            let (exit, timed_out, completed) = self
                .spawn_with(
                    &spec,
                    &step.id,
                    step.timeout_ms.map(Duration::from_millis),
                    Some(&artifact),
                    &notes,
                )
                .await?;
            if self.aborted() {
                return Ok(self.cancelled());
            }
            if timed_out && !completed {
                // `spawn_with` cancelled the spawn, which kills its process tree. This
                // returns before the after-the-fact budget check below, which is fine: the
                // step fails either way, what it spent is recorded, and the next attempt's
                // `price_spawn` counts it.
                let ms = step.timeout_ms.unwrap_or_default();
                self.emit(
                    obj! { "type" => "step:timeout", "stepId" => step.id.as_str(), "timeoutMs" => ms },
                );
                return Ok(self.fail(
                    &format!("agent step '{}' timed out after {ms}ms", step.id),
                    Some(&step.id),
                ));
            }
            self.emit(obj! {
                "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => if completed { 0 } else { i64::from(exit) },
            });
            if let Some(failed) = self.over_budget(step, notes.budget_stop.get()) {
                return Ok(failed);
            }
            if !completed && exit != 0 {
                let base = format!("step '{}' exited with code {exit}", step.id);
                return Ok(self.fail(&with_last_error(base, &notes.error), Some(&step.id)));
            }
        }
        if let Some(moved) = self.check_head(step, head).await {
            return Ok(self.fail(&moved, Some(&step.id)));
        }
        self.finish_step(&as_step, before, None, harvest_reply.as_deref())
            .await
    }

    /// A step with `max_budget_usd`: what its execution has recorded spending across
    /// every attempt of it in the run, and the budget. `None` without one.
    /// The budget is `max_budget_usd` plus what a resume's `--extra-budget` granted this
    /// execution (`extraBudgetUsd` on its row).
    fn budget_of(&self, step: &AgentStep) -> Option<(f64, f64)> {
        let budget = step.max_budget_usd? + self.journal.execution_extra_budget_usd(&step.id);
        Some((self.journal.execution_cost_usd(&step.id), budget))
    }

    /// Before any agent spawn, with a run budget: what the run may still spend; or, with
    /// nothing left, the run's stop (`budget-exhausted`, resumable). `Ok(None)` without a
    /// run budget.
    /// `step_spent` is the step's own budget figures, so a stop names both budgets
    /// when both have run out.
    fn run_budget_left(
        &self,
        step_id: &str,
        step_spent: Option<(f64, f64)>,
    ) -> Result<Option<f64>, Outcome> {
        let Some(budget) = self.run_budget else {
            return Ok(None);
        };
        let spent = self.journal.run_cost_usd();
        let left = budget - spent;
        if nothing_left(left) {
            return Err(self.run_exhausted(spent, budget, step_id, step_spent));
        }
        Ok(Some(left))
    }

    /// The run's stop on its run budget, resumable: `budget-exhausted`, or
    /// `run-and-step-budget` when the step's own `max_budget_usd` (`step_spent`: what it
    /// recorded, and its budget) has nothing left either.
    fn run_exhausted(
        &self,
        spent: f64,
        budget: f64,
        step_id: &str,
        step_spent: Option<(f64, f64)>,
    ) -> Outcome {
        match step_spent.filter(|(s, b)| nothing_left(b - s)) {
            Some((step_spent, step_budget)) => self.fail_for(
                &format!(
                    "run budget and step '{step_id}''s max_budget_usd exhausted: {} recorded of the run's {} budget, {} of the step's {}{}",
                    usd(spent),
                    usd(budget),
                    usd(step_spent),
                    usd(step_budget),
                    self.more_budget_hint()
                ),
                Some(step_id),
                Some(RUN_AND_STEP_BUDGET),
            ),
            None => self.fail_for(
                &format!(
                    "run budget exhausted: {} recorded of its {} budget{}",
                    usd(spent),
                    usd(budget),
                    self.more_budget_hint()
                ),
                Some(step_id),
                Some(BUDGET_EXHAUSTED),
            ),
        }
    }

    /// How to continue a run a budget stopped, ending its failure message.
    fn more_budget_hint(&self) -> String {
        format!(
            "; resume with more budget to continue (whiphand run --resume {} --extra-budget <usd>)",
            self.run_id
        )
    }

    /// Before every spawn of an agent step: the run budget, then the step's own. What
    /// the spawn may still spend (the smaller of the two) goes to the adapter
    /// (`ctx.budgets`); with nothing left of either, the run stops.
    fn price_spawn(&self, step: &AgentStep) -> Option<Outcome> {
        let mut left = match self.run_budget_left(&step.id, self.budget_of(step)) {
            Ok(left) => left,
            Err(stopped) => return Some(stopped),
        };
        if let Some((spent, budget)) = self.budget_of(step) {
            let step_left = budget - spent;
            if nothing_left(step_left) {
                return Some(self.fail_for(
                    &format!(
                        "step '{}' has no budget left: {} recorded of its max_budget_usd {}{}",
                        step.id,
                        usd(spent),
                        usd(budget),
                        self.more_budget_hint()
                    ),
                    Some(&step.id),
                    Some(STEP_BUDGET),
                ));
            }
            left = Some(left.map_or(step_left, |run_left| run_left.min(step_left)));
        }
        let run_capped = self
            .run_budget_remaining()
            .is_some_and(|run_left| left.is_some_and(|l| run_left <= l));
        {
            let mut st = self.st.borrow_mut();
            if run_capped {
                st.run_capped.insert(step.id.clone());
            } else {
                st.run_capped.remove(&step.id);
            }
        }
        if let Some(left) = left {
            self.st
                .borrow_mut()
                .ctx
                .budgets
                .insert(step.id.clone(), left);
        }
        None
    }

    /// With a run budget, the first spawn of the run whose cost is not recorded in USD
    /// (it counts $0) gets a `run:degraded` (`run-budget`), once per run.
    ///
    /// A claude interactive session's read carries only the token totals; its cost
    /// is counted from the harvest, whose `modelUsage` and cost cover the whole
    /// resumed session, an earlier run's spend included when it was resumed from one.
    fn note_unknown_cost(&self, adapter: Adapter, step: &AgentStep) {
        if self.run_budget.is_none() || self.unknown_cost_noted.get() {
            return;
        }
        let why = if adapter == Adapter::Copilot {
            "copilot reports premium requests, not a USD cost"
        } else if step.mode == StepMode::Interactive {
            "an interactive session records no USD cost (a claude harvest's is counted)"
        } else {
            return;
        };
        self.unknown_cost_noted.set(true);
        self.emit(obj! {
            "type" => "run:degraded", "capability" => "run-budget",
            "reason" => format!(
                "step '{}' is the first spawn the run budget cannot count: {why}, so it, and any later one like it, counts $0",
                step.id
            ),
        });
    }

    /// After a step's last spawn: its failure when what it recorded is over its budget
    /// (checked here for every runner, after the fact), or its runner stopped there.
    ///
    /// Claude is capped at the smaller of the run's and the step's remainder, so a stop
    /// there is the run budget's when the run's remainder was the cap it got (or the run
    /// budget is used up now): the run stops as `budget-exhausted`, or as
    /// `run-and-step-budget` when the step's own budget is used up too (a tie). Only a
    /// stop at the step's own remainder alone, or a recorded cost over `max_budget_usd`
    /// with run budget left, is `step-budget`.
    fn over_budget(&self, step: &AgentStep, stopped: bool) -> Option<Outcome> {
        let step_budget = self.budget_of(step);
        let over_step = step_budget.is_some_and(|(spent, budget)| spent > budget);
        if !stopped && !over_step {
            return None;
        }
        if let Some(budget) = self.run_budget {
            let spent = self.journal.run_cost_usd();
            let run_capped = self.st.borrow().run_capped.contains(&step.id);
            if nothing_left(budget - spent) || (stopped && run_capped) {
                return Some(self.run_exhausted(spent, budget, &step.id, step_budget));
            }
        }
        let (spent, budget) = step_budget?;
        let how = if stopped { "stopped at" } else { "went over" };
        Some(self.fail_for(
            &format!(
                "step '{}' {how} its max_budget_usd: {} recorded of {}{}",
                step.id,
                usd(spent),
                usd(budget),
                self.more_budget_hint()
            ),
            Some(&step.id),
            Some(STEP_BUDGET),
        ))
    }

    /// What is left of the run budget now, without stopping anything.
    fn run_budget_remaining(&self) -> Option<f64> {
        self.run_budget
            .map(|budget| budget - self.journal.run_cost_usd())
    }

    /// Where the session's own record ends before it runs, so only what this
    /// session adds to it is counted (see `session_usage`).
    fn session_usage_mark(&self, step: &AgentStep, spec: &JsObject) -> SessionMark {
        let Some(sid) = self.st.borrow().ctx.session_ids.get(&step.id).cloned() else {
            return SessionMark::default();
        };
        let cwd = spec.str_prop("cwd").unwrap_or_default();
        session_usage::mark(step.runner_id(), &sid, cwd, &UsageHomes::live())
    }

    /// An interactive session reports no spend of its own: once it has
    /// ended, its tokens are read from the runner's record of it and folded
    /// in as that spawn's usage, which the harvest's then adds to. When they
    /// cannot be read the step keeps whatever its harvest reports, and the
    /// run says so.
    ///
    /// A claude session's read carries only the token totals. The harvest
    /// resumes the session, so its `modelUsage` and cost cover the whole of
    /// it (and an earlier run's spend too, when the session was resumed from
    /// one), while its top-level token counts are its own turns only.
    fn record_session_usage(&self, step: &AgentStep, spec: &JsObject, mark: &SessionMark) {
        let sid = self.st.borrow().ctx.session_ids.get(&step.id).cloned();
        let cwd = spec.str_prop("cwd").unwrap_or_default();
        let read = session_usage::read(
            step.runner_id(),
            sid.as_deref().unwrap_or_default(),
            cwd,
            &UsageHomes::live(),
            mark,
        );
        match read {
            Ok(Some(usage)) => {
                self.emit(obj! { "type" => "step:progress", "stepId" => step.id.as_str(), "progress" => usage });
            }
            Ok(None) => {}
            Err(reason) => self.emit(obj! {
                "type" => "run:degraded", "capability" => "usage", "stepId" => step.id.as_str(),
                "reason" => format!("{reason}; the session's own usage is not recorded"),
            }),
        }
    }

    async fn record_capture(&self, adapter: Adapter, step: &AgentStep) -> Option<String> {
        let ctx = self.ctx();
        let captured = adapter.capture_session_id(step, &ctx).await?;
        self.st
            .borrow_mut()
            .ctx
            .session_ids
            .insert(step.id.clone(), captured.clone());
        self.emit(obj! { "type" => "step:session", "stepId" => step.id.as_str(), "sessionId" => captured.as_str() });
        Some(captured)
    }

    async fn execute_command(
        &self,
        step: &CommandStep,
        frame: Option<&Frame>,
    ) -> Result<Outcome, String> {
        let capture = step
            .output
            .as_ref()
            .map(|o| artifact_path(&self.run_dir, o, frame));
        if let Some(c) = &capture {
            self.record_artifact(&step.id, c);
            ensure_artifact_dir(c).map_err(|e| e.to_string())?;
        }
        let mut scoped = step.clone();
        scoped.inputs = self.scope_inputs(&step.id, &step.inputs, frame);
        let spec = command_spec(&scoped, &self.ctx(), capture.as_deref()).map_err(|e| e.0)?;
        if self.opts.dry_run {
            self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => spec, "phase" => "main" });
            self.emit(
                obj! { "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => 0u32 },
            );
            return Ok(Outcome::Continue);
        }
        if let Some(c) = &capture {
            let argv = spec::argv(&spec);
            std::fs::write(
                c,
                capture_header(step, argv.last().map_or("", String::as_str), frame),
            )
            .map_err(|e| e.to_string())?;
        }
        let as_step = Step::Command(step.clone());
        let (before, _, failure) = self.guard_before(&as_step).await;
        if let Some(f) = failure {
            return Ok(self.fail(&f, Some(&step.id)));
        }
        self.emit(obj! { "type" => "step:spawn", "stepId" => step.id.as_str(), "spec" => spec.clone(), "phase" => "main" });
        let spec = command::spawned(step, spec);
        let notes = SpawnNotes::default();
        let (exit, timed_out, _) = self
            .spawn_with(
                &spec,
                &step.id,
                step.timeout_ms.map(Duration::from_millis),
                None,
                &notes,
            )
            .await?;
        let timed_out = timed_out && !self.aborted();
        if self.aborted() {
            return Ok(self.cancelled());
        }
        self.emit(obj! { "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => i64::from(exit) });
        if let Some(c) = &capture {
            let tail = if timed_out {
                format!(
                    "\n(timed out after {}ms)\n",
                    step.timeout_ms.unwrap_or_default()
                )
            } else {
                capture_footer(exit)
            };
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(c)
                .map_err(|e| e.to_string())?;
            std::io::Write::write_all(&mut f, tail.as_bytes()).map_err(|e| e.to_string())?;
        }
        if timed_out {
            let ms = step.timeout_ms.unwrap_or_default();
            self.emit(
                obj! { "type" => "step:timeout", "stepId" => step.id.as_str(), "timeoutMs" => ms },
            );
            return Ok(self.fail(
                &format!("command step '{}' timed out after {ms}ms", step.id),
                Some(&step.id),
            ));
        }
        let v = verdict_from_exit(exit, step.expect_exit.as_deref());
        if step.verdict != Some(true) && v == "fail" {
            return Ok(self.fail(
                &format!("command step '{}' exited with code {exit}", step.id),
                Some(&step.id),
            ));
        }
        self.finish_step(&as_step, before, Some(v), None).await
    }

    async fn manual_extras(&self, frame: Option<&Frame>) -> ManualExtras {
        let Some(stage) = nearest_stage(frame) else {
            return ManualExtras::default();
        };
        let key = stage_frame_key(stage);
        let (exhausted, entry) = {
            let st = self.st.borrow();
            match st.stage_notes.get(&key) {
                None => return ManualExtras::default(),
                Some(n) => (n.exhausted.clone(), n.entry_snapshot.clone()),
            }
        };
        let mut notes: Vec<String> = exhausted
            .iter()
            .map(|(loop_id, _, iterations)| {
                format!("The review cycle '{loop_id}' never passed within {iterations} iterations — its findings are attached.")
            })
            .collect();
        if let Some(entry) = entry
            && let GitResult::Ok(now) = snapshot_tree(Path::new(&self.tree())).await
            && diff_snapshots(&entry, &now).is_empty()
        {
            notes.push("This stage produced no changes.".into());
        }
        ManualExtras {
            notes,
            force_inputs: exhausted.into_iter().map(|(_, until, _)| until).collect(),
        }
    }

    /// `attest:`: each file's path and SHA-256 as the human approved it.
    /// A file that cannot be read fails the gate: an approval of nothing
    /// must not read as an approval of something.
    fn attest(&self, step: &ManualStep) -> Result<Vec<JsValue>, String> {
        let scope = self.ctx().scope();
        let tree = self.tree();
        let mut out = Vec::new();
        for template in step.attest.iter().flatten() {
            let rendered = crate::template::render_template(template, &scope).map_err(|e| e.0)?;
            let path = if crate::node_path::is_absolute(&rendered) {
                rendered
            } else {
                crate::node_path::resolve(&crate::node_path::join(&[&tree, &rendered]))
            };
            let fwd = crate::path_form::to_fwd_abs(&path);
            let bytes = std::fs::read(&path).map_err(|e| {
                format!(
                    "cannot attest {fwd}: {}; the file this gate approves must exist when it is answered",
                    crate::process::launch::errno_name_of(&e)
                )
            })?;
            out.push(JsValue::Obj(obj! {
                "path" => fwd,
                "sha256" => crate::stage_check::sha256_hex(&bytes),
            }));
        }
        Ok(out)
    }

    async fn execute_manual(
        &self,
        step: &ManualStep,
        kind: &str,
        frame: Option<&Frame>,
    ) -> Result<Outcome, String> {
        let mut scoped = step.clone();
        scoped.inputs = self.scope_inputs(&step.id, &step.inputs, frame);
        let extras = self.manual_extras(frame).await;
        let (request, diff_unavailable) = build_manual_request(&scoped, kind, &self.ctx(), &extras)
            .await
            .map_err(|e| e.0)?;
        if let Some(reason) = diff_unavailable {
            self.emit(obj! { "type" => "run:degraded", "capability" => "diff", "stepId" => step.id.as_str(), "reason" => reason });
        }
        let default_choice = request.prop("defaultChoice").to_js_string();
        let title = request.prop("title").to_js_string();
        let instructions = request.prop("instructions").to_js_string();
        if self.opts.dry_run {
            self.emit(obj! { "type" => "step:manual", "stepId" => step.id.as_str(), "request" => request });
            self.emit(obj! { "type" => "step:manual-resolved", "stepId" => step.id.as_str(), "choice" => default_choice });
            self.emit(
                obj! { "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => 0u32 },
            );
            if let Some(o) = &step.output {
                self.record_artifact(&step.id, &artifact_path(&self.run_dir, o, frame));
            }
            return Ok(Outcome::Continue);
        }
        if !self.frontend.can_run_manual() {
            return Ok(self.fail(
                &format!("step '{}': this frontend cannot run {kind} steps", step.id),
                Some(&step.id),
            ));
        }
        self.emit(obj! { "type" => "step:manual", "stepId" => step.id.as_str(), "request" => request.clone() });
        let answer = match self
            .frontend
            .run_manual(&request, self.signal.child_token())
            .await
        {
            Ok(a) => a,
            Err(message) => {
                if self.aborted() {
                    return Ok(self.cancelled());
                }
                return Ok(self.fail(&format!("step '{}': {message}", step.id), Some(&step.id)));
            }
        };
        if self.aborted() {
            return Ok(self.cancelled());
        }
        let attested = if answer.choice == "continue" && step.attest.is_some() {
            match self.attest(step) {
                Ok(list) => Some(list),
                Err(reason) => {
                    // The human did answer; the event says so, and that the
                    // answer was not recorded as an approval, and why.
                    self.emit(obj! { "type" => "step:manual-resolved", "stepId" => step.id.as_str(), "choice" => answer.choice.as_str(), "error" => reason.as_str() });
                    self.emit(obj! { "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => 1u32 });
                    return Ok(self.fail(
                        &format!("{kind} step '{}': {reason}", step.id),
                        Some(&step.id),
                    ));
                }
            }
        } else {
            None
        };
        let mut resolved = obj! { "type" => "step:manual-resolved", "stepId" => step.id.as_str(), "choice" => answer.choice.as_str() };
        if let Some(list) = attested {
            resolved.set("attested", JsValue::Arr(list));
        }
        self.emit(resolved);
        let code: u32 = if answer.choice == "abort" { 1 } else { 0 };
        self.emit(obj! { "type" => "step:done", "stepId" => step.id.as_str(), "exitCode" => code });
        if answer.choice == "abort" {
            return Ok(self.fail(
                &format!("{kind} step '{}' was declined", step.id),
                Some(&step.id),
            ));
        }
        if let Some(o) = &step.output {
            let path = artifact_path(&self.run_dir, o, frame);
            self.record_artifact(&step.id, &path);
            ensure_artifact_dir(&path).map_err(|e| e.to_string())?;
            let body = match step.capture {
                Some(crate::types::Capture::Review) => review_artifact(step, kind, &title, &answer),
                Some(crate::types::Capture::Note) => {
                    note_artifact(step, kind, &title, answer.note.as_deref().unwrap_or(""))
                }
                None => format!(
                    "# {title}\n\n{instructions}\n\n**Resolved:** {}\n",
                    answer.choice
                ),
            };
            std::fs::write(&path, body).map_err(|e| e.to_string())?;
        }
        let kind_step = if kind == "approval" {
            Step::Approval(step.clone())
        } else {
            Step::Manual(step.clone())
        };
        self.finish_step(
            &kind_step,
            None,
            Some(verdict_from_choice(&answer.choice)),
            None,
        )
        .await
    }

    fn execute_step<'s>(&'s self, step: &'s Step, frame: Option<Frame>) -> Step2<'s> {
        Box::pin(async move {
            let enclosing = {
                let mut st = self.st.borrow_mut();
                let prev = st.ctx.frame.take();
                st.ctx.frame = frame.clone();
                st.ctx.loop_frame = nearest_loop(frame.as_ref()).cloned();
                prev
            };
            let result = self.execute_step_inner(step, frame.as_ref()).await;
            {
                let mut st = self.st.borrow_mut();
                st.ctx.loop_frame = nearest_loop(enclosing.as_ref()).cloned();
                st.ctx.frame = enclosing;
            }
            result
        })
    }

    async fn execute_step_inner(
        &self,
        step: &Step,
        frame: Option<&Frame>,
    ) -> Result<Outcome, String> {
        match step {
            Step::Stages(s) => return self.execute_stages(s).await,
            Step::Loop(l) => return self.execute_loop(l).await,
            _ => {}
        }
        let idn = frame_identity(frame);
        let key = identity_key(step.id(), &idn);
        let already = self.st.borrow_mut().skippable.remove(&key);
        if let Some(done) = already {
            if let Some(a) = &done.artifact {
                self.record_artifact(step.id(), a);
            }
            if let Some(v) = &done.verdict {
                self.st
                    .borrow_mut()
                    .ctx
                    .verdicts
                    .insert(step.id().to_string(), v.clone());
            }
            let mut event = obj! { "type" => "step:skipped", "stepId" => step.id() };
            event.assign(&execution_fields(&idn));
            self.emit(event);
            if !carries_verdict(step, frame) {
                return Ok(Outcome::Continue);
            }
            if step.verdict() {
                self.st.borrow_mut().verdict = match done.verdict.as_deref() {
                    Some("pass") => Some("pass"),
                    Some("fail") => Some("fail"),
                    _ => None,
                };
            }
            return Ok(if done.verdict.as_deref() == Some("fail") {
                Outcome::VerdictFail
            } else {
                Outcome::Continue
            });
        }
        let pack = match step {
            Step::Agent(a) => self.prepare_context_pack(a, frame).await,
            _ => None,
        };
        let mut start =
            obj! { "type" => "step:start", "stepId" => step.id(), "kind" => step.kind() };
        if let Step::Agent(a) = step {
            start.set("runner", a.runner_id());
            start.set("model", a.model.clone());
            start.set("mode", a.mode.as_str());
        }
        if let Some(p) = &pack {
            start.set("contextPack", p.summary());
        }
        start.assign(&execution_fields(&idn));
        self.emit(start);
        if let Some(reason) = pack.and_then(|p| p.degraded) {
            self.emit(obj! { "type" => "run:degraded", "capability" => "context-pack", "stepId" => step.id(), "reason" => reason });
        }
        match step {
            Step::Agent(a) => {
                let outcome = self.execute_agent(a, frame).await;
                // The server definitions outlive the spawn only as long as the step does.
                clear_step_file(&self.run_dir, &a.id, MCP_CONFIG);
                clear_step_file(&self.run_dir, &a.id, COPILOT_MCP_CONFIG);
                {
                    let mut st = self.st.borrow_mut();
                    st.ctx.context_packs.remove(&a.id);
                    st.ctx.budgets.remove(&a.id);
                    st.run_capped.remove(&a.id);
                }
                outcome
            }
            Step::Command(c) => self.execute_command(c, frame).await,
            Step::Manual(m) => self.execute_manual(m, "manual", frame).await,
            Step::Approval(m) => self.execute_manual(m, "approval", frame).await,
            Step::Loop(_) | Step::Stages(_) => unreachable!(),
        }
    }

    // ---------------------------------------------------------------------
    // Loops
    // ---------------------------------------------------------------------

    async fn execute_loop(&self, lp: &crate::types::LoopStep) -> Result<Outcome, String> {
        let outer = self.st.borrow().ctx.frame.clone();
        let idn = frame_identity(outer.as_ref());
        let mut loop_event = JsObject::new();
        if let Some(l) = &idn.loop_id {
            loop_event.set("parentLoopId", l.as_str());
            loop_event.set("parentIteration", idn.iteration);
        }
        if let Some(s) = &idn.stage {
            loop_event.set("parentStage", s.as_str());
        }
        if !idn.outer_loops.is_empty() {
            loop_event.set("outerLoops", loop_refs_js(&idn.outer_loops));
        }
        let key = identity_key(&lp.id, &idn);
        let grant = self
            .opts
            .resume
            .as_ref()
            .and_then(|r| r.loop_budgets.get(&key))
            .copied();
        let closed = self
            .opts
            .resume
            .as_ref()
            .and_then(|r| r.closed_loops.get(&key))
            .copied();
        let max_iterations = closed
            .map(|c| c.budget)
            .or(self.opts.max_iterations)
            .or(grant.map(|g| g.budget))
            .or(lp.max_iterations)
            .unwrap_or(self.opts.config.loop_.max_iterations);
        if let Some(g) = grant
            && max_iterations <= g.completed
        {
            self.emit(obj! {
                "type" => "guard:warning",
                "message" => format!(
                    "loop '{}' has already completed {} iterations but this run allows only {max_iterations}, so it cannot pass",
                    lp.id, g.completed
                ),
            });
        }
        let event = |mut base: JsObject| {
            base.assign(&loop_event);
            base
        };
        self.emit(event(obj! { "type" => "loop:start", "loopId" => lp.id.as_str(), "maxIterations" => max_iterations }));
        let mut passed = false;
        let first_iteration = self
            .st
            .borrow()
            .loop_last_iteration
            .get(&key)
            .map_or(1, |k| k + 1);
        let last_allowed = first_iteration - 1 + max_iterations;
        let mut iteration = first_iteration;
        while iteration <= last_allowed && !passed {
            if self.aborted() {
                return Ok(self.cancelled());
            }
            self.st
                .borrow_mut()
                .loop_last_iteration
                .insert(key.clone(), iteration);
            self.emit(event(obj! {
                "type" => "loop:iteration", "loopId" => lp.id.as_str(), "iteration" => iteration, "maxIterations" => max_iterations,
            }));
            let frame = Frame::Loop(LoopFrame {
                id: lp.id.clone(),
                iteration,
                max_iterations,
                parent: outer.clone().map(Box::new),
            });
            for body in &lp.steps {
                if self.aborted() {
                    return Ok(self.cancelled());
                }
                let outcome = self.execute_step(body, Some(frame.clone())).await?;
                match outcome {
                    Outcome::StageExhausted => {
                        self.emit(event(obj! {
                            "type" => "loop:done", "loopId" => lp.id.as_str(), "iterations" => iteration, "passed" => false,
                        }));
                        return Ok(Outcome::StageExhausted);
                    }
                    Outcome::Done(r) => return Ok(Outcome::Done(r)),
                    _ => {}
                }
                if body.id() == lp.until {
                    passed = !matches!(outcome, Outcome::VerdictFail);
                    break;
                }
            }
            iteration += 1;
        }
        let iterations = iteration - 1;
        self.emit(event(obj! {
            "type" => "loop:done", "loopId" => lp.id.as_str(), "iterations" => iterations, "passed" => passed,
        }));
        {
            let mut st = self.st.borrow_mut();
            st.ctx.frame = outer.clone();
            st.ctx.loop_frame = nearest_loop(outer.as_ref()).cloned();
        }
        let stage = nearest_stage(outer.as_ref()).cloned();
        if passed {
            if let Some(s) = &stage
                && let Some(notes) = self
                    .st
                    .borrow_mut()
                    .stage_notes
                    .get_mut(&stage_frame_key(s))
            {
                notes.exhausted.retain(|(id, _, _)| id != &lp.id);
            }
            return Ok(Outcome::Continue);
        }
        if let Some(s) = &stage
            && lp.on_exhausted != Some(OnFindings::Interactive)
        {
            if let Some(notes) = self
                .st
                .borrow_mut()
                .stage_notes
                .get_mut(&stage_frame_key(s))
            {
                notes.exhausted.retain(|(id, _, _)| id != &lp.id);
                notes
                    .exhausted
                    .push((lp.id.clone(), lp.until.clone(), max_iterations));
            }
            return Ok(Outcome::StageExhausted);
        }
        if self.st.borrow().replan_loop.as_deref() == Some(key.as_str()) {
            return Ok(Outcome::VerdictFail);
        }
        let policy = lp.on_exhausted.unwrap_or(self.on_findings);
        let until_step = lp.steps.iter().find(|s| s.id() == lp.until);
        if policy == OnFindings::Interactive {
            match until_step {
                Some(s @ Step::Agent(_)) => {
                    if let Some(Outcome::Done(r)) = self.run_triage(s, None).await? {
                        return Ok(Outcome::Done(r));
                    }
                }
                _ => self.emit(obj! {
                    "type" => "guard:warning",
                    "message" => format!(
                        "loop '{}': on_exhausted 'interactive' needs an agent step as 'until'; '{}' is not one, so the findings just stand",
                        lp.id, lp.until
                    ),
                }),
            }
        }
        Ok(self.fail(
            &format!(
                "loop '{}' did not pass '{}' within {max_iterations} iterations",
                lp.id, lp.until
            ),
            Some(&lp.id),
        ))
    }

    // ---------------------------------------------------------------------
    // Stages
    // ---------------------------------------------------------------------

    fn stages_key(&self, id: &str, frame: Option<&Frame>) -> String {
        identity_key(id, &frame_identity(frame))
    }

    async fn stage_entry_snapshot(
        &self,
        stages: &crate::types::StagesStep,
    ) -> Result<Option<String>, Outcome> {
        match snapshot_tree(Path::new(&self.tree())).await {
            GitResult::Ok(t) => Ok(Some(t)),
            GitResult::Unavailable(reason) => {
                if flatten_steps(&stages.steps)
                    .iter()
                    .any(|f| is_guarded_step(f.step))
                {
                    return Err(self.fail(
                        &format!(
                            "stages step '{}' cannot run without its git write-guard, and git is unavailable: {reason}",
                            stages.id
                        ),
                        Some(&stages.id),
                    ));
                }
                self.emit(obj! {
                    "type" => "run:degraded", "capability" => "diff", "stepId" => stages.id.as_str(), "reason" => reason,
                });
                Ok(None)
            }
            GitResult::NotARepo => Ok(None),
        }
    }

    async fn execute_stages(&self, stages: &crate::types::StagesStep) -> Result<Outcome, String> {
        let outer = self.st.borrow().ctx.frame.clone();
        let pattern = render_template(&stages.items, &self.ctx().scope()).map_err(|e| e.0)?;
        let skey = self.stages_key(&stages.id, outer.as_ref());
        let mut completed: HashSet<String> = self
            .opts
            .resume
            .as_ref()
            .and_then(|r| r.stages_completed.get(&skey))
            .map(|v| v.iter().cloned().collect())
            .unwrap_or_default();
        let max_attempts = 1 + stages.max_retries.unwrap_or(DEFAULT_STAGE_RETRIES);
        let mut pending = self.seed_replans(&skey, outer.as_ref());
        let mut started = false;
        loop {
            if self.aborted() {
                return Ok(self.cancelled());
            }
            let list = match discover_stages(&self.tree(), &pattern) {
                Ok(l) => l,
                Err(e) => {
                    return Ok(self.fail(
                        &format!("stages step '{}': {e}", stages.id),
                        Some(&stages.id),
                    ));
                }
            };
            if !started {
                if list.is_empty() {
                    return Ok(self.fail(
                        &format!(
                            "stages step '{}' matched no stage files ({pattern})",
                            stages.id
                        ),
                        Some(&stages.id),
                    ));
                }
                let odd: HashSet<String> = odd_stage_names(&list).into_iter().collect();
                for s in list.iter().filter(|s| odd.contains(&s.id)) {
                    let base = s.path.rsplit(['/', '\\']).next().unwrap_or(&s.path);
                    self.emit(obj! {
                        "type" => "guard:warning", "stepId" => stages.id.as_str(),
                        "message" => format!("stage file '{base}' is not named NN-slug, so its position in the order is not obvious"),
                    });
                }
                self.emit(obj! { "type" => "stages:start", "id" => stages.id.as_str(), "total" => list.len() as u64 });
                started = true;
            }
            if let Some(p) = pending.take() {
                // The run stopped while replanning: go back into that round, not on to
                // another attempt at the rejected stage.
                let stage = list
                    .iter()
                    .find(|s| s.id == p.stage_id)
                    .cloned()
                    .unwrap_or_else(|| Stage {
                        index: p.index.unwrap_or(0),
                        total: list.len() as u64,
                        id: p.stage_id.clone(),
                        title: p.title.clone().unwrap_or_else(|| p.stage_id.clone()),
                        path: String::new(),
                    });
                let accepted: Vec<String> = list
                    .iter()
                    .filter(|s| completed.contains(&s.id))
                    .map(|s| s.path.clone())
                    .collect();
                if let Some(outcome) = self
                    .replan_round(
                        stages,
                        &stage,
                        &p.gate,
                        p.feedback.clone(),
                        &accepted,
                        outer.as_ref(),
                        false,
                    )
                    .await?
                {
                    return Ok(outcome);
                }
                continue;
            }
            let Some(stage) = next_stage(&list, &completed).cloned() else {
                break;
            };
            let mut rejected = None;
            if let Some(outcome) = self
                .run_stage(
                    stages,
                    &stage,
                    max_attempts,
                    outer.as_ref(),
                    &mut completed,
                    &mut rejected,
                )
                .await?
            {
                return Ok(outcome);
            }
            if let Some((gate, feedback)) = rejected {
                let accepted: Vec<String> = list
                    .iter()
                    .filter(|s| completed.contains(&s.id))
                    .map(|s| s.path.clone())
                    .collect();
                if let Some(outcome) = self
                    .replan_round(
                        stages,
                        &stage,
                        &gate,
                        feedback,
                        &accepted,
                        outer.as_ref(),
                        true,
                    )
                    .await?
                {
                    return Ok(outcome);
                }
            }
        }
        self.emit(obj! { "type" => "stages:done", "id" => stages.id.as_str(), "completed" => completed.len() as u64 });
        Ok(Outcome::Continue)
    }

    /// Seeds the counters a replan numbers on from with what a resumed run recorded, once
    /// the walk reaches the stages step (the planning loop before it has to be walked from
    /// its first iteration to skip what it finished). Returns the replan round the run
    /// stopped in, if any.
    fn seed_replans(
        &self,
        skey: &str,
        outer: Option<&Frame>,
    ) -> Option<crate::engine::resume::PendingReplan> {
        let resume = self.opts.resume.as_ref()?;
        let mut st = self.st.borrow_mut();
        for rp in resume.replans.get(skey)? {
            let target = self.stages_key(&rp.target, outer);
            if let Some(n) = resume.loop_last_iteration.get(&target) {
                let e = st.loop_last_iteration.entry(target).or_insert(0);
                *e = (*e).max(*n);
            }
            let stage = stage_budget_key(skey, &rp.stage_id);
            if let Some(n) = resume.stage_last_attempt.get(&stage) {
                let e = st.stage_last_attempt.entry(stage.clone()).or_insert(0);
                *e = (*e).max(*n);
            }
            st.replanned_stages.insert(stage);
        }
        resume.replan_pending.get(skey).cloned()
    }

    /// A human rejected `stage` at `gate` and the stages step names a replan loop: run
    /// that loop again with the feedback, then let the caller discover the stage files
    /// anew. `Some` ends the stages step (the loop did not pass, or the run ended).
    ///
    /// `announce` is false when a resume goes back into a round the journal already holds
    /// the `stages:replan` of.
    #[allow(clippy::too_many_arguments)]
    async fn replan_round(
        &self,
        stages: &crate::types::StagesStep,
        stage: &Stage,
        gate: &str,
        feedback: Option<String>,
        accepted: &[String],
        outer: Option<&Frame>,
        announce: bool,
    ) -> Result<Option<Outcome>, String> {
        let target_id = stages.replan.as_deref().expect("replan is set");
        if announce {
            self.emit(obj! {
                "type" => "stages:replan", "id" => stages.id.as_str(), "stageId" => stage.id.as_str(),
                "gate" => gate, "target" => target_id, "feedback" => feedback.clone(),
            });
        }
        let Some(target) = flatten_steps(&self.effective.steps)
            .into_iter()
            .map(|f| f.step)
            .find(|s| s.id() == target_id && matches!(s, Step::Loop(_)))
        else {
            return Ok(Some(self.fail(
                &format!(
                    "stages step '{}': replan loop '{target_id}' is not in the workflow",
                    stages.id
                ),
                Some(&stages.id),
            )));
        };
        let Step::Loop(target_loop) = target else {
            unreachable!()
        };
        let agents: Vec<String> = flatten_steps(&target_loop.steps)
            .iter()
            .filter_map(|f| match f.step {
                Step::Agent(a) => Some(a.id.clone()),
                _ => None,
            })
            .collect();
        let shown = feedback.as_deref().map(|p| to_workspace(p, &self.tree()));
        let note = crate::engine::replan::replan_note(stage, gate, shown.as_deref(), accepted);
        self.st
            .borrow_mut()
            .replanned_stages
            .insert(stage_budget_key(
                &self.stages_key(&stages.id, outer),
                &stage.id,
            ));
        {
            let mut st = self.st.borrow_mut();
            for id in &agents {
                let mut notes = get_vec(&st.extra_notes, id);
                notes.push(note.clone());
                set_vec(&mut st.extra_notes, id, notes);
            }
        }
        self.st.borrow_mut().replan_loop = Some(self.stages_key(target_id, outer));
        let outcome = self.execute_step(target, outer.cloned()).await;
        self.st.borrow_mut().replan_loop = None;
        {
            let mut st = self.st.borrow_mut();
            for id in &agents {
                let mut notes = get_vec(&st.extra_notes, id);
                if let Some(i) = notes.iter().position(|n| n == &note) {
                    notes.remove(i);
                }
                set_vec(&mut st.extra_notes, id, notes);
            }
        }
        match outcome? {
            Outcome::Continue => Ok(None),
            Outcome::Done(r) => Ok(Some(Outcome::Done(r))),
            _ => Ok(Some(self.fail(
                &format!(
                    "stages step '{}': replan after stage {} of {} ('{}') was rejected, but loop '{target_id}' did not pass",
                    stages.id, stage.index, stage.total, stage.title
                ),
                Some(&stages.id),
            ))),
        }
    }

    /// Runs one stage to acceptance. With a replan loop named, a rejection at a gate ends
    /// the stage at once: it is left in `rejected` (gate id, its artifact path), not
    /// retried and not added to `completed`.
    async fn run_stage(
        &self,
        stages: &crate::types::StagesStep,
        stage: &Stage,
        max_attempts: u64,
        outer: Option<&Frame>,
        completed: &mut HashSet<String>,
        replan_rejection: &mut Option<(String, Option<String>)>,
    ) -> Result<Option<Outcome>, String> {
        if let Err(e) = assert_artifact(&stage.path, &to_workspace(&stage.path, &self.workspace)) {
            let base = stage.path.rsplit(['/', '\\']).next().unwrap_or(&stage.path);
            return Ok(Some(self.fail(
                &format!(
                    "stages step '{}': stage file '{base}' cannot be used: {}",
                    stages.id, e.message
                ),
                Some(&stages.id),
            )));
        }
        let resume_key = stage_budget_key(&self.stages_key(&stages.id, outer), &stage.id);
        let resume = self.opts.resume.as_ref();
        let granted = resume
            .and_then(|r| r.stage_budgets.get(&resume_key))
            .copied();
        let allowed = granted.unwrap_or(max_attempts);
        let interrupted_attempt = resume
            .and_then(|r| r.stages_interrupted.get(&resume_key))
            .copied();

        let saved = {
            let st = self.st.borrow();
            (
                st.ctx.artifacts.clone(),
                st.ctx.verdicts.clone(),
                st.extra_findings.clone(),
                st.extra_notes.clone(),
                st.verdict,
            )
        };
        let restore = || {
            let mut st = self.st.borrow_mut();
            st.ctx.artifacts = saved.0.clone();
            st.ctx.verdicts = saved.1.clone();
            st.extra_findings = saved.2.clone();
            st.extra_notes = saved.3.clone();
            st.verdict = saved.4;
        };
        let implementers: Vec<String> = flatten_steps(&stages.steps)
            .iter()
            .filter_map(|f| match f.step {
                Step::Agent(a) if a.writes => Some(a.id.clone()),
                _ => None,
            })
            .collect();
        let tell_implementers = |note: &str| {
            let mut st = self.st.borrow_mut();
            for id in &implementers {
                let mut notes = get_vec(&st.extra_notes, id);
                notes.push(note.to_string());
                set_vec(&mut st.extra_notes, id, notes);
            }
        };
        let body_ids: Vec<String> = flatten_steps(&stages.steps)
            .iter()
            .map(|f| f.step.id().to_string())
            .collect();
        let resumed_stage = resume.is_some_and(|r| r.stages_started.contains(&resume_key))
            || granted.is_some()
            || interrupted_attempt.is_some();
        let entry = if self.opts.dry_run || resumed_stage {
            None
        } else {
            match self.stage_entry_snapshot(stages).await {
                Ok(t) => t,
                Err(failed) => return Ok(Some(failed)),
            }
        };
        let mut rejection: Option<(String, Option<String>)> = None;
        // A stage built again after a replan numbers its attempts on, so no attempt
        // folder or execution key is reused.
        let last_attempt = self
            .st
            .borrow()
            .stage_last_attempt
            .get(&resume_key)
            .copied();
        let first_attempt = last_attempt.map_or(1, |k| k + 1);
        // Attempts numbered on from the recorded ones leave no attempt number to match an
        // interrupted one: the first attempt of this build stands in for it.
        let interrupted_attempt = match (last_attempt, interrupted_attempt) {
            (Some(_), Some(_)) if resume.is_some() => Some(first_attempt),
            (_, other) => other,
        };
        for attempt in first_attempt..first_attempt + allowed {
            if attempt > first_attempt {
                restore();
            }
            self.st
                .borrow_mut()
                .stage_last_attempt
                .insert(resume_key.clone(), attempt);
            {
                let mut st = self.st.borrow_mut();
                for id in &body_ids {
                    st.ctx.artifacts.remove(id);
                    st.ctx.verdicts.remove(id);
                }
                st.ctx
                    .artifacts
                    .insert(STAGE_REF.to_string(), stage.path.clone());
                if let Some((gate_id, path)) = &rejection {
                    st.ctx.verdicts.insert(gate_id.clone(), "fail".into());
                    if let Some(p) = path {
                        st.ctx.artifacts.insert(gate_id.clone(), p.clone());
                        if let Some(target) = stage_retry_target(&stages.steps, gate_id) {
                            set_vec(&mut st.extra_findings, &target.id, vec![gate_id.clone()]);
                        }
                    }
                }
            }
            if attempt == first_attempt && self.st.borrow().replanned_stages.contains(&resume_key) {
                tell_implementers(&crate::engine::replan::rebuilt_stage_note());
            }
            if Some(attempt) == interrupted_attempt {
                tell_implementers(
                    "A previous attempt was interrupted; reconcile whatever it left in the tree.",
                );
            }
            if let Some(g) = granted
                && attempt == g
                && Some(attempt) != interrupted_attempt
            {
                tell_implementers(&format!(
                    "A human has just been through the tree in a triage session after this stage was rejected {} times; build on the tree as it is now.",
                    g - 1
                ));
            }
            self.emit(obj! {
                "type" => "stages:item", "id" => stages.id.as_str(), "index" => stage.index, "total" => stage.total,
                "stageId" => stage.id.as_str(), "title" => stage.title.as_str(), "attempt" => attempt, "maxAttempts" => allowed,
            });
            let sf = StageFrame {
                id: stages.id.clone(),
                stage: stage.clone(),
                attempt,
                max_attempts: allowed,
                parent: outer.cloned().map(Box::new),
            };
            self.st.borrow_mut().stage_notes.insert(
                stage_frame_key(&sf),
                StageNotes {
                    exhausted: Vec::new(),
                    entry_snapshot: entry.clone(),
                },
            );
            let frame = Frame::Stage(sf);
            let mut rejected = false;
            for body in &stages.steps {
                if self.aborted() {
                    return Ok(Some(self.cancelled()));
                }
                match self.execute_step(body, Some(frame.clone())).await? {
                    Outcome::StageExhausted => continue,
                    Outcome::VerdictFail => {
                        if body.as_manual().is_some() {
                            let path = self.st.borrow().ctx.artifacts.get(body.id()).cloned();
                            rejection = Some((body.id().to_string(), path));
                            rejected = true;
                            break;
                        }
                        continue;
                    }
                    Outcome::Done(r) => return Ok(Some(Outcome::Done(r))),
                    Outcome::Continue => {}
                }
            }
            if rejected && stages.replan.is_some() {
                restore();
                *replan_rejection = rejection;
                return Ok(None);
            }
            if !rejected {
                completed.insert(stage.id.clone());
                self.emit(obj! { "type" => "stages:accepted", "id" => stages.id.as_str(), "stageId" => stage.id.as_str() });
                restore();
                return Ok(None);
            }
        }
        let (gate_id, gate_path) = rejection.expect("out of attempts means at least one rejection");
        self.emit(obj! {
            "type" => "stages:exhausted", "id" => stages.id.as_str(), "stageId" => stage.id.as_str(), "attempts" => allowed,
        });
        match stage_retry_target(&stages.steps, &gate_id) {
            None => self.emit(obj! {
                "type" => "guard:warning", "stepId" => stages.id.as_str(),
                "message" => format!(
                    "stages step '{}': no writes: true agent step before '{gate_id}', so stage '{}' has no session to hand over to",
                    stages.id, stage.id
                ),
            }),
            Some(target) => {
                let findings = stage_findings_id(&stages.steps, &gate_id)
                    .and_then(|id| self.st.borrow().ctx.artifacts.get(&id).cloned());
                let mut parts = vec![
                    format!(
                        "Stage {} of {} ('{}') was rejected {allowed} times, so its retries have run out. The stage file is {}.",
                        stage.index, stage.total, stage.title, stage.path
                    ),
                    "A previous attempt's work is in the working tree.".to_string(),
                ];
                if let Some(f) = findings {
                    parts.push(format!("The last review's findings are in {f}."));
                }
                if let Some(p) = gate_path {
                    parts.push(format!("The last rejection note is in {p}."));
                }
                parts.push("Read them and work with me to finish this stage.".into());
                let target_step = Step::Agent(target.clone());
                if let Some(Outcome::Done(r)) = self.run_triage(&target_step, Some(parts.join(" "))).await? {
                    return Ok(Some(Outcome::Done(r)));
                }
            }
        }
        Ok(Some(self.fail(
            &format!(
                "stages step '{}': stage {} of {} ('{}') was rejected {allowed} times",
                stages.id, stage.index, stage.total, stage.title
            ),
            Some(&stages.id),
        )))
    }

    /// The `on_findings: interactive` handoff: a live session seeded with the findings.
    async fn run_triage(
        &self,
        source: &Step,
        prompt: Option<String>,
    ) -> Result<Option<Outcome>, String> {
        let Step::Agent(src) = source else {
            return Ok(None);
        };
        let prompt = prompt.unwrap_or_else(|| {
            let path = self.st.borrow().ctx.artifacts.get(&src.id).cloned().unwrap_or_else(|| "undefined".into());
            format!("The review found problems. The findings are in {path}. Read them and work with me to resolve them.")
        });
        let adapter = Adapter::get(src.runner_id()).expect("validated at start");
        if let Err(stopped) = self.run_budget_left(&src.id, None) {
            return Ok(Some(stopped));
        }
        let triage = AgentStep {
            id: format!("{}-triage", src.id),
            mode: StepMode::Interactive,
            writes: true,
            verdict: None,
            prompt,
            ..src.clone()
        };
        if adapter.capabilities().session_id_injection {
            self.st
                .borrow_mut()
                .ctx
                .session_ids
                .insert(triage.id.clone(), crate::random::uuid_v4());
        }
        self.note_unknown_cost(adapter, &triage);
        let spec = match self.prepare_interactive(adapter, &triage)? {
            Ok(s) => s,
            Err(failed) => return Ok(Some(failed)),
        };
        self.frontend
            .run_interactive(&spec, self.signal.child_token(), Box::new(|e| self.emit(e)))
            .await?;
        if self.aborted() {
            return Ok(Some(self.cancelled()));
        }
        Ok(None)
    }
}

/// What a headless spawn's output said about how it went, kept for the
/// failure message: the reason it gave for failing, and (a harvest only) its
/// reply.
#[derive(Default)]
struct SpawnNotes {
    error: RefCell<Option<String>>,
    reply: RefCell<Option<String>>,
    /// The runner said it stopped at its `--max-budget-usd`.
    budget_stop: Cell<bool>,
}

/// Why a step's `max_budget_usd` is not capped by its runner, if it is not: only a
/// headless claude spawn takes a cap. A runner that reports a USD cost is checked after
/// the fact; copilot reports none, so its steps are never failed for cost.
fn budget_degradation(adapter: Adapter, step: &AgentStep) -> Option<&'static str> {
    step.max_budget_usd?;
    let interactive = step.mode == StepMode::Interactive;
    match adapter {
        Adapter::Claude if !interactive => None,
        Adapter::Claude => Some(
            "an interactive claude session takes no spending cap and records no cost; its harvest is capped at what is left",
        ),
        Adapter::Copilot => Some(
            "copilot reports premium requests, not a USD cost, so max_budget_usd is not checked",
        ),
        Adapter::Opencode if interactive => Some(
            "opencode takes no spending cap and its session's cost is not read; the step fails after it ends if its recorded cost is over max_budget_usd",
        ),
        Adapter::Opencode => Some(
            "opencode takes no spending cap; the step fails after it ends if its recorded cost is over max_budget_usd",
        ),
    }
}

/// Why a step's `fallback_model` is not passed to its runner: only claude takes one
/// (`--fallback-model`); the others run on `model` alone. `None` without the field.
fn fallback_model_degradation(adapter: Adapter, step: &AgentStep) -> Option<&'static str> {
    step.fallback_model.as_ref()?;
    match adapter {
        Adapter::Claude => None,
        Adapter::Copilot => {
            Some("copilot has no fallback model flag; the step runs on its model alone")
        }
        Adapter::Opencode => {
            Some("opencode has no fallback model flag; the step runs on its model alone")
        }
    }
}

/// Whether a budget's remainder is gone: under the hundredth of a cent
/// `--max-budget-usd` could still be given.
fn nothing_left(left: f64) -> bool {
    budget_text(left).parse::<f64>().unwrap_or(0.0) <= 0.0
}

/// A dollar figure in a budget failure: to the hundredth of a cent, trailing zeros off.
fn usd(amount: f64) -> String {
    format!("${}", budget_text(amount))
}

/// How much of a harvest's reply a failure message quotes.
const REPLY_MAX_CHARS: usize = 300;

/// `message`, then the harvest's reply on one line and cut to a readable
/// length: why it wrote no artifact is usually in what it said.
fn with_reply(message: String, reply: Option<&str>) -> String {
    let Some(reply) = reply else { return message };
    let flat = reply.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.is_empty() {
        return message;
    }
    let quoted = if flat.chars().count() > REPLY_MAX_CHARS {
        let cut: String = flat.chars().take(REPLY_MAX_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        flat
    };
    format!("{message} (the harvest replied: {quoted})")
}

fn with_last_error(message: String, last: &RefCell<Option<String>>) -> String {
    match last.borrow().as_ref() {
        Some(e) => format!("{message}: {e}"),
        None => message,
    }
}

/// `(size, mtimeMs)` of a file, when it exists.
fn stat_of(path: &str) -> Option<(u64, u128)> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some((m.len(), mtime))
}
