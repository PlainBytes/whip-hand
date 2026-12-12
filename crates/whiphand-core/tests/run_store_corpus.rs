//! Runs recorded by earlier releases still list, show and resume with today's engine.
//!
//! Each entry of `tests/fixtures/run-store/index.json` is a run folder an earlier release
//! left (see that folder's README and `scripts/run-store-corpus.mjs`): its workflow's step
//! `first` succeeded and `second` failed because the workspace had no file `go`. The test
//! copies the folder into a fresh workspace, reads it as the CLI, the desktop and the
//! terminal UI do, creates `go`, and resumes the run to success.

mod common;

use std::path::Path;

use common::{Plain, big_stack, config};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::resume::plan_resume;
use whiphand_core::engine::runner::{RunOptions, run_workflow};
use whiphand_core::jsval::{JsObject, JsValue, ObjExt};
use whiphand_core::node_path;
use whiphand_core::store::run_log::{ReadRunLogParams, read_run_log};
use whiphand_core::store::runs::{get_run, list_runs, runs_dir};

#[derive(Debug)]
struct Entry {
    dir: String,
    run_id: String,
    manifest_version: f64,
}

fn corpus_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run-store")
}

fn entries() -> Vec<Entry> {
    let index: Value =
        serde_json::from_slice(&std::fs::read(corpus_dir().join("index.json")).unwrap()).unwrap();
    index["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| Entry {
            dir: r["dir"].as_str().unwrap().to_string(),
            run_id: r["runId"].as_str().unwrap().to_string(),
            manifest_version: r["manifestVersion"].as_f64().unwrap(),
        })
        .collect()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// The run's step rows as `(id, status)`.
fn rows(obj: &JsObject) -> Vec<(String, String)> {
    obj.prop("steps")
        .as_arr()
        .unwrap()
        .iter()
        .map(|r| {
            let r = r.as_obj().unwrap();
            (r.prop("id").to_js_string(), r.prop("status").to_js_string())
        })
        .collect()
}

fn row<'a>(obj: &'a JsObject, id: &str) -> &'a JsObject {
    obj.prop("steps")
        .as_arr()
        .unwrap()
        .iter()
        .filter_map(JsValue::as_obj)
        .find(|r| r.prop("id").to_js_string() == id)
        .unwrap()
}

/// How many times `events.ndjson` saw `step_id` start.
fn starts(run_dir: &str, step_id: &str) -> usize {
    std::fs::read_to_string(Path::new(run_dir).join("events.ndjson"))
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|e| e["event"]["type"] == "step:start" && e["event"]["stepId"] == step_id)
        .count()
}

