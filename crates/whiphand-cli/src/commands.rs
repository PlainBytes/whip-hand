//! The commands (`commands/*.ts` and the inline ones in `program.ts`).
//! Usage errors exit 2; a run that legitimately failed exits 1; anything
//! thrown in TS is a `Thrown`, which `main` prints and exits 1 with.

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;
use whiphand_core::canonicalize::open_workspace;
use whiphand_core::config::{
    Actor, Actors, CONFIG_KEYS, PartialConfig, WorkspaceConfig, config_to_js, default_config,
    diff_config_layer, is_valid_actor_name, load_config_layer, load_workspace_config, merge_config,
    partial_config_to_js, unset_config_key,
};
use whiphand_core::config_home::global_workflows_dir;
use whiphand_core::config_home::{global_config_path, host_config_home};
use whiphand_core::doctor::config::{global_doctor_config_path, load_doctor_config};
use whiphand_core::doctor::tools::{detect_tools, doctor_report};
use whiphand_core::durable_fs::{rename_replacing, temp_name_for};
use whiphand_core::engine::attachments::{AttachmentSource, validate_attachments};
use whiphand_core::engine::resume::{ResumePlan, plan_resume};
use whiphand_core::engine::runner::{RunError, RunOptions, run_workflow};
use whiphand_core::engine::worktree::{
    RemoveWorktree, busy_run, lock_claims, record_from_manifest, remove_sync, sharing_runs,
};
use whiphand_core::js::number_to_string;
use whiphand_core::migrate::{MigrateRefusal, migrate_workflow_text};
use whiphand_core::node_path;
use whiphand_core::process::container::Container;
use whiphand_core::scaffold::{
    InitOptions, InitWorkflows, ScaffoldError, check_shipped_names, create_workflow,
    create_workflow_from_text, existing_storage, init_workspace, restore_workflows as restore,
    shipped_workflow_status,
};
use whiphand_core::schema::{
    WorkflowError, check_workflow_text, parse_workflow, unattended_problems,
    validate_workflow_warnings,
};
use whiphand_core::storage::Storage;
use whiphand_core::storage::{data_dir, resolve_layout};
use whiphand_core::store::runs::{get_run, rename_run, runs_dir};
use whiphand_core::types::{OnFindings, RunBudget, Scope, Workflow};
use whiphand_core::work_dir::{list_work_dirs, run_repo_dir, validate_subdir};
use whiphand_core::workspace::{parse_input_pairs, resolve_workflow_path};
use whiphand_core::yaml_emit::stringify_yaml;

use crate::io::{err_line, out_line, out_raw};
use crate::prompt::Prompter;
use crate::render::{RenderOptions, Renderer, Sinks};
use crate::restriction_flags::parse_restriction_flags;
use crate::tty::{Echo, EventSink, Tty};

/// Usage errors exit 2, a failed run 1.
pub const USAGE_ERROR: i32 = 2;

/// What TS let escape to `main`'s catch: printed as `<name>: <message>`, exit 1.
#[derive(Debug)]
pub struct Thrown {
    pub name: &'static str,
    pub message: String,
}

impl Thrown {
    pub fn error(message: impl Into<String>) -> Self {
        Thrown {
            name: "Error",
            message: message.into(),
        }
    }
}

impl From<WorkflowError> for Thrown {
    fn from(e: WorkflowError) -> Self {
        Thrown {
            name: "WorkflowError",
            message: e.to_string(),
        }
    }
}

pub type CmdResult = Result<i32, Thrown>;

pub(crate) fn workspace_config(workdir: &str) -> Result<WorkspaceConfig, Thrown> {
    Ok(load_workspace_config(
        Path::new(workdir),
        &host_config_home(),
    )?)
}

// ---------------------------------------------------------------- doctor

pub async fn doctor(dir: &str) -> CmdResult {
    let config = load_doctor_config(&global_doctor_config_path())?;
    let workdir = node_path::resolve(dir);
    let statuses = detect_tools(&config, Some(&workdir)).await?;
    out_line(&doctor_report(&statuses));
    // CLI-only, after everything the desktop's doctor shares: this copy and
    // its update status, from the cached state (no network).
    let exe = std::env::current_exe().ok();
    out_line("");
    out_line(&crate::update::check::doctor_section(
        &crate::update::check::Context::host(),
        exe.as_deref(),
    ));
    Ok(0)
}

// ---------------------------------------------------------------- init / new-workflow

/// Asks `question` on stderr and reads one line from stdin; an empty or
/// unrecognised answer is `default`, the first of `choices`.
fn ask_choice(question: &str, choices: [&str; 2]) -> String {
    use std::io::{BufRead, Write};
    eprint!(
        "{question} [{}/{}] ({}): ",
        choices[0], choices[1], choices[0]
    );
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    let answer = line.trim().to_lowercase();
    choices
        .into_iter()
        .find(|c| !answer.is_empty() && c.starts_with(&answer))
        .unwrap_or(choices[0])
        .to_string()
}

