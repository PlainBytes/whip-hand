//! The worktree a run asked for: the workflow's `worktree:` key, overridden per run.

use std::path::Path;

use crate::config::WorkspaceConfig;
use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::node_path;
use crate::obj;
use crate::path_form::{to_fwd_abs, to_native, to_workspace};
use crate::process::git::{
    GitResult, branch_exists, check_ref_format, current_branch, fetch, is_ancestor,
    rev_parse_commit, show_prefix, upstream_of, worktree_add,
};
use crate::store::runs::{get_run, list_runs};
use crate::types::{Workflow, WorktreeSetting};
use crate::work_dir::run_repo_dir;

/// What a run asked for, before rendering: `None` = run in the workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct WorktreeRequest {
    /// Raw template: the git revision the branch starts from.
    pub base: String,
    /// Raw template: the new branch's name.
    pub branch: String,
    /// Start from the base's up-to-date upstream. On unless the workflow says `sync: false`.
    pub sync: bool,
}

pub const DEFAULT_BASE: &str = "HEAD";
pub const DEFAULT_BRANCH: &str = "whiphand/{{ run.slug }}";

fn request(base: Option<&String>, branch: Option<&String>, sync: Option<bool>) -> WorktreeRequest {
    WorktreeRequest {
        base: base.map_or(DEFAULT_BASE, String::as_str).to_string(),
        branch: branch.map_or(DEFAULT_BRANCH, String::as_str).to_string(),
        sync: sync.unwrap_or(true),
    }
}

/// The per-run override wins; otherwise the workflow's own setting.
pub fn resolve_request(workflow: &Workflow, run_override: Option<bool>) -> Option<WorktreeRequest> {
    if run_override == Some(false) {
        return None;
    }
    match &workflow.worktree {
        Some(WorktreeSetting::Enabled { base, branch, sync }) => {
            Some(request(base.as_ref(), branch.as_ref(), *sync))
        }
        Some(WorktreeSetting::Disabled) | None => {
            (run_override == Some(true)).then(|| request(None, None, None))
        }
    }
}

/// Where a workspace keeps its runs' worktrees, below the data dir.
pub const WORKTREES_DIR: &str = crate::storage::WORKTREES_DIR_NAME;

/// Recorded in run.json as `worktree`. `path` and `tree` are absolute, `/`-form (like `workdir`).
#[derive(Clone, Debug, PartialEq)]
pub struct WorktreeRecord {
    /// The worktree root: `<data dir>/wt/<suffix>-<short-slug>`, or `<suffix>` when the run has no
    /// usable name (`<run-id>-<slug>` when that folder was taken; older runs: `worktrees/`). Always read from here, never rebuilt from the run id.
    pub path: String,
    /// Where steps run: `path` plus the workspace's prefix inside its repository.
    pub tree: String,
    /// Rendered.
    pub branch: String,
    /// Rendered, as written (e.g. `main`).
    pub base: String,
    /// The commit actually used: `base`'s, or its upstream's when synced.
    pub base_sha: String,
    /// What the branch started from: `origin/main` when synced, else `base`. Absent in
    /// records written before sync existed.
    pub started_from: Option<String>,
    /// The run whose worktree this run continues in; absent for the run that created it.
    pub continued_from: Option<String>,
}

/// A created worktree, and why it did not start from the synced upstream when it was
/// asked to (the runner reports that as a `worktree-sync` degradation).
#[derive(Clone, Debug, PartialEq)]
pub struct Created {
    pub record: WorktreeRecord,
    pub fallback: Option<String>,
}

/// Where the new branch starts.
struct Start {
    sha: String,
    from: String,
    fallback: Option<String>,
}

