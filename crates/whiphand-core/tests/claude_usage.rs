//! A claude spawn's closing `result`, end to end through the runner's line
//! sink: its spend lands on the step, an error becomes the failure reason,
//! and a harvest's reply is logged. `claude` is a shell stub.
#![cfg(unix)]

mod common;

use std::sync::{Arc, Mutex};

use common::{Plain, big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::frontend::{EventSink, Frontend, LocalFuture};
use whiphand_core::engine::manual::ManualResponse;
use whiphand_core::engine::runner::{RunOptions, RunResult, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::jsval::{self, JsObject, JsValue, ObjExt};
use whiphand_core::process::launch::LineSink;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

/// Runs every headless spawn as `sh -c <script> claude <args…>` and keeps
/// every event; an interactive session ends at once, as if the human quit.
struct Stub {
    script: String,
    events: Mutex<Vec<JsObject>>,
}

static PLAIN: Plain = Plain;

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
        Box::pin(async move { PLAIN.spawn_headless(&stubbed, cancel, on_line).await })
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

const INTERACTIVE: &str = "name: w\nsteps:\n  - { id: plan, kind: agent, runner: claude, mode: interactive, writes: true, prompt: p, output: plan.md }\n";
const HEADLESS: &str = "name: w\nsteps:\n  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md }\n";

/// The harvest prompt names the artifact as `… to <path>. Write only the artifact content …`.
const WRITE_ARTIFACT: &str = r#"out=$(sed -n 's/.* to \([^ ]*\)\. Write only the artifact content.*/\1/p' | head -n 1); [ -n "$out" ] || exit 5; printf 'PLAN\n' > "$out";"#;

const USAGE: &str = r#""num_turns":2,"total_cost_usd":0.02,"usage":{"input_tokens":3,"cache_creation_input_tokens":10,"cache_read_input_tokens":100,"output_tokens":5},"modelUsage":{"claude-haiku-4-5":{"outputTokens":5,"costUSD":0.02}}"#;

fn run(workflow: &str, script: String) -> (RunResult, Vec<JsObject>) {
    let workflow = workflow.to_string();
    let out = Arc::new(Mutex::new(None));
    let sink = out.clone();
    big_stack(move || async move {
        let stub = Stub {
            script,
            events: Mutex::new(Vec::new()),
        };
        let d = repo();
        let result = run_workflow(
            &RunOptions {
                workflow: parse_workflow(&workflow).unwrap(),
                workdir: d.path().to_string_lossy().into_owned(),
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
                worktree: None,
                continue_in: None,
                subdir: None,
                degradations: Vec::new(),
                whiphand_bin: None,
            },
            &stub,
        )
        .await
        .unwrap();
        // Read run.json while the repo (and the run dir in it) still exists.
        let manifest =
            std::fs::read_to_string(std::path::Path::new(&result.run_dir).join("run.json"))
                .unwrap();
        let mut events = stub.events.into_inner().unwrap();
        events.push(jsval::parse(&manifest).unwrap().as_obj().unwrap().clone());
        *sink.lock().unwrap() = Some((result, events));
    });
    let taken = out.lock().unwrap().take();
    taken.unwrap()
}

/// The manifest (the last entry) and the events before it.
fn split(events: &[JsObject]) -> (&JsObject, &[JsObject]) {
    events.split_last().unwrap()
}

fn progress_of(manifest: &JsObject) -> String {
    jsval::stringify_compact(manifest.prop("steps").as_arr().unwrap()[0].get("progress"))
}

fn logs<'a>(events: &'a [JsObject], stream: &str) -> Vec<&'a str> {
    events
        .iter()
        .filter(|e| e.str_prop("type") == Some("step:log") && e.str_prop("stream") == Some(stream))
        .filter_map(|e| e.str_prop("line"))
        .collect()
}

fn run_error(events: &[JsObject]) -> Option<&str> {
    events
        .iter()
        .find(|e| e.str_prop("type") == Some("run:error"))
        .and_then(|e| e.str_prop("message"))
}