pub fn init(storage: Option<&str>, workflows: Option<&str>, dir: &str) -> CmdResult {
    use std::io::IsTerminal;
    let workdir = node_path::resolve(dir);
    let home = host_config_home();
    let interactive = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let existing = existing_storage(&workdir, &home);
    let storage = match (storage, existing) {
        (Some(s), _) => s.to_string(),
        (None, Some(s)) => if s == Storage::User { "user" } else { "local" }.to_string(),
        (None, None) if interactive => ask_choice(
            "Keep whiphand data in the workspace (local) or in your user folder (user)?",
            ["local", "user"],
        ),
        (None, None) => "local".to_string(),
    };
    let workflows = match workflows {
        Some(w) => w.to_string(),
        None if interactive => ask_choice(
            "Copy the starter workflows into this workspace (local) or use the global ones (global)?",
            ["local", "global"],
        ),
        None => "local".to_string(),
    };
    let opts = InitOptions {
        storage: if storage == "user" {
            Storage::User
        } else {
            Storage::Local
        },
        workflows: if workflows == "global" {
            InitWorkflows::Global
        } else {
            InitWorkflows::Local
        },
    };
    let out = init_workspace(&workdir, &home, opts).map_err(|e| Thrown::error(e.to_string()))?;
    let layout = resolve_layout(Path::new(&workdir), &home);
    let data = match opts.storage {
        Storage::Local => layout.project_dir.display().to_string(),
        Storage::User => layout.user_dir.display().to_string(),
    };
    let flows = match opts.workflows {
        InitWorkflows::Local => format!("{data}/workflows"),
        InitWorkflows::Global => global_workflows_dir(&home).display().to_string(),
    };
    let mut lines: Vec<String> = if out.created.is_empty() {
        vec!["workspace already initialized — nothing to do".to_string()]
    } else {
        out.created.iter().map(|p| format!("created {p}")).collect()
    };
    lines.push(format!("data: {data}"));
    lines.push(format!("workflows: {flows}"));
    out_line(&lines.join("\n"));
    Ok(0)
}

/// The text `new-workflow --from` saves: stdin for `-`, otherwise the file,
/// relative to the working folder as `validate`'s paths are.
fn read_from_source(from: &str, workdir: &str) -> Result<String, String> {
    if from == "-" {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cannot read stdin: {e}"))?;
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let path = Path::new(workdir).join(from);
    std::fs::read(&path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| {
            whiphand_core::process::launch::node_error_message(&e, &path.to_string_lossy())
        })
}

/// `whiphand new-workflow <name> [--from <file> [--replace]]`. Without
/// `--from` it scaffolds the `iterate` template. With it, the file is
/// validated and saved under `name`; a file with problems prints them on
/// stderr and exits 1 with nothing written, and an unreadable one is a
/// usage error.
pub fn new_workflow(
    name: &str,
    from: Option<&str>,
    replace: bool,
    global: bool,
    workspace: bool,
    dir: &str,
) -> CmdResult {
    let scope = if global {
        Scope::Global
    } else if workspace {
        Scope::Workspace
    } else {
        Scope::Project
    };
    let workdir = node_path::resolve(dir);
    let home = host_config_home();
    let Some(from) = from else {
        let path = create_workflow(&workdir, name, scope, &home)
            .map_err(|e| Thrown::error(e.to_string()))?;
        out_line(&format!("created {path}"));
        return Ok(0);
    };
    let text = match read_from_source(from, &workdir) {
        Ok(text) => text,
        Err(message) => {
            err_line(&format!("✘ {message}"));
            return Ok(USAGE_ERROR);
        }
    };
    match create_workflow_from_text(&workdir, name, &text, scope, &home, replace) {
        Ok(path) => {
            out_line(&format!("created {path}"));
            Ok(0)
        }
        Err(ScaffoldError::Invalid(problems)) => {
            let n = problems.len();
            let mut lines: Vec<String> = problems.iter().map(|p| format!("error: {p}")).collect();
            lines.push(format!(
                "✘ {} — {n} problem{}; nothing written",
                if from == "-" { "stdin" } else { from },
                if n == 1 { "" } else { "s" }
            ));
            err_line(&lines.join("\n"));
            Ok(1)
        }
        Err(e) => Err(Thrown::error(e.to_string())),
    }
}

/// `whiphand restore-workflows [name…] [--replace | --list] [--global | --workspace]`:
/// writes the named (or all) starter workflows missing from the scope's
/// workflows dir, resets existing ones to stock only with `--replace`, and
/// prints one line per template. `--list` prints each one's status instead
/// and writes nothing. An unknown name is a usage error, with nothing written.
pub fn restore_workflows(
    names: &[String],
    replace: bool,
    list: bool,
    global: bool,
    workspace: bool,
    dir: &str,
) -> CmdResult {
    let scope = if global {
        Scope::Global
    } else if workspace {
        Scope::Workspace
    } else {
        Scope::Project
    };
    if let Err(e) = check_shipped_names(names) {
        err_line(&format!("✘ {e}"));
        return Ok(USAGE_ERROR);
    }
    let workdir = node_path::resolve(dir);
    let home = host_config_home();
    let wanted = |name: &str| names.is_empty() || names.iter().any(|n| n == name);
    let rows: Vec<(&str, String)> = if list {
        shipped_workflow_status(&workdir, &home, scope)
            .map_err(|e| Thrown::error(e.to_string()))?
            .into_iter()
            .filter(|w| wanted(w.name))
            .map(|w| (w.name, w.status.as_str().to_string()))
            .collect()
    } else {
        let targets = (!names.is_empty()).then_some(names);
        let all: Vec<String>;
        let replaced: &[String] = match (replace, targets) {
            (false, _) => &[],
            (true, Some(named)) => named,
            (true, None) => {
                all = whiphand_core::scaffold::shipped_workflow_names()
                    .into_iter()
                    .map(String::from)
                    .collect();
                &all
            }
        };
        restore(&workdir, &home, scope, targets, replaced)
            .map_err(|e| Thrown::error(e.to_string()))?
            .into_iter()
            .map(|r| {
                let outcome = r.outcome.as_str();
                let text = if outcome == "kept" {
                    "kept (exists; --replace resets it to stock)".to_string()
                } else {
                    outcome.to_string()
                };
                (r.name, text)
            })
            .collect()
    };
    let width = rows.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
    let lines: Vec<String> = rows
        .iter()
        .map(|(name, text)| format!("{name:<width$}  {text}"))
        .collect();
    out_line(&lines.join("\n"));
    Ok(0)
}

// ---------------------------------------------------------------- rename-run

pub fn rename(run_id: &str, name: &str, dir: &str) -> CmdResult {
    let workdir = node_path::resolve(dir);
    let config = workspace_config(&workdir)?;
    let (renamed, stored) = rename_run(&workdir, &config, run_id, Some(name));
    if !renamed {
        err_line(&format!(
            "✘ no run '{run_id}' under {}",
            config.artifacts_dir
        ));
        return Ok(USAGE_ERROR);
    }
    out_line(&match stored {
        None => format!("{run_id} — name cleared"),
        Some(n) => format!("{run_id} — {n}"),
    });
    Ok(0)
}

// ---------------------------------------------------------------- worktree remove

pub fn worktree_remove(run_id: &str, force: bool, dir: &str) -> CmdResult {
    let workdir = node_path::resolve(dir);
    let config = workspace_config(&workdir)?;
    let Some(run) = get_run(&workdir, &config, run_id) else {
        err_line(&format!(
            "✘ no run '{run_id}' under {}",
            config.artifacts_dir
        ));
        return Ok(USAGE_ERROR);
    };
    if run.status() == "running" {
        err_line(&format!("✘ run '{run_id}' is still running"));
        return Ok(1);
    }
    let Some(record) = record_from_manifest(&run.obj) else {
        err_line(&format!("✘ run '{run_id}' has no worktree"));
        return Ok(1);
    };
    // Held through the removal, so no run claims the worktree between the check and it.
    let _claims =
        lock_claims(&data_dir(&workdir, &config)).map_err(|e| Thrown::error(e.to_string()))?;
    if let Some(other) = busy_run(&workdir, &config, &record.path, None) {
        err_line(&format!(
            "✘ worktree {} is in use by run '{other}'",
            record.path
        ));
        return Ok(1);
    }
    let others = sharing_runs(&workdir, &config, &record.path, &[run_id.to_string()]);
    let also_used = if others.is_empty() {
        String::new()
    } else {
        format!(
            "; also used by run(s) {}; they can no longer be resumed",
            others.join(", ")
        )
    };
    match remove_sync(&run_repo_dir(&workdir, &run.obj), &record, force) {
        RemoveWorktree::Removed => {
            out_line(&format!(
                "removed {}; branch {} kept{also_used}",
                record.path, record.branch
            ));
            Ok(0)
        }
        RemoveWorktree::Absent => {
            out_line(&format!(
                "{} is already gone; branch {} kept{also_used}",
                record.path, record.branch
            ));
            Ok(0)
        }
        RemoveWorktree::Dirty(reason) => {
            err_line(&format!(
                "✘ {reason}\n  Commit or discard the changes in {}, or run `whiphand worktree remove {run_id} --force`.",
                record.path
            ));
            Ok(1)
        }
        RemoveWorktree::Failed(reason) => Err(Thrown::error(reason)),
    }
}

// ---------------------------------------------------------------- config

/// The `actors.*` forms each subcommand takes, as the unknown-key message lists them.
const GET_ACTOR_FORMS: &str = "actors.<name>, actors.<name>.runner|model|effort";
const SET_ACTOR_FORMS: &str = "actors.<name>.runner|model|effort";
const UNSET_ACTOR_FORMS: &str = "actors.<name>";

fn unknown_key_message(key: &str, actor_forms: &str) -> String {
    format!(
        "unknown config key '{key}' — want one of: {}, {actor_forms}",
        CONFIG_KEYS.join(", ")
    )
}

#[derive(Clone, Copy)]
enum ActorField {
    Runner,
    Model,
    Effort,
}

impl ActorField {
    fn name(self) -> &'static str {
        match self {
            ActorField::Runner => "runner",
            ActorField::Model => "model",
            ActorField::Effort => "effort",
        }
    }
}

