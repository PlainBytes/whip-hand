//! An agent step's `timeout_ms` and `max_budget_usd`, end to end: a timed-out spawn is
//! killed and the step fails, a budget reaches claude as what is left of it across
//! attempts (a resume included), a runner without a cap is checked after the fact, and
//! every such failure resumes. The run budget (`budget:`) stops the run before a spawn
//! once the whole run's recorded cost reaches it, and `--extra-budget` continues it. The
//! runners are `sh` stubs.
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
        restriction_overrides: None,
    }
}

/// One run (a resume of `resume`, if given) in `ws`; its result and events.
async fn run_in(
    ws: &Path,
    workflow: &str,
    script: &str,
    resume: Option<&str>,
) -> (RunResult, Vec<JsObject>) {
    resume_with(ws, workflow, script, resume, None).await
}

/// `run_in`, the resume granted `extra_budget` (`--extra-budget`).
async fn resume_with(
    ws: &Path,
    workflow: &str,
    script: &str,
    resume: Option<&str>,
    extra_budget: Option<f64>,
) -> (RunResult, Vec<JsObject>) {
    let stub = Stub::new(script);
    let mut opts = options(workflow, ws, false);
    if let Some(id) = resume {
        let ws = ws.to_string_lossy();
        let mut plan = plan_resume(&ws, &config(), id, None).await.unwrap();
        if let Some(usd) = extra_budget {
            plan.grant_extra_budget(usd);
        }
        opts.resume = Some(plan);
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
        let msg = run_error(&events).unwrap();
        assert!(
            msg.starts_with("step 'c' stopped at its max_budget_usd: $1.02 recorded of $1; resume with more budget to continue (whiphand run --resume ")
                && msg.ends_with(" --extra-budget <usd>)"),
            "{msg}"
        );
        let (second, events) = run_in(d.path(), HEADLESS_BUDGET, stop, Some(&first.run_id)).await;
        assert!(!second.ok);
        assert!(spawns(&events).is_empty());
        assert!(
            run_error(&events).is_some_and(|m| m
                .starts_with("step 'c' has no budget left: $1.02 recorded of its max_budget_usd $1; resume with more budget")),
            "{:?}",
            run_error(&events)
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
        assert!(
            run_error(&events).is_some_and(|m| m
                .starts_with("step 'o' went over its max_budget_usd: $0.6 recorded of $0.5; resume with more budget")),
            "{:?}",
            run_error(&events)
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
        // No run budget either: nothing recorded, nothing reported.
        assert!(run_degradations(&events).is_empty());
        assert!(manifest(&result.run_dir).prop("budgetUsd").is_undefined());
        let all = spawns(&events);
        assert_eq!(all.len(), 3);
        for (_, argv) in &all {
            assert_eq!(budget_flag(argv), None, "{argv:?}");
        }
    });
}

// ---- the run budget ----

fn run_degradations(events: &[JsObject]) -> Vec<&str> {
    of_type(events, "run:degraded")
        .into_iter()
        .filter(|e| e.str_prop("capability") == Some("run-budget"))
        .filter_map(|e| e.str_prop("reason"))
        .collect()
}

/// Each spawn's script picks its cost from the step's own artifact name.
fn per_step(costs: &[(&str, f64, bool)]) -> String {
    let mut script = String::from(
        r#"prompt=$(cat); out=$(printf '%s\n' "$prompt" | sed -n "s/^Write your '[^']*' artifact to: //p" | head -n 1); case "$out" in "#,
    );
    for (name, cost, ok) in costs {
        let write = if *ok {
            r#"printf 'DONE\n' > "$out";"#
        } else {
            ""
        };
        let end = if *ok { "" } else { " exit 1;" };
        script.push_str(&format!(
            "*/{name}) {write} {}{end} ;; ",
            claude_result(*cost)
        ));
    }
    script.push_str("esac");
    script
}

const TWO_STEPS: &str = "name: w\nbudget: { usd: 1 }\nsteps:\n  - { id: a, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: a.md }\n  - { id: b, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: b.md }\n";

#[test]
fn the_run_budget_counts_every_row_and_attempt_and_stops_the_run_before_a_spawn() {
    big_stack(|| async {
        let d = repo();
        // a spends $0.60 and passes; b spends $0.50 and fails.
        let first_script = per_step(&[("a.md", 0.6, true), ("b.md", 0.5, false)]);
        let (first, events) = run_in(d.path(), TWO_STEPS, &first_script, None).await;
        assert!(!first.ok);
        let all = spawns(&events);
        // Claude gets what is left of the run budget: all of it, then what a left.
        assert_eq!(budget_flag(&all[0].1), Some("1"));
        assert_eq!(budget_flag(&all[1].1), Some("0.4"));
        assert_eq!(
            manifest(&first.run_dir).prop("budgetUsd").as_f64(),
            Some(1.0)
        );
        // The resume counts a's cost and b's earlier attempt ($1.10 >= $1): no spawn.
        let (second, events) =
            run_in(d.path(), TWO_STEPS, &first_script, Some(&first.run_id)).await;
        assert!(!second.ok);
        assert!(spawns(&events).is_empty());
        let msg = run_error(&events).unwrap();
        assert!(
            msg.starts_with("run budget exhausted: $1.1 recorded of its $1 budget"),
            "{msg}"
        );
        let m = manifest(&second.run_dir);
        assert_eq!(m.prop("status").as_str(), Some("failed"));
        assert_eq!(
            m.prop("error").get("reason").as_str(),
            Some("budget-exhausted")
        );
        assert_eq!(m.prop("error").get("stepId").as_str(), Some("b"));
        // --extra-budget 1 continues it: $2 in all, $0.90 left for b, and it is kept.
        let ok = per_step(&[("b.md", 0.25, true)]);
        let (third, events) =
            resume_with(d.path(), TWO_STEPS, &ok, Some(&first.run_id), Some(1.0)).await;
        assert!(third.ok, "{:?}", run_error(&events));
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("0.9"));
        let m = manifest(&third.run_dir);
        assert_eq!(m.prop("budgetUsd").as_f64(), Some(2.0));
        // Only the run budget was exhausted, so only it was raised.
        assert!(
            m.prop("steps")
                .as_arr()
                .unwrap()
                .iter()
                .all(|r| r.get("extraBudgetUsd").is_undefined())
        );
    });
}

