//! A run stopped while it replans after a stage rejection, or while it builds the reworked stages,
//! resumes from there: it re-enters the planning round (not another attempt at the rejected
//! stage), numbers its iterations and attempts on from what is recorded, and overwrites no folder.

mod common;

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Plain, big_stack, config};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::frontend::{EventSink, Frontend, LocalFuture};
use whiphand_core::engine::manual::ManualResponse;
use whiphand_core::engine::resume::plan_resume;
use whiphand_core::engine::runner::{RunOptions, RunResult, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::jsval::{JsObject, ObjExt};
use whiphand_core::process::launch::LineSink;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

/// Round one of `planning` passes at iteration 1. A replan round runs iterations 2 (which
/// the check fails) and 3. `stop-replan` fails the draft of iteration 3; `stop-build` fails
/// the build of a stage.
const FLOW: &str = r#"name: w
steps:
  - id: planning
    kind: loop
    until: check
    max_iterations: 3
    steps:
      - id: draft
        kind: command
        run: |
          mkdir -p plans
          printf '# Stage A\n' > plans/01-a.md
          printf '# Stage B\n' > plans/02-b.md
          if [ "{{ loop.iteration }}" = 3 ] && [ -f stop-replan ]; then exit 1; fi
          echo drafted
        output: draft.md
      - id: check
        kind: command
        verdict: true
        run: |
          echo checked
          [ "{{ loop.iteration }}" != 2 ]
        output: check.md
  - id: build
    kind: stages
    items: "plans/*.md"
    replan: planning
    steps:
      - id: impl
        kind: command
        run: |
          if [ -f stop-build ]; then exit 1; fi
          echo x >> builds.log
          wc -l < builds.log
        output: impl.md
      - id: gate
        kind: approval
        title: Accept the stage
        instructions: Accept it, or send it back.
        capture: note
        output: gate.md
"#;

/// Rejects the first gate it is asked at, when told to, and keeps the events it sees.
struct Script {
    reject_first: bool,
    gates: AtomicUsize,
    events: Mutex<Vec<JsObject>>,
}

impl Script {
    fn new(reject_first: bool) -> Self {
        Script {
            reject_first,
            gates: AtomicUsize::new(0),
            events: Mutex::new(Vec::new()),
        }
    }

    /// The events that say where the run went, one short line each.
    fn trace(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| {
                let stage = e.str_prop("stageId").unwrap_or_default();
                match e.str_prop("type")? {
                    "loop:iteration" => Some(format!("iter {}", e.num_prop("iteration")?)),
                    "stages:item" => Some(format!("item {stage}#{}", e.num_prop("attempt")?)),
                    "stages:replan" => Some(format!("replan {stage}")),
                    "stages:accepted" => Some(format!("accepted {stage}")),
                    "stages:done" => Some("done".to_string()),
                    _ => None,
                }
            })
            .collect()
    }

    /// How many times the step ran (not skipped).
    fn starts(&self, step: &str) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| {
                e.str_prop("type") == Some("step:start") && e.str_prop("stepId") == Some(step)
            })
            .count()
    }
}

impl Frontend for Script {
    fn on_event(&self, event: &JsObject, _seq: u64, _ts: &str) {
        self.events.lock().unwrap().push(event.clone());
    }

    fn spawn_headless<'a>(
        &'a self,
        spec: &'a JsObject,
        cancel: CancellationToken,
        on_line: Option<LineSink<'a>>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        Plain.spawn_headless(spec, cancel, on_line)
    }

    fn run_interactive<'a>(
        &'a self,
        spec: &'a JsObject,
        cancel: CancellationToken,
        emit: EventSink<'a>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        Plain.run_interactive(spec, cancel, emit)
    }

    fn can_run_manual(&self) -> bool {
        true
    }

    fn run_manual<'a>(
        &'a self,
        _request: &'a JsObject,
        _cancel: CancellationToken,
    ) -> LocalFuture<'a, Result<ManualResponse, String>> {
        let first = self.gates.fetch_add(1, Ordering::SeqCst) == 0;
        let reject = self.reject_first && first;
        Box::pin(async move {
            Ok(ManualResponse {
                choice: if reject { "retry" } else { "continue" }.into(),
                note: Some("rework the plan".into()),
                comments: Vec::new(),
            })
        })
    }
}