/// A key as `whiphand config` addresses it.
enum ConfigKey<'a> {
    /// One of [`CONFIG_KEYS`].
    Setting,
    /// `actors.<name>`.
    Actor(&'a str),
    /// `actors.<name>.<field>`.
    ActorField(&'a str, ActorField),
}

/// `Err` is the message to print: an unknown key, or a bad actor name.
fn parse_key<'a>(key: &'a str, actor_forms: &str) -> Result<ConfigKey<'a>, String> {
    if CONFIG_KEYS.contains(&key) {
        return Ok(ConfigKey::Setting);
    }
    let unknown = || unknown_key_message(key, actor_forms);
    let rest = key.strip_prefix("actors.").ok_or_else(unknown)?;
    let (name, field) = match rest.split_once('.') {
        None => (rest, None),
        Some((name, field)) => {
            let field = match field {
                "runner" => ActorField::Runner,
                "model" => ActorField::Model,
                "effort" => ActorField::Effort,
                _ => return Err(unknown()),
            };
            (name, Some(field))
        }
    };
    if !is_valid_actor_name(name) {
        return Err(format!(
            "bad actor name '{name}' — an actor name is [A-Za-z0-9_-]+"
        ));
    }
    Ok(match field {
        None => ConfigKey::Actor(name),
        Some(field) => ConfigKey::ActorField(name, field),
    })
}

/// The field's value, `null` for a model or effort that isn't set.
fn read_actor_field(actor: &Actor, field: ActorField) -> String {
    let value = serde_json::to_value(actor).expect("an actor serializes");
    value[field.name()].as_str().unwrap_or("null").to_string()
}