#[test]
fn claude_gets_the_smaller_of_what_the_run_and_the_step_have_left() {
    big_stack(|| async {
        for (run, step, want) in [("1", "0.3", "0.3"), ("0.2", "0.5", "0.2")] {
            let d = repo();
            let flow = format!(
                "name: w\nbudget: {{ usd: {run} }}\nsteps:\n  - {{ id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, max_budget_usd: {step} }}\n"
            );
            let ok = format!("{WRITE_HEADLESS} {}", claude_result(0.01));
            let (result, events) = run_in(d.path(), &flow, &ok, None).await;
            assert!(result.ok, "{:?}", run_error(&events));
            assert_eq!(
                budget_flag(&spawns(&events)[0].1),
                Some(want),
                "{run}/{step}"
            );
        }
    });
}

#[test]
fn spawns_without_a_usd_cost_count_nothing_and_are_reported_once() {
    const FLOW: &str = "name: w\nbudget: { usd: 0.01 }\nsteps:\n  - { id: k, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: k.md }\n  - { id: l, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: l.md }\n";
    big_stack(|| async {
        let d = repo();
        // A dry run prices every spawn as a real one does, and records no cost.
        let stub = Stub::new("");
        let result = run_workflow(&options(FLOW, d.path(), true), &stub)
            .await
            .unwrap();
        let events = stub.events.into_inner().unwrap();
        assert!(result.ok, "{:?}", run_error(&events));
        let reasons = run_degradations(&events);
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(reasons[0].contains("step 'k'") && reasons[0].contains("not a USD cost"));
        let m = manifest(&result.run_dir);
        let kept = m.prop("degradations").as_arr().unwrap();
        assert_eq!(
            kept.iter()
                .filter(|d| d.get("capability").as_str() == Some("run-budget"))
                .count(),
            1
        );
    });
}

#[test]
fn extra_budget_raises_the_allowance_of_a_step_that_stopped_at_its_own_budget() {
    big_stack(|| async {
        let d = repo();
        let stop = r#"cat >/dev/null; printf '%s\n' '{"type":"result","subtype":"error_max_budget_usd","is_error":true,"num_turns":3,"total_cost_usd":1.02,"errors":["Reached maximum budget ($1)"]}'; exit 1"#;
        let (first, _) = run_in(d.path(), HEADLESS_BUDGET, stop, None).await;
        let m = manifest(&first.run_dir);
        assert_eq!(m.prop("error").get("reason").as_str(), Some("step-budget"));
        assert!(m.prop("budgetUsd").is_undefined(), "no run budget");
        // $1 + $0.50 granted, $1.02 spent: $0.48 left.
        let ok = format!("{WRITE_HEADLESS} {}", claude_result(0.1));
        let (second, events) = resume_with(
            d.path(),
            HEADLESS_BUDGET,
            &ok,
            Some(&first.run_id),
            Some(0.5),
        )
        .await;
        assert!(second.ok, "{:?}", run_error(&events));
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("0.48"));
        let row = manifest(&second.run_dir).prop("steps").as_arr().unwrap()[0].clone();
        assert_eq!(row.get("extraBudgetUsd").as_f64(), Some(0.5));
    });
}