/// With `sync`, fetches `base`'s upstream and starts from the remote-tracking commit when the
/// local `base` is behind it. Never checks out or moves `base`. A base with no upstream starts
/// from itself silently; every other case that cannot sync falls back with a reason.
async fn choose_start(workspace: &Path, base: &str, base_sha: String, sync: bool) -> Start {
    let local = |fallback: Option<String>| Start {
        sha: base_sha.clone(),
        from: base.to_string(),
        fallback,
    };
    if !sync {
        return local(None);
    }
    let up = match upstream_of(workspace, base).await {
        GitResult::Ok(Some(up)) => up,
        GitResult::Ok(None) => return local(None),
        GitResult::NotARepo => return local(Some(not_a_repo(workspace))),
        GitResult::Unavailable(reason) => return local(Some(reason)),
    };
    match fetch(workspace, &up.remote, &up.merge_ref).await {
        GitResult::Ok(()) => {}
        GitResult::NotARepo => return local(Some(not_a_repo(workspace))),
        GitResult::Unavailable(reason) => {
            return local(Some(format!(
                "could not fetch {} from {}, starting from local '{base}': {reason}",
                up.merge_ref, up.remote
            )));
        }
    }
    let tracking = up
        .tracking_ref
        .strip_prefix("refs/remotes/")
        .unwrap_or(&up.tracking_ref)
        .to_string();
    let tip = match rev_parse_commit(workspace, &up.tracking_ref).await {
        GitResult::Ok(Some(sha)) => sha,
        GitResult::Ok(None) => {
            return local(Some(format!(
                "{tracking} does not exist after the fetch, starting from local '{base}'"
            )));
        }
        GitResult::NotARepo => return local(Some(not_a_repo(workspace))),
        GitResult::Unavailable(reason) => return local(Some(reason)),
    };
    match is_ancestor(workspace, &base_sha, &tip).await {
        GitResult::Ok(true) => Start {
            sha: tip,
            from: tracking,
            fallback: None,
        },
        GitResult::Ok(false) => local(Some(format!(
            "local '{base}' has commits not in {tracking}, starting from local '{base}'"
        ))),
        GitResult::NotARepo => local(Some(not_a_repo(workspace))),
        GitResult::Unavailable(reason) => local(Some(reason)),
    }
}

impl WorktreeRecord {
    /// The execution tree as a native path.
    pub fn native_tree(&self) -> String {
        to_native(&self.tree, "")
    }
}

/// What the refusals that need no run directory learned.
#[derive(Clone, Debug, PartialEq)]
pub struct Preflight {
    /// `git rev-parse --show-prefix`, `/`-form, "" at the repository root.
    pub prefix: String,
}

fn git_unavailable(reason: String) -> String {
    format!("worktree: {reason}")
}

/// A revision starting with `-` would be read by git as an option.
async fn resolve_base(workspace: &Path, base: &str) -> Result<String, String> {
    let not_a_commit = || format!("worktree: base '{base}' is not a commit in this repository");
    if base.starts_with('-') {
        return Err(not_a_commit());
    }
    match rev_parse_commit(workspace, base).await {
        GitResult::Ok(Some(sha)) => Ok(sha),
        GitResult::Ok(None) if base == DEFAULT_BASE => {
            Err("worktree: the repository has no commits yet".into())
        }
        GitResult::Ok(None) => Err(not_a_commit()),
        GitResult::NotARepo => Err(not_a_repo(workspace)),
        GitResult::Unavailable(reason) => Err(git_unavailable(reason)),
    }
}

fn not_a_repo(workspace: &Path) -> String {
    format!(
        "worktree: {} is not a git repository",
        workspace.to_string_lossy()
    )
}

/// Refusals that need no run dir: called before `create_run_dir`. `base` is rendered.
pub async fn preflight(workspace: &Path, base: &str) -> Result<Preflight, String> {
    let prefix = match show_prefix(workspace).await {
        GitResult::Ok(p) => p,
        GitResult::NotARepo => return Err(not_a_repo(workspace)),
        GitResult::Unavailable(reason) => return Err(git_unavailable(reason)),
    };
    resolve_base(workspace, base).await?;
    Ok(Preflight { prefix })
}

/// Longest slug part of a worktree folder name.
const FOLDER_SLUG_MAX: usize = 16;

/// The short worktree folder: the run id's random suffix, then the start of the run's slug when
/// the run has a usable name (`run_slug_for` yields the run id otherwise). Short, to keep paths
/// below the Windows limit; not unique, see [`long_folder_name`].
fn folder_name(run_id: &str, slug: &str) -> String {
    let suffix = run_id.rsplit('-').next().unwrap_or(run_id);
    if slug.is_empty() || slug == run_id {
        return suffix.to_string();
    }
    let short: String = slug.chars().take(FOLDER_SLUG_MAX).collect();
    let short = short.trim_end_matches('-');
    if short.is_empty() {
        suffix.to_string()
    } else {
        format!("{suffix}-{short}")
    }
}