/// The actor `config set actors.<name>.<field> <raw>` writes, starting from
/// `current`, with the names of the fields a change of runner cleared.
fn with_actor_field(
    current: Option<&Actor>,
    name: &str,
    field: ActorField,
    raw: &str,
) -> Result<(Actor, Vec<&'static str>), String> {
    let key = format!("actors.{name}.{}", field.name());
    if raw.is_empty() {
        return Err(format!("'{key}' cannot be empty"));
    }
    let mut cleared = Vec::new();
    if let ActorField::Runner = field {
        if raw == "null" {
            return Err(format!(
                "'{key}' cannot be null — `config unset actors.{name}` removes the actor from a layer"
            ));
        }
        let mut next = current.cloned().unwrap_or(Actor {
            runner: raw.to_string(),
            model: None,
            effort: None,
        });
        if next.runner != raw {
            next.runner = raw.to_string();
            if next.model.take().is_some() {
                cleared.push("model");
            }
            if next.effort.take().is_some() {
                cleared.push("effort");
            }
        }
        return Ok((next, cleared));
    }
    let Some(mut next) = current.cloned() else {
        return Err(format!(
            "no actor '{name}' — set actors.{name}.runner first"
        ));
    };
    let value = (raw != "null").then(|| raw.to_string());
    if let ActorField::Model = field {
        next.model = value;
    } else {
        next.effort = value
            .map(|v| serde_json::from_value(serde_json::Value::String(v)))
            .transpose()
            .map_err(|_| {
                format!("'{key}' must be one of: low, medium, high, xhigh, max, or 'null'")
            })?;
    }
    Ok((next, cleared))
}

fn read_leaf(config: &WorkspaceConfig, key: &str) -> String {
    match key {
        "defaults.runner" => config.defaults.runner.clone(),
        "on_findings" => on_findings_str(config.on_findings).to_string(),
        "loop.max_iterations" => config.loop_.max_iterations.to_string(),
        "artifacts_dir" => config.artifacts_dir.clone(),
        "runs.max_retained" => config
            .runs
            .max_retained
            .map_or_else(|| "null".to_string(), |n| n.to_string()),
        "runs.auto_name" => config.runs.auto_name.to_string(),
        "runs.max_attachment_mb" => number_to_string(config.runs.max_attachment_mb),
        _ => unreachable!("checked against CONFIG_KEYS"),
    }
}

fn on_findings_str(o: OnFindings) -> &'static str {
    match o {
        OnFindings::Report => "report",
        OnFindings::Loop => "loop",
        OnFindings::Interactive => "interactive",
    }
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `/^\d+(\.\d+)?$/`.
fn is_decimal(s: &str) -> bool {
    match s.split_once('.') {
        None => is_digits(s),
        Some((a, b)) => is_digits(a) && is_digits(b),
    }
}

/// The JS number a digit string reads as, saturated into u64.
fn digits_to_u64(s: &str) -> u64 {
    s.parse::<u64>().unwrap_or(u64::MAX)
}

/// Validates `raw` for `key` and lays it onto `config`.
fn with_leaf(config: &WorkspaceConfig, key: &str, raw: &str) -> Result<WorkspaceConfig, String> {
    let mut next = config.clone();
    match key {
        "defaults.runner" | "artifacts_dir" => {
            if raw.is_empty() {
                return Err(format!("'{key}' cannot be empty"));
            }
            if key == "artifacts_dir" {
                next.artifacts_dir = raw.to_string();
            } else {
                next.defaults.runner = raw.to_string();
            }
        }
        "on_findings" => {
            next.on_findings = match raw {
                "report" => OnFindings::Report,
                "loop" => OnFindings::Loop,
                "interactive" => OnFindings::Interactive,
                _ => return Err(format!("'{key}' must be one of: report, loop, interactive")),
            };
        }
        "loop.max_iterations" => {
            if !is_digits(raw) || digits_to_u64(raw) < 1 {
                return Err(format!("'{key}' must be a positive integer"));
            }
            next.loop_.max_iterations = digits_to_u64(raw);
        }
        "runs.max_retained" => {
            if raw == "null" {
                next.runs.max_retained = None;
            } else if !is_digits(raw) || digits_to_u64(raw) < 1 {
                return Err(format!(
                    "'{key}' must be a positive integer, or 'null' to keep every run"
                ));
            } else {
                next.runs.max_retained = Some(digits_to_u64(raw));
            }
        }
        "runs.auto_name" => {
            next.runs.auto_name = match raw {
                "true" => true,
                "false" => false,
                _ => return Err(format!("'{key}' must be true or false")),
            };
        }
        "runs.max_attachment_mb" => {
            // A cap, not a count: 0.5 MB is a perfectly good one.
            let n: f64 = raw.parse().unwrap_or(f64::NAN);
            if !is_decimal(raw) || n.is_nan() || n <= 0.0 {
                return Err(format!("'{key}' must be a positive number of megabytes"));
            }
            next.runs.max_attachment_mb = n;
        }
        _ => unreachable!("checked against CONFIG_KEYS"),
    }
    Ok(next)
}

/// The file `config set` writes for a workspace: `config.yaml` in its data dir.
fn workspace_config_path(workdir: &str) -> String {
    resolve_layout(Path::new(workdir), &host_config_home())
        .config_path()
        .to_string_lossy()
        .into_owned()
}

fn global_layer_config() -> Result<WorkspaceConfig, Thrown> {
    let global = load_config_layer(&global_config_path(&host_config_home()))?;
    Ok(merge_config(&default_config(), &[&global]))
}

