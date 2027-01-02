//! Workspace and workflow scaffolding (`scaffold.ts`): what `whiphand init`
//! and `whiphand new-workflow` write, and the desktop's update, delete and
//! clone of a workflow file.
//! The templates are `templates/*.yaml`, compiled in: a single
//! binary has no files beside it to read. Each starts with the
//! yaml-language-server modeline, so `init`, `new-workflow` and restore
//! write it as they write the template.

use std::io::{self, Write};
use std::path::Path;

use crate::config::{config_to_js, default_config};
use crate::config_home::{global_workflows_dir, user_workspace_dir};
use crate::engine::workflow_js::workflow_to_js;
use crate::node_path;
use crate::schema::{
    WorkflowError, check_workflow_text, parse_workflow, validate_workflow_semantics,
};
use crate::storage::{MARKER_NAME, Storage, resolve_layout, write_user_marker};
use crate::types::{Scope, Workflow};
use crate::workflow_name::assert_valid_workflow_name;
use crate::workflow_write::{merge_workflow, with_schema_modeline};
use crate::yaml_emit::stringify_yaml;

/// Every shipped template, in the order `init_workspace` writes them.
pub const SHIPPED_TEMPLATES: [(&str, &str); 5] = [
    ("iterate", include_str!("../templates/iterate.yaml")),
    ("develop", include_str!("../templates/develop.yaml")),
    ("factory", include_str!("../templates/factory.yaml")),
    ("research", include_str!("../templates/research.yaml")),
    (
        "author-workflow",
        include_str!("../templates/author-workflow.yaml"),
    ),
];

fn read_template(name: &str) -> &'static str {
    SHIPPED_TEMPLATES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| *text)
        .expect("a shipped template")
}

/// Replaces the first line that is exactly `from` (JS `/^from$/m`), or that
/// starts with it when `whole_line` is false.
fn replace_line_start(text: &str, from: &str, to: &str, whole_line: bool) -> String {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let body = body.strip_suffix('\r').unwrap_or(body);
        let hit = if whole_line {
            body == from
        } else {
            body.starts_with(from)
        };
        if hit {
            return format!("{}{to}{}", &text[..start], &text[start + from.len()..]);
        }
        start += line.len();
    }
    text.to_string()
}

/// The workflow `whiphand new-workflow` scaffolds under any name: the
/// `iterate` template with its header comment and `name:` renamed.
pub fn workflow_template(name: &str) -> String {
    let text = replace_line_start(
        read_template("iterate"),
        "# iterate — ",
        &format!("# {name} — "),
        false,
    );
    replace_line_start(&text, "name: iterate", &format!("name: {name}"), true)
}

/// The error a write over an existing workflow raises; `init` skips those.
/// `Invalid` carries the validator's problems, one per entry, for a text
/// that was refused before anything was written.
#[derive(Debug)]
pub enum ScaffoldError {
    Exists(String),
    Invalid(Vec<String>),
    Other(String),
}

impl std::fmt::Display for ScaffoldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScaffoldError::Exists(m) | ScaffoldError::Other(m) => f.write_str(m),
            ScaffoldError::Invalid(problems) => {
                f.write_str(&WorkflowError::new(problems.clone()).to_string())
            }
        }
    }
}

fn workflows_dir(workdir: &str, scope: Scope, config_home: &Path) -> String {
    match scope {
        Scope::Global => global_workflows_dir(config_home)
            .to_string_lossy()
            .into_owned(),
        Scope::Workspace => user_workspace_dir(config_home, Path::new(workdir))
            .join("workflows")
            .to_string_lossy()
            .into_owned(),
        Scope::Project => node_path::join(&[workdir, ".whiphand", "workflows"]),
    }
}

/// `writeFile(path, content, { flag: 'wx' })`: `Ok(false)` when the file exists.
fn write_exclusive(path: &str, content: &str) -> io::Result<bool> {
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut f) => {
            f.write_all(content.as_bytes())?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// `<scope's workflows dir>/<name>.yaml`, creating the dir if needed.
fn workflow_target_path(
    workdir: &str,
    name: &str,
    scope: Scope,
    config_home: &Path,
) -> Result<String, ScaffoldError> {
    let dir = workflows_dir(workdir, scope, config_home);
    std::fs::create_dir_all(&dir).map_err(|e| ScaffoldError::Other(e.to_string()))?;
    Ok(node_path::join(&[&dir, &format!("{name}.yaml")]))
}

fn write_workflow_file(
    workdir: &str,
    name: &str,
    content: &str,
    scope: Scope,
    config_home: &Path,
) -> Result<String, ScaffoldError> {
    assert_valid_workflow_name(name).map_err(ScaffoldError::Other)?;
    let path = workflow_target_path(workdir, name, scope, config_home)?;
    match write_exclusive(&path, content) {
        Ok(true) => Ok(path),
        Ok(false) => Err(ScaffoldError::Exists(format!(
            "workflow '{name}' already exists at {path}"
        ))),
        Err(e) => Err(ScaffoldError::Other(e.to_string())),
    }
}

/// `createWorkflow`: the `iterate` template under `name`, in `scope`'s workflows dir.
pub fn create_workflow(
    workdir: &str,
    name: &str,
    scope: Scope,
    config_home: &Path,
) -> Result<String, ScaffoldError> {
    write_workflow_file(workdir, name, &workflow_template(name), scope, config_home)
}

/// `new-workflow --from`: saves `text`, a whole workflow file, under `name`
/// in `scope`'s workflows dir. The text is validated first and refused with
/// its problems, writing nothing, when it has any. Its `name:` becomes
/// `name`, merged onto the text so its comments and layout survive; no
/// schema modeline is added, the author's text is theirs. An
/// existing workflow of that name is refused unless `replace` is set, when
/// it is overwritten with the new text (not merged onto the old file).
pub fn create_workflow_from_text(
    workdir: &str,
    name: &str,
    text: &str,
    scope: Scope,
    config_home: &Path,
    replace: bool,
) -> Result<String, ScaffoldError> {
    assert_valid_workflow_name(name).map_err(ScaffoldError::Other)?;
    let check = check_workflow_text(text);
    if !check.problems.is_empty() {
        return Err(ScaffoldError::Invalid(check.problems));
    }
    let parsed = parse_workflow(text).map_err(|e| ScaffoldError::Other(e.to_string()))?;
    let renamed = Workflow {
        name: name.to_string(),
        ..parsed
    };
    let content = merge_workflow(text, &workflow_to_js(&renamed));
    if !replace {
        return write_workflow_file(workdir, name, &content, scope, config_home);
    }
    let path = workflow_target_path(workdir, name, scope, config_home)?;
    std::fs::write(&path, content).map_err(|e| ScaffoldError::Other(e.to_string()))?;
    Ok(path)
}

/// `updateWorkflow`: writes `workflow` under `name` (the name always wins
/// over the workflow's own `name:`), merged onto the existing file so its
/// comments and layout survive, or freshly emitted when there is none (with
/// the schema modeline on top).
pub fn update_workflow(
    workdir: &str,
    name: &str,
    workflow: &Workflow,
    scope: Scope,
    config_home: &Path,
) -> Result<String, ScaffoldError> {
    assert_valid_workflow_name(name).map_err(ScaffoldError::Other)?;
    let locked = Workflow {
        name: name.to_string(),
        ..workflow.clone()
    };
    let problems = validate_workflow_semantics(&locked);
    if !problems.is_empty() {
        return Err(ScaffoldError::Other(
            WorkflowError::new(problems).to_string(),
        ));
    }
    let dir = workflows_dir(workdir, scope, config_home);
    std::fs::create_dir_all(&dir).map_err(|e| ScaffoldError::Other(e.to_string()))?;
    let path = node_path::join(&[&dir, &format!("{name}.yaml")]);
    let js = workflow_to_js(&locked);
    let content = match std::fs::read(&path) {
        Ok(bytes) => merge_workflow(&String::from_utf8_lossy(&bytes), &js),
        Err(e) if e.kind() == io::ErrorKind::NotFound => with_schema_modeline(&stringify_yaml(&js)),
        Err(e) => return Err(ScaffoldError::Other(e.to_string())),
    };
    std::fs::write(&path, content).map_err(|e| ScaffoldError::Other(e.to_string()))?;
    Ok(path)
}

/// `deleteWorkflow`: removes `name.yaml`, else `name.yml`, from `scope`'s
/// directory only, so deleting from one scope uncovers the next lower one
/// rather than taking it too. `Ok(false)` when neither file was there.
pub fn delete_workflow(
    workdir: &str,
    name: &str,
    scope: Scope,
    config_home: &Path,
) -> Result<bool, ScaffoldError> {
    assert_valid_workflow_name(name).map_err(ScaffoldError::Other)?;
    let dir = workflows_dir(workdir, scope, config_home);
    for ext in ["yaml", "yml"] {
        match std::fs::remove_file(node_path::join(&[&dir, &format!("{name}.{ext}")])) {
            Ok(()) => return Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(ScaffoldError::Other(e.to_string())),
        }
    }
    Ok(false)
}

/// `cloneWorkflow`: copies `from` onto `to` in the same scope. The source
/// is reparsed and merged so `to` lands in its `name:` too, keeping the
/// source's comments and putting the schema modeline on top when the source
/// has none; an existing target is refused, never overwritten.
pub fn clone_workflow(
    workdir: &str,
    from: &str,
    to: &str,
    scope: Scope,
    config_home: &Path,
) -> Result<String, ScaffoldError> {
    assert_valid_workflow_name(from).map_err(ScaffoldError::Other)?;
    assert_valid_workflow_name(to).map_err(ScaffoldError::Other)?;
    let dir = workflows_dir(workdir, scope, config_home);
    let mut raw = None;
    for ext in ["yaml", "yml"] {
        match std::fs::read(node_path::join(&[&dir, &format!("{from}.{ext}")])) {
            Ok(bytes) => {
                raw = Some(String::from_utf8_lossy(&bytes).into_owned());
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(ScaffoldError::Other(e.to_string())),
        }
    }
    let raw = raw.ok_or_else(|| ScaffoldError::Other(format!("workflow '{from}' not found")))?;
    let parsed = parse_workflow(&raw).map_err(|e| ScaffoldError::Other(e.to_string()))?;
    let renamed = Workflow {
        name: to.to_string(),
        ..parsed
    };
    let content = with_schema_modeline(&merge_workflow(&raw, &workflow_to_js(&renamed)));
    write_workflow_file(workdir, to, &content, scope, config_home)
}

/// How a shipped workflow's file in a scope compares to its template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShippedStatus {
    /// No `<name>.yaml` (or `.yml`) in that scope.
    Missing,
    /// The file's text is the template's (line endings aside).
    Stock,
    /// The file is there but differs from the template.
    Modified,
}

impl ShippedStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ShippedStatus::Missing => "missing",
            ShippedStatus::Stock => "stock",
            ShippedStatus::Modified => "modified",
        }
    }
}

/// One shipped workflow and how it stands in a scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShippedWorkflow {
    pub name: &'static str,
    /// The template's `description:`, empty when it has none.
    pub description: String,
    pub status: ShippedStatus,
}

/// What `restore_workflows` did with one template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// It was missing and has been written.
    Added,
    /// It was there and has been overwritten with the template.
    Replaced,
    /// It was there and has been left alone.
    Kept,
}

impl RestoreOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            RestoreOutcome::Added => "added",
            RestoreOutcome::Replaced => "replaced",
            RestoreOutcome::Kept => "kept",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreResult {
    pub name: &'static str,
    pub outcome: RestoreOutcome,
}

/// The names of the shipped workflows, in `SHIPPED_TEMPLATES` order.
pub fn shipped_workflow_names() -> Vec<&'static str> {
    SHIPPED_TEMPLATES.iter().map(|(n, _)| *n).collect()
}