const TOKENS: &str = r#""turns":2,"costUsd":0.02,"inputTokens":3,"cacheReadTokens":100,"cacheWriteTokens":10,"outputTokens":5,"modelUsage":{"claude-haiku-4-5":{"outputTokens":5,"costUsd":0.02}}"#;

#[test]
fn a_harvests_json_result_records_its_spend_on_the_interactive_step() {
    let script = format!(
        r#"{WRITE_ARTIFACT} printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"done",{USAGE}}}'"#
    );
    let (result, events) = run(INTERACTIVE, script);
    let (manifest, events) = split(&events);
    assert!(result.ok, "{:?}", run_error(events));
    assert_eq!(progress_of(manifest), format!("{{{TOKENS}}}"));
    assert_eq!(logs(events, "stdout"), ["done"]);
}

#[test]
fn a_harvest_that_writes_nothing_still_says_why() {
    let script = r#"cat >/dev/null; echo 'not json, but still output'; printf '   \n\n'; printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"I cannot write that file.\nIt is outside the project.","num_turns":1,"total_cost_usd":0.01}'"#;
    let (result, events) = run(INTERACTIVE, script.to_string());
    let (manifest, events) = split(&events);
    assert!(!result.ok);
    assert_eq!(
        logs(events, "stdout"),
        [
            "not json, but still output",
            "I cannot write that file.",
            "It is outside the project."
        ]
    );
    // The reply is in the failure itself, which every surface shows.
    assert!(
        run_error(events).is_some_and(|m| m.starts_with("expected artifact was not written: ")
            && m.ends_with(
                "plan.md (the harvest replied: I cannot write that file. It is outside the project.)"
            )),
        "{:?}",
        run_error(events)
    );
    assert_eq!(progress_of(manifest), r#"{"turns":1,"costUsd":0.01}"#);
}

#[test]
fn a_long_harvest_reply_is_cut_short_in_the_failure() {
    let long = "word ".repeat(200);
    let script = format!(
        r#"cat >/dev/null; printf '%s\n' '{{"type":"result","is_error":false,"result":"{long}"}}'"#
    );
    let (result, events) = run(INTERACTIVE, script);
    let (_, events) = split(&events);
    assert!(!result.ok);
    let message = run_error(events).unwrap();
    let quoted = message
        .split_once("(the harvest replied: ")
        .map(|(_, q)| q.trim_end_matches(')'))
        .expect(message);
    assert!(quoted.ends_with("word…"), "{quoted}");
    assert!(quoted.chars().count() <= 300, "{}", quoted.chars().count());
}

#[test]
fn a_harvest_that_replies_nothing_fails_as_it_always_did() {
    let (result, events) = run(INTERACTIVE, "cat >/dev/null".to_string());
    let (_, events) = split(&events);
    assert!(!result.ok);
    let message = run_error(events).unwrap();
    assert!(
        message.starts_with("expected artifact was not written: ") && message.ends_with("plan.md"),
        "{message}"
    );
}

#[test]
fn an_error_result_is_the_failure_reason_and_still_records_its_spend() {
    let script = format!(
        r#"cat >/dev/null; printf '%s\n' '{{"type":"result","subtype":"success","is_error":true,"result":"API Error: 529 overloaded",{USAGE}}}'; exit 1"#
    );
    let (result, events) = run(HEADLESS, script);
    let (manifest, events) = split(&events);
    assert!(!result.ok);
    assert_eq!(
        run_error(events),
        Some("step 'c' exited with code 1: API Error: 529 overloaded")
    );
    assert_eq!(logs(events, "stderr"), ["API Error: 529 overloaded"]);
    // A headless step's reply is its assistant text; the result is not logged twice.
    assert!(logs(events, "stdout").is_empty());
    assert_eq!(progress_of(manifest), format!("{{{TOKENS}}}"));
}