pub fn config_get(key: Option<&str>, global: bool, dir: &str) -> CmdResult {
    let config = if global {
        global_layer_config()?
    } else {
        workspace_config(&node_path::resolve(dir))?
    };
    let Some(key) = key else {
        out_raw(&stringify_yaml(&config_to_js(&config)));
        return Ok(0);
    };
    let (name, field) = match parse_key(key, GET_ACTOR_FORMS) {
        Ok(ConfigKey::Setting) => {
            out_line(&read_leaf(&config, key));
            return Ok(0);
        }
        Ok(ConfigKey::Actor(name)) => (name, None),
        Ok(ConfigKey::ActorField(name, field)) => (name, Some(field)),
        Err(message) => {
            err_line(&message);
            return Ok(USAGE_ERROR);
        }
    };
    let Some(actor) = config.actors.get(name) else {
        err_line(&format!("no actor '{name}'"));
        return Ok(USAGE_ERROR);
    };
    match field {
        Some(field) => out_line(&read_actor_field(actor, field)),
        None => {
            let value = serde_json::to_value(actor).expect("an actor serializes");
            out_raw(&stringify_yaml(&whiphand_core::jsval::from_json(&value)));
        }
    }
    Ok(0)
}

/// The file of the layer `config set` and `unset` write.
fn layer_path(global: bool, dir: &str) -> String {
    if global {
        global_config_path(&host_config_home())
            .to_string_lossy()
            .into_owned()
    } else {
        workspace_config_path(&node_path::resolve(dir))
    }
}

fn write_layer(path: &str, layer: &PartialConfig) -> Result<(), Thrown> {
    if let Some(parent) = Path::new(path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| Thrown::error(e.to_string()))?;
    }
    std::fs::write(path, stringify_yaml(&partial_config_to_js(layer)))
        .map_err(|e| Thrown::error(e.to_string()))
}

fn layer_name(global: bool) -> &'static str {
    if global { "global" } else { "project" }
}

/// Writes the whole actor into the one layer, leaving the rest of it as it was.
fn config_set_actor(
    name: &str,
    field: ActorField,
    value: &str,
    global: bool,
    dir: &str,
) -> CmdResult {
    let config = if global {
        global_layer_config()?
    } else {
        workspace_config(&node_path::resolve(dir))?
    };
    let (actor, cleared) = match with_actor_field(config.actors.get(name), name, field, value) {
        Ok(next) => next,
        Err(message) => {
            err_line(&message);
            return Ok(USAGE_ERROR);
        }
    };
    let path = layer_path(global, dir);
    let mut layer = load_config_layer(Path::new(&path))?;
    let shown = read_actor_field(&actor, field);
    layer
        .actors
        .get_or_insert_with(Actors::new)
        .insert(name.to_string(), actor);
    write_layer(&path, &layer)?;
    let note = if cleared.is_empty() {
        String::new()
    } else {
        format!("; cleared its {}", cleared.join(" and "))
    };
    out_line(&format!(
        "set actors.{name}.{} = {shown} ({}){note}",
        field.name(),
        layer_name(global)
    ));
    Ok(0)
}

pub fn config_unset(key: &str, global: bool, dir: &str) -> CmdResult {
    if let Err(message) = parse_key(key, UNSET_ACTOR_FORMS).and_then(|k| match k {
        ConfigKey::ActorField(..) => Err(unknown_key_message(key, UNSET_ACTOR_FORMS)),
        _ => Ok(()),
    }) {
        err_line(&message);
        return Ok(USAGE_ERROR);
    }
    let path = layer_path(global, dir);
    let mut layer = load_config_layer(Path::new(&path))?;
    let scope = layer_name(global);
    if !unset_config_key(&mut layer, key) {
        out_line(&format!("{key} is not set ({scope}); nothing to unset"));
        return Ok(0);
    }
    write_layer(&path, &layer)?;
    out_line(&format!("unset {key} ({scope})"));
    Ok(0)
}

pub fn config_set(key: &str, value: &str, global: bool, dir: &str) -> CmdResult {
    match parse_key(key, SET_ACTOR_FORMS) {
        Ok(ConfigKey::Setting) => {}
        Ok(ConfigKey::ActorField(name, field)) => {
            return config_set_actor(name, field, value, global, dir);
        }
        Ok(ConfigKey::Actor(_)) => {
            err_line(&unknown_key_message(key, SET_ACTOR_FORMS));
            return Ok(USAGE_ERROR);
        }
        Err(message) => {
            err_line(&message);
            return Ok(USAGE_ERROR);
        }
    }
    let home = host_config_home();
    let global_layer = load_config_layer(&global_config_path(&home))?;
    // What this write's layer sits on: the defaults for a global write, the
    // defaults plus the global layer for a project write. Diffing against it
    // writes only what differs, so later changes beneath keep propagating.
    let base = if global {
        default_config()
    } else {
        merge_config(&default_config(), &[&global_layer])
    };
    let current = if global {
        merge_config(&default_config(), &[&global_layer])
    } else {
        workspace_config(&node_path::resolve(dir))?
    };
    let desired = match with_leaf(&current, key, value) {
        Ok(d) => d,
        Err(message) => {
            err_line(&message);
            return Ok(USAGE_ERROR);
        }
    };
    let path = layer_path(global, dir);
    let mut layer = diff_config_layer(&desired, &base, &[]);
    // This write isn't editing actors: the file keeps its own, even one that
    // equals what it would inherit.
    layer.actors = load_config_layer(Path::new(&path))?.actors;
    write_layer(&path, &layer)?;
    out_line(&format!(
        "set {key} = {} ({})",
        read_leaf(&desired, key),
        layer_name(global)
    ));
    Ok(0)
}

// ---------------------------------------------------------------- validate

