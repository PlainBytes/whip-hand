//! A run's restriction overrides: applied before the run is validated, written to its
//! `workflow.yaml` snapshot, recorded in `run.json`, and added to by a resume.

mod common;

use std::path::Path;

use common::{Plain, big_stack, config, repo};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::resume::plan_resume;
use whiphand_core::engine::run_overrides::{
    RestrictionOverride, RunRestrictionOverrides, TargetOverride,
};
use whiphand_core::engine::runner::{RunError, RunOptions, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::{Restriction, Scope, Step, Workflow};

/// Defines the server `extra-server` and allows none.
const FLOW: &str = r#"
name: overrides
mcp:
  allow: []
  servers:
    extra-server:
      command: npx
steps:
  - { id: a, kind: agent, runner: claude, mode: headless, writes: false, prompt: p, output: a.md }
  - { id: b, kind: agent, runner: claude, mode: headless, writes: false, prompt: p, output: b.md }
"#;

fn options(ws: &Path, overrides: Option<RunRestrictionOverrides>) -> RunOptions {
    RunOptions {
        workflow: parse_workflow(FLOW).unwrap(),
        workdir: ws.to_string_lossy().into_owned(),
        inputs: Record::new(),
        config: config(),
        workflow_source: Some(Scope::Project),
        dry_run: true,
        max_iterations: None,
        max_retained_runs: None,
        resume: None,
        name: None,
        attachments: Vec::new(),
        cancel: CancellationToken::new(),
        worktree: None,
        continue_in: None,
        subdir: None,
        degradations: Vec::new(),
        whiphand_bin: None,
        restriction_overrides: overrides,
    }
}

fn mcp(value: RestrictionOverride) -> TargetOverride {
    TargetOverride {
        mcp: Some(value),
        plugins: None,
    }
}

fn allow_extra() -> RunRestrictionOverrides {
    RunRestrictionOverrides {
        workflow: Some(mcp(RestrictionOverride::Allow(vec!["extra-server".into()]))),
        steps: Record::new(),
    }
}

fn step_override(id: &str, target: TargetOverride) -> RunRestrictionOverrides {
    let mut overrides = RunRestrictionOverrides::default();
    overrides.steps.insert(id.into(), target);
    overrides
}

fn spawns(run_dir: &str) -> Vec<String> {
    std::fs::read_to_string(Path::new(run_dir).join("events.ndjson"))
        .unwrap()
        .lines()
        .filter(|l| l.contains(r#""type":"step:spawn""#))
        .map(str::to_string)
        .collect()
}

fn snapshot_text(run_dir: &str) -> String {
    std::fs::read_to_string(Path::new(run_dir).join("workflow.yaml")).unwrap()
}

fn snapshot(run_dir: &str) -> Workflow {
    parse_workflow(&snapshot_text(run_dir)).unwrap()
}

fn manifest(run_dir: &str) -> Value {
    serde_json::from_slice(&std::fs::read(Path::new(run_dir).join("run.json")).unwrap()).unwrap()
}

/// Makes a finished dry run look like one that failed at its last step, so it can resume.
fn fail_last_step(run_dir: &str) {
    let mut v = manifest(run_dir);
    v["status"] = json!("failed");
    v["ok"] = json!(false);
    v["steps"][1]["status"] = json!("failed");
    std::fs::write(
        Path::new(run_dir).join("run.json"),
        serde_json::to_vec_pretty(&v).unwrap(),
    )
    .unwrap();
}

async fn resume_options(
    ws: &Path,
    run_id: &str,
    overrides: Option<RunRestrictionOverrides>,
) -> RunOptions {
    let plan = plan_resume(&ws.to_string_lossy(), &config(), run_id, None)
        .await
        .unwrap();
    let mut opts = options(ws, overrides);
    opts.workflow = plan.workflow.clone();
    opts.resume = Some(plan);
    opts
}

fn run_dirs(ws: &Path) -> usize {
    std::fs::read_dir(ws.join(".whiphand/runs"))
        .map(|d| d.count())
        .unwrap_or(0)
}

#[test]
fn a_workflow_override_is_applied_snapshotted_and_recorded() {
    big_stack(|| async {
        let d = repo();
        let plain = run_workflow(&options(d.path(), None), &Plain)
            .await
            .unwrap();
        let patched = run_workflow(&options(d.path(), Some(allow_extra())), &Plain)
            .await
            .unwrap();
        assert!(plain.ok && patched.ok);

        let without = spawns(&plain.run_dir);
        let with = spawns(&patched.run_dir);
        assert_eq!((without.len(), with.len()), (2, 2));
        assert!(without.iter().all(|s| !s.contains("extra-server")));
        assert!(with.iter().all(|s| s.contains("extra-server")), "{with:?}");

        let allowed = Some(Restriction::Allow(vec!["extra-server".into()]));
        assert_eq!(snapshot(&patched.run_dir).mcp.unwrap().restriction, allowed);
        assert_eq!(
            snapshot(&plain.run_dir).mcp.unwrap().restriction,
            Some(Restriction::Allow(Vec::new()))
        );

        assert_eq!(
            manifest(&patched.run_dir)["restrictionOverrides"],
            json!({ "workflow": { "mcp": { "mode": "allow", "names": ["extra-server"] } } })
        );
        assert!(
            manifest(&plain.run_dir)
                .get("restrictionOverrides")
                .is_none()
        );
    });
}

#[test]
fn an_invalid_override_creates_no_run() {
    big_stack(|| async {
        let d = repo();
        let overrides = step_override("nope", mcp(RestrictionOverride::All));
        let error = run_workflow(&options(d.path(), Some(overrides)), &Plain)
            .await
            .unwrap_err();
        assert!(matches!(error, RunError::Workflow(_)), "{error}");
        assert_eq!(run_dirs(d.path()), 0);
    });
}

#[test]
fn a_resume_adds_its_overrides_and_later_resumes_keep_them() {
    big_stack(|| async {
        let d = repo();
        let first = run_workflow(&options(d.path(), Some(allow_extra())), &Plain)
            .await
            .unwrap();
        fail_last_step(&first.run_dir);

        // A refused resume writes nothing.
        let before = (snapshot_text(&first.run_dir), manifest(&first.run_dir));
        let bad = step_override("nope", mcp(RestrictionOverride::All));
        let opts = resume_options(d.path(), &first.run_id, Some(bad)).await;
        let error = run_workflow(&opts, &Plain).await.unwrap_err();
        assert!(matches!(error, RunError::Workflow(_)), "{error}");
        assert_eq!(
            (snapshot_text(&first.run_dir), manifest(&first.run_dir)),
            before
        );

        let deny = step_override("b", mcp(RestrictionOverride::Allow(Vec::new())));
        let opts = resume_options(d.path(), &first.run_id, Some(deny)).await;
        assert!(run_workflow(&opts, &Plain).await.unwrap().ok);

        let patched = snapshot(&first.run_dir);
        assert_eq!(
            patched.mcp.as_ref().unwrap().restriction,
            Some(Restriction::Allow(vec!["extra-server".into()]))
        );
        let Step::Agent(b) = &patched.steps[1] else {
            panic!("step b is an agent step");
        };
        assert_eq!(
            b.mcp.as_ref().unwrap().restriction,
            Some(Restriction::Allow(Vec::new()))
        );
        let recorded = json!({
            "workflow": { "mcp": { "mode": "allow", "names": ["extra-server"] } },
            "steps": { "b": { "mcp": { "mode": "allow", "names": [] } } },
        });
        assert_eq!(manifest(&first.run_dir)["restrictionOverrides"], recorded);
        // The resumed step ran under its override.
        let all = spawns(&first.run_dir);
        assert!(!all.last().unwrap().contains("extra-server"), "{all:?}");

        fail_last_step(&first.run_dir);
        let text = snapshot_text(&first.run_dir);
        let opts = resume_options(d.path(), &first.run_id, None).await;
        assert!(run_workflow(&opts, &Plain).await.unwrap().ok);
        assert_eq!(snapshot_text(&first.run_dir), text);
        assert_eq!(manifest(&first.run_dir)["restrictionOverrides"], recorded);
    });
}