/// The fallback folder when [`folder_name`] is taken: the full run id (unique), then the slug.
fn long_folder_name(run_id: &str, slug: &str) -> String {
    if slug.is_empty() || slug == run_id {
        run_id.to_string()
    } else {
        format!("{run_id}-{slug}")
    }
}

/// After auto-naming, before `run:start`. `branch` and `base` are rendered with the final scope.
/// Git is asked in `repo` (the run's work directory); the worktree folder goes below
/// `data_dir`, which holds the run data: `.whiphand/` or the user folder.
#[allow(clippy::too_many_arguments)]
pub async fn create(
    repo: &Path,
    data_dir: &Path,
    run_id: &str,
    slug: &str,
    branch: &str,
    base: &str,
    sync: bool,
    pf: &Preflight,
) -> Result<Created, String> {
    let invalid = || format!("worktree: '{branch}' is not a valid branch name");
    match check_ref_format(repo, branch).await {
        GitResult::Ok(true) => {}
        GitResult::Ok(false) => return Err(invalid()),
        GitResult::NotARepo => return Err(not_a_repo(repo)),
        GitResult::Unavailable(reason) => return Err(git_unavailable(reason)),
    }
    match branch_exists(repo, branch).await {
        GitResult::Ok(false) => {}
        GitResult::Ok(true) => {
            return Err(format!("worktree: branch '{branch}' already exists"));
        }
        GitResult::NotARepo => return Err(not_a_repo(repo)),
        GitResult::Unavailable(reason) => return Err(git_unavailable(reason)),
    }
    let local_sha = resolve_base(repo, base).await?;
    let start = choose_start(repo, base, local_sha, sync).await;
    let parent = worktrees_parent(&data_dir.to_string_lossy())
        .map_err(|e| format!("worktree: cannot create {WORKTREES_DIR}: {e}"))?;
    let mut path = node_path::join(&[&parent, &folder_name(run_id, slug)]);
    if Path::new(&path).exists() {
        path = node_path::join(&[&parent, &long_folder_name(run_id, slug)]);
    }
    match worktree_add(repo, Path::new(&path), branch, &start.sha).await {
        GitResult::Ok(()) => {}
        GitResult::NotARepo => return Err(not_a_repo(repo)),
        GitResult::Unavailable(reason) => return Err(git_unavailable(reason)),
    }
    let path = to_fwd_abs(&path);
    let tree = if pf.prefix.is_empty() {
        path.clone()
    } else {
        format!("{path}/{}", pf.prefix.trim_end_matches('/'))
    };
    // A workspace directory with nothing tracked in it is not in the checkout.
    std::fs::create_dir_all(to_native(&tree, ""))
        .map_err(|e| format!("worktree: cannot create {tree}: {e}"))?;
    Ok(Created {
        record: WorktreeRecord {
            path,
            tree,
            branch: branch.to_string(),
            base: base.to_string(),
            base_sha: start.sha,
            started_from: Some(start.from),
            continued_from: None,
        },
        fallback: start.fallback,
    })
}

/// Resume: the recorded worktree must still be there and still be that branch.
pub async fn check(record: &WorktreeRecord) -> Result<(), String> {
    let root = to_native(&record.path, "");
    if !Path::new(&root).is_dir() {
        return Err(format!("{root} is not a directory"));
    }
    match current_branch(Path::new(&root)).await {
        GitResult::Ok(Some(b)) if b == record.branch => Ok(()),
        GitResult::Ok(_) => Err(format!("{root} is not on branch '{}'", record.branch)),
        GitResult::NotARepo => Err(format!("{root} is not a git working tree")),
        GitResult::Unavailable(reason) => Err(reason),
    }
}

/// What `remove_sync` found.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoveWorktree {
    Removed,
    /// The directory was already gone; git's record of it is pruned.
    Absent,
    /// Modified or untracked files in it: git's first complaint line.
    Dirty(String),
    Failed(String),
}