/// The bytes of the workflow `reference` names: stdin for `-` (no path),
/// otherwise the file `run` would resolve, with its path. A reference that
/// resolves to nothing, or a file that cannot be read, is a usage error.
fn read_workflow_source(reference: &str, dir: &str) -> Result<(Option<PathBuf>, Vec<u8>), String> {
    if reference == "-" {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cannot read stdin: {e}"))?;
        return Ok((None, bytes));
    }
    let workdir = node_path::resolve(dir);
    let resolved = resolve_workflow_path(reference, Path::new(&workdir), &host_config_home())?;
    let bytes = std::fs::read(&resolved.path).map_err(|e| {
        whiphand_core::process::launch::node_error_message(&e, &resolved.path.to_string_lossy())
    })?;
    Ok((Some(resolved.path), bytes))
}

/// The text `validate` checks: stdin for `-`, otherwise the workflow `run`
/// would resolve.
fn validate_source(reference: &str, dir: &str) -> Result<String, String> {
    read_workflow_source(reference, dir).map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
}

/// `whiphand validate`: the checks the editor's `validateWorkflow` runs,
/// plus the workflow warnings, one line each on stdout, then a summary.
/// Exit 0 with no problems (warnings alone pass), 1 with problems, 2 when
/// the workflow could not be found or read.
pub fn validate(reference: &str, dir: &str) -> CmdResult {
    let text = match validate_source(reference, dir) {
        Ok(text) => text,
        Err(message) => {
            err_line(&format!("✘ {message}"));
            return Ok(USAGE_ERROR);
        }
    };
    let check = check_workflow_text(&text);
    let mut lines: Vec<String> = check
        .problems
        .iter()
        .map(|p| format!("error: {p}"))
        .chain(check.warnings.iter().map(|w| format!("warning: {w}")))
        .collect();
    let n = check.problems.len();
    lines.push(match (n, &check.name) {
        (0, Some(name)) => format!("ok: {name}"),
        (0, None) => "ok".to_string(),
        (1, _) => "1 problem".to_string(),
        _ => format!("{n} problems"),
    });
    out_line(&lines.join("\n"));
    Ok(if n == 0 { 0 } else { 1 })
}

// ---------------------------------------------------------------- migrate

/// `whiphand migrate`: rewrites a workflow file into the current format in
/// place, or for `-` from stdin to stdout. Prints `migrated: <path>` and one
/// indented line per change, `up to date: <path>`, or one `error:` line per
/// reason it was left alone; on stdout for a file, on stderr for `-` (whose
/// stdout is the workflow). Exit 0 when the file is current, 1 when it was
/// refused, 2 when it could not be found or read.
pub fn migrate(reference: &str, dir: &str) -> CmdResult {
    let (path, bytes) = match read_workflow_source(reference, dir) {
        Ok(source) => source,
        Err(message) => {
            err_line(&format!("✘ {message}"));
            return Ok(USAGE_ERROR);
        }
    };
    let say: fn(&str) = if path.is_some() { out_line } else { err_line };
    let shown = path
        .as_ref()
        .map_or_else(|| "stdin".to_string(), |p| p.display().to_string());
    // Rewriting lossily decoded text would change the bytes it could not decode.
    let Ok(text) = String::from_utf8(bytes) else {
        say("error: the file is not UTF-8 text");
        return Ok(1);
    };
    match migrate_workflow_text(&text) {
        Ok(None) => {
            if path.is_none() {
                out_raw(&text);
            }
            say(&format!("up to date: {shown}"));
            Ok(0)
        }
        Ok(Some(migrated)) => {
            match &path {
                Some(path) => write_in_place(path, migrated.text.as_bytes()).map_err(|e| {
                    Thrown::error(whiphand_core::process::launch::node_error_message(
                        &e,
                        &path.to_string_lossy(),
                    ))
                })?,
                None => out_raw(&migrated.text),
            }
            let lines: Vec<String> = std::iter::once(format!("migrated: {shown}"))
                .chain(migrated.changes.iter().map(|c| format!("  {c}")))
                .collect();
            say(&lines.join("\n"));
            Ok(0)
        }
        Err(refusal) => {
            let reasons = match refusal {
                MigrateRefusal::Invalid(problems) => problems,
                other => vec![other.to_string()],
            };
            let lines: Vec<String> = reasons.iter().map(|r| format!("error: {r}")).collect();
            say(&lines.join("\n"));
            Ok(1)
        }
    }
}

/// Replaces `path`'s contents atomically: a temp file beside it, given the
/// file's permissions, renamed over it. A symlink is followed, so the file it
/// names is rewritten and the link is kept.
fn write_in_place(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path)?;
    let permissions = std::fs::metadata(&target)?.permissions();
    let tmp = temp_name_for(&target);
    let result = std::fs::write(&tmp, data)
        .and_then(|()| std::fs::set_permissions(&tmp, permissions))
        .and_then(|()| rename_replacing(&tmp, &target));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------- workflow-reference

/// `whiphand workflow-reference`: the compiled-in format reference on stdout.
pub fn workflow_reference() -> CmdResult {
    out_raw(whiphand_core::reference::workflow_reference());
    Ok(0)
}

// ---------------------------------------------------------------- run

#[derive(Default)]
pub struct RunArgs {
    pub workflow: Option<String>,
    pub resume: Option<String>,
    pub fresh_session: bool,
    pub dry_run: bool,
    pub input: Vec<String>,
    /// Resolved against the shell's working directory, not `-C`: a path the
    /// operator typed means what it means in their shell.
    pub attach: Vec<String>,
    pub dir: String,
    pub json: bool,
    pub yes: bool,
    pub name: Option<String>,
    pub max_iterations: Option<u64>,
    pub extra_iterations: Option<u64>,
    /// `--max-cost`: the run budget in USD, replacing the workflow's `budget:`.
    pub max_cost: Option<f64>,
    /// `--extra-budget`: on resume, USD added to the run budget and to a step that
    /// stopped at its own `max_budget_usd` (`ResumePlan::grant_extra_budget`).
    pub extra_budget: Option<f64>,
    pub worktree: bool,
    pub no_worktree: bool,
    pub in_worktree: Option<String>,
    /// `--subdir`: the work directory below the workspace.
    pub subdir: Option<String>,
    /// `--mcp` / `--plugins`: `[STEP=]SPEC` values (`restriction_flags`).
    pub mcp: Vec<String>,
    pub plugins: Vec<String>,
}

