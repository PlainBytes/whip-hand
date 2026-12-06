//! An agent step's `timeout_ms` and `max_budget_usd`, end to end: a timed-out spawn is
//! killed and the step fails, a budget reaches claude as what is left of it across
//! attempts (a resume included), a runner without a cap is checked after the fact, and
//! every such failure resumes. The runners are `sh` stubs.
#![cfg(unix)]

mod common;

use std::path::Path;
use std::sync::Mutex;

use common::{big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::frontend::{EventSink, Frontend, LocalFuture};
use whiphand_core::engine::manual::ManualResponse;
use whiphand_core::engine::resume::plan_resume;
use whiphand_core::engine::runner::{RunOptions, RunResult, run_workflow};
use whiphand_core::engine::spec;
use whiphand_core::js::Record;
use whiphand_core::jsval::{self, JsObject, JsValue, ObjExt};
use whiphand_core::process::container::Container;
use whiphand_core::process::launch::{
    LineSink, Out, PipeOptions, SpawnOptions, StdinFrom, pipe_child, spawn_runner,
};
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

/// Runs every headless spawn as `sh -c <script> <runner> <args…>` (`$PWD` is the tree)
/// and keeps every event; an interactive session ends at once, as if the human quit.
struct Stub {
    script: String,
    events: Mutex<Vec<JsObject>>,
    /// As the CLI and the desktop spawn: every child leads its own process group under
    /// the run's container, and a cancelled spawn ends the whole tree.
    container: Container,
}

impl Stub {
    fn new(script: &str) -> Self {
        Self {
            script: script.to_string(),
            events: Mutex::new(Vec::new()),
            container: Container::create().unwrap(),
        }
    }
}

impl Frontend for Stub {
    fn on_event(&self, event: &JsObject, _seq: u64, _ts: &str) {
        self.events.lock().unwrap().push(event.clone());
    }

    fn spawn_headless<'a>(
        &'a self,
        spec: &'a JsObject,
        cancel: CancellationToken,
        on_line: Option<LineSink<'a>>,
    ) -> LocalFuture<'a, Result<i32, String>> {
        let mut argv = vec![
            JsValue::from("sh"),
            JsValue::from("-c"),
            JsValue::from(self.script.as_str()),
        ];
        argv.extend(spec.prop("argv").as_arr().unwrap_or(&[]).iter().cloned());
        let mut stubbed = spec.clone();
        stubbed.set("argv", argv);
        Box::pin(async move {
            let opts = SpawnOptions {
                cwd: Some(spec::cwd(&stubbed).into()),
                env: spec::env(&stubbed),
                stdin: spec::stdin_file(&stubbed)
                    .map_or(StdinFrom::Null, |f| StdinFrom::File(f.into())),
                stdout: Out::Piped,
                stderr: Out::Piped,
            };
            let child = spawn_runner(&spec::argv(&stubbed), opts, Some(&self.container), true)
                .map_err(|e| e.to_string())?;
            let code = pipe_child(
                child,
                PipeOptions {
                    on_line,
                    cancel: Some(cancel.clone()),
                    abort_exit_code: Some(130),
                    ..PipeOptions::default()
                },
            )
            .await
            .map_err(|e| e.to_string())?;
            if cancel.is_cancelled() {
                self.container.kill_all().await;
            }
            Ok(code)
        })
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

/// A headless step's prompt ends `Write your '<output>' artifact to: <path>`.
const WRITE_HEADLESS: &str = r#"out=$(sed -n "s/^Write your '[^']*' artifact to: //p" | head -n 1); printf 'DONE\n' > "$out";"#;
/// The harvest prompt names the artifact as `… to <path>. Write only the artifact content …`.
const WRITE_HARVEST: &str = r#"out=$(sed -n 's/.* to \([^ ]*\)\. Write only the artifact content.*/\1/p' | head -n 1); printf 'PLAN\n' > "$out";"#;

fn claude_result(cost: f64) -> String {
    format!(
        r#"printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"ok","num_turns":1,"total_cost_usd":{cost}}}';"#
    )
}

fn options(workflow: &str, ws: &Path, dry_run: bool) -> RunOptions {
    RunOptions {
        workflow: parse_workflow(workflow).unwrap(),
        workdir: ws.to_string_lossy().into_owned(),
        inputs: Record::new(),
        config: config(),
        workflow_source: Some(Scope::Project),
        dry_run,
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
    }
}

/// One run (a resume of `resume`, if given) in `ws`; its result and events.
async fn run_in(
    ws: &Path,
    workflow: &str,
    script: &str,
    resume: Option<&str>,
) -> (RunResult, Vec<JsObject>) {
    let stub = Stub::new(script);
    let mut opts = options(workflow, ws, false);
    if let Some(id) = resume {
        let ws = ws.to_string_lossy();
        opts.resume = Some(plan_resume(&ws, &config(), id, None).await.unwrap());
    }
    let result = run_workflow(&opts, &stub).await.unwrap();
    (result, stub.events.into_inner().unwrap())
}

fn run_error(events: &[JsObject]) -> Option<&str> {
    events
        .iter()
        .find(|e| e.str_prop("type") == Some("run:error"))
        .and_then(|e| e.str_prop("message"))
}

fn of_type<'a>(events: &'a [JsObject], ty: &str) -> Vec<&'a JsObject> {
    events
        .iter()
        .filter(|e| e.str_prop("type") == Some(ty))
        .collect()
}

