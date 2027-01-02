//! A step's `actor:` is filled in from the run's config when the run starts; the run's
//! snapshot, journal and events hold what it resolved to. Nothing here spawns a
//! runner.

mod common;

use std::cell::{Cell, RefCell};
use std::path::Path;

use common::{Plain, big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::config::{Actor, WorkspaceConfig};
use whiphand_core::engine::frontend::{EventSink, Frontend, LocalFuture};
use whiphand_core::engine::manual::ManualResponse;
use whiphand_core::engine::resume::plan_resume;
use whiphand_core::engine::runner::{RunError, RunOptions, RunResult, run_workflow};
use whiphand_core::engine::spec;
use whiphand_core::js::Record;
use whiphand_core::jsval::JsObject;
use whiphand_core::process::launch::LineSink;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::{EffortLevel, Scope, Workflow};

const WORKFLOW: &str = r#"
name: actors
steps:
  - { id: a, actor: reviewer, mode: headless, writes: true, prompt: p, output: a.md }
"#;

fn with_reviewer(model: &str, effort: EffortLevel) -> WorkspaceConfig {
    let mut config = config();
    config.actors.insert(
        "reviewer".to_string(),
        Actor {
            runner: "claude".into(),
            model: Some(model.into()),
            effort: Some(effort),
        },
    );
    config
}

fn options(workdir: &Path, workflow: Workflow, config: WorkspaceConfig) -> RunOptions {
    RunOptions {
        workflow,
        workdir: workdir.to_string_lossy().into_owned(),
        inputs: Record::new(),
        config,
        workflow_source: Some(Scope::Project),
        dry_run: false,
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
        restriction_overrides: None,
    }
}

async fn dry_run(
    workdir: &Path,
    text: &str,
    config: WorkspaceConfig,
) -> Result<RunResult, RunError> {
    let mut options = options(workdir, parse_workflow(text).unwrap(), config);
    options.dry_run = true;
    run_workflow(&options, &Plain).await
}

fn read(run_dir: &str, file: &str) -> String {
    std::fs::read_to_string(Path::new(run_dir).join(file)).unwrap()
}

fn spawn_line(run_dir: &str) -> String {
    read(run_dir, "events.ndjson")
        .lines()
        .find(|l| l.contains(r#""type":"step:spawn""#))
        .expect("a spawn")
        .to_string()
}

#[test]
fn a_run_takes_the_configured_actor_and_records_what_it_resolved_to() {
    big_stack(|| async {
        let d = repo();
        for (model, effort) in [("first", EffortLevel::High), ("second", EffortLevel::Low)] {
            let result = dry_run(d.path(), WORKFLOW, with_reviewer(model, effort))
                .await
                .unwrap();
            assert!(result.ok);
            let spawn = spawn_line(&result.run_dir);
            assert!(spawn.contains(r#""claude""#), "{spawn}");
            assert!(
                spawn.contains(&format!(r#""--model","{model}""#)),
                "{spawn}"
            );
            assert!(
                spawn.contains(&format!(r#""--effort","{}""#, effort.as_str())),
                "{spawn}"
            );

            let snapshot = read(&result.run_dir, "workflow.yaml");
            assert!(!snapshot.contains("actor:"), "{snapshot}");
            for line in [
                "runner: claude".to_string(),
                format!("model: {model}"),
                format!("effort: {}", effort.as_str()),
            ] {
                assert!(snapshot.contains(&line), "{line}: {snapshot}");
            }
            let manifest = read(&result.run_dir, "run.json");
            assert!(!manifest.contains(r#""actor""#), "{manifest}");
            assert!(
                manifest.contains(&format!(r#""model": "{model}""#)),
                "{manifest}"
            );
            let events = read(&result.run_dir, "events.ndjson");
            assert!(!events.contains(r#""actor""#), "{events}");
        }
    });
}

/// Spawns nothing: keeps each argv, command steps' included, and answers with `exit`.
#[derive(Default)]
struct Recording {
    spawned: RefCell<Vec<String>>,
    exit: Cell<i32>,
}

impl Frontend for Recording {
    fn on_event(&self, _event: &JsObject, _seq: u64, _ts: &str) {}

    fn spawn_headless<'a>(
        &'a self,
        spec_obj: &'a JsObject,
        _cancel: CancellationToken,
        _on_line: Option<LineSink<'a>>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        self.spawned
            .borrow_mut()
            .push(spec::argv(spec_obj).join(" "));
        let exit = self.exit.get();
        Box::pin(async move { Ok(exit) })
    }

    fn run_interactive<'a>(
        &'a self,
        _spec: &'a JsObject,
        _cancel: CancellationToken,
        _emit: EventSink<'a>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        Box::pin(async { Ok(0) })
    }

    fn can_run_manual(&self) -> bool {
        true
    }

    fn run_manual<'a>(
        &'a self,
        _gate: &'a JsObject,
        _cancel: CancellationToken,
    ) -> LocalFuture<'a, Result<ManualResponse, String>> {
        Box::pin(async { Err("no gate here".to_string()) })
    }
}

#[test]
fn a_resume_keeps_the_runner_and_model_the_run_started_with() {
    big_stack(|| async {
        let d = repo();
        // The first attempt stops at a command step, before the agent step has run.
        let text = r#"
name: actors
steps:
  - { id: gate, kind: command, run: test -f go }
  - { id: a, actor: reviewer, mode: headless, writes: true, prompt: p, output: a.md }
"#;
        let mut options = options(
            d.path(),
            parse_workflow(text).unwrap(),
            with_reviewer("original", EffortLevel::High),
        );
        let frontend = Recording::default();
        frontend.exit.set(1);
        let first = run_workflow(&options, &frontend).await.unwrap();
        assert!(!first.ok);
        assert_eq!(frontend.spawned.borrow().len(), 1, "only the gate");

        // By the time of the resume the actor names another harness and model.
        frontend.exit.set(0);
        let mut changed = config();
        changed.actors.insert(
            "reviewer".to_string(),
            Actor {
                runner: "copilot".into(),
                model: Some("changed".into()),
                effort: None,
            },
        );
        let plan = plan_resume(&options.workdir, &changed, &first.run_id, None)
            .await
            .unwrap();
        options.workflow = plan.workflow.clone();
        options.config = changed;
        options.resume = Some(plan);
        run_workflow(&options, &frontend).await.unwrap();
        let spawned = frontend.spawned.borrow();
        let argv = spawned.last().expect("spawns");
        assert!(argv.contains("claude"), "{argv}");
        assert!(argv.contains("--model original --effort high"), "{argv}");
    });
}

#[test]
fn an_unknown_actor_refuses_the_run_before_it_has_a_folder() {
    big_stack(|| async {
        let d = repo();
        let text = WORKFLOW.replace("reviewer", "ghost");
        let Err(RunError::Workflow(problems)) = dry_run(d.path(), &text, config()).await else {
            panic!("a refusal")
        };
        assert_eq!(
            problems,
            [
                "step 'a': unknown actor 'ghost' (defined actors: planner, executor, reviewer, summarizer)"
            ]
        );
        assert!(!d.path().join(".whiphand").exists());
    });
}

#[test]
fn a_disabled_step_with_an_unknown_actor_does_not_refuse_the_run() {
    big_stack(|| async {
        let d = repo();
        let text = format!(
            "{WORKFLOW}  - {{ id: off, actor: ghost, enabled: false, mode: headless, writes: false, prompt: p, output: off.md }}\n"
        );
        let result = dry_run(d.path(), &text, config()).await.unwrap();
        assert!(result.ok);
        let snapshot = read(&result.run_dir, "workflow.yaml");
        assert!(!snapshot.contains("actor:"), "{snapshot}");
    });
}