fn attachment_refusal(problems: &[String]) -> i32 {
    for p in problems {
        err_line(&format!("✘ {p}"));
    }
    USAGE_ERROR
}

/// The flag combinations `run` refuses before touching anything.
fn usage_problem(a: &RunArgs) -> Option<&'static str> {
    if a.extra_iterations.is_some() && a.resume.is_none() {
        return Some(
            "--extra-iterations only means something with --resume; a fresh run sets its budget with \
             --max-iterations",
        );
    }
    if a.extra_budget.is_some() && a.resume.is_none() {
        return Some(
            "--extra-budget only means something with --resume; a fresh run sets its budget with --max-cost",
        );
    }
    if (a.worktree || a.no_worktree) && a.resume.is_some() {
        return Some(
            "--resume returns to the working tree the run started in; --worktree and --no-worktree only apply to a new run",
        );
    }
    if a.in_worktree.is_some() && (a.worktree || a.no_worktree || a.resume.is_some()) {
        return Some(
            "--in-worktree runs in the worktree an earlier run made; it cannot be combined with \
             --worktree, --no-worktree or --resume",
        );
    }
    if a.worktree && a.no_worktree {
        return Some("--worktree and --no-worktree contradict each other; pass one");
    }
    if a.subdir.is_some() && a.resume.is_some() {
        return Some(
            "--resume returns to the work directory the run started in; --subdir only applies to a new run",
        );
    }
    if a.resume.is_some() {
        // The run's own snapshot decides what executes.
        if a.workflow.is_some() {
            return Some("--resume runs the workflow the run recorded; do not also name one");
        }
        // A dry run mints no artifacts, so it cannot honour a skip set.
        if a.dry_run {
            return Some("--resume and --dry-run cannot be combined");
        }
        if a.name.is_some() {
            return Some(
                "--resume continues an existing run; rename it with 'whiphand rename-run' instead",
            );
        }
        if !a.attach.is_empty() {
            return Some(
                "--resume keeps the files the run was started with; --attach cannot add to them",
            );
        }
        if a.extra_iterations.is_some() && a.max_iterations.is_some() {
            return Some(
                "--max-iterations sets an absolute budget and --extra-iterations raises the recorded one; \
                 pass one or the other",
            );
        }
        if a.max_cost.is_some() {
            return Some(
                "--resume keeps the budget the run started with; raise it with --extra-budget instead of --max-cost",
            );
        }
    } else if a.workflow.is_none() {
        return Some(
            "missing workflow: name one, or pass --resume <runId> to continue a stopped run",
        );
    }
    None
}

/// Ctrl+C and SIGTERM (the desktop's cross-process cancel) both cancel the
/// run, which ends every spawn's whole tree. Without this a signal would kill
/// this process and orphan its children.
fn watch_signals(cancel: CancellationToken) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let (Ok(mut int), Ok(mut term)) = (
                signal(SignalKind::interrupt()),
                signal(SignalKind::terminate()),
            ) else {
                return;
            };
            loop {
                tokio::select! {
                    _ = int.recv() => cancel.cancel(),
                    _ = term.recv() => cancel.cancel(),
                }
            }
        }
        #[cfg(not(unix))]
        {
            while tokio::signal::ctrl_c().await.is_ok() {
                cancel.cancel();
            }
        }
    })
}