/// Every spawn's argv, in order, with its phase.
fn spawns(events: &[JsObject]) -> Vec<(String, Vec<String>)> {
    of_type(events, "step:spawn")
        .into_iter()
        .map(|e| {
            let argv = e
                .prop("spec")
                .get("argv")
                .as_arr()
                .unwrap()
                .iter()
                .filter_map(|a| a.as_str().map(str::to_string))
                .collect();
            (e.str_prop("phase").unwrap().to_string(), argv)
        })
        .collect()
}

fn budget_flag(argv: &[String]) -> Option<&str> {
    let i = argv.iter().position(|a| a == "--max-budget-usd")?;
    argv.get(i + 1).map(String::as_str)
}

fn degradations(events: &[JsObject]) -> Vec<&str> {
    of_type(events, "run:degraded")
        .into_iter()
        .filter(|e| e.str_prop("capability") == Some("budget"))
        .filter_map(|e| e.str_prop("reason"))
        .collect()
}

fn manifest(run_dir: &str) -> JsObject {
    let text = std::fs::read_to_string(Path::new(run_dir).join("run.json")).unwrap();
    jsval::parse(&text).unwrap().as_obj().unwrap().clone()
}

const HEADLESS_BUDGET: &str = "name: w\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, max_budget_usd: 1 }\n";

#[test]
fn a_claude_budget_counts_every_attempt_and_a_resume_gets_the_rest() {
    big_stack(|| async {
        let d = repo();
        // The first attempt spends $0.40 and fails.
        let fail = format!("cat >/dev/null; {} exit 1", claude_result(0.4));
        let (first, events) = run_in(d.path(), HEADLESS_BUDGET, &fail, None).await;
        assert!(!first.ok);
        assert!(degradations(&events).is_empty(), "claude headless caps it");
        let argv = &spawns(&events)[0].1;
        assert_eq!(budget_flag(argv), Some("1"), "{argv:?}");
        // The resume runs the step again with what the first attempt left.
        let ok = format!("{WRITE_HEADLESS} {}", claude_result(0.25));
        let (second, events) = run_in(d.path(), HEADLESS_BUDGET, &ok, Some(&first.run_id)).await;
        assert!(second.ok, "{:?}", run_error(&events));
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("0.6"));
        let row = manifest(&second.run_dir).prop("steps").as_arr().unwrap()[0].clone();
        assert_eq!(row.get("earlierCostUsd").as_f64(), Some(0.4));
        assert_eq!(row.get("progress").get("costUsd").as_f64(), Some(0.25));
    });
}

#[test]
fn claude_stopping_at_its_budget_fails_the_step_and_a_resume_with_nothing_left_spawns_nothing() {
    big_stack(|| async {
        let d = repo();
        // As claude 2.1.337 ends a `-p` run that reached `--max-budget-usd`.
        let stop = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"error_max_budget_usd","is_error":true,"num_turns":3,"total_cost_usd":1.02,"errors":["Reached maximum budget ($1)"]}'; exit 1"#;
        let (first, events) = run_in(d.path(), HEADLESS_BUDGET, stop, None).await;
        assert!(!first.ok);
        assert_eq!(
            run_error(&events),
            Some("step 'c' stopped at its max_budget_usd: $1.02 recorded of $1")
        );
        let (second, events) = run_in(d.path(), HEADLESS_BUDGET, stop, Some(&first.run_id)).await;
        assert!(!second.ok);
        assert!(spawns(&events).is_empty());
        assert_eq!(
            run_error(&events),
            Some("step 'c' has no budget left: $1.02 recorded of its max_budget_usd $1")
        );
    });
}

#[test]
fn an_interactive_claude_harvest_gets_what_earlier_attempts_left() {
    const FLOW: &str = "name: w\nsteps:\n  - { id: plan, kind: agent, runner: claude, mode: interactive, writes: true, prompt: p, output: plan.md, max_budget_usd: 0.5 }\n";
    big_stack(|| async {
        let d = repo();
        let fail = format!("cat >/dev/null; {} exit 1", claude_result(0.2));
        let (first, events) = run_in(d.path(), FLOW, &fail, None).await;
        assert!(!first.ok);
        let reasons = degradations(&events);
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("records no cost"), "{reasons:?}");
        let all = spawns(&events);
        assert_eq!(budget_flag(&all[0].1), None, "the session takes no cap");
        assert_eq!(
            (all[1].0.as_str(), budget_flag(&all[1].1)),
            ("harvest", Some("0.5"))
        );
        let ok = format!("{WRITE_HARVEST} {}", claude_result(0.1));
        let (second, events) = run_in(d.path(), FLOW, &ok, Some(&first.run_id)).await;
        assert!(second.ok, "{:?}", run_error(&events));
        let harvest = spawns(&events)
            .into_iter()
            .find(|(p, _)| p == "harvest")
            .unwrap();
        assert_eq!(budget_flag(&harvest.1), Some("0.3"));
    });
}