fn git_sync(dir: &str, args: &[&str]) -> Result<std::process::Output, String> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| format!("git could not be run: {e}"))
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim()
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// `git worktree remove [--force] <path>`, then `git worktree prune`, asked in `repo`: the
/// run's work directory ([`run_repo_dir`]). Never deletes the branch.
/// Synchronous: retention is, so this does not go through `exec_runner`.
pub fn remove_sync(repo: &str, record: &WorktreeRecord, force: bool) -> RemoveWorktree {
    let path = to_native(&record.path, "");
    let prune = || git_sync(repo, &["worktree", "prune"]);
    if !Path::new(&path).exists() {
        return match prune() {
            Ok(out) if out.status.success() => RemoveWorktree::Absent,
            Ok(out) => RemoveWorktree::Failed(format!(
                "git worktree prune failed: {}",
                first_line(&out.stderr)
            )),
            Err(reason) => RemoveWorktree::Failed(reason),
        };
    }
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push("--");
    args.push(&path);
    let out = match git_sync(repo, &args) {
        Ok(out) => out,
        Err(reason) => return RemoveWorktree::Failed(reason),
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let line = first_line(&out.stderr);
        return if stderr.contains("contains modified or untracked files") {
            RemoveWorktree::Dirty(line)
        } else {
            RemoveWorktree::Failed(line)
        };
    }
    // The tree is gone either way; a failed prune only leaves stale metadata.
    let _ = prune();
    RemoveWorktree::Removed
}

pub fn record_from_manifest(manifest: &JsObject) -> Option<WorktreeRecord> {
    let w = manifest.prop("worktree").as_obj()?;
    let field = |k: &str| w.str_prop(k).map(str::to_string);
    Some(WorktreeRecord {
        path: field("path")?,
        tree: field("tree")?,
        branch: field("branch")?,
        base: field("base")?,
        base_sha: field("baseSha")?,
        started_from: field("startedFrom"),
        continued_from: field("continuedFrom"),
    })
}

pub fn record_to_js(r: &WorktreeRecord) -> JsObject {
    let mut o = obj! {
        "path" => r.path.as_str(), "tree" => r.tree.as_str(), "branch" => r.branch.as_str(),
        "base" => r.base.as_str(), "baseSha" => r.base_sha.as_str(),
    };
    if let Some(from) = &r.started_from {
        o.set("startedFrom", from.as_str());
    }
    if let Some(from) = &r.continued_from {
        o.set("continuedFrom", from.as_str());
    }
    o
}

/// The `worktree` an event carries: `path` is rewritten to workspace-relative on emit.
pub fn record_to_event(r: &WorktreeRecord) -> JsObject {
    let mut o = obj! {
        "path" => r.path.as_str(), "branch" => r.branch.as_str(),
        "base" => r.base.as_str(), "baseSha" => r.base_sha.as_str(),
    };
    if let Some(from) = &r.continued_from {
        o.set("continuedFrom", from.as_str());
    }
    o
}

/// `<data dir>/wt`, created with a `.gitignore` that hides it from git.
fn worktrees_parent(data_dir: &str) -> std::io::Result<String> {
    let parent = crate::storage::worktrees_dir_of(data_dir);
    std::fs::create_dir_all(&parent)?;
    let ignore = node_path::join(&[&parent, ".gitignore"]);
    if !Path::new(&ignore).exists() {
        std::fs::write(&ignore, "*\n")?;
    }
    Ok(parent)
}

/// The file under the worktrees dir that [`lock_claims`] locks.
pub const CLAIM_LOCK_NAME: &str = ".lock";

/// Held while a run claims an existing worktree (finds no running run in it, then writes a
/// `running` manifest that names it) and while a deletion decides a worktree is unused and
/// removes it, so neither sees the other half-done. An OS file lock: it spans processes and
/// goes when its holder does. Never hold one across an `.await`: the hosts run on one
/// thread, and a synchronous deletion waiting on it would stall the run holding it.
pub struct ClaimLock {
    _file: std::fs::File,
}

/// Waits for the workspace's [`ClaimLock`]; `data_dir` is where its worktrees live.
pub fn lock_claims(data_dir: &str) -> std::io::Result<ClaimLock> {
    let dir = worktrees_parent(data_dir)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(node_path::join(&[&dir, CLAIM_LOCK_NAME]))?;
    file.lock()?;
    Ok(ClaimLock { _file: file })
}