async fn check(entry: Entry) {
    let ws = tempfile::tempdir().unwrap();
    let wd = ws.path().to_string_lossy().into_owned();
    let cfg = config();
    copy_tree(
        &corpus_dir()
            .join(&entry.dir)
            .join("runs")
            .join(&entry.run_id),
        &Path::new(&runs_dir(&wd, &cfg)).join(&entry.run_id),
    );
    let what = entry.dir.as_str();

    // List.
    let runs = list_runs(&wd, &cfg);
    assert_eq!(runs.len(), 1, "{what}: listed");
    let listed = &runs[0];
    assert_eq!(listed.run_id(), entry.run_id, "{what}");
    assert_eq!(listed.status(), "failed", "{what}");
    assert_eq!(
        listed.obj.num_prop("version"),
        Some(entry.manifest_version),
        "{what}"
    );
    assert_eq!(
        listed.obj.prop("workflow").to_js_string(),
        "corpus",
        "{what}"
    );

    // Show: the detail with its artifacts, the step rows and the journal.
    let shown = get_run(&wd, &cfg, &entry.run_id).expect("shown");
    let artifacts: Vec<String> = shown
        .obj
        .prop("artifacts")
        .as_arr()
        .unwrap()
        .iter()
        .map(|a| a.as_obj().unwrap().prop("name").to_js_string())
        .collect();
    assert_eq!(artifacts, ["first.log", "second.log"], "{what}");
    assert_eq!(
        rows(&shown.obj),
        [
            ("first".into(), "done".into()),
            ("second".into(), "failed".into())
        ],
        "{what}"
    );
    // Early stores recorded each artifact as an absolute path in the workspace the run
    // ran in, and the reader keeps it as recorded, so it names the generator's folder.
    // Later stores record it relative to the run dir, and the reader resolves it there.
    let recorded: Value = serde_json::from_slice(
        &std::fs::read(
            corpus_dir()
                .join(&entry.dir)
                .join("runs")
                .join(&entry.run_id)
                .join("run.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let recorded = recorded["steps"][0]["artifact"]
        .as_str()
        .unwrap()
        .to_string();
    let artifact = row(&shown.obj, "first").prop("artifact").to_js_string();
    if recorded.starts_with('/') {
        assert_eq!(artifact, recorded, "{what}");
        assert!(
            artifact.ends_with(&format!(
                "/whiphand-corpus/ws/.whiphand/runs/{}/first.log",
                entry.run_id
            )),
            "{what}: {artifact}"
        );
    } else {
        assert_eq!(recorded, "first.log", "{what}");
        assert_eq!(
            std::fs::canonicalize(&artifact).unwrap(),
            std::fs::canonicalize(Path::new(&shown.run_dir()).join("first.log")).unwrap(),
            "{what}: {artifact}"
        );
    }
    // The artifact's content, found by name in the detail's listing and read inside
    // the run dir, as the desktop's `readArtifact` does.
    let listed = shown
        .obj
        .prop("artifacts")
        .as_arr()
        .unwrap()
        .iter()
        .filter_map(JsValue::as_obj)
        .find(|a| a.prop("name").to_js_string() == "first.log")
        .map(|a| a.prop("path").to_js_string())
        .expect("first.log listed");
    let real = std::fs::canonicalize(node_path::resolve(&listed)).unwrap();
    assert!(
        real.starts_with(std::fs::canonicalize(shown.run_dir()).unwrap()),
        "{what}: {}",
        real.display()
    );
    let content = std::fs::read_to_string(&real).unwrap();
    assert!(content.contains("first ran"), "{what}: {content}");
    let log = read_run_log(
        Path::new(&shown.run_dir()),
        &ReadRunLogParams {
            limit: 500,
            from_end: true,
            ..ReadRunLogParams::default()
        },
    );
    assert!(
        log.lines
            .iter()
            .any(|l| l.contains("step:start") && l.contains("first")),
        "{what}: {:?}",
        log.lines
    );
    assert!(
        log.lines.last().is_some_and(|l| l.contains("run:done")),
        "{what}: {:?}",
        log.lines
    );
    let first_started = row(&shown.obj, "first").prop("startedAt").clone();

    // Resume.
    let plan = plan_resume(&wd, &cfg, &entry.run_id, None)
        .await
        .expect("the run resumes");
    assert!(plan.done.contains_key("first"), "{what}: {:?}", plan.done);
    assert_eq!(plan.restart_at, Some(("second".into(), None)), "{what}");
    std::fs::write(ws.path().join("go"), "").unwrap();
    let opts = RunOptions {
        workflow: plan.workflow.clone(),
        workdir: wd.clone(),
        inputs: plan.inputs.clone(),
        config: cfg.clone(),
        workflow_source: None,
        dry_run: false,
        max_iterations: None,
        max_retained_runs: None,
        resume: Some(plan),
        name: None,
        attachments: Vec::new(),
        cancel: CancellationToken::new(),
        worktree: None,
        continue_in: None,
        subdir: None,
        degradations: Vec::new(),
        whiphand_bin: None,
        restriction_overrides: None,
    };
    let result = run_workflow(&opts, &Plain).await.expect("run_workflow");
    assert!(result.ok, "{what}: the resume failed");
    assert_eq!(result.run_id, entry.run_id, "{what}");

    // `first` was not run again: its file is missing from this workspace, its row is
    // the one the old release wrote, and the events saw it start once.
    assert!(
        !ws.path().join("first.txt").exists(),
        "{what}: first re-ran"
    );
    let after = get_run(&wd, &cfg, &entry.run_id).unwrap();
    assert_eq!(after.status(), "succeeded", "{what}");
    assert_eq!(
        rows(&after.obj),
        [
            ("first".into(), "done".into()),
            ("second".into(), "done".into())
        ],
        "{what}"
    );
    assert_eq!(
        row(&after.obj, "first").prop("startedAt"),
        &first_started,
        "{what}"
    );
    assert_eq!(starts(&after.run_dir(), "first"), 1, "{what}");
    assert_eq!(starts(&after.run_dir(), "second"), 2, "{what}");
    let second = std::fs::read_to_string(Path::new(&after.run_dir()).join("second.log")).unwrap();
    assert!(second.contains("second ran"), "{what}: {second}");
}

#[test]
fn every_corpus_run_lists_shows_and_resumes() {
    let all = entries();
    assert!(!all.is_empty());
    for entry in all {
        big_stack(move || check(entry));
    }
}