#[test]
fn extra_budget_with_nothing_to_raise_says_so() {
    big_stack(|| async {
        let d = repo();
        const FLOW: &str = "name: w\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md }\n";
        let (first, _) = run_in(d.path(), FLOW, "cat >/dev/null; exit 1", None).await;
        let ws = d.path().to_string_lossy();
        let mut plan = plan_resume(&ws, &config(), &first.run_id, None)
            .await
            .unwrap();
        plan.grant_extra_budget(1.0);
        assert!(
            plan.warnings.iter().any(|w| w.contains("had no effect")),
            "{:?}",
            plan.warnings
        );
        assert!(plan.manifest.prop("budgetUsd").is_undefined());
    });
}

/// As claude 2.1.337 ends a `-p` run that reached `--max-budget-usd`, having spent `cost`.
fn claude_budget_stop(cost: f64) -> String {
    format!(
        r#"cat >/dev/null; printf '%s\n' '{{"type":"result","subtype":"error_max_budget_usd","is_error":true,"num_turns":3,"total_cost_usd":{cost},"errors":["Reached maximum budget"]}}'; exit 1"#
    )
}

fn error_reason(run_dir: &str) -> Option<String> {
    manifest(run_dir)
        .prop("error")
        .get("reason")
        .as_str()
        .map(str::to_string)
}

#[test]
fn claude_stopping_at_the_run_budgets_cap_stops_the_run_as_budget_exhausted() {
    const FLOW: &str = "name: w\nbudget: { usd: 1 }\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md }\n";
    big_stack(|| async {
        let d = repo();
        // No step budget: the cap claude got was the run's, and it stopped there.
        let (first, events) = run_in(d.path(), FLOW, &claude_budget_stop(0.98), None).await;
        assert!(!first.ok);
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("1"));
        assert_eq!(
            error_reason(&first.run_dir).as_deref(),
            Some("budget-exhausted")
        );
        assert!(
            run_error(&events).is_some_and(
                |m| m.starts_with("run budget exhausted: $0.98 recorded of its $1 budget")
            ),
            "{:?}",
            run_error(&events)
        );
    });
}

#[test]
fn a_step_budget_above_the_runs_remainder_is_not_what_stopped_it() {
    const FLOW: &str = "name: w\nbudget: { usd: 0.5 }\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, max_budget_usd: 2 }\n";
    big_stack(|| async {
        let d = repo();
        let (first, events) = run_in(d.path(), FLOW, &claude_budget_stop(0.51), None).await;
        assert!(!first.ok);
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("0.5"));
        assert_eq!(
            error_reason(&first.run_dir).as_deref(),
            Some("budget-exhausted")
        );
    });
}

#[test]
fn a_step_budget_below_the_runs_remainder_is_what_stopped_it() {
    const FLOW: &str = "name: w\nbudget: { usd: 5 }\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, max_budget_usd: 0.5 }\n";
    big_stack(|| async {
        let d = repo();
        let (first, events) = run_in(d.path(), FLOW, &claude_budget_stop(0.51), None).await;
        assert!(!first.ok);
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("0.5"));
        assert_eq!(error_reason(&first.run_dir).as_deref(), Some("step-budget"));
    });
}

#[test]
fn a_run_stopped_before_spawning_reports_no_unknown_cost_spawn() {
    // a spends the whole budget; the copilot step after it never spawns.
    const FLOW: &str = "name: w\nbudget: { usd: 0.5 }\nsteps:\n  - { id: a, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: a.md }\n  - { id: k, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: k.md }\n";
    big_stack(|| async {
        let d = repo();
        let script = per_step(&[("a.md", 0.5, true)]);
        let (first, events) = run_in(d.path(), FLOW, &script, None).await;
        assert!(!first.ok);
        assert_eq!(
            error_reason(&first.run_dir).as_deref(),
            Some("budget-exhausted")
        );
        assert_eq!(spawns(&events).len(), 1);
        assert!(
            run_degradations(&events).is_empty(),
            "{:?}",
            run_degradations(&events)
        );
    });
}