/// The id of a `running` run, other than `except`, whose worktree is at `path`.
pub fn busy_run(
    workspace: &str,
    config: &WorkspaceConfig,
    path: &str,
    except: Option<&str>,
) -> Option<String> {
    list_runs(workspace, config).into_iter().find_map(|run| {
        let id = run.run_id();
        if run.status() != "running" || Some(id.as_str()) == except {
            return None;
        }
        let record = record_from_manifest(&run.obj)?;
        (record.path == path).then_some(id)
    })
}

/// The ids of the runs, other than those in `exclude`, whose recorded worktree is at `path`
/// (compared in normalized `/`-form). `exclude` lets pruning ignore runs it removes in the
/// same pass.
pub fn sharing_runs(
    workspace: &str,
    config: &WorkspaceConfig,
    path: &str,
    exclude: &[String],
) -> Vec<String> {
    let want = normalize_path(path);
    list_runs(workspace, config)
        .into_iter()
        .filter_map(|run| {
            let id = run.run_id();
            if exclude.contains(&id) {
                return None;
            }
            let record = record_from_manifest(&run.obj)?;
            (normalize_path(&record.path) == want).then_some(id)
        })
        .collect()
}

fn normalize_path(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').to_string()
}

/// Where a run's steps ran, as a native path: its worktree, or its work directory
/// (the workspace itself, or the folder below it the run chose) when it had none. A recorded worktree that is gone is an error, not the workspace.
pub fn execution_tree(
    workspace: &str,
    config: &WorkspaceConfig,
    run_id: &str,
) -> Result<String, String> {
    let run = get_run(workspace, config, run_id).ok_or_else(|| format!("no run '{run_id}'"))?;
    let Some(record) = record_from_manifest(&run.obj) else {
        return Ok(run_repo_dir(workspace, &run.obj));
    };
    let tree = record.native_tree();
    if Path::new(&tree).is_dir() {
        Ok(tree)
    } else {
        Err(format!("the worktree for run '{run_id}' no longer exists"))
    }
}