fn options(ws: &Path) -> RunOptions {
    RunOptions {
        workflow: parse_workflow(FLOW).unwrap(),
        workdir: ws.to_string_lossy().into_owned(),
        inputs: Record::new(),
        config: config(),
        workflow_source: Some(Scope::Project),
        dry_run: false,
        max_iterations: None,
        max_retained_runs: None,
        resume: None,
        name: None,
        attachments: Vec::new(),
        cancel: CancellationToken::new(),
        worktree: Some(false),
        continue_in: None,
        subdir: None,
        degradations: Vec::new(),
        whiphand_bin: None,
        restriction_overrides: None,
    }
}

fn ws_str(ws: &Path) -> String {
    ws.to_string_lossy().into_owned()
}

async fn resume(ws: &Path, run_id: &str, frontend: &Script) -> (RunResult, Vec<String>) {
    let plan = plan_resume(&ws_str(ws), &config(), run_id, None)
        .await
        .unwrap();
    let warnings = plan.warnings.clone();
    let mut opts = options(ws);
    opts.resume = Some(plan);
    // A resumed run keeps the tree it started in.
    opts.worktree = None;
    (run_workflow(&opts, frontend).await.unwrap(), warnings)
}

/// The folder names directly under `dir` in the run directory, sorted.
fn folders(run_dir: &str, dir: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(Path::new(run_dir).join(dir))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn read(run_dir: &str, rel: &str) -> String {
    std::fs::read_to_string(Path::new(run_dir).join(rel)).unwrap()
}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_run_stopped_in_the_replan_round_resumes_into_that_round() {
    big_stack(|| async {
        let d = common::repo();
        std::fs::write(d.path().join("stop-replan"), "").unwrap();
        let first_ui = Script::new(true);
        let first = run_workflow(&options(d.path()), &first_ui).await.unwrap();
        assert!(!first.ok);
        assert_eq!(
            first_ui.trace(),
            strs(&["iter 1", "item 01-a#1", "replan 01-a", "iter 2", "iter 3"])
        );
        std::fs::remove_file(d.path().join("stop-replan")).unwrap();

        let plan = plan_resume(&ws_str(d.path()), &config(), &first.run_id, None)
            .await
            .unwrap();
        assert_eq!(plan.replan_pending.len(), 1);
        let pending = plan.replan_pending.values().next().unwrap();
        assert_eq!(
            (pending.stage_id.as_str(), pending.gate.as_str()),
            ("01-a", "gate")
        );
        assert_eq!(pending.target, "planning");
        assert!(
            pending
                .feedback
                .as_deref()
                .is_some_and(|f| f.ends_with("gate.md"))
        );
        assert_eq!(plan.loop_last_iteration.get("planning"), Some(&1));
        assert_eq!(plan.stage_last_attempt.get("build@01-a"), Some(&1));

        let second_ui = Script::new(false);
        let (second, _) = resume(d.path(), &first.run_id, &second_ui).await;
        assert!(second.ok);
        // The planning loop comes first; its replan round carries on at iteration 2, and no
        // attempt at the rejected stage starts before it has passed.
        assert_eq!(
            second_ui.trace(),
            strs(&[
                "iter 1",
                "iter 2",
                "iter 3",
                "item 01-a#2",
                "accepted 01-a",
                "item 02-b#1",
                "accepted 02-b",
                "done",
            ])
        );
        // Iteration 2 finished before the stop, so only iteration 3's draft ran again.
        assert_eq!(second_ui.starts("draft"), 1);
        assert_eq!(second_ui.starts("check"), 1);

        let run = &first.run_dir;
        assert_eq!(folders(run, "planning"), ["iter-1", "iter-2", "iter-3"]);
        assert_eq!(folders(run, "build/01-a"), ["attempt-1", "attempt-2"]);
        assert_eq!(folders(run, "build/02-b"), ["attempt-1"]);
        // Each attempt's artifact still says which attempt wrote it.
        assert!(read(run, "build/01-a/attempt-1/impl.md").contains("attempt 1/3"));
        assert!(read(run, "build/01-a/attempt-2/impl.md").contains("attempt 2/3"));
    });
}

#[test]
fn a_run_stopped_while_building_after_a_replan_numbers_its_attempts_on() {
    big_stack(|| async {
        let d = common::repo();
        let first_ui = Script::new(true);
        let first_opts = options(d.path());
        // The build of the reworked stage is the one that stops.
        let stopper = d.path().join("stop-build");
        let first = {
            // The rejected attempt builds; once it is rejected, the next build must fail.
            struct Arm<'a>(&'a Script, std::path::PathBuf);
            impl Frontend for Arm<'_> {
                fn on_event(&self, e: &JsObject, s: u64, t: &str) {
                    self.0.on_event(e, s, t);
                    if e.str_prop("type") == Some("stages:replan") {
                        std::fs::write(&self.1, "").unwrap();
                    }
                }
                fn spawn_headless<'a>(
                    &'a self,
                    spec: &'a JsObject,
                    cancel: CancellationToken,
                    on_line: Option<LineSink<'a>>,
                ) -> LocalFuture<'a, Result<i32, String>> {
                    self.0.spawn_headless(spec, cancel, on_line)
                }
                fn run_interactive<'a>(
                    &'a self,
                    spec: &'a JsObject,
                    cancel: CancellationToken,
                    emit: EventSink<'a>,
                ) -> LocalFuture<'a, Result<i32, String>> {
                    self.0.run_interactive(spec, cancel, emit)
                }
                fn can_run_manual(&self) -> bool {
                    true
                }
                fn run_manual<'a>(
                    &'a self,
                    request: &'a JsObject,
                    cancel: CancellationToken,
                ) -> LocalFuture<'a, Result<ManualResponse, String>> {
                    self.0.run_manual(request, cancel)
                }
            }
            run_workflow(&first_opts, &Arm(&first_ui, stopper.clone()))
                .await
                .unwrap()
        };
        assert!(!first.ok);
        assert_eq!(
            first_ui.trace(),
            strs(&[
                "iter 1",
                "item 01-a#1",
                "replan 01-a",
                "iter 2",
                "iter 3",
                "item 01-a#2"
            ])
        );
        std::fs::remove_file(&stopper).unwrap();

        let plan = plan_resume(&ws_str(d.path()), &config(), &first.run_id, None)
            .await
            .unwrap();
        assert!(plan.replan_pending.is_empty());
        assert_eq!(plan.stage_last_attempt.get("build@01-a"), Some(&2));

        let second_ui = Script::new(false);
        let (second, _) = resume(d.path(), &first.run_id, &second_ui).await;
        assert!(second.ok);
        // No planning round runs again; the stage builds as attempt 3, above both recorded.
        assert_eq!(
            second_ui.trace(),
            strs(&[
                "iter 1",
                "item 01-a#3",
                "accepted 01-a",
                "item 02-b#1",
                "accepted 02-b",
                "done",
            ])
        );

        let run = &first.run_dir;
        assert_eq!(folders(run, "planning"), ["iter-1", "iter-2", "iter-3"]);
        assert_eq!(
            folders(run, "build/01-a"),
            ["attempt-1", "attempt-2", "attempt-3"]
        );
        assert_eq!(folders(run, "build/02-b"), ["attempt-1"]);
        assert!(read(run, "build/01-a/attempt-1/impl.md").contains("attempt 1/3"));
        assert!(read(run, "build/01-a/attempt-3/impl.md").contains("attempt 3/3"));
    });
}