/// Refuses any of `names` that is not a shipped workflow, listing the valid ones.
pub fn check_shipped_names<'a>(
    names: impl IntoIterator<Item = &'a String>,
) -> Result<(), ScaffoldError> {
    let unknown: Vec<&str> = names
        .into_iter()
        .map(String::as_str)
        .filter(|n| !SHIPPED_TEMPLATES.iter().any(|(t, _)| t == n))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let quoted: Vec<String> = unknown.iter().map(|n| format!("'{n}'")).collect();
    Err(ScaffoldError::Other(format!(
        "no shipped workflow named {}; the shipped workflows are: {}",
        quoted.join(", "),
        shipped_workflow_names().join(", ")
    )))
}

/// The file a shipped workflow has in `dir`: `name.yaml`, else `name.yml`,
/// with its text. `None` when neither is there.
fn existing_workflow_file(
    dir: &str,
    name: &str,
) -> Result<Option<(String, String)>, ScaffoldError> {
    for ext in ["yaml", "yml"] {
        let path = node_path::join(&[dir, &format!("{name}.{ext}")]);
        match std::fs::read(&path) {
            Ok(bytes) => return Ok(Some((path, String::from_utf8_lossy(&bytes).into_owned()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(ScaffoldError::Other(e.to_string())),
        }
    }
    Ok(None)
}

fn template_description(text: &str) -> String {
    parse_workflow(text)
        .ok()
        .and_then(|wf| wf.description)
        .unwrap_or_default()
}

/// Each shipped workflow's status in `scope`'s workflows dir only (a copy in
/// another scope does not count), in `SHIPPED_TEMPLATES` order. Writes nothing.
pub fn shipped_workflow_status(
    workdir: &str,
    config_home: &Path,
    scope: Scope,
) -> Result<Vec<ShippedWorkflow>, ScaffoldError> {
    let dir = workflows_dir(workdir, scope, config_home);
    SHIPPED_TEMPLATES
        .iter()
        .map(|(name, template)| {
            let status = match existing_workflow_file(&dir, name)? {
                None => ShippedStatus::Missing,
                Some((_, text)) if text.replace("\r\n", "\n") == *template => ShippedStatus::Stock,
                Some(_) => ShippedStatus::Modified,
            };
            Ok(ShippedWorkflow {
                name,
                description: template_description(template),
                status,
            })
        })
        .collect()
}

/// Brings the shipped workflows back into `scope`'s workflows dir: each of
/// `names` (every one when `None`) that is missing there is written from its
/// template; one that is there is overwritten with the template when it is
/// also in `replace`, and kept otherwise. An unknown name in either list
/// is refused before anything is written. Results follow
/// `SHIPPED_TEMPLATES` order. `init_workspace` is unaffected.
pub fn restore_workflows(
    workdir: &str,
    config_home: &Path,
    scope: Scope,
    names: Option<&[String]>,
    replace: &[String],
) -> Result<Vec<RestoreResult>, ScaffoldError> {
    check_shipped_names(names.unwrap_or_default().iter().chain(replace))?;
    let dir = workflows_dir(workdir, scope, config_home);
    let mut results = Vec::new();
    for (name, template) in SHIPPED_TEMPLATES {
        if names.is_some_and(|ns| !ns.iter().any(|n| n == name)) {
            continue;
        }
        let outcome = match existing_workflow_file(&dir, name)? {
            Some((path, _)) if replace.iter().any(|n| n == name) => {
                std::fs::write(&path, template).map_err(io_err)?;
                RestoreOutcome::Replaced
            }
            Some(_) => RestoreOutcome::Kept,
            None => match write_workflow_file(workdir, name, template, scope, config_home) {
                Ok(_) => RestoreOutcome::Added,
                // Appeared since the check: leave it, as for any existing one.
                Err(ScaffoldError::Exists(_)) => RestoreOutcome::Kept,
                Err(e) => return Err(e),
            },
        };
        results.push(RestoreResult { name, outcome });
    }
    Ok(results)
}

/// Where `init` puts the shipped workflows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitWorkflows {
    /// Into this workspace's data dir (`<data dir>/workflows`).
    Local,
    /// Into the user-level workflows dir, each only when absent there.
    Global,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitOptions {
    pub storage: Storage,
    pub workflows: InitWorkflows,
}

impl Default for InitOptions {
    fn default() -> Self {
        InitOptions {
            storage: Storage::Local,
            workflows: InitWorkflows::Local,
        }
    }
}

/// What `init_workspace` did: the files it created and the storage in effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitOutcome {
    pub created: Vec<String>,
    pub storage: Storage,
}

/// The storage a workspace already has: user when its marker names it, local when
/// `<workspace>/.whiphand` exists, `None` for a workspace `init` has not touched.
pub fn existing_storage(workdir: &str, config_home: &Path) -> Option<Storage> {
    let layout = resolve_layout(Path::new(workdir), config_home);
    match layout.storage {
        Storage::User => Some(Storage::User),
        Storage::Local => layout.project_dir.is_dir().then_some(Storage::Local),
    }
}

/// A created path as `init` reports it: relative to the workspace when inside it.
fn report_path(workdir: &str, path: &str) -> String {
    match Path::new(path).strip_prefix(workdir) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string(),
    }
}

fn io_err(e: io::Error) -> ScaffoldError {
    ScaffoldError::Other(e.to_string())
}

/// `initWorkspace`: the default config and the shipped workflows, each written
/// only when absent. `opts.storage` picks the data dir (`<ws>/.whiphand` or the
/// user folder, which also gets the marker); `opts.workflows` picks whether the
/// templates land in that data dir or in the global workflows dir. Returns the
/// created paths, workspace-relative when inside it.
pub fn init_workspace(
    workdir: &str,
    config_home: &Path,
    opts: InitOptions,
) -> Result<InitOutcome, ScaffoldError> {
    let layout = resolve_layout(Path::new(workdir), config_home);
    let existing = existing_storage(workdir, config_home);
    if let Some(current) = existing
        && current != opts.storage
    {
        let (where_, wanted) = match current {
            Storage::Local => (format!("in {}", layout.project_dir.display()), "user"),
            Storage::User => (format!("in {}", layout.user_dir.display()), "local"),
        };
        return Err(ScaffoldError::Other(format!(
            "this workspace already keeps its whiphand data {where_}; \
             moving it to {wanted} storage is not supported yet"
        )));
    }
    let mut created = Vec::new();
    let data_dir = match opts.storage {
        Storage::Local => layout.project_dir.clone(),
        Storage::User => {
            if existing.is_none() {
                let marker = layout.user_dir.join(MARKER_NAME);
                if marker.exists() {
                    return Err(ScaffoldError::Other(format!(
                        "{} already belongs to another workspace",
                        marker.display()
                    )));
                }
                write_user_marker(&layout).map_err(io_err)?;
                created.push(report_path(workdir, &marker.to_string_lossy()));
            }
            layout.user_dir.clone()
        }
    };
    std::fs::create_dir_all(&data_dir).map_err(io_err)?;
    let config_path = data_dir.join("config.yaml").to_string_lossy().into_owned();
    // Writing the built-in actors would pin them over every later global change.
    let mut config = config_to_js(&default_config());
    if let Some(keys) = config.as_obj_mut() {
        keys.remove("actors");
    }
    let config_text = stringify_yaml(&config);
    if write_exclusive(&config_path, &config_text).map_err(io_err)? {
        created.push(report_path(workdir, &config_path));
    }
    let scope = match (opts.workflows, opts.storage) {
        (InitWorkflows::Global, _) => Scope::Global,
        (InitWorkflows::Local, Storage::Local) => Scope::Project,
        (InitWorkflows::Local, Storage::User) => Scope::Workspace,
    };
    for (name, text) in SHIPPED_TEMPLATES {
        match write_workflow_file(workdir, name, text, scope, config_home) {
            Ok(path) => created.push(report_path(workdir, &path)),
            Err(ScaffoldError::Exists(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(InitOutcome {
        created,
        storage: opts.storage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::actors::resolve_actors;
    use crate::types::{AgentStep, EffortLevel, Step};

    #[test]
    fn renames_the_iterate_template() {
        let t = workflow_template("triage");
        assert!(t.contains("\nname: triage\n") || t.starts_with("name: triage\n"));
        assert!(t.lines().nth(1).unwrap().starts_with("# triage — "), "{t}");
        assert!(!t.contains("\nname: iterate\n"));
    }

    #[test]
    fn init_skips_what_exists() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        let first = init_workspace(&ws, &home, InitOptions::default()).unwrap();
        assert_eq!(first.created.len(), 1 + SHIPPED_TEMPLATES.len());
        assert_eq!(first.storage, Storage::Local);
        assert!(first.created.contains(&".whiphand/config.yaml".to_string()));
        let again = init_workspace(&ws, &home, InitOptions::default()).unwrap();
        assert!(again.created.is_empty());
        let err = create_workflow(&ws, "iterate", Scope::Project, &home).unwrap_err();
        assert!(matches!(err, ScaffoldError::Exists(_)), "{err}");
    }

    #[test]
    fn init_leaves_actors_out_so_global_changes_stay_visible() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        init_workspace(&ws, &home, InitOptions::default()).unwrap();
        let written = std::fs::read_to_string(dir.path().join(".whiphand/config.yaml")).unwrap();
        assert!(!written.contains("actors"), "{written}");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("config.yaml"),
            "actors:\n  reviewer:\n    runner: copilot\n",
        )
        .unwrap();
        let config = crate::config::load_workspace_config(dir.path(), &home).unwrap();
        assert_eq!(config.actors.get("reviewer").unwrap().runner, "copilot");
    }

    const AUTHORED: &str = "# drafted by an agent\nname: draft\n\nsteps:\n  # first\n  - id: a\n    kind: command\n    run: echo a\n";

    #[test]
    fn create_from_text_renames_and_keeps_comments() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        let path =
            create_workflow_from_text(&ws, "demo", AUTHORED, Scope::Project, &home, false).unwrap();
        assert!(path.ends_with("demo.yaml"), "{path}");
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, AUTHORED.replace("name: draft", "name: demo"));
        assert_eq!(parse_workflow(&text).unwrap().name, "demo");
    }

    #[test]
    fn create_from_text_refuses_an_existing_name_unless_replacing() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        create_workflow_from_text(&ws, "demo", AUTHORED, Scope::Project, &home, false).unwrap();
        let err = create_workflow_from_text(&ws, "demo", AUTHORED, Scope::Project, &home, false)
            .unwrap_err();
        assert!(matches!(err, ScaffoldError::Exists(_)), "{err}");
        let other = AUTHORED.replace("echo a", "echo b");
        let path =
            create_workflow_from_text(&ws, "demo", &other, Scope::Project, &home, true).unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains("echo b"));
        // `replace` on a name that is not there yet just creates it.
        create_workflow_from_text(&ws, "fresh", AUTHORED, Scope::Global, &home, true).unwrap();
        assert!(home.join("workflows/fresh.yaml").is_file());
    }

    #[test]
    fn create_from_text_refuses_invalid_text_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        let err = create_workflow_from_text(
            &ws,
            "demo",
            "name: x\nsteps: []\n",
            Scope::Project,
            &home,
            true,
        )
        .unwrap_err();
        let ScaffoldError::Invalid(problems) = err else {
            panic!("{err}");
        };
        assert!(!problems.is_empty());
        assert!(!dir.path().join(".whiphand").exists());
        let err =
            create_workflow_from_text(&ws, "Bad Name", AUTHORED, Scope::Project, &home, false)
                .unwrap_err();
        assert!(matches!(err, ScaffoldError::Other(_)), "{err}");
    }

    #[test]
    fn a_desktop_save_keeps_the_version_line() {
        // The editor's round trip: the workflow as JSON, a field edited, the shape
        // checked again (`updateWorkflow`), then merged onto the file.
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        let authored = AUTHORED.replace("name: draft\n", "version: 1 # format\nname: draft\n");
        let path = create_workflow_from_text(&ws, "demo", &authored, Scope::Project, &home, false)
            .unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let save = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut json = serde_json::to_value(parse_workflow(&before).unwrap()).unwrap();
            edit(&mut json);
            let mut cx = crate::zod::Ctx::new();
            let raw = crate::raw::Raw::from_json(&json);
            let workflow = crate::schema::shape::workflow(&mut cx, Some(&raw)).unwrap();
            assert_eq!(workflow.version, Some(1));
            update_workflow(&ws, "demo", &workflow, Scope::Project, &home).unwrap();
            std::fs::read_to_string(&path).unwrap()
        };
        assert_eq!(save(&|_| {}), before);
        let edited = save(&|json| json["steps"][0]["run"] = "echo b".into());
        assert_eq!(edited, before.replace("echo a", "echo b"));
        assert!(edited.contains("\nversion: 1 # format\n"), "{edited}");
    }

    #[test]
    fn every_shipped_template_validates() {
        for (name, text) in SHIPPED_TEMPLATES {
            let wf = parse_workflow(text).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(wf.name, name);
            let problems = validate_workflow_semantics(&wf);
            assert!(problems.is_empty(), "{name}: {problems:?}");
        }
    }

    /// Every agent step of `steps`, in document order, through loops and stages.
    fn agent_steps(steps: &[Step]) -> Vec<&AgentStep> {
        let mut found = Vec::new();
        for step in steps {
            match step {
                Step::Agent(a) => found.push(a),
                Step::Loop(l) => found.extend(agent_steps(&l.steps)),
                Step::Stages(s) => found.extend(agent_steps(&s.steps)),
                _ => {}
            }
        }
        found
    }

    /// `text` as a run with the built-in actors would see it.
    fn resolved_template(text: &str) -> Workflow {
        let wf = parse_workflow(text).unwrap();
        resolve_actors(&wf, &default_config()).unwrap().into_owned()
    }

    #[test]
    fn no_shipped_agent_step_sets_a_runner_model_or_effort() {
        for (name, text) in SHIPPED_TEMPLATES {
            let wf = parse_workflow(text).unwrap();
            for step in agent_steps(&wf.steps) {
                let at = format!("{name}: {}", step.id);
                assert!(step.actor.is_some(), "{at}");
                assert_eq!(step.runner, None, "{at}");
                assert_eq!(step.model, None, "{at}");
                assert_eq!(step.effort, None, "{at}");
            }
        }
    }

    #[test]
    fn shipped_templates_resolve_with_the_built_in_actors() {
        use EffortLevel::{High, Low, Medium};
        let plan = ("planner", "opus", None);
        let execute = ("executor", "sonnet", Some(Medium));
        let review = ("reviewer", "opus", Some(High));
        let summary = ("summarizer", "haiku", Some(Low));
        // Each template's agent steps, in document order.
        let expected = [
            (
                "iterate",
                vec![
                    ("plan", plan),
                    ("execute", execute),
                    ("review", review),
                    ("commit-message", summary),
                ],
            ),
            (
                "develop",
                vec![("plan", plan), ("execute", execute), ("review", review)],
            ),
            (
                "factory",
                vec![
                    ("plan", plan),
                    ("issue-body", summary),
                    ("execute", execute),
                    ("review", review),
                    ("pr-summary", summary),
                    ("ci-fix", execute),
                ],
            ),
            (
                "research",
                vec![("frame", plan), ("research", plan), ("check", review)],
            ),
            ("author-workflow", vec![("design", plan)]),
        ];
        assert_eq!(expected.len(), SHIPPED_TEMPLATES.len());
        let config = default_config();
        for (name, steps) in expected {
            let wf = parse_workflow(read_template(name)).unwrap();
            let named: Vec<_> = agent_steps(&wf.steps)
                .iter()
                .map(|s| (s.id.as_str(), s.actor.as_deref().unwrap()))
                .collect();
            let want: Vec<_> = steps.iter().map(|(id, s)| (*id, s.0)).collect();
            assert_eq!(named, want, "{name}");

            let resolved = resolve_actors(&wf, &config).unwrap();
            let got: Vec<_> = agent_steps(&resolved.steps)
                .iter()
                .map(|s| {
                    (
                        s.id.as_str(),
                        s.runner.as_deref(),
                        s.model.as_deref(),
                        s.effort,
                    )
                })
                .collect();
            let want: Vec<_> = steps
                .iter()
                .map(|(id, (_, model, effort))| (*id, Some("claude"), Some(*model), *effort))
                .collect();
            assert_eq!(got, want, "{name}");
        }
    }

    #[test]
    fn every_shipped_template_starts_with_the_schema_modeline() {
        use crate::workflow_write::schema_modeline;
        for (name, text) in SHIPPED_TEMPLATES {
            assert_eq!(
                text.lines().next(),
                Some(schema_modeline().as_str()),
                "{name}"
            );
        }
    }

    #[test]
    fn every_writer_puts_the_modeline_on_top_once() {
        use crate::workflow_write::schema_modeline;
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        let home = dir.path().join("home");
        let modeline = format!("{}\n", schema_modeline());
        let once = |path: &str| {
            let text = std::fs::read_to_string(path).unwrap();
            assert!(text.starts_with(&modeline), "{path}: {text}");
            assert_eq!(text.matches("yaml-language-server").count(), 1, "{path}");
        };
        let wf_dir = format!("{ws}/.whiphand/workflows");
        init_workspace(&ws, &home, InitOptions::default()).unwrap();
        for (name, _) in SHIPPED_TEMPLATES {
            once(&format!("{wf_dir}/{name}.yaml"));
        }
        once(&create_workflow(&ws, "triage", Scope::Project, &home).unwrap());
        std::fs::remove_file(format!("{wf_dir}/research.yaml")).unwrap();
        restore_workflows(&ws, &home, Scope::Project, None, &["develop".into()]).unwrap();
        once(&format!("{wf_dir}/research.yaml"));
        once(&format!("{wf_dir}/develop.yaml"));
        // Clone keeps the source's modeline, and adds one to a source without.
        once(&clone_workflow(&ws, "iterate", "copy", Scope::Project, &home).unwrap());
        create_workflow_from_text(&ws, "bare", AUTHORED, Scope::Project, &home, false).unwrap();
        once(&clone_workflow(&ws, "bare", "bare-copy", Scope::Project, &home).unwrap());
        // A fresh save emits the workflow and puts the modeline on top.
        let wf = parse_workflow(AUTHORED).unwrap();
        once(&update_workflow(&ws, "saved", &wf, Scope::Project, &home).unwrap());
        // `--from` keeps the author's text: no modeline when it had none,
        // theirs as it is when it had one.
        let bare = std::fs::read_to_string(format!("{wf_dir}/bare.yaml")).unwrap();
        assert!(!bare.contains("yaml-language-server"), "{bare}");
        let theirs = format!("# yaml-language-server: $schema=./mine.json\n{AUTHORED}");
        let path = create_workflow_from_text(&ws, "theirs", &theirs, Scope::Project, &home, false)
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            theirs.replace("name: draft", "name: theirs")
        );
    }

    #[test]
    fn every_shipped_template_is_in_the_current_format() {
        use crate::migrate::migrate_workflow_text;
        use crate::schema::WORKFLOW_FORMAT_VERSION;
        for (name, text) in SHIPPED_TEMPLATES {
            let wf = parse_workflow(text).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(wf.version, Some(WORKFLOW_FORMAT_VERSION), "{name}");
            assert_eq!(migrate_workflow_text(text), Ok(None), "{name}");
        }
    }

    #[test]
    fn no_shipped_template_writes_over_the_run_snapshot() {
        use crate::store::markers::WORKFLOW_SNAPSHOT_NAME;
        let forbidden = [
            format!("{{{{ run.dir }}}}/{WORKFLOW_SNAPSHOT_NAME}"),
            format!("$WHIPHAND_RUN_DIR/{WORKFLOW_SNAPSHOT_NAME}"),
        ];
        for (name, text) in SHIPPED_TEMPLATES {
            for path in &forbidden {
                assert!(
                    !text.contains(path.as_str()),
                    "{name} refers to {path}, the run's workflow snapshot"
                );
            }
        }
    }

    #[test]
    fn develop_runs_in_a_worktree() {
        use crate::types::WorktreeSetting;
        let text = read_template("develop");
        let wf = parse_workflow(text).unwrap();
        assert_eq!(
            wf.worktree,
            Some(WorktreeSetting::Enabled {
                base: Some("{{ inputs.base }}".into()),
                branch: Some("feature/{{ run.slug }}".into()),
                sync: None,
            })
        );
        assert!(
            !text
                .lines()
                .any(|l| l.trim().trim_start_matches("- ").trim() == "id: branch"),
            "develop still has a branch step"
        );
        assert!(!text.contains("git checkout"), "develop still checks out");
        assert!(
            !text.contains("sync-base"),
            "develop still has a sync-base step"
        );
        assert!(
            !text.contains("git reset --hard"),
            "develop still resets hard"
        );
        assert!(text.contains("run: eval \"{{ inputs.push_command }}\""));
    }

    #[test]
    fn develop_runs_unattended() {
        let wf = parse_workflow(read_template("develop")).unwrap();
        let problems = crate::schema::unattended_problems(&wf);
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn iterate_stays_on_the_current_branch() {
        let text = read_template("iterate");
        let wf = parse_workflow(text).unwrap();
        assert_eq!(wf.worktree, None);
        for moves in ["git checkout", "git switch", "git reset", "git fetch"] {
            assert!(!text.contains(moves), "iterate runs {moves}");
        }
        assert!(text.contains("\n  - id: commit\n"));
        assert!(text.contains("run: git status --porcelain"));
        assert!(text.contains("inputs: [plan, execute, checks, sign-off, baseline]"));
    }

    /// Lean defaults (docs/design.md "Starter workflows"): headless steps load no
    /// plugins or MCP servers and get a tool list and an effort per role; the
    /// human's planning session keeps their setup; checks run before review.
    #[test]
    fn iterate_ships_lean_defaults() {
        use crate::types::{
            BuiltinTool as T, ContextDiff, ContextInputs, ContextTests, EffortLevel, Restriction,
            Step, StepMode, effective_context,
        };
        fn find<'a>(steps: &'a [Step], id: &str) -> Option<&'a Step> {
            steps.iter().find_map(|s| match s {
                _ if s.id() == id => Some(s),
                Step::Loop(l) => find(&l.steps, id),
                _ => None,
            })
        }
        let text = read_template("iterate");
        let wf = resolved_template(text);
        let none = Some(Restriction::Allow(vec![]));
        let open = Some(Restriction::Deny(vec![]));
        assert_eq!(wf.mcp.as_ref().unwrap().restriction, none);
        assert_eq!(wf.plugins.as_ref().unwrap().restriction, none);
        assert!(wf.inputs.as_ref().unwrap().get("lint_command").is_some());
        let agent = |id: &str| match find(&wf.steps, id) {
            Some(Step::Agent(a)) => a.clone(),
            _ => panic!("{id} is not an agent step"),
        };
        let plan = agent("plan");
        assert_eq!(plan.mode, StepMode::Interactive);
        assert_eq!(plan.mcp.as_ref().unwrap().restriction, open);
        assert_eq!(plan.plugins.as_ref().unwrap().restriction, open);
        assert_eq!((plan.tools.as_ref(), plan.effort), (None, None));
        for (id, tools, effort) in [
            (
                "execute",
                &[T::Read, T::Search, T::Edit, T::Shell][..],
                EffortLevel::Medium,
            ),
            (
                "review",
                &[T::Read, T::Search, T::Shell][..],
                EffortLevel::High,
            ),
            (
                "commit-message",
                &[T::Read, T::Search, T::Shell][..],
                EffortLevel::Low,
            ),
        ] {
            let a = agent(id);
            assert_eq!(a.mode, StepMode::Headless, "{id}");
            assert_eq!(a.tools.as_deref(), Some(tools), "{id}");
            assert_eq!(a.effort, Some(effort), "{id}");
            let c = effective_context(&wf, &a).unwrap();
            assert_eq!(c.inputs, ContextInputs::Inline, "{id}");
            let packs_diff = id != "execute";
            assert_eq!(c.diff != ContextDiff::Off, packs_diff, "{id}");
            let tail = if id == "commit-message" {
                ContextTests::None
            } else {
                ContextTests::Tail
            };
            assert_eq!(c.tests, tail, "{id}");
        }
        assert_eq!(agent("commit-message").model.as_deref(), Some("haiku"));
        let Some(Step::Loop(fix)) = find(&wf.steps, "check-fix") else {
            panic!("check-fix is not a loop")
        };
        assert_eq!(fix.until, "checks");
        let Some(Step::Command(checks)) = find(&wf.steps, "checks") else {
            panic!("checks is not a command step")
        };
        assert_eq!(checks.verdict, Some(true));
        assert!(checks.run.contains(
            "\"{{ run.whiphand }}\" check-stage --report \"$WHIPHAND_ARTIFACT_EXECUTE\""
        ));
        assert!(checks.run.contains("eval \"{{ inputs.lint_command }}\""));
        // check-stage sees the tree before the tests or lint can write to it.
        let at = |needle: &str| checks.run.find(needle).unwrap();
        assert!(at("check-stage") < at("eval \"{{ inputs.test_command }}\""));
    }

    /// `develop` gets iterate's lean defaults, plus what stage files allow: a
    /// human approves every stage's Verify commands when planning ends (the
    /// checks hold the frozen list to that approval), and each stage's commit
    /// message is written by a command from the stage file, not by a model.
    #[test]
    fn develop_ships_lean_defaults() {
        use crate::types::{
            BuiltinTool as T, Capture, ContextDiff, ContextInputs, ContextTests, EffortLevel,
            ManualDefault, Restriction, Step, StepMode, effective_context,
        };
        fn find<'a>(steps: &'a [Step], id: &str) -> Option<&'a Step> {
            steps.iter().find_map(|s| {
                if s.id() == id {
                    Some(s)
                } else if s.is_container() {
                    find(s.child_steps(), id)
                } else {
                    None
                }
            })
        }
        let text = read_template("develop");
        let wf = resolved_template(text);
        let none = Some(Restriction::Allow(vec![]));
        let open = Some(Restriction::Deny(vec![]));
        assert_eq!(wf.mcp.as_ref().unwrap().restriction, none);
        assert_eq!(wf.plugins.as_ref().unwrap().restriction, none);
        assert!(wf.inputs.as_ref().unwrap().get("lint_command").is_some());
        let agent = |id: &str| match find(&wf.steps, id) {
            Some(Step::Agent(a)) => a.clone(),
            _ => panic!("{id} is not an agent step"),
        };
        let command = |id: &str| match find(&wf.steps, id) {
            Some(Step::Command(c)) => c.clone(),
            _ => panic!("{id} is not a command step"),
        };
        let until = |id: &str| match find(&wf.steps, id) {
            Some(Step::Loop(l)) => l.until.clone(),
            _ => panic!("{id} is not a loop"),
        };

        // Planning: plan → collect-verify until it parses, then the human
        // approves the commands; a rejection reopens the plan.
        let plan = agent("plan");
        assert_eq!(plan.mode, StepMode::Interactive);
        assert_eq!(plan.mcp.as_ref().unwrap().restriction, open);
        assert_eq!(plan.plugins.as_ref().unwrap().restriction, open);
        assert_eq!((plan.tools.as_ref(), plan.effort), (None, None));
        for needed in ["collect-verify", "approve-verify"] {
            assert!(plan.inputs.as_ref().unwrap().iter().any(|i| i == needed));
        }
        for format in [
            "## Files",
            "## Verify",
            "```sh",
            "<<",
            "both the old and the new path",
        ] {
            assert!(plan.prompt.contains(format), "plan prompt: {format}");
        }
        assert_eq!(until("plan-check"), "collect-verify");
        assert_eq!(until("planning"), "approve-verify");
        let collect = command("collect-verify");
        assert_eq!(collect.verdict, Some(true));
        assert_eq!(collect.run, "\"{{ run.whiphand }}\" check-stage --collect");
        let Some(Step::Approval(gate)) = find(&wf.steps, "approve-verify") else {
            panic!("approve-verify is not an approval step")
        };
        assert_eq!(gate.default, Some(ManualDefault::Ask));
        assert_eq!(gate.capture, Some(Capture::Review));
        assert_eq!(gate.verdict, Some(true));
        assert!(
            gate.inputs
                .as_ref()
                .unwrap()
                .iter()
                .any(|i| i == "collect-verify")
        );
        assert_eq!(
            gate.attest.as_deref(),
            Some(
                &[
                    "{{ run.dir }}/verify.md".to_string(),
                    "{{ run.dir }}/verify.lock".to_string()
                ][..]
            )
        );

        // Each stage: execute → checks until they pass, then review.
        for (id, tools, effort) in [
            (
                "execute",
                &[T::Read, T::Search, T::Edit, T::Shell][..],
                EffortLevel::Medium,
            ),
            (
                "review",
                &[T::Read, T::Search, T::Shell][..],
                EffortLevel::High,
            ),
        ] {
            let a = agent(id);
            assert_eq!(a.mode, StepMode::Headless, "{id}");
            assert_eq!(a.tools.as_deref(), Some(tools), "{id}");
            assert_eq!(a.effort, Some(effort), "{id}");
            let c = effective_context(&wf, &a).unwrap();
            assert_eq!(c.inputs, ContextInputs::Inline, "{id}");
            assert_eq!(c.diff != ContextDiff::Off, id == "review", "{id}");
            assert_eq!(c.tests, ContextTests::Tail, "{id}");
        }
        assert!(agent("execute").prompt.contains("both the old and"));
        assert_eq!(until("check-fix"), "checks");
        let checks = command("checks");
        assert_eq!(checks.verdict, Some(true));
        assert!(checks.run.contains(
            "\"{{ run.whiphand }}\" check-stage --approved-by approve-verify --require-stage \
             --report \"$WHIPHAND_ARTIFACT_EXECUTE\""
        ));
        assert!(checks.run.contains("eval \"{{ inputs.lint_command }}\""));
        let at = |needle: &str| checks.run.find(needle).unwrap();
        assert!(at("check-stage") < at("eval \"{{ inputs.test_command }}\""));

        // The commit message is a command: no step but plan, execute and
        // review spawns a model.
        let message = command("commit-message");
        let file = "\"{{ run.dir }}/commit-messages/{{ stage.id }}.txt\"";
        assert!(message.run.contains(&format!("msg={file}")));
        assert!(message.run.contains("\"{{ stage.title }}\""));
        assert!(message.run.contains("goal"));
        assert!(
            command("commit")
                .run
                .contains(&format!("git commit --cleanup=whitespace -F {file}"))
        );
        let mut agents = Vec::new();
        fn agents_in(steps: &[Step], out: &mut Vec<String>) {
            for s in steps {
                match s {
                    Step::Agent(a) => out.push(a.id.clone()),
                    _ if s.is_container() => agents_in(s.child_steps(), out),
                    _ => {}
                }
            }
        }
        agents_in(&wf.steps, &mut agents);
        assert_eq!(agents, ["plan", "execute", "review"]);
    }

    /// The shell command steps use, with Git for Windows' tools first on
    /// `PATH` on Windows, as they get it.
    struct ShellRig {
        shell: String,
        path: Option<String>,
    }

    impl ShellRig {
        /// `None` when there is no POSIX shell.
        fn new() -> Option<Self> {
            use crate::process::shell::{ShellResult, resolve_shell};
            let ShellResult::Ok(shell) = resolve_shell() else {
                return None;
            };
            let path = cfg!(windows).then(|| {
                crate::engine::command::path_with_shell_dir(
                    &shell,
                    std::env::var("PATH").ok().as_deref(),
                )
            });
            Some(ShellRig { shell, path })
        }

        fn sh(&self, script: &str, cwd: &std::path::Path) -> std::process::Command {
            let mut cmd = std::process::Command::new(&self.shell);
            cmd.arg("-c").arg(script).current_dir(cwd);
            if let Some(p) = &self.path {
                cmd.env("PATH", p);
            }
            cmd
        }

        fn has(&self, tool: &str) -> bool {
            self.sh(&format!("command -v {tool}"), std::path::Path::new("."))
                .output()
                .is_ok_and(|o| o.status.success())
        }
    }

    /// A command step's `run:` as the shell sees it: each placeholder it
    /// uses is a shell variable.
    fn as_shell(run: &str) -> String {
        let mut script = run
            .replace("{{ run.dir }}", "${WHIPHAND_RUN_DIR}")
            .replace("{{ stage.id }}", "${WHIPHAND_STAGE_ID}")
            .replace("{{ stage.title }}", "${WHIPHAND_STAGE_TITLE}");
        while let Some(at) = script.find("{{ inputs.") {
            let end = at + script[at..].find(" }}").expect("a closed placeholder");
            let key = script[at + "{{ inputs.".len()..end].to_uppercase();
            script.replace_range(at..end + 3, &format!("${{WHIPHAND_INPUT_{key}}}"));
        }
        assert!(!script.contains("{{"), "{script}");
        script
    }

    /// develop's commit-message script, run through the shell and awk command
    /// steps use: a CRLF stage file whose ## Goal holds paragraphs, bullets
    /// and a fenced block (with a `# comment` that is not a heading), and
    /// titles that are cut at a space, or on a UTF-8 character boundary.
    #[test]
    fn develop_writes_the_commit_message_from_the_stage_file() {
        commit_message_from_the_stage_file("develop", "");
    }

    /// factory's is develop's, plus the run's issue as a trailer.
    #[test]
    fn factory_writes_the_commit_message_from_the_stage_file() {
        commit_message_from_the_stage_file("factory", "\nRefs: #42\n");
    }

    fn commit_message_from_the_stage_file(name: &str, trailer: &str) {
        use crate::types::Step;
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        let sh = |script: &str, cwd: &std::path::Path| rig.sh(script, cwd);
        let has = |tool: &str| rig.has(tool);
        if !has("awk") {
            eprintln!("skipped: no awk");
            return;
        }
        let wf = parse_workflow(read_template(name)).unwrap();
        let Some(Step::Stages(build)) = wf.steps.iter().find(|s| s.id() == "build") else {
            panic!("no build stages step")
        };
        let Some(Step::Command(step)) = build.steps.iter().find(|s| s.id() == "commit-message")
        else {
            panic!("commit-message is not a command step")
        };
        let script = as_shell(&step.run);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("issue-number"), "42\n").unwrap();
        let stage = dir.path().join("01-api.md");
        let text = "# ignored: the title comes from the engine\n\
            ## Out of scope\n```sh\n## Goal\n```\n\
            ## Goal\n\
            Parse the stage sections strictly, so a check can fail precisely instead of\n\
            guessing at what the planner meant.\n\
            \n\
            - a bullet that runs on long enough to need wrapping at seventy-two columns\n\
            - second\n\
            \n\
            ```sh\n# a comment, not a heading\ncargo test   --all\n\n```\n\
            After the fence.\n\
            ## Scope\nNot this.\n";
        std::fs::write(&stage, text.replace('\n', "\r\n")).unwrap();
        let body = "\n\
            Parse the stage sections strictly, so a check can fail precisely instead\n\
            of guessing at what the planner meant.\n\
            \n\
            - a bullet that runs on long enough to need wrapping at seventy-two\n\
            \x20 columns\n\
            - second\n\
            \n\
            ```sh\n# a comment, not a heading\ncargo test   --all\n\n```\n\
            After the fence.\n";
        let long =
            "Add the stage parser and wire it into check-stage for every staged workflow run";
        let accents = format!("a{}", "é".repeat(40));
        let euros = format!("x{}", "€".repeat(30));
        for (title, subject) in [
            (
                long,
                "Add the stage parser and wire it into check-stage for every staged",
            ),
            // 72 bytes would end inside an é (2 bytes) or a € (3 bytes).
            (accents.as_str(), &format!("a{}", "é".repeat(35))[..]),
            (euros.as_str(), &format!("x{}", "€".repeat(23))[..]),
            ("Short title", "Short title"),
        ] {
            let out = sh(&script, dir.path())
                .env("WHIPHAND_RUN_DIR", dir.path())
                .env("WHIPHAND_STAGE_ID", "01-api")
                .env("WHIPHAND_STAGE_TITLE", title)
                .env("WHIPHAND_STAGE_PATH", &stage)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let message = std::fs::read(dir.path().join("commit-messages/01-api.txt")).unwrap();
            let message = String::from_utf8(message).expect("the message is valid UTF-8");
            assert_eq!(message, format!("{subject}\n{body}{trailer}"), "{title}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), message);
        }

        // The commit step keeps the last message as written, the `#` line
        // in its fence included (git's default cleanup strips it).
        if !has("git") {
            eprintln!("skipped the commit: no git");
            return;
        }
        let Some(Step::Command(commit)) = build.steps.iter().find(|s| s.id() == "commit") else {
            panic!("commit is not a command step")
        };
        let commit = as_shell(&commit.run).replace(
            "git commit",
            "git -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit",
        );
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let mut setup = sh("git init -q && echo x > a.txt && git add a.txt", &repo);
        assert!(setup.output().unwrap().status.success());
        let out = sh(&commit, &repo)
            .env("WHIPHAND_RUN_DIR", dir.path())
            .env("WHIPHAND_STAGE_ID", "01-api")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let logged = sh("git log -1 --format=%B", &repo).output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&logged.stdout).trim_end(),
            format!("Short title\n{body}{trailer}").trim_end()
        );
    }

    #[test]
    fn factory_runs_in_a_worktree_and_unattended() {
        use crate::types::WorktreeSetting;
        let wf = parse_workflow(read_template("factory")).unwrap();
        assert_eq!(
            wf.worktree,
            Some(WorktreeSetting::Enabled {
                base: Some("{{ inputs.base }}".into()),
                branch: Some("feature/{{ run.slug }}".into()),
                sync: None,
            })
        );
        let problems = crate::schema::unattended_problems(&wf);
        assert!(problems.is_empty(), "{problems:?}");
        let description = wf.description.as_deref().unwrap();
        assert!(description.starts_with("GitHub only"), "{description}");
        assert!(description.contains("gh CLI"), "{description}");
    }

    /// `factory` is `develop` taken to a pull request: the same planning
    /// with its `default: ask` Verify gate and the same stage body, plus an
    /// issue, a guard that stops a stage no review passed before `--yes`
    /// accepts it, a pull request whose body is written by a command, and a
    /// CI loop whose fixer gets the failing log in its prompt.
    #[test]
    fn factory_ships_lean_defaults() {
        use crate::types::{
            BuiltinTool as T, Capture, ContextDiff, ContextInputs, ContextTests, EffortLevel,
            ManualDefault, Restriction, Step, StepMode, effective_context,
        };
        fn find<'a>(steps: &'a [Step], id: &str) -> Option<&'a Step> {
            steps.iter().find_map(|s| {
                if s.id() == id {
                    Some(s)
                } else if s.is_container() {
                    find(s.child_steps(), id)
                } else {
                    None
                }
            })
        }
        fn ids(steps: &[Step]) -> Vec<&str> {
            steps.iter().map(Step::id).collect()
        }
        let wf = resolved_template(read_template("factory"));
        let none = Some(Restriction::Allow(vec![]));
        let open = Some(Restriction::Deny(vec![]));
        assert_eq!(wf.mcp.as_ref().unwrap().restriction, none);
        assert_eq!(wf.plugins.as_ref().unwrap().restriction, none);
        let inputs = wf.inputs.as_ref().unwrap();
        for name in [
            "lint_command",
            "issue",
            "ci_timeout_minutes",
            "allow_no_checks",
        ] {
            assert!(inputs.get(name).is_some(), "{name}");
        }
        assert!(inputs.get("push_command").is_none());
        let agent = |id: &str| match find(&wf.steps, id) {
            Some(Step::Agent(a)) => a.clone(),
            _ => panic!("{id} is not an agent step"),
        };
        let command = |id: &str| match find(&wf.steps, id) {
            Some(Step::Command(c)) => c.clone(),
            _ => panic!("{id} is not a command step"),
        };
        let body = |id: &str| match find(&wf.steps, id) {
            Some(s) if s.is_container() => ids(s.child_steps()),
            _ => panic!("{id} is not a container"),
        };
        assert_eq!(
            ids(&wf.steps),
            [
                "planning",
                "issue-body",
                "issue",
                "build",
                "push",
                "pr-summary",
                "pr-body",
                "pr",
                "ci-loop"
            ]
        );
        assert_eq!(
            body("build"),
            [
                "do-review",
                "guard",
                "accept",
                "stage-changes",
                "commit-message",
                "commit"
            ]
        );
        assert_eq!(body("ci-loop"), ["ci-fix", "ci-push", "ci"]);

        // Planning is develop's: the human approves the Verify commands at a
        // gate --yes never answers.
        let plan = agent("plan");
        assert_eq!(plan.mode, StepMode::Interactive);
        assert_eq!(plan.mcp.as_ref().unwrap().restriction, open);
        assert_eq!(plan.plugins.as_ref().unwrap().restriction, open);
        assert_eq!((plan.tools.as_ref(), plan.effort), (None, None));
        let develop = parse_workflow(read_template("develop")).unwrap();
        let Some(Step::Agent(develop_plan)) = find(&develop.steps, "plan") else {
            panic!("develop has no plan step")
        };
        for line in develop_plan.prompt.lines().filter(|l| l.contains("## ")) {
            assert!(plan.prompt.contains(line), "plan prompt lacks: {line}");
        }
        let Some(Step::Approval(gate)) = find(&wf.steps, "approve-verify") else {
            panic!("approve-verify is not an approval step")
        };
        assert_eq!(gate.default, Some(ManualDefault::Ask));
        assert_eq!(gate.capture, Some(Capture::Review));
        assert_eq!(
            gate.attest.as_deref(),
            Some(
                &[
                    "{{ run.dir }}/verify.md".to_string(),
                    "{{ run.dir }}/verify.lock".to_string()
                ][..]
            )
        );
        assert_eq!(
            command("collect-verify").run,
            "\"{{ run.whiphand }}\" check-stage --collect"
        );

        // Each stage: develop's checks and roles; the gate takes --yes.
        for (id, tools, effort, diff) in [
            (
                "execute",
                &[T::Read, T::Search, T::Edit, T::Shell][..],
                EffortLevel::Medium,
                false,
            ),
            (
                "review",
                &[T::Read, T::Search, T::Shell][..],
                EffortLevel::High,
                true,
            ),
            (
                "ci-fix",
                &[T::Read, T::Search, T::Edit, T::Shell][..],
                EffortLevel::Medium,
                false,
            ),
        ] {
            let a = agent(id);
            assert_eq!(a.mode, StepMode::Headless, "{id}");
            assert_eq!(a.tools.as_deref(), Some(tools), "{id}");
            assert_eq!(a.effort, Some(effort), "{id}");
            let c = effective_context(&wf, &a).unwrap();
            assert_eq!(c.inputs, ContextInputs::Inline, "{id}");
            assert_eq!(c.diff != ContextDiff::Off, diff, "{id}");
            assert_eq!(c.tests, ContextTests::Tail, "{id}");
        }
        assert!(command("checks").run.contains(
            "\"{{ run.whiphand }}\" check-stage --approved-by approve-verify --require-stage \
             --report \"$WHIPHAND_ARTIFACT_EXECUTE\""
        ));
        let guard = command("guard");
        assert_eq!(guard.verdict, None);
        // The engine's parse_verdict: case-insensitive, any blank after the
        // colon, a word boundary after PASS.
        assert!(
            guard
                .run
                .contains("grep -Eiq '^verdict:[[:space:]]*pass([^[:alnum:]_]|$)'")
        );
        let Some(Step::Approval(accept)) = find(&wf.steps, "accept") else {
            panic!("accept is not an approval step")
        };
        assert_eq!(accept.default, Some(ManualDefault::Continue));
        assert_eq!(
            command("commit").run,
            match find(&develop.steps, "commit") {
                Some(Step::Command(c)) => c.run.clone(),
                _ => panic!("develop has no commit step"),
            }
        );

        // The pull request and CI: no model but ci-fix, bounded rounds.
        let Some(Step::Loop(ci)) = find(&wf.steps, "ci-loop") else {
            panic!("ci-loop is not a loop")
        };
        assert_eq!((ci.until.as_str(), ci.max_iterations), ("ci", Some(4)));
        assert_eq!(command("ci").verdict, Some(true));
        assert_eq!(agent("ci-fix").inputs.as_deref(), Some(&["ci".into()][..]));
        assert!(command("pr").run.contains("gh pr edit"));
        assert!(command("pr").run.contains("gh pr create"));
        let mut agents = Vec::new();
        fn agents_in(steps: &[Step], out: &mut Vec<String>) {
            for s in steps {
                match s {
                    Step::Agent(a) => out.push(a.id.clone()),
                    _ if s.is_container() => agents_in(s.child_steps(), out),
                    _ => {}
                }
            }
        }
        agents_in(&wf.steps, &mut agents);
        assert_eq!(
            agents,
            [
                "plan",
                "issue-body",
                "execute",
                "review",
                "pr-summary",
                "ci-fix"
            ]
        );
        for id in ["issue-body", "pr-summary"] {
            let a = agent(id);
            assert_eq!(a.mode, StepMode::Headless, "{id}");
            assert_eq!(a.tools.as_deref(), Some(&[T::Read, T::Search][..]), "{id}");
            assert_eq!(a.effort, Some(EffortLevel::Low), "{id}");
            assert_eq!(a.model.as_deref(), Some("haiku"), "{id}");
            assert!(!a.writes, "{id}");
            assert_eq!(a.inputs.as_deref(), Some(&["plan".into()][..]), "{id}");
            assert_eq!(
                effective_context(&wf, &a).unwrap().inputs,
                ContextInputs::Inline,
                "{id}"
            );
        }
        let issue_body = agent("issue-body");
        assert_eq!(issue_body.mode, StepMode::Headless);
        assert_eq!(issue_body.tools.as_deref(), Some(&[T::Read, T::Search][..]));
        assert_eq!(issue_body.effort, Some(EffortLevel::Low));
        assert_eq!(issue_body.model.as_deref(), Some("haiku"));
        assert!(!issue_body.writes);
        assert_eq!(issue_body.inputs.as_deref(), Some(&["plan".into()][..]));
        assert_eq!(
            effective_context(&wf, &issue_body).unwrap().inputs,
            ContextInputs::Inline
        );
        assert_eq!(
            command("issue").inputs.as_deref(),
            Some(&["plan".into(), "issue-body".into()][..])
        );
        assert_eq!(
            command("pr-body").inputs.as_deref(),
            Some(&["plan".into(), "pr-summary".into()][..])
        );

        // Inputs reach the shell only as quoted variables, and only the two
        // whole-command inputs are eval'd.
        fn commands_in(steps: &[Step], out: &mut Vec<String>) {
            for s in steps {
                match s {
                    Step::Command(c) => out.push(c.run.clone()),
                    _ if s.is_container() => commands_in(s.child_steps(), out),
                    _ => {}
                }
            }
        }
        let mut runs = Vec::new();
        commands_in(&wf.steps, &mut runs);
        for run in &runs {
            assert_eq!(
                run.matches("{{ inputs.").count(),
                run.matches("\"{{ inputs.").count(),
                "{run}"
            );
            for line in run.lines().filter(|l| l.contains("eval ")) {
                assert!(
                    line.contains("eval \"{{ inputs.test_command }}\"")
                        || line.contains("eval \"{{ inputs.lint_command }}\""),
                    "{line}"
                );
            }
            assert!(!run.contains("echo \"{{"), "{run}");
        }
    }

    /// Every command step of `factory` parses under the shell command steps
    /// use (`sh -n`): dash on Linux, Git for Windows' sh on Windows.
    #[test]
    fn factory_commands_parse_under_sh() {
        use crate::types::Step;
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        fn commands_in(steps: &[Step], out: &mut Vec<(String, String)>) {
            for s in steps {
                match s {
                    Step::Command(c) => out.push((c.id.clone(), c.run.clone())),
                    _ if s.is_container() => commands_in(s.child_steps(), out),
                    _ => {}
                }
            }
        }
        let wf = parse_workflow(read_template("factory")).unwrap();
        let mut runs = Vec::new();
        commands_in(&wf.steps, &mut runs);
        for (id, run) in runs {
            let out = rig
                .sh(&format!("set -n\n{run}"), std::path::Path::new("."))
                .output()
                .unwrap();
            assert!(out.status.success(), "{id}: {out:?}");
        }
    }

    fn factory_command(id: &str) -> String {
        use crate::types::Step;
        fn find(steps: &[Step], id: &str) -> Option<String> {
            steps.iter().find_map(|s| match s {
                Step::Command(c) if c.id == id => Some(c.run.clone()),
                _ if s.is_container() => find(s.child_steps(), id),
                _ => None,
            })
        }
        let wf = parse_workflow(read_template("factory")).unwrap();
        as_shell(&find(&wf.steps, id).expect("a factory command step"))
    }

    /// factory's pr-body script, run through the shell and awk command steps
    /// use: the agent's body (`pr-summary`) as it is, or, when that is
    /// missing, empty or blank, the plan's summary (its title and `## `
    /// section left out, a `## ` inside a fence kept), then `Closes #<issue>`;
    /// with neither, just the `Closes` line. No stage or commit lists.
    #[test]
    fn factory_writes_the_pr_body_from_the_run() {
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        if !rig.has("awk") {
            eprintln!("skipped: no awk");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("issue-number"), "42\n").unwrap();
        let plan = run.join("plan.md");
        let agent = run.join("pr-summary.md");
        let script = factory_command("pr-body");
        let go = |with_agent: bool| {
            let mut cmd = rig.sh(&script, dir.path());
            cmd.env("WHIPHAND_RUN_DIR", &run)
                .env("WHIPHAND_ARTIFACT_PLAN", &plan);
            if with_agent {
                cmd.env("WHIPHAND_ARTIFACT_PR_SUMMARY", &agent);
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            let body = std::fs::read_to_string(run.join("pr-body.md")).unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), body);
            assert!(!body.contains("## Stages") && !body.contains("## Commits"));
            body
        };
        std::fs::write(
            &plan,
            "# Plan: OAuth support\n\n\
             Sign in with GitHub instead\nof a password.\n\n\
             ```sh\n## not a heading\n```\n\n\
             ## Stages\n\n1. not in the summary\n",
        )
        .unwrap();
        let fallback = "Sign in with GitHub instead\nof a password.\n\n\
            ```sh\n## not a heading\n```\n\nCloses #42\n";

        std::fs::write(&agent, "Adds GitHub sign-in.\n\n- one\n- two\n\n").unwrap();
        assert_eq!(
            go(true),
            "Adds GitHub sign-in.\n\n- one\n- two\n\nCloses #42\n"
        );
        // A missing, empty or whitespace-only agent body falls back.
        std::fs::remove_file(&agent).unwrap();
        assert_eq!(go(true), fallback);
        assert_eq!(go(false), fallback);
        std::fs::write(&agent, "").unwrap();
        assert_eq!(go(true), fallback);
        std::fs::write(&agent, " \n\t\n\n").unwrap();
        assert_eq!(go(true), fallback);

        // No summary and no agent body: only the issue link.
        std::fs::write(&plan, "# Title only\n\n## Stages\n\nx\n").unwrap();
        assert_eq!(go(true), "Closes #42\n");
    }

    /// factory's issue script with a stand-in `gh`: the title is the plan's
    /// `# ` heading (not one in a fenced block or after a `## `), or else the
    /// feature's first line, cut at 120 bytes on a character boundary; the
    /// body is the agent's (`issue-body`) as it is, or, when that is missing,
    /// empty or blank, the plan's summary (its text before the first `## `
    /// outside fenced blocks, without the title heading); a second run (a
    /// resume) or an `issue` input opens nothing; and with neither source of
    /// a title the step fails.
    #[cfg(unix)]
    #[test]
    fn factory_opens_one_issue() {
        use std::os::unix::fs::PermissionsExt;
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        for tool in ["awk", "git"] {
            if !rig.has(tool) {
                eprintln!("skipped: no {tool}");
                return;
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(run.join("plans")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(run.join("plan.md"), "Summary.\n").unwrap();
        std::fs::write(run.join("plans/01-a.md"), "# First\n").unwrap();
        std::fs::write(run.join("plans/02-b.md"), "## Goal\nx\n").unwrap();
        let gh = bin.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\nprintf '%s|' \"$@\" >> \"$GH_CALLS\"; echo >> \"$GH_CALLS\"\n\
             echo https://github.com/o/r/issues/42\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        let init = "git init -q && git -c user.name=t -c user.email=t@t \
                    -c commit.gpgsign=false commit -q --allow-empty -m base";
        assert!(rig.sh(init, &repo).output().unwrap().status.success());
        let calls = dir.path().join("calls");
        let long = format!("Fix {}\nsecond line", "é".repeat(80));
        let feature = std::cell::RefCell::new(long);
        let issue = |given: &str| {
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
            rig.sh(&factory_command("issue"), &repo)
                .env("PATH", path)
                .env("GH_CALLS", &calls)
                .env("WHIPHAND_RUN_DIR", &run)
                .env("WHIPHAND_ARTIFACT_PLAN", run.join("plan.md"))
                .env("WHIPHAND_ARTIFACT_ISSUE_BODY", run.join("issue-body.md"))
                .env("WHIPHAND_INPUT_FEATURE", &*feature.borrow())
                .env("WHIPHAND_INPUT_ISSUE", given)
                .env("WHIPHAND_INPUT_CI_TIMEOUT_MINUTES", "60")
                .env("WHIPHAND_INPUT_ALLOW_NO_CHECKS", "no")
                .output()
                .unwrap()
        };
        let out = issue("");
        assert!(out.status.success(), "{out:?}");
        // "Fix " is 4 bytes; 58 é are 116 more, and a 59th would end at 122.
        let title = format!("Fix {}", "é".repeat(58));
        assert_eq!(
            std::fs::read_to_string(run.join("title.txt")).unwrap(),
            format!("{title}\n")
        );
        // No agent body yet: the plan's summary is posted.
        let body = run.join("issue-summary.md");
        assert_eq!(std::fs::read_to_string(&body).unwrap(), "Summary.\n");
        let called = format!(
            "issue|create|--title|{title}|--body-file|{}|\n",
            body.display()
        );
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), called);
        assert_eq!(
            std::fs::read_to_string(run.join("issue-number")).unwrap(),
            "42\n"
        );

        // A new run of the step over `plan`: the title, the plan's part of
        // the issue body, and the `gh` call it made.
        let open = |plan: &str| {
            std::fs::write(run.join("plan.md"), plan).unwrap();
            std::fs::remove_file(run.join("issue-number")).unwrap();
            std::fs::remove_file(&calls).unwrap();
            let out = issue("");
            assert!(out.status.success(), "{out:?}");
            let title = std::fs::read_to_string(run.join("title.txt")).unwrap();
            let text = std::fs::read_to_string(&body).unwrap();
            assert!(!text.contains("## Stages"), "{text}");
            let called = std::fs::read_to_string(&calls).unwrap();
            assert_eq!(
                called,
                format!(
                    "issue|create|--title|{}|--body-file|{}|\n",
                    title.trim_end_matches('\n'),
                    body.display()
                )
            );
            (title, text)
        };
        // The feature's first line stays the long one throughout.
        let planned = ("Planned title\n".to_string(), "Summary.\n".to_string());
        assert_eq!(open("# Planned title\n\nSummary.\n"), planned);
        assert_eq!(
            open("# Planned title ## \r\n\r\n \t\r\nSummary.\n"),
            planned
        );
        assert_eq!(
            open("```sh\n# a comment\n```\n~~~\n# another\n~~~\n# Real\nSummary.\n"),
            (
                "Real\n".into(),
                "```sh\n# a comment\n```\n~~~\n# another\n~~~\nSummary.\n".into()
            )
        );
        for (untitled, summary) in [
            ("Summary.\n\n## Scope\n\n# Too late\n", "Summary.\n"),
            ("```\n# fenced only\n```\n", "```\n# fenced only\n```\n"),
            ("# #\n\nSummary.\n", "# #\n\nSummary.\n"),
        ] {
            assert_eq!(open(untitled), (format!("{title}\n"), summary.to_string()));
        }
        // The summary stops at the first `## ` outside a fenced block; one
        // inside a fence stays, and so do the lines after it.
        assert_eq!(
            open("# T\n\nIntro.\n\n```md\n## in a fence\n```\nMore.\n\n## Scope\nout\n"),
            (
                "T\n".into(),
                "Intro.\n\n```md\n## in a fence\n```\nMore.\n".into()
            )
        );
        assert_eq!(
            open(&format!("# Add {}\n", "é".repeat(80))).0,
            format!("Add {}\n", "é".repeat(58))
        );
        // A titled plan needs nothing from the feature.
        *feature.borrow_mut() = " \nsecond line".into();
        assert_eq!(open("# Planned title\n\nSummary.\n"), planned);

        // The agent's body is posted as it is, with no stage list; a missing,
        // empty or blank one falls back to the plan's summary.
        let agent_body = run.join("issue-body.md");
        let posted = |plan: &str| {
            std::fs::write(run.join("plan.md"), plan).unwrap();
            std::fs::remove_file(run.join("issue-number")).unwrap();
            std::fs::remove_file(&calls).unwrap();
            let _ = std::fs::remove_file(&body);
            let out = issue("");
            assert!(out.status.success(), "{out:?}");
            let called = std::fs::read_to_string(&calls).unwrap();
            let used = called.split("|--body-file|").nth(1).unwrap();
            let used = used.trim_end_matches(['|', '\n']);
            (used.to_string(), std::fs::read_to_string(used).unwrap())
        };
        let written = "### Summary\nAgent text.\r\n\n## Why\nBecause.\n\n\n";
        std::fs::write(&agent_body, written).unwrap();
        assert_eq!(
            posted("# Planned title\n\nSummary.\n"),
            (agent_body.display().to_string(), written.to_string())
        );
        for blank in [None, Some(""), Some(" \n\t\r\n\n")] {
            match blank {
                None => std::fs::remove_file(&agent_body).unwrap(),
                Some(text) => std::fs::write(&agent_body, text).unwrap(),
            }
            assert_eq!(
                posted("# Planned title\n\nSummary.\n\n## Scope\nx\n"),
                (body.display().to_string(), "Summary.\n".to_string()),
                "{blank:?}"
            );
        }

        std::fs::write(run.join("plan.md"), "Summary.\n").unwrap();
        std::fs::write(&calls, &called).unwrap();
        *feature.borrow_mut() = "Feature".into();
        let out = issue("");
        assert!(out.status.success(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("reusing issue #42"));
        std::fs::remove_file(run.join("issue-number")).unwrap();
        assert!(issue("#7").status.success());
        assert_eq!(
            std::fs::read_to_string(run.join("issue-number")).unwrap(),
            "7\n"
        );
        std::fs::remove_file(run.join("issue-number")).unwrap();
        assert!(!issue("7a").status.success());
        // No title from either source is refused, with an issue to create,
        // given or reused: the pull request needs the title after every stage
        // is built.
        *feature.borrow_mut() = " \nsecond line".into();
        for given in ["", "7"] {
            let out = issue(given);
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr)
                    .contains("neither the plan's # heading nor the feature's first line"),
                "{out:?}"
            );
            assert!(!run.join("issue-number").exists());
        }
        std::fs::write(run.join("issue-number"), "42\n").unwrap();
        assert!(!issue("").status.success());
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), called);
    }

    /// factory's pr script with a stand-in `gh`: a branch with an open pull
    /// request gets the title and the new body put on it, and nothing is
    /// created.
    #[cfg(unix)]
    #[test]
    fn factory_retitles_an_open_pr() {
        use std::os::unix::fs::PermissionsExt;
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(run.join("title.txt"), "Planned title\n").unwrap();
        std::fs::write(run.join("pr-body.md"), "Body.\n").unwrap();
        let gh = bin.join("gh");
        std::fs::write(
            &gh,
            "#!/bin/sh\nprintf '%s|' \"$@\" >> \"$GH_CALLS\"; echo >> \"$GH_CALLS\"\n\
             case \"$*\" in *state*) echo OPEN ;; esac\n",
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let calls = dir.path().join("calls");
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let out = rig
            .sh(&factory_command("pr"), dir.path())
            .env("PATH", path)
            .env("GH_CALLS", &calls)
            .env("WHIPHAND_RUN_DIR", &run)
            .env("WHIPHAND_INPUT_BASE", "main")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            std::fs::read_to_string(&calls).unwrap(),
            format!(
                "pr|view|--json|state|-q|.state|\n\
                 pr|edit|--title|Planned title|--body-file|{}|\n\
                 pr|view|--json|url|-q|.url|\n",
                run.join("pr-body.md").display()
            )
        );
    }

    /// factory's ci-push refuses a ci-fix change under .github, which could
    /// make a failing check pass by dropping it, and commits nothing.
    #[cfg(unix)]
    #[test]
    fn factory_ci_push_stops_when_ci_fix_edits_the_ci_configuration() {
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        for tool in ["awk", "git"] {
            if !rig.has(tool) {
                eprintln!("skipped: no {tool}");
                return;
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let run = dir.path().join("run");
        std::fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("issue-number"), "42\n").unwrap();
        std::fs::write(run.join("ci-fix.md"), "Drop the failing job\n").unwrap();
        std::fs::write(
            repo.join(".github/workflows/ci.yml"),
            "jobs: {a: {}, b: {}}\n",
        )
        .unwrap();
        let git = "git -c user.name=t -c user.email=t@t -c commit.gpgsign=false -c core.hooksPath=";
        let init = format!("git init -q && git add -A && {git} commit -q -m base");
        assert!(rig.sh(&init, &repo).output().unwrap().status.success());
        std::fs::write(repo.join(".github/workflows/ci.yml"), "jobs: {a: {}}\n").unwrap();
        std::fs::write(repo.join("fix.txt"), "fixed\n").unwrap();
        let out = rig
            .sh(&factory_command("ci-push"), &repo)
            .env("WHIPHAND_RUN_DIR", &run)
            .env("WHIPHAND_ARTIFACT_CI_FIX", run.join("ci-fix.md"))
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "commit.gpgsign")
            .env("GIT_CONFIG_VALUE_0", "false")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&out.stdout);
        assert!(!out.status.success(), "{log}");
        assert!(
            log.contains("ci-fix changed the CI configuration; a human must review it:\n.github/workflows/ci.yml\n"),
            "{log}"
        );
        // Nothing was committed, and the index is left as it was.
        let head = rig
            .sh(
                "git rev-list --count HEAD && git diff --cached --name-only",
                &repo,
            )
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout), "1\n");
    }

    /// factory's CI wait with a stand-in `gh` (and `sleep` and `date`, so a
    /// five-minute wait takes no time): pending then green passes; a failed
    /// or cancelled check fails with its job's log; no checks fails unless
    /// allow_no_checks is yes, and always when the branch changed a workflow.
    #[cfg(unix)]
    #[test]
    fn factory_waits_for_ci() {
        use std::os::unix::fs::PermissionsExt;
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        for tool in ["awk", "git", "sed"] {
            if !rig.has(tool) {
                eprintln!("skipped: no {tool}");
                return;
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let tool = |name: &str, text: &str| {
            let path = bin.join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        // Call n of `gh pr checks` answers with checks-<n>.*, else checks.*.
        tool(
            "gh",
            "#!/bin/sh\ncase \"$1 $2\" in\n\
             'pr checks') n=$(cat \"$GH_DIR/n\" 2>/dev/null || echo 0); n=$((n + 1))\n\
             echo \"$n\" > \"$GH_DIR/n\"; f=\"$GH_DIR/checks-$n\"\n\
             [ -f \"$f.code\" ] || f=\"$GH_DIR/checks\"\n\
             [ -f \"$f.out\" ] && cat \"$f.out\"; [ -f \"$f.err\" ] && cat \"$f.err\" >&2\n\
             exit \"$(cat \"$f.code\")\" ;;\n\
             'run view') echo \"log of job $4\" ;;\nesac\n",
        );
        tool("sleep", "#!/bin/sh\n:\n");
        tool(
            "date",
            "#!/bin/sh\nt=$(cat \"$GH_DIR/t\" 2>/dev/null || echo 1000)\n\
             echo $((t + 31)) > \"$GH_DIR/t\"; echo \"$t\"\n",
        );
        let repo = dir.path().join("repo");
        let run = dir.path().join("run");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&run).unwrap();
        let git = "git -c user.name=t -c user.email=t@t -c commit.gpgsign=false";
        let init = format!(
            "git init -q && {git} commit -q --allow-empty -m base && \
             git rev-parse HEAD > ../run/start-commit"
        );
        assert!(rig.sh(&init, &repo).output().unwrap().status.success());
        let job = |n: u32| format!("https://github.com/o/r/actions/runs/1/job/{n}");
        // (answers as [(call, code, stdout, stderr)], allow_no_checks)
        let ci = |answers: &[(&str, i32, String, &str)], allow: &str| {
            let gh = dir.path().join(format!("gh-{}", rand_suffix()));
            std::fs::create_dir_all(&gh).unwrap();
            for (call, code, out, err) in answers {
                let f = gh.join(format!("checks{call}"));
                std::fs::write(f.with_extension("code"), code.to_string()).unwrap();
                std::fs::write(f.with_extension("out"), out).unwrap();
                std::fs::write(f.with_extension("err"), err).unwrap();
            }
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
            let out = rig
                .sh(&factory_command("ci"), &repo)
                .env("PATH", path)
                .env("GH_DIR", &gh)
                .env("WHIPHAND_RUN_DIR", &run)
                .env("WHIPHAND_INPUT_CI_TIMEOUT_MINUTES", "60")
                .env("WHIPHAND_INPUT_ALLOW_NO_CHECKS", allow)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            (out.status.success(), text)
        };
        let none = "no checks reported on the 'feature/x' branch\n";

        let (ok, log) = ci(
            &[
                ("-1", 8, format!("pending\tbuild\t{}\n", job(11)), ""),
                (
                    "",
                    0,
                    format!("pass\tbuild\t{}\nskipping\tdocs\t\n", job(11)),
                    "",
                ),
            ],
            "no",
        );
        assert!(ok, "{log}");
        assert!(log.ends_with("CI passed\nVERDICT: PASS\n"), "{log}");

        let (ok, log) = ci(
            &[(
                "",
                1,
                format!("fail\tbuild\t{}\npass\ttest\t{}\n", job(11), job(12)),
                "",
            )],
            "no",
        );
        assert!(!ok, "{log}");
        assert!(
            log.contains("== failed job 11 (last 30 lines)\nlog of job 11\n"),
            "{log}"
        );
        assert!(!log.contains("failed job 12"), "{log}");
        assert!(log.ends_with("VERDICT: FAIL\n"), "{log}");

        // A cancelled check (a job past its timeout) fails even on exit 0.
        let (ok, log) = ci(
            &[("", 0, format!("cancel\tbuild\t{}\n", job(13)), "")],
            "no",
        );
        assert!(!ok, "{log}");
        assert!(log.contains("log of job 13"), "{log}");

        let (ok, log) = ci(&[("", 1, String::new(), none)], "no");
        assert!(!ok, "{log}");
        assert!(log.contains("No checks were reported"), "{log}");
        assert!(log.ends_with("VERDICT: FAIL\n"), "{log}");
        let (ok, log) = ci(&[("", 1, String::new(), none)], "yes");
        assert!(ok, "{log}");
        assert!(log.ends_with("VERDICT: PASS\n"), "{log}");

        // Checks that appear within the five minutes are waited for.
        let (ok, log) = ci(
            &[
                ("-1", 1, String::new(), none),
                ("", 0, format!("pass\tbuild\t{}\n", job(11)), ""),
            ],
            "no",
        );
        assert!(ok, "{log}");

        // No checks after a workflow change never passes.
        let change = format!(
            "mkdir -p .github/workflows && echo x > .github/workflows/ci.yml && \
             git add . && {git} commit -q -m 'Change CI'"
        );
        assert!(rig.sh(&change, &repo).output().unwrap().status.success());
        let (ok, log) = ci(&[("", 1, String::new(), none)], "yes");
        assert!(!ok, "{log}");
        assert!(log.contains(".github/workflows/ci.yml"), "{log}");
    }

    /// factory's guard reads the review's first line as the engine does.
    #[test]
    fn factory_guard_reads_the_verdict_as_the_engine_does() {
        let Some(rig) = ShellRig::new() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let review = dir.path().join("review.md");
        for first in [
            "VERDICT: PASS",
            "verdict:pass",
            "Verdict:   Pass.",
            "VERDICT: PASS\r",
            "VERDICT: FAIL",
            "VERDICT: PASSED",
            " VERDICT: PASS",
            "",
        ] {
            std::fs::write(&review, format!("{first}\n## Blocking\n")).unwrap();
            let out = rig
                .sh(&factory_command("guard"), dir.path())
                .env("WHIPHAND_ARTIFACT_REVIEW", &review)
                .env("WHIPHAND_STAGE_ID", "01-a")
                .output()
                .unwrap();
            let engine = crate::engine::verdict::parse_verdict(first) == Some("pass");
            assert_eq!(out.status.success(), engine, "{first:?}");
        }
    }

    #[cfg(unix)] // only the Unix-only CI wait test uses it
    fn rand_suffix() -> u32 {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    #[test]
    fn executing_templates_keep_their_pins() {
        for name in ["iterate", "develop", "factory"] {
            let text = read_template(name);
            assert!(text.contains("uncommitted"), "{name}");
            assert!(
                text.contains("eval \"{{ inputs.test_command }}\""),
                "{name}"
            );
        }
    }

    #[test]
    fn author_workflow_designs_checks_signs_off_and_saves() {
        use crate::types::{Step, StepMode};
        let text = read_template("author-workflow");
        let wf = parse_workflow(text).unwrap();
        assert!(wf.description.is_some());
        let inputs = wf.inputs.as_ref().unwrap();
        for name in ["goal", "name"] {
            assert!(inputs.get(name).unwrap().required, "{name}");
        }
        assert_eq!(
            inputs.get("scope").unwrap().default.as_deref(),
            Some("project")
        );
        let ids: Vec<&str> = wf.steps.iter().map(Step::id).collect();
        assert_eq!(ids, ["human-review", "save"]);
        let Step::Loop(review) = &wf.steps[0] else {
            panic!("human-review is not a loop")
        };
        assert_eq!(
            (review.until.as_str(), review.max_iterations),
            ("sign-off", Some(5))
        );
        let Step::Loop(valid) = &review.steps[0] else {
            panic!("valid is not a loop")
        };
        assert_eq!(
            (valid.until.as_str(), valid.max_iterations),
            ("check", Some(3))
        );
        let Step::Agent(design) = &valid.steps[0] else {
            panic!("design is not an agent step")
        };
        assert_eq!(design.mode, StepMode::Interactive);
        assert!(!design.writes);
        assert_eq!(
            design.inputs.as_deref(),
            Some(&["attachments".into(), "check".into(), "sign-off".into()][..])
        );
        assert!(
            design
                .prompt
                .contains("\"{{ run.whiphand }}\" workflow-reference")
        );
        assert!(design.prompt.contains("{{ run.dir }}/draft.yaml"));
        let Step::Command(check) = &valid.steps[1] else {
            panic!("check is not a command")
        };
        assert_eq!(check.verdict, Some(true));
        assert!(check.run.contains("\"{{ run.whiphand }}\" validate"));
        let Step::Approval(sign_off) = &review.steps[1] else {
            panic!("sign-off is not an approval")
        };
        assert_eq!(sign_off.verdict, Some(true));
        let Step::Command(save) = &wf.steps[1] else {
            panic!("save is not a command")
        };
        assert!(
            save.run
                .contains("new-workflow \"{{ inputs.name }}\" --from")
        );
        assert!(save.run.contains("--replace"));
        // Never eval'd, never pasted unquoted: every input is a quoted variable.
        assert!(!save.run.contains("eval"));
        assert_eq!(
            save.run.matches("{{ inputs.").count(),
            save.run.matches("\"{{ inputs.").count() + save.run.matches("'{{ inputs.").count()
        );
    }

    #[test]
    fn init_writes_the_worktree_templates() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().to_string_lossy().into_owned();
        init_workspace(&ws, &dir.path().join("home"), InitOptions::default()).unwrap();
        let written =
            std::fs::read_to_string(dir.path().join(".whiphand/workflows/develop.yaml")).unwrap();
        assert!(written.contains("\nworktree:\n"));
    }

    struct Rig {
        _ws: tempfile::TempDir,
        _home: tempfile::TempDir,
        ws: String,
        home: std::path::PathBuf,
    }

    fn rig() -> Rig {
        let ws = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        Rig {
            ws: ws.path().to_string_lossy().into_owned(),
            home: home.path().to_path_buf(),
            _ws: ws,
            _home: home,
        }
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    const TEMPLATE_FILES: [&str; 5] = [
        "author-workflow.yaml",
        "develop.yaml",
        "factory.yaml",
        "iterate.yaml",
        "research.yaml",
    ];

    #[test]
    fn init_local_storage_global_workflows() {
        let r = rig();
        let opts = InitOptions {
            storage: Storage::Local,
            workflows: InitWorkflows::Global,
        };
        let out = init_workspace(&r.ws, &r.home, opts).unwrap();
        assert_eq!(out.created.len(), 1 + SHIPPED_TEMPLATES.len());
        assert_eq!(
            names_in(&Path::new(&r.ws).join(".whiphand")),
            ["config.yaml"]
        );
        assert_eq!(names_in(&r.home.join("workflows")), TEMPLATE_FILES);
        assert!(
            init_workspace(&r.ws, &r.home, opts)
                .unwrap()
                .created
                .is_empty()
        );
    }

    #[test]
    fn init_user_storage_local_workflows() {
        let r = rig();
        let opts = InitOptions {
            storage: Storage::User,
            workflows: InitWorkflows::Local,
        };
        let out = init_workspace(&r.ws, &r.home, opts).unwrap();
        assert_eq!(out.storage, Storage::User);
        assert!(names_in(Path::new(&r.ws)).is_empty());
        let layout = resolve_layout(Path::new(&r.ws), &r.home);
        assert_eq!(layout.storage, Storage::User);
        assert_eq!(
            names_in(&layout.user_dir),
            ["config.yaml", "workflows", "workspace.yaml"]
        );
        assert_eq!(names_in(&layout.user_dir.join("workflows")), TEMPLATE_FILES);
        assert!(!r.home.join("workflows").exists());
        let listed = crate::workspace::list_workflows(Path::new(&r.ws), &r.home);
        assert_eq!(listed.len(), SHIPPED_TEMPLATES.len());
        assert!(listed.iter().all(|e| e.source == Scope::Workspace));
        // marker and workflows are outside the workspace: reported absolutely
        assert!(out.created.iter().all(|p| Path::new(p).is_absolute()));
        assert_eq!(out.created.len(), 2 + SHIPPED_TEMPLATES.len());
        assert!(
            init_workspace(&r.ws, &r.home, opts)
                .unwrap()
                .created
                .is_empty()
        );
    }

    #[test]
    fn init_user_storage_global_workflows_keeps_existing_ones() {
        let r = rig();
        let global = r.home.join("workflows");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("iterate.yaml"), "mine").unwrap();
        let opts = InitOptions {
            storage: Storage::User,
            workflows: InitWorkflows::Global,
        };
        let out = init_workspace(&r.ws, &r.home, opts).unwrap();
        assert!(names_in(Path::new(&r.ws)).is_empty());
        assert_eq!(
            std::fs::read_to_string(global.join("iterate.yaml")).unwrap(),
            "mine"
        );
        assert_eq!(names_in(&global), TEMPLATE_FILES);
        // marker + config + the templates that were missing (all but iterate)
        assert_eq!(out.created.len(), 2 + SHIPPED_TEMPLATES.len() - 1);
        let layout = resolve_layout(Path::new(&r.ws), &r.home);
        assert_eq!(
            names_in(&layout.user_dir),
            ["config.yaml", "workspace.yaml"]
        );
    }

    fn statuses(r: &Rig, scope: Scope) -> Vec<(&'static str, &'static str)> {
        shipped_workflow_status(&r.ws, &r.home, scope)
            .unwrap()
            .into_iter()
            .map(|w| (w.name, w.status.as_str()))
            .collect()
    }

    fn outcomes(results: Vec<RestoreResult>) -> Vec<(&'static str, &'static str)> {
        results
            .into_iter()
            .map(|r| (r.name, r.outcome.as_str()))
            .collect()
    }

    fn owned(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn shipped_status_tells_missing_stock_and_modified() {
        let r = rig();
        assert_eq!(
            statuses(&r, Scope::Project),
            [
                ("iterate", "missing"),
                ("develop", "missing"),
                ("factory", "missing"),
                ("research", "missing"),
                ("author-workflow", "missing")
            ]
        );
        init_workspace(&r.ws, &r.home, InitOptions::default()).unwrap();
        let dir = Path::new(&r.ws).join(".whiphand/workflows");
        std::fs::remove_file(dir.join("develop.yaml")).unwrap();
        std::fs::write(dir.join("iterate.yaml"), "name: iterate\n").unwrap();
        // CRLF line endings (a Windows checkout) still read as stock.
        let research = read_template("research").replace('\n', "\r\n");
        std::fs::write(dir.join("research.yaml"), research).unwrap();
        assert_eq!(
            statuses(&r, Scope::Project),
            [
                ("iterate", "modified"),
                ("develop", "missing"),
                ("factory", "stock"),
                ("research", "stock"),
                ("author-workflow", "stock")
            ]
        );
        let listed = shipped_workflow_status(&r.ws, &r.home, Scope::Project).unwrap();
        assert!(listed.iter().all(|w| !w.description.is_empty()));
        // The global scope is its own: nothing there yet.
        assert!(
            statuses(&r, Scope::Global)
                .iter()
                .all(|(_, s)| *s == "missing")
        );
    }

    /// The `version:` line every file `init`, `new-workflow`, restore and
    /// clone write carries, just above its `name:`.
    fn assert_versioned(path: &Path, name: &str) {
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            text.contains(&format!("\nversion: 1\nname: {name}\n")),
            "{}: {text}",
            path.display()
        );
        assert_eq!(parse_workflow(&text).unwrap().version, Some(1));
    }

    #[test]
    fn init_new_workflow_restore_and_clone_write_the_version() {
        let r = rig();
        init_workspace(&r.ws, &r.home, InitOptions::default()).unwrap();
        let dir = Path::new(&r.ws).join(".whiphand/workflows");
        for (name, _) in SHIPPED_TEMPLATES {
            assert_versioned(&dir.join(format!("{name}.yaml")), name);
        }
        create_workflow(&r.ws, "triage", Scope::Project, &r.home).unwrap();
        assert_versioned(&dir.join("triage.yaml"), "triage");
        clone_workflow(&r.ws, "develop", "copy", Scope::Project, &r.home).unwrap();
        assert_versioned(&dir.join("copy.yaml"), "copy");
        std::fs::remove_file(dir.join("factory.yaml")).unwrap();
        restore_workflows(&r.ws, &r.home, Scope::Project, None, &[]).unwrap();
        assert_versioned(&dir.join("factory.yaml"), "factory");
    }

    #[test]
    fn an_older_stock_copy_reads_as_modified() {
        // A copy `init` wrote before templates carried `version: 1` is the
        // template without that line; like any template edit, it now
        // differs from the template and reads as modified.
        let r = rig();
        let dir = Path::new(&r.ws).join(".whiphand/workflows");
        std::fs::create_dir_all(&dir).unwrap();
        let older = read_template("research").replacen("version: 1\n", "", 1);
        assert_ne!(older, read_template("research"));
        std::fs::write(dir.join("research.yaml"), older).unwrap();
        assert_eq!(statuses(&r, Scope::Project)[3], ("research", "modified"));
    }

    #[test]
    fn restore_adds_the_missing_and_keeps_the_rest() {
        let r = rig();
        init_workspace(&r.ws, &r.home, InitOptions::default()).unwrap();
        let dir = Path::new(&r.ws).join(".whiphand/workflows");
        std::fs::remove_file(dir.join("develop.yaml")).unwrap();
        std::fs::write(dir.join("iterate.yaml"), "mine").unwrap();
        let out = restore_workflows(&r.ws, &r.home, Scope::Project, None, &[]).unwrap();
        assert_eq!(
            outcomes(out),
            [
                ("iterate", "kept"),
                ("develop", "added"),
                ("factory", "kept"),
                ("research", "kept"),
                ("author-workflow", "kept")
            ]
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("develop.yaml")).unwrap(),
            read_template("develop")
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("iterate.yaml")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn restore_replaces_only_what_it_is_told_to() {
        let r = rig();
        init_workspace(&r.ws, &r.home, InitOptions::default()).unwrap();
        let dir = Path::new(&r.ws).join(".whiphand/workflows");
        std::fs::write(dir.join("iterate.yaml"), "mine").unwrap();
        std::fs::write(dir.join("research.yaml"), "mine too").unwrap();
        let only = owned(&["iterate"]);
        let out = restore_workflows(&r.ws, &r.home, Scope::Project, Some(&only), &only).unwrap();
        assert_eq!(outcomes(out), [("iterate", "replaced")]);
        assert_eq!(
            std::fs::read_to_string(dir.join("iterate.yaml")).unwrap(),
            read_template("iterate")
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("research.yaml")).unwrap(),
            "mine too"
        );
    }

    #[test]
    fn restore_overwrites_a_yml_in_place() {
        let r = rig();
        let dir = Path::new(&r.ws).join(".whiphand/workflows");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("research.yml"), "old").unwrap();
        let names = owned(&["research"]);
        assert_eq!(statuses(&r, Scope::Project)[3], ("research", "modified"));
        let out = restore_workflows(&r.ws, &r.home, Scope::Project, Some(&names), &names).unwrap();
        assert_eq!(outcomes(out), [("research", "replaced")]);
        assert_eq!(names_in(&dir), ["research.yml"]);
        assert_eq!(statuses(&r, Scope::Project)[3], ("research", "stock"));
    }

    #[test]
    fn restore_acts_on_its_scope_only() {
        let r = rig();
        let out = restore_workflows(&r.ws, &r.home, Scope::Global, None, &[]).unwrap();
        assert!(out.iter().all(|x| x.outcome == RestoreOutcome::Added));
        assert_eq!(names_in(&r.home.join("workflows")), TEMPLATE_FILES);
        assert!(names_in(Path::new(&r.ws)).is_empty());
        let out = restore_workflows(&r.ws, &r.home, Scope::Workspace, None, &[]).unwrap();
        assert!(out.iter().all(|x| x.outcome == RestoreOutcome::Added));
        let private = user_workspace_dir(&r.home, Path::new(&r.ws)).join("workflows");
        assert_eq!(names_in(&private), TEMPLATE_FILES);
        assert!(names_in(Path::new(&r.ws)).is_empty());
    }

    #[test]
    fn restore_refuses_an_unknown_name_and_writes_nothing() {
        let r = rig();
        for (names, replace) in [
            (Some(owned(&["develop", "nope"])), vec![]),
            (None, owned(&["Bad"])),
        ] {
            let err = restore_workflows(&r.ws, &r.home, Scope::Project, names.as_deref(), &replace)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains(
                    "the shipped workflows are: iterate, develop, factory, research, author-workflow"
                ),
                "{err}"
            );
        }
        assert!(names_in(Path::new(&r.ws)).is_empty());
    }

    #[test]
    fn init_refuses_to_switch_storage() {
        let r = rig();
        init_workspace(&r.ws, &r.home, InitOptions::default()).unwrap();
        let user = InitOptions {
            storage: Storage::User,
            ..InitOptions::default()
        };
        let err = init_workspace(&r.ws, &r.home, user)
            .unwrap_err()
            .to_string();
        assert!(err.contains("not supported yet"), "{err}");
        assert!(!resolve_layout(Path::new(&r.ws), &r.home).user_dir.exists());

        let r = rig();
        init_workspace(&r.ws, &r.home, user).unwrap();
        let err = init_workspace(&r.ws, &r.home, InitOptions::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("not supported yet"), "{err}");
        assert!(names_in(Path::new(&r.ws)).is_empty());
        assert_eq!(existing_storage(&r.ws, &r.home), Some(Storage::User));
    }
}
