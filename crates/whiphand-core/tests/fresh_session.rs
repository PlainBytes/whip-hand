//! Which session id an interactive step is spawned under across resumes: a
//! plain resume continues the step's session, a fresh-session resume starts
//! one under a new id, records it, and later resumes continue that one.
//! The session itself is never run: every spawn here is interactive, and
//! quits with an error so the run can be resumed again.

mod common;

use std::sync::Mutex;

use common::{big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::frontend::{EventSink, Frontend, LocalFuture};
use whiphand_core::engine::manual::ManualResponse;
use whiphand_core::engine::resume::{ResumePlan, plan_resume};
use whiphand_core::engine::runner::{RunOptions, RunResult, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::jsval::{self, JsObject, JsValue, ObjExt};
use whiphand_core::process::launch::LineSink;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::{Scope, Workflow};

const WORKFLOW: &str = "name: w\nsteps:\n  - { id: plan, kind: agent, runner: claude, mode: interactive, writes: true, prompt: p, output: plan.md }\n";

/// Keeps every event and every interactive argv; each session exits 1.
#[derive(Default)]
struct Quits {
    events: Mutex<Vec<JsObject>>,
    spawns: Mutex<Vec<Vec<String>>>,
}

impl Frontend for Quits {
    fn on_event(&self, event: &JsObject, _seq: u64, _ts: &str) {
        self.events.lock().unwrap().push(event.clone());
    }

    fn spawn_headless<'a>(
        &'a self,
        _spec: &'a JsObject,
        _cancel: CancellationToken,
        _on_line: Option<LineSink<'a>>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        Box::pin(async { Err("nothing headless runs here".to_string()) })
    }

    fn run_interactive<'a>(
        &'a self,
        spec: &'a JsObject,
        _cancel: CancellationToken,
        _emit: EventSink<'a>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        let argv = spec
            .prop("argv")
            .as_arr()
            .unwrap()
            .iter()
            .filter_map(|a| a.as_str().map(str::to_string))
            .collect();
        self.spawns.lock().unwrap().push(argv);
        Box::pin(async { Ok(1) })
    }

    fn can_run_manual(&self) -> bool {
        false
    }

    fn run_manual<'a>(
        &'a self,
        _request: &'a JsObject,
        _cancel: CancellationToken,
    ) -> LocalFuture<'a, Result<ManualResponse, String>> {
        Box::pin(async { Err("no human here".to_string()) })
    }
}

/// One run or resume: its result, its only spawn's argv and its events.
async fn attempt(
    workdir: &str,
    workflow: Workflow,
    resume: Option<ResumePlan>,
) -> (RunResult, Vec<String>, Vec<JsObject>) {
    let frontend = Quits::default();
    let result = run_workflow(
        &RunOptions {
            workflow,
            workdir: workdir.to_string(),
            inputs: resume
                .as_ref()
                .map_or_else(Record::new, |p| p.inputs.clone()),
            config: config(),
            workflow_source: Some(Scope::Project),
            dry_run: false,
            max_iterations: None,
            max_retained_runs: None,
            resume,
            name: None,
            attachments: Vec::new(),
            cancel: CancellationToken::new(),
            worktree: None,
            continue_in: None,
            subdir: None,
            degradations: Vec::new(),
            whiphand_bin: None,
            restriction_overrides: None,
        },
        &frontend,
    )
    .await
    .unwrap();
    assert!(!result.ok);
    let mut spawns = frontend.spawns.into_inner().unwrap();
    assert_eq!(spawns.len(), 1, "{spawns:?}");
    (
        result,
        spawns.remove(0),
        frontend.events.into_inner().unwrap(),
    )
}

async fn plan(workdir: &str, run_id: &str) -> ResumePlan {
    plan_resume(workdir, &config(), run_id, None).await.unwrap()
}

fn flag<'a>(argv: &'a [String], name: &str) -> Option<&'a str> {
    let at = argv.iter().position(|a| a == name)?;
    argv.get(at + 1).map(String::as_str)
}

fn recorded_id(run_dir: &str) -> Option<String> {
    let text = std::fs::read_to_string(std::path::Path::new(run_dir).join("run.json")).unwrap();
    let manifest = jsval::parse(&text).unwrap();
    manifest
        .as_obj()
        .and_then(|m| m.prop("sessionIds").as_obj())
        .and_then(|ids| ids.get("plan"))
        .and_then(JsValue::as_str)
        .map(str::to_string)
}

fn session_events(events: &[JsObject]) -> Vec<(&str, &str)> {
    events
        .iter()
        .filter(|e| e.str_prop("type") == Some("step:session"))
        .map(|e| {
            (
                e.str_prop("stepId").unwrap(),
                e.str_prop("sessionId").unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_fresh_session_resume_starts_and_records_a_new_id() {
    big_stack(|| async {
        let d = repo();
        let workdir = d.path().to_string_lossy().into_owned();
        let (first, argv, events) =
            attempt(&workdir, parse_workflow(WORKFLOW).unwrap(), None).await;
        let original = flag(&argv, "--session-id").unwrap().to_string();
        assert!(session_events(&events).is_empty(), "a new run emits none");

        let mut fresh = plan(&workdir, &first.run_id).await;
        assert!(fresh.resumed_step_ids.contains("plan"), "it was opened");
        fresh.start_fresh_sessions();
        let (_, argv, events) = attempt(&workdir, fresh.workflow.clone(), Some(fresh)).await;
        let new = flag(&argv, "--session-id").unwrap().to_string();
        assert_ne!(new, original);
        assert!(!argv.iter().any(|a| a == "--resume"), "{argv:?}");
        assert_eq!(session_events(&events), [("plan", new.as_str())]);
        assert_eq!(recorded_id(&first.run_dir).as_deref(), Some(new.as_str()));

        let next = plan(&workdir, &first.run_id).await;
        let (_, argv, events) = attempt(&workdir, next.workflow.clone(), Some(next)).await;
        assert_eq!(flag(&argv, "--resume"), Some(new.as_str()), "{argv:?}");
        assert!(session_events(&events).is_empty(), "nothing was minted");
    });
}

#[test]
fn a_plain_resume_continues_the_original_session() {
    big_stack(|| async {
        let d = repo();
        let workdir = d.path().to_string_lossy().into_owned();
        let (first, argv, _) = attempt(&workdir, parse_workflow(WORKFLOW).unwrap(), None).await;
        let original = flag(&argv, "--session-id").unwrap().to_string();

        let again = plan(&workdir, &first.run_id).await;
        let (_, argv, events) = attempt(&workdir, again.workflow.clone(), Some(again)).await;
        assert_eq!(flag(&argv, "--resume"), Some(original.as_str()), "{argv:?}");
        assert!(session_events(&events).is_empty());
        assert_eq!(recorded_id(&first.run_dir), Some(original));
    });
}