/// A run summary as the protocol exposes it: `worktree` shrinks to the
/// workspace-relative `path` and the `branch`; a run without one keeps no key.
pub fn summary_for_protocol(summary: &JsObject, workspace: &str) -> JsObject {
    match record_from_manifest(summary) {
        Some(r) => {
            let mut w = obj! {
                "path" => to_workspace(&to_native(&r.path, ""), workspace),
                "branch" => r.branch.as_str(),
            };
            if let Some(from) = &r.continued_from {
                w.set("continuedFrom", from.as_str());
            }
            summary.spread(&obj! { "worktree" => JsValue::Obj(w) })
        }
        None => summary.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(worktree: Option<WorktreeSetting>) -> Workflow {
        Workflow {
            version: None,
            name: "w".into(),
            description: None,
            inputs: None,
            on_findings: None,
            worktree,
            mcp: None,
            plugins: None,
            context: None,
            budget: None,
            steps: vec![],
        }
    }

    fn defaults() -> WorktreeRequest {
        WorktreeRequest {
            base: DEFAULT_BASE.into(),
            branch: DEFAULT_BRANCH.into(),
            sync: true,
        }
    }

    fn custom() -> WorktreeSetting {
        WorktreeSetting::Enabled {
            base: Some("main".into()),
            branch: Some("f/{{ run.slug }}".into()),
            sync: None,
        }
    }

    fn custom_request() -> WorktreeRequest {
        WorktreeRequest {
            base: "main".into(),
            branch: "f/{{ run.slug }}".into(),
            sync: true,
        }
    }

    fn bare() -> WorktreeSetting {
        WorktreeSetting::Enabled {
            base: None,
            branch: None,
            sync: None,
        }
    }

    fn with_sync(sync: Option<bool>) -> WorktreeSetting {
        WorktreeSetting::Enabled {
            base: None,
            branch: None,
            sync,
        }
    }

    #[test]
    fn sync_follows_the_workflow_and_defaults_on() {
        let sync = |s| {
            resolve_request(&workflow(Some(with_sync(s))), None)
                .unwrap()
                .sync
        };
        assert!(sync(None));
        assert!(sync(Some(true)));
        assert!(!sync(Some(false)));
        // The `--worktree` override on a workflow without the key gets the default.
        assert!(resolve_request(&workflow(None), Some(true)).unwrap().sync);
        assert!(
            resolve_request(&workflow(Some(WorktreeSetting::Disabled)), Some(true))
                .unwrap()
                .sync
        );
    }

    #[test]
    fn override_off_always_runs_in_the_workspace() {
        for setting in [
            None,
            Some(WorktreeSetting::Disabled),
            Some(bare()),
            Some(custom()),
        ] {
            assert_eq!(resolve_request(&workflow(setting), Some(false)), None);
        }
    }

    #[test]
    fn override_on_uses_the_workflow_templates_or_defaults() {
        let on = Some(true);
        assert_eq!(resolve_request(&workflow(None), on), Some(defaults()));
        assert_eq!(
            resolve_request(&workflow(Some(WorktreeSetting::Disabled)), on),
            Some(defaults())
        );
        assert_eq!(
            resolve_request(&workflow(Some(bare())), on),
            Some(defaults())
        );
        assert_eq!(
            resolve_request(&workflow(Some(custom())), on),
            Some(custom_request())
        );
    }

    #[test]
    fn no_override_follows_the_workflow() {
        assert_eq!(resolve_request(&workflow(None), None), None);
        assert_eq!(
            resolve_request(&workflow(Some(WorktreeSetting::Disabled)), None),
            None
        );
        assert_eq!(
            resolve_request(&workflow(Some(bare())), None),
            Some(defaults())
        );
        assert_eq!(
            resolve_request(&workflow(Some(custom())), None),
            Some(custom_request())
        );
    }

    #[test]
    fn a_half_set_map_fills_the_other_field_from_defaults() {
        let setting = WorktreeSetting::Enabled {
            base: Some("dev".into()),
            branch: None,
            sync: None,
        };
        assert_eq!(
            resolve_request(&workflow(Some(setting)), None),
            Some(WorktreeRequest {
                base: "dev".into(),
                branch: DEFAULT_BRANCH.into(),
                sync: true,
            })
        );
    }

    fn sh(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
    }

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        sh(d.path(), &["init", "-q"]);
        sh(d.path(), &["config", "user.name", "T"]);
        sh(d.path(), &["config", "user.email", "t@example.com"]);
        std::fs::write(d.path().join("f"), "x").unwrap();
        sh(d.path(), &["add", "."]);
        sh(d.path(), &["commit", "-q", "-m", "i"]);
        d
    }

    fn linked_worktree(repo: &Path) -> WorktreeRecord {
        let tree = repo.join("wt");
        sh(
            repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "kept",
                tree.to_str().unwrap(),
            ],
        );
        let path = tree.to_string_lossy().replace('\\', "/");
        WorktreeRecord {
            path: path.clone(),
            tree: path,
            branch: "kept".into(),
            base: "HEAD".into(),
            base_sha: "abc".into(),
            started_from: None,
            continued_from: None,
        }
    }

    #[test]
    fn remove_sync_removes_a_clean_tree_and_keeps_the_branch() {
        let d = repo();
        let record = linked_worktree(d.path());
        let ws = d.path().to_string_lossy();
        assert_eq!(remove_sync(&ws, &record, false), RemoveWorktree::Removed);
        assert!(!d.path().join("wt").exists());
        sh(d.path(), &["rev-parse", "--verify", "-q", "kept"]);
    }

    #[test]
    fn remove_sync_refuses_a_dirty_tree_unless_forced() {
        let d = repo();
        let record = linked_worktree(d.path());
        std::fs::write(d.path().join("wt/scratch"), "wip").unwrap();
        let ws = d.path().to_string_lossy();
        assert!(matches!(
            remove_sync(&ws, &record, false),
            RemoveWorktree::Dirty(_)
        ));
        assert!(d.path().join("wt/scratch").is_file());
        assert_eq!(remove_sync(&ws, &record, true), RemoveWorktree::Removed);
        assert!(!d.path().join("wt").exists());
        sh(d.path(), &["rev-parse", "--verify", "-q", "kept"]);
    }

    #[test]
    fn remove_sync_reports_a_tree_that_is_already_gone() {
        let d = repo();
        let record = linked_worktree(d.path());
        std::fs::remove_dir_all(d.path().join("wt")).unwrap();
        let ws = d.path().to_string_lossy();
        assert_eq!(remove_sync(&ws, &record, false), RemoveWorktree::Absent);
        let listed = std::process::Command::new("git")
            .args(["worktree", "list"])
            .current_dir(d.path())
            .output()
            .unwrap();
        assert!(!String::from_utf8_lossy(&listed.stdout).contains("wt"));
    }

    #[test]
    fn record_round_trips_through_the_manifest() {
        let r = WorktreeRecord {
            path: "/w/p".into(),
            tree: "/w/p/sub".into(),
            branch: "b".into(),
            base: "main".into(),
            base_sha: "abc".into(),
            started_from: Some("origin/main".into()),
            continued_from: Some("r0".into()),
        };
        let manifest = obj! { "worktree" => record_to_js(&r) };
        assert_eq!(record_from_manifest(&manifest), Some(r));
        assert_eq!(record_from_manifest(&JsObject::new()), None);
    }

    #[test]
    fn a_record_without_started_from_still_loads() {
        let mut js = record_to_js(&WorktreeRecord {
            path: "/w/p".into(),
            tree: "/w/p".into(),
            branch: "b".into(),
            base: "main".into(),
            base_sha: "abc".into(),
            started_from: None,
            continued_from: None,
        });
        assert_eq!(js.str_prop("startedFrom"), None);
        let manifest = obj! { "worktree" => js.clone() };
        assert_eq!(record_from_manifest(&manifest).unwrap().started_from, None);
        js.set("startedFrom", "origin/main");
        let manifest = obj! { "worktree" => js };
        assert_eq!(
            record_from_manifest(&manifest)
                .unwrap()
                .started_from
                .as_deref(),
            Some("origin/main")
        );
    }

    #[tokio::test]
    async fn preflight_refuses_what_is_not_a_repo_or_not_a_commit() {
        let plain = tempfile::tempdir().unwrap();
        let e = preflight(plain.path(), "HEAD").await.unwrap_err();
        assert!(e.contains("is not a git repository"), "{e}");

        let empty = tempfile::tempdir().unwrap();
        sh(empty.path(), &["init", "-q"]);
        let e = preflight(empty.path(), "HEAD").await.unwrap_err();
        assert!(e.contains("no commits yet"), "{e}");

        let r = repo();
        for bad in ["nope", "--help"] {
            let e = preflight(r.path(), bad).await.unwrap_err();
            assert!(e.contains(&format!("base '{bad}' is not a commit")), "{e}");
        }
        assert_eq!(preflight(r.path(), "HEAD").await.unwrap().prefix, "");
    }

    #[test]
    fn folder_name_is_the_id_suffix_and_a_short_slug() {
        let id = "20261030-090650-29b4";
        assert_eq!(
            folder_name(id, "plan-storage-locations-for-workflows"),
            "29b4-plan-storage-loc"
        );
        assert_eq!(folder_name(id, "fix-login"), "29b4-fix-login");
        // The cut lands after a dash: it is trimmed.
        assert_eq!(
            folder_name(id, "plan-storage-lo-cations"),
            "29b4-plan-storage-lo"
        );
        assert_eq!(
            folder_name(id, "abcdefghijklmno-pq"),
            "29b4-abcdefghijklmno"
        );
        assert_eq!(folder_name(id, id), "29b4");
        assert_eq!(folder_name(id, ""), "29b4");
        assert_eq!(long_folder_name(id, "fix-login"), format!("{id}-fix-login"));
        assert_eq!(long_folder_name(id, id), id);
    }

    #[tokio::test]
    async fn create_uses_the_short_folder_then_the_long_one_when_it_is_taken() {
        let r = repo();
        let pf = preflight(r.path(), "HEAD").await.unwrap();
        let id = "20261030-090650-29b4";
        let slug = "plan-storage-locations-for-workflows";
        let first = create(r.path(), r.path(), id, slug, "b1", "HEAD", true, &pf)
            .await
            .unwrap();
        let wt = r.path().join(WORKTREES_DIR);
        assert_eq!(WORKTREES_DIR, "wt");
        assert_eq!(
            first.record.path,
            to_fwd_abs(&wt.join("29b4-plan-storage-loc").to_string_lossy())
        );
        assert_eq!(
            std::fs::read_to_string(wt.join(".gitignore")).unwrap(),
            "*\n"
        );

        let second = create(r.path(), r.path(), id, slug, "b2", "HEAD", true, &pf)
            .await
            .unwrap();
        assert_eq!(
            second.record.path,
            to_fwd_abs(&wt.join(format!("{id}-{slug}")).to_string_lossy())
        );
        check(&second.record).await.unwrap();

        let bare = create(r.path(), r.path(), id, id, "b3", "HEAD", true, &pf)
            .await
            .unwrap();
        assert_eq!(
            bare.record.path,
            to_fwd_abs(&wt.join("29b4").to_string_lossy())
        );
    }

    #[tokio::test]
    async fn a_worktree_recorded_under_the_old_worktrees_folder_still_checks_and_removes() {
        let d = repo();
        let old = d
            .path()
            .join(".whiphand/worktrees/20260101-000000-abcd-old");
        sh(
            d.path(),
            &["worktree", "add", "-q", "-b", "old", old.to_str().unwrap()],
        );
        let path = old.to_string_lossy().replace('\\', "/");
        let record = WorktreeRecord {
            path: path.clone(),
            tree: path,
            branch: "old".into(),
            base: "HEAD".into(),
            base_sha: "abc".into(),
            started_from: None,
            continued_from: None,
        };
        check(&record).await.unwrap();
        let ws = d.path().to_string_lossy();
        assert_eq!(remove_sync(&ws, &record, false), RemoveWorktree::Removed);
        assert!(!old.exists());
    }

    #[tokio::test]
    async fn create_names_the_folder_after_the_slug() {
        let r = repo();
        let pf = preflight(r.path(), "HEAD").await.unwrap();
        let created = create(
            r.path(),
            r.path(),
            "r1",
            "fix-login",
            "b1",
            "HEAD",
            true,
            &pf,
        )
        .await
        .unwrap();
        assert!(
            created.record.path.ends_with("/wt/r1-fix-login"),
            "{}",
            created.record.path
        );
        check(&created.record).await.unwrap();
    }

    #[tokio::test]
    async fn create_checks_the_branch_then_adds_a_worktree_in_the_workspace_prefix() {
        let r = repo();
        std::fs::create_dir(r.path().join("sub")).unwrap();
        let sub = r.path().join("sub");
        let pf = preflight(&sub, "HEAD").await.unwrap();
        assert_eq!(pf.prefix, "sub/");

        let e = create(&sub, &sub, "r1", "r1", "bad..name", "HEAD", true, &pf)
            .await
            .unwrap_err();
        assert!(e.contains("not a valid branch name"), "{e}");
        let created = create(&sub, &sub, "r1", "r1", "master-or-main", "HEAD", true, &pf)
            .await
            .unwrap();
        assert_eq!(created.fallback, None);
        let rec = created.record;
        assert_eq!(rec.started_from.as_deref(), Some("HEAD"));
        assert!(rec.tree.ends_with("/r1/sub"), "{}", rec.tree);
        assert!(Path::new(&rec.native_tree()).is_dir());
        check(&rec).await.unwrap();

        let e = create(&sub, &sub, "r2", "r2", "master-or-main", "HEAD", true, &pf)
            .await
            .unwrap_err();
        assert!(e.contains("already exists"), "{e}");

        let mut moved = rec.clone();
        moved.branch = "other".into();
        assert!(check(&moved).await.is_err());
    }

    #[test]
    fn the_claim_lock_is_held_by_one_holder_at_a_time_and_hidden_from_git() {
        let d = tempfile::tempdir().unwrap();
        let ws = d.path().to_string_lossy().into_owned();
        let held = lock_claims(&ws).unwrap();
        let path = d.path().join(WORKTREES_DIR).join(CLAIM_LOCK_NAME);
        let other = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        // A sibling test may be between fork and exec with a copy of the
        // descriptor, which keeps the lock alive for a few milliseconds.
        let mut acquired = false;
        for _ in 0..200 {
            if other.try_lock().is_ok() {
                acquired = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            acquired,
            "the lock was not released after the holder dropped"
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join(WORKTREES_DIR).join(".gitignore")).unwrap(),
            "*\n"
        );
    }
}