#[test]
fn a_runner_without_a_cap_is_checked_after_the_fact_and_resumes() {
    const FLOW: &str = "name: w\nsteps:\n  - { id: o, kind: agent, runner: opencode, mode: headless, writes: true, prompt: p, output: o.md, max_budget_usd: 0.5 }\n";
    big_stack(|| async {
        let d = repo();
        let spend =
            r#"printf '%s\n' '{"type":"step_start"}' '{"type":"step_finish","part":{"cost":0.6}}'"#;
        let (first, events) = run_in(d.path(), FLOW, spend, None).await;
        assert!(!first.ok);
        let reasons = degradations(&events);
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("fails after it ends"), "{reasons:?}");
        assert!(!spawns(&events)[0].1.iter().any(|a| a.contains("budget")));
        assert_eq!(
            run_error(&events),
            Some("step 'o' went over its max_budget_usd: $0.6 recorded of $0.5")
        );
        // Resumable: the run picks the step up again (and, with nothing left, says so).
        let (second, events) = run_in(d.path(), FLOW, spend, Some(&first.run_id)).await;
        assert!(!second.ok);
        assert_eq!(second.run_id, first.run_id);
        assert!(
            run_error(&events).is_some_and(|m| m.starts_with("step 'o' has no budget left")),
            "{:?}",
            run_error(&events)
        );
    });
}

#[test]
fn copilot_reports_no_usd_so_its_budget_is_never_failed_on() {
    const FLOW: &str = "name: w\nsteps:\n  - { id: k, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: k.md, max_budget_usd: 0.01 }\n";
    big_stack(|| async {
        let d = repo();
        // Premium requests, no USD; then the artifact.
        let script = format!(
            r#"printf '%s\n' '{{"type":"result","usage":{{"premiumRequests":3}}}}'; {WRITE_HEADLESS}"#
        );
        let (_, events) = run_in(d.path(), FLOW, &script, None).await;
        let reasons = degradations(&events);
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("not a USD cost"), "{reasons:?}");
        assert!(
            run_error(&events).is_none_or(|m| !m.contains("budget")),
            "{:?}",
            run_error(&events)
        );
    });
}

const SLOW: &str = "name: w\nsteps:\n  - { id: s, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: s.md, timeout_ms: 300 }\n";

#[test]
fn a_timed_out_agent_step_is_killed_fails_and_resumes() {
    big_stack(|| async {
        let d = repo();
        let pid_file = d.path().join("child.pid");
        // A grandchild that would outlive a kill of the shell alone.
        let hang = format!(
            "cat >/dev/null; sleep 30 & echo $! > '{}'; wait",
            pid_file.display()
        );
        let started = std::time::Instant::now();
        let (first, events) = run_in(d.path(), SLOW, &hang, None).await;
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        assert!(!first.ok);
        assert_eq!(
            run_error(&events),
            Some("agent step 's' timed out after 300ms")
        );
        let timeout = of_type(&events, "step:timeout");
        assert_eq!(timeout.len(), 1);
        assert_eq!(timeout[0].prop("timeoutMs").as_f64(), Some(300.0));
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let alive = std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(!alive, "the runner's process tree was killed");
        let row = manifest(&first.run_dir).prop("steps").as_arr().unwrap()[0].clone();
        assert_eq!(row.get("status").as_str(), Some("failed"));

        let (second, events) = run_in(d.path(), SLOW, WRITE_HEADLESS, Some(&first.run_id)).await;
        assert!(second.ok, "{:?}", run_error(&events));
    });
}

#[test]
fn steps_without_limits_spawn_exactly_as_before() {
    const FLOW: &str = "name: w\nsteps:\n  - { id: h, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: h.md }\n  - { id: i, kind: agent, runner: claude, mode: interactive, writes: true, prompt: p, output: i.md }\n";
    big_stack(|| async {
        let d = repo();
        let stub = Stub::new("");
        let result = run_workflow(&options(FLOW, d.path(), true), &stub)
            .await
            .unwrap();
        assert!(result.ok);
        let events = stub.events.into_inner().unwrap();
        assert!(degradations(&events).is_empty());
        let all = spawns(&events);
        assert_eq!(all.len(), 3);
        for (_, argv) in &all {
            assert_eq!(budget_flag(argv), None, "{argv:?}");
        }
    });
}
