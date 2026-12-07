//! Workspace and workflow scaffolding (`scaffold.ts`): what `whiphand init`
//! and `whiphand new-workflow` write, and the desktop's update, delete and
//! clone of a workflow file.
//! The templates are `templates/*.yaml`, compiled in: a single
//! binary has no files beside it to read.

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
use crate::workflow_write::merge_workflow;
use crate::yaml_emit::stringify_yaml;

/// Every shipped template, in the order `init_workspace` writes them.
pub const SHIPPED_TEMPLATES: [(&str, &str); 4] = [
    ("iterate", include_str!("../templates/iterate.yaml")),
    ("develop", include_str!("../templates/develop.yaml")),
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
/// `name`, merged onto the text so its comments and layout survive. An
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
/// comments and layout survive, or freshly emitted when there is none.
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
        Err(e) if e.kind() == io::ErrorKind::NotFound => stringify_yaml(&js),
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
/// source's comments; an existing target is refused, never overwritten.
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
    let content = merge_workflow(&raw, &workflow_to_js(&renamed));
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
    let config_text = stringify_yaml(&config_to_js(&default_config()));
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

    #[test]
    fn renames_the_iterate_template() {
        let t = workflow_template("triage");
        assert!(t.contains("\nname: triage\n") || t.starts_with("name: triage\n"));
        assert!(t.starts_with("# triage — "));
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
    fn every_shipped_template_validates() {
        for (name, text) in SHIPPED_TEMPLATES {
            let wf = parse_workflow(text).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(wf.name, name);
            let problems = validate_workflow_semantics(&wf);
            assert!(problems.is_empty(), "{name}: {problems:?}");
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
        let wf = parse_workflow(text).unwrap();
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
        let wf = parse_workflow(text).unwrap();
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

    /// develop's commit-message script, run through the shell and awk command
    /// steps use: a CRLF stage file whose ## Goal holds paragraphs, bullets
    /// and a fenced block (with a `# comment` that is not a heading), and
    /// titles that are cut at a space, or on a UTF-8 character boundary.
    #[test]
    fn develop_writes_the_commit_message_from_the_stage_file() {
        use crate::process::shell::{ShellResult, resolve_shell};
        use crate::types::Step;
        let ShellResult::Ok(shell) = resolve_shell() else {
            eprintln!("skipped: no POSIX shell");
            return;
        };
        let path = if cfg!(windows) {
            Some(crate::engine::command::path_with_shell_dir(
                &shell,
                std::env::var("PATH").ok().as_deref(),
            ))
        } else {
            None
        };
        let sh = |script: &str, cwd: &std::path::Path| {
            let mut cmd = std::process::Command::new(&shell);
            cmd.arg("-c").arg(script).current_dir(cwd);
            if let Some(p) = &path {
                cmd.env("PATH", p);
            }
            cmd
        };
        let has = |tool: &str| {
            sh(&format!("command -v {tool}"), std::path::Path::new("."))
                .output()
                .is_ok_and(|o| o.status.success())
        };
        if !has("awk") {
            eprintln!("skipped: no awk");
            return;
        }
        let wf = parse_workflow(read_template("develop")).unwrap();
        let Some(Step::Stages(build)) = wf.steps.iter().find(|s| s.id() == "build") else {
            panic!("no build stages step")
        };
        let Some(Step::Command(step)) = build.steps.iter().find(|s| s.id() == "commit-message")
        else {
            panic!("commit-message is not a command step")
        };
        // As command steps see them: each placeholder is a shell variable.
        let script = step
            .run
            .replace("{{ run.dir }}", "${WHIPHAND_RUN_DIR}")
            .replace("{{ stage.id }}", "${WHIPHAND_STAGE_ID}")
            .replace("{{ stage.title }}", "${WHIPHAND_STAGE_TITLE}");
        assert!(!script.contains("{{"), "{script}");
        let dir = tempfile::tempdir().unwrap();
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
            assert_eq!(message, format!("{subject}\n{body}"), "{title}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), message);
        }

        // develop's commit step keeps the last message as written, the `#`
        // line in its fence included (git's default cleanup strips it).
        if !has("git") {
            eprintln!("skipped the commit: no git");
            return;
        }
        let Some(Step::Command(commit)) = build.steps.iter().find(|s| s.id() == "commit") else {
            panic!("commit is not a command step")
        };
        let commit = commit
            .run
            .replace("{{ run.dir }}", "${WHIPHAND_RUN_DIR}")
            .replace("{{ stage.id }}", "${WHIPHAND_STAGE_ID}")
            .replace(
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
            format!("Short title\n{body}").trim_end()
        );
    }

    #[test]
    fn executing_templates_keep_their_pins() {
        for name in ["iterate", "develop"] {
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

    const TEMPLATE_FILES: [&str; 4] = [
        "author-workflow.yaml",
        "develop.yaml",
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
        assert_eq!(statuses(&r, Scope::Project)[2], ("research", "modified"));
        let out = restore_workflows(&r.ws, &r.home, Scope::Project, Some(&names), &names).unwrap();
        assert_eq!(outcomes(out), [("research", "replaced")]);
        assert_eq!(names_in(&dir), ["research.yml"]);
        assert_eq!(statuses(&r, Scope::Project)[2], ("research", "stock"));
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
                    "the shipped workflows are: iterate, develop, research, author-workflow"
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