pub async fn run(a: RunArgs) -> CmdResult {
    // A typed UNC path is refused with the fix named, and a workspace too
    // deep for Windows' path limit warns now rather than failing later.
    let opened = match open_workspace(&a.dir) {
        Ok(o) => o,
        Err(message) => {
            err_line(&format!("✘ {message}"));
            return Ok(USAGE_ERROR);
        }
    };
    for w in &opened.warnings {
        err_line(&format!("  ⚠ {w}"));
    }
    let workdir = opened.root.clone();
    let prompter = Prompter::terminal(a.yes, a.json, &workdir);

    if let Some(problem) = usage_problem(&a) {
        err_line(problem);
        return Ok(USAGE_ERROR);
    }
    let restriction_overrides = match parse_restriction_flags(&a.mcp, &a.plugins) {
        Ok(o) => o,
        Err(message) => {
            err_line(&message);
            return Ok(USAGE_ERROR);
        }
    };

    let config = workspace_config(&workdir)?;

    if let Err(message) = validate_subdir(&workdir, a.subdir.as_deref()) {
        err_line(&format!("✘ {message}"));
        return Ok(USAGE_ERROR);
    }
    // A new run at a root that is not a repository, with some below it, is told about them.
    if a.subdir.is_none()
        && a.resume.is_none()
        && a.in_worktree.is_none()
        && !a.json
        && let Ok(dirs) = list_work_dirs(Path::new(&workdir)).await
        && !dirs.root_is_repo
        && !dirs.repos.is_empty()
    {
        err_line(&format!(
            "  ⚠ the workspace is not a git repository; to work in one of the repositories below it, pass --subdir <dir> ({})",
            dirs.repos.join(", ")
        ));
    }

    let mut plan: Option<ResumePlan> = None;
    if let Some(run_id) = &a.resume {
        let mut p = match plan_resume(&workdir, &config, run_id, a.extra_iterations).await {
            Ok(p) => p,
            Err(message) => {
                // A refusal is a run that did not happen, not a mistyped command.
                err_line(&format!("✘ {message}"));
                return Ok(1);
            }
        };
        if let Some(usd) = a.extra_budget {
            p.grant_extra_budget(usd);
        }
        for w in &p.warnings {
            err_line(&format!("  ⚠ {w}"));
        }
        if a.fresh_session {
            p.start_fresh_sessions();
        }
        plan = Some(p);
    }

    let mut workflow_source = None;
    let mut workflow: Workflow = match &plan {
        Some(p) => p.workflow.clone(),
        None => {
            let reference = a.workflow.as_deref().unwrap_or_default();
            let resolved =
                resolve_workflow_path(reference, Path::new(&workdir), &host_config_home())
                    .map_err(Thrown::error)?;
            workflow_source = Some(resolved.source);
            let text = std::fs::read(&resolved.path)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .map_err(|e| {
                    Thrown::error(whiphand_core::process::launch::node_error_message(
                        &e,
                        &resolved.path.to_string_lossy(),
                    ))
                })?;
            parse_workflow(&text)?
        }
    };
    // `--max-cost` replaces the workflow's budget for this run; the run's snapshot and
    // manifest (`budgetUsd`) record the value it ran with.
    if let Some(usd) = a.max_cost {
        workflow.budget = Some(RunBudget { usd });
    }
    for w in validate_workflow_warnings(&workflow) {
        err_line(&format!("  ⚠ {w}"));
    }

    // Unchecked, --yes would accept every stage of a `stages` step on its
    // own. A gate opts in by declaring its default itself.
    if a.yes {
        let problems = unattended_problems(&workflow);
        if !problems.is_empty() {
            err_line(&format!(
                "✘ --yes refuses to run: {} gate(s) inside a stages step have no explicit default",
                problems.len()
            ));
            for p in &problems {
                err_line(&format!("  - {p}"));
            }
            err_line(
                "  fix: add 'default: continue' (or 'default: abort') to each gate listed above",
            );
            return Ok(USAGE_ERROR);
        }
    }

    let attachments: Vec<AttachmentSource> = a
        .attach
        .iter()
        .map(|p| AttachmentSource::Path(node_path::resolve(p)))
        .collect();
    // Checked here as well as in the run, so a bad --attach is refused
    // before the operator types inputs for nothing.
    if let Err(problems) =
        validate_attachments(&attachments, &workflow, config.runs.max_attachment_mb)
    {
        return Ok(attachment_refusal(&problems));
    }

    // A resumed run keeps the inputs it started with.
    let inputs = match &plan {
        Some(p) => p.inputs.clone(),
        None => {
            let given = parse_input_pairs(&a.input).map_err(Thrown::error)?;
            prompter
                .missing_inputs(&workflow, given)
                .await
                .map_err(Thrown::error)?
        }
    };

    // One container per run: every runner child is adopted into it, and
    // nothing it started survives the run. A dry run spawns nothing.
    let container = if a.dry_run {
        None
    } else {
        match Container::create() {
            Ok(c) => Some(c),
            Err(e) => {
                err_line(&format!("✘ {e}"));
                return Ok(1);
            }
        }
    };

    let events = if a.json {
        EventSink::Json
    } else if a.dry_run {
        // A dry run copies nothing, so it says where a real run would have put each file.
        let (wd, cfg) = (workdir.clone(), config.clone());
        EventSink::Human(Box::new(Renderer::new(
            Sinks::default(),
            RenderOptions {
                run_dir_of: Some(Box::new(move |run_id| {
                    node_path::resolve(&node_path::join(&[&runs_dir(&wd, &cfg), run_id]))
                })),
                show_prompts: true,
            },
        )))
    } else {
        EventSink::Human(Box::new(Renderer::new(
            Sinks::default(),
            RenderOptions::default(),
        )))
    };
    let tty = Tty {
        container,
        events,
        prompter,
        echo: Echo::default(),
        last_step_id: Default::default(),
    };

    let cancel = CancellationToken::new();
    let signals = watch_signals(cancel.clone());
    let opts = RunOptions {
        workflow,
        workdir,
        inputs,
        config,
        workflow_source,
        dry_run: a.dry_run,
        max_iterations: a.max_iterations,
        max_retained_runs: None,
        resume: plan,
        name: a.name.clone(),
        attachments,
        cancel,
        worktree: match (a.worktree, a.no_worktree) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        },
        continue_in: a.in_worktree.clone(),
        subdir: a.subdir.clone(),
        degradations: opened.degradations.clone(),
        whiphand_bin: whiphand_core::whiphand_bin::resolve(),
        restriction_overrides,
    };
    let result = run_workflow(&opts, &tty).await;
    signals.abort();
    // Nothing we spawned outlives the run.
    if let Some(c) = &tty.container {
        c.dispose().await;
    }
    match result {
        Ok(r) => Ok(if r.ok { 0 } else { 1 }),
        // A file that changed between the check above and the run's own.
        Err(RunError::Attachment(problems)) => Ok(attachment_refusal(&problems)),
        // The engine refuses a missing, gone or busy worktree, or a work directory the
        // continued run did not use, before it makes a run.
        Err(RunError::Workflow(problems)) if a.in_worktree.is_some() => {
            for p in &problems {
                err_line(&format!("✘ {p}"));
            }
            Ok(1)
        }
        Err(RunError::Workflow(problems)) => Err(WorkflowError::new(problems).into()),
        Err(RunError::Failed(message)) => Err(Thrown::error(message)),
    }
}