#[test]
fn run_and_step_budgets_running_out_together_both_rise_with_one_extra_budget() {
    const FLOW: &str = "name: w\nbudget: { usd: 1 }\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, max_budget_usd: 1 }\n";
    big_stack(|| async {
        let d = repo();
        let (first, events) = run_in(d.path(), FLOW, &claude_budget_stop(1.0), None).await;
        assert!(!first.ok);
        assert_eq!(
            error_reason(&first.run_dir).as_deref(),
            Some("run-and-step-budget")
        );
        let msg = run_error(&events).unwrap();
        assert!(
            msg.starts_with("run budget and step 'c''s max_budget_usd exhausted: $1 recorded of the run's $1 budget, $1 of the step's $1; resume with more budget"),
            "{msg}"
        );
        // One grant raises both, so the step runs again and passes.
        let ok = format!("{WRITE_HEADLESS} {}", claude_result(0.25));
        let (second, events) =
            resume_with(d.path(), FLOW, &ok, Some(&first.run_id), Some(1.0)).await;
        assert!(second.ok, "{:?}", run_error(&events));
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("1"));
        let m = manifest(&second.run_dir);
        assert_eq!(m.prop("budgetUsd").as_f64(), Some(2.0));
        let row = m.prop("steps").as_arr().unwrap()[0].clone();
        assert_eq!(row.get("extraBudgetUsd").as_f64(), Some(1.0));
    });
}

#[test]
fn an_opencode_step_over_its_budget_as_the_runs_runs_out_resumes_with_one_grant() {
    const FLOW: &str = "name: w\nbudget: { usd: 0.5 }\nsteps:\n  - { id: o, kind: agent, runner: opencode, mode: headless, writes: true, prompt: p, output: o.md, max_budget_usd: 0.5 }\n";
    big_stack(|| async {
        let d = repo();
        let spend = |cost: f64| {
            format!(
                r#"printf '%s\n' '{{"type":"step_start"}}' '{{"type":"step_finish","part":{{"cost":{cost}}}}}'"#
            )
        };
        let (first, _) = run_in(d.path(), FLOW, &spend(0.6), None).await;
        assert!(!first.ok);
        assert_eq!(
            error_reason(&first.run_dir).as_deref(),
            Some("run-and-step-budget")
        );
        // $1 more for both: the step spawns again (it writes no artifact, so it fails,
        // but not on a budget).
        let (second, events) =
            resume_with(d.path(), FLOW, &spend(0.1), Some(&first.run_id), Some(1.0)).await;
        assert!(!second.ok);
        assert_eq!(spawns(&events).len(), 1, "{:?}", run_error(&events));
        assert!(
            run_error(&events).is_none_or(|m| !m.contains("budget")),
            "{:?}",
            run_error(&events)
        );
        let m = manifest(&second.run_dir);
        assert_eq!(m.prop("budgetUsd").as_f64(), Some(1.5));
        let row = m.prop("steps").as_arr().unwrap()[0].clone();
        assert_eq!(row.get("extraBudgetUsd").as_f64(), Some(1.0));
    });
}

#[test]
fn a_step_budget_stop_with_run_budget_left_raises_only_the_step() {
    const FLOW: &str = "name: w\nbudget: { usd: 5 }\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, max_budget_usd: 0.5 }\n";
    big_stack(|| async {
        let d = repo();
        let (first, _) = run_in(d.path(), FLOW, &claude_budget_stop(0.51), None).await;
        assert_eq!(error_reason(&first.run_dir).as_deref(), Some("step-budget"));
        let ok = format!("{WRITE_HEADLESS} {}", claude_result(0.1));
        let (second, events) =
            resume_with(d.path(), FLOW, &ok, Some(&first.run_id), Some(1.0)).await;
        assert!(second.ok, "{:?}", run_error(&events));
        // $0.5 + $1 - $0.51 left of the step; the run's $5 is untouched.
        assert_eq!(budget_flag(&spawns(&events)[0].1), Some("0.99"));
        let m = manifest(&second.run_dir);
        assert_eq!(m.prop("budgetUsd").as_f64(), Some(5.0));
        let row = m.prop("steps").as_arr().unwrap()[0].clone();
        assert_eq!(row.get("extraBudgetUsd").as_f64(), Some(1.0));
    });
}
