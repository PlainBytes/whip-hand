//! Every screen on ratatui's `TestBackend`, at 80×24 and 200×50.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use serde_json::{Value, json};
use whiphand_core::time::date_parse;
use whiphand_protocol::{self as p, JobStatus};
use whiphand_tui::client::notify::Notification;
use whiphand_tui::cmd::{LogPage, Then};
use whiphand_tui::model::{ArtifactOwner, Model};
use whiphand_tui::msg::Msg;
use whiphand_tui::update::update;
use whiphand_tui::view::view;

const SIZES: [(u16, u16); 2] = [(80, 24), (200, 50)];
const RUN: &str = "20261010-100000-a1b2";

fn render(model: &Model, (w, h): (u16, u16)) -> String {
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| view(model, f)).unwrap();
    terminal.backend().to_string()
}

fn snapshot(name: &str, model: &Model) {
    for size in SIZES {
        insta::assert_snapshot!(format!("{name}_{}x{}", size.0, size.1), render(model, size));
    }
    survives_any_size(name, model);
    dump_cells(name, model);
}

/// README screenshots (scripts/screenshots/tui.mjs): with `WHIPHAND_TUI_SHOTS`
/// set, every screen is also drawn at [`SHOT_SIZE`] and written there as
/// `<name>.json`, styles included, for the script to render. Off otherwise.
const SHOT_SIZE: (u16, u16) = (110, 26);

fn dump_cells(name: &str, model: &Model) {
    let Some(dir) = std::env::var_os("WHIPHAND_TUI_SHOTS") else {
        return;
    };
    let (w, h) = SHOT_SIZE;
    let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
    terminal.draw(|f| view(model, f)).unwrap();
    let buffer = terminal.backend().buffer();
    let colour = |c: ratatui::style::Color| match c {
        ratatui::style::Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        ratatui::style::Color::Indexed(i) => format!("idx:{i}"),
        named => format!("{named:?}"),
    };
    let rows: Vec<Value> = (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    let cell = &buffer[(x, y)];
                    let mods: Vec<String> = cell
                        .modifier
                        .iter_names()
                        .map(|(n, _)| n.to_string())
                        .collect();
                    json!([cell.symbol(), colour(cell.fg), colour(cell.bg), mods])
                })
                .collect()
        })
        .collect();
    let out = json!({ "width": w, "height": h, "rows": rows });
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        std::path::Path::new(&dir).join(format!("{name}.json")),
        out.to_string(),
    )
    .unwrap();
}

/// A terminal can be made tiny, or very wide and short, mid-resize: every
/// screen draws at any size without a panic. Not compared, only drawn.
fn survives_any_size(name: &str, model: &Model) {
    let odd = [(200, 1), (200, 3), (1, 50), (3, 50), (300, 100)];
    let small = (1..=30).flat_map(|w| (1..=8).map(move |h| (w, h)));
    for size in small.chain(odd) {
        let drawn = std::panic::catch_unwind(|| render(model, size));
        assert!(drawn.is_ok(), "{name} panicked at {}x{}", size.0, size.1);
    }
}

fn now() -> f64 {
    date_parse("2026-10-10T10:05:00.000Z").unwrap()
}

fn key(model: &mut Model, code: KeyCode) {
    update(model, Msg::Key(KeyEvent::from(code)));
}

fn chars(model: &mut Model, text: &str) {
    for c in text.chars() {
        key(model, KeyCode::Char(c));
    }
}

fn reply(model: &mut Model, then: Then, value: Value) {
    update(model, Msg::Reply(then, Ok(value)));
}

fn hello(model: &mut Model) {
    reply(
        model,
        Then::Hello,
        json!({ "version": "0.4.0", "protocolVersion": 1 }),
    );
}

fn running_job(model: &mut Model) {
    update(
        model,
        Msg::Agent(Notification::RunStateChanged(p::RunStateChangedParams {
            job_id: "j1".into(),
            workdir: None,
            identity_key: None,
            run_id: Some(RUN.into()),
            status: JobStatus::Running,
        })),
    );
}

/// A run of each kind: live here and waiting, foreign, finished, locked.
fn busy() -> Model {
    let mut model = Model::new("/home/dev/shop".into(), now());
    hello(&mut model);
    running_job(&mut model);
    update(
        &mut model,
        Msg::Agent(Notification::PtyAwait(p::PtyAwaitParams {
            job_id: "j1".into(),
            step_id: "plan".into(),
            awaiting: true,
            reason: None,
        })),
    );
    model.toast = None;
    let runs = json!([
        { "runId": RUN, "name": "checkout flow", "workflow": "feature",
          "status": "running", "startedAt": "2026-10-10T10:00:00.000Z",
          "steps": [{ "id": "plan", "status": "running" }] },
        { "runId": "20261010-095500-c3d4", "workflow": "cycle", "status": "running",
          "startedAt": "2026-10-10T09:55:00.000Z", "heartbeatAt": "2026-10-10T10:04:30.000Z",
          "steps": [{ "id": "plan", "status": "done" }, { "id": "fix-cycle", "status": "running" }] },
        { "runId": "20261009-170000-e5f6", "workflow": "bugfix", "status": "failed", "locked": true,
          "startedAt": "2026-10-09T17:00:00.000Z", "endedAt": "2026-10-09T18:02:10.000Z" },
        { "runId": "20261009-120000-0789", "workflow": "feature", "status": "succeeded",
          "startedAt": "2026-10-09T12:00:00.000Z", "endedAt": "2026-10-09T12:00:42.000Z" },
    ]);
    reply(&mut model, Then::Runs, runs);
    model
}

// ------------------------------------------------------------------ runs

#[test]
fn loading() {
    snapshot("loading", &Model::new("/home/dev/shop".into(), now()));
}

#[test]
fn no_runs_yet() {
    let mut model = Model::new("/home/dev/shop".into(), now());
    hello(&mut model);
    reply(&mut model, Then::Runs, json!([]));
    snapshot("empty", &model);
}

#[test]
fn live_foreign_and_finished_runs() {
    snapshot("runs", &busy());
}

#[test]
fn a_filter_narrows_the_runs() {
    let mut model = busy();
    key(&mut model, KeyCode::Char('/'));
    chars(&mut model, "feat");
    snapshot("runs_filtered", &model);
}

#[test]
fn ongoing_runs_across_workspaces() {
    let mut model = busy();
    key(&mut model, KeyCode::Char('o'));
    reply(
        &mut model,
        Then::RecentRuns,
        json!([
            { "runId": RUN, "workflow": "feature", "status": "running", "workspace": "/home/dev/shop",
              "startedAt": "2026-10-10T10:00:00.000Z", "steps": [{ "id": "plan", "status": "running" }] },
            { "runId": "20261010-090000-9999", "workflow": "develop", "status": "running", "workspace": "/home/dev/api",
              "startedAt": "2026-10-10T09:00:00.000Z", "heartbeatAt": "2026-10-10T10:04:59.000Z" },
            { "runId": "20261009-090000-8888", "workflow": "develop", "status": "succeeded", "workspace": "/home/dev/api" },
        ]),
    );
    snapshot("runs_ongoing", &model);
}

#[test]
fn quitting_with_a_live_run_asks() {
    let mut model = busy();
    key(&mut model, KeyCode::Char('q'));
    snapshot("confirm_quit", &model);
}

#[test]
fn a_dead_agent_is_a_banner() {
    let mut model = busy();
    update(&mut model, Msg::HostGone);
    snapshot("host_gone", &model);
}

#[test]
fn the_help_overlay() {
    let mut model = busy();
    key(&mut model, KeyCode::Char('?'));
    snapshot("help", &model);
}

// ------------------------------------------------------------ workspaces

fn app_state(recents: Value) -> Value {
    json!({ "schemaVersion": 1, "window": null, "lastPage": null, "theme": "system", "workspaces": {},
        "runsRetention": { "maxPerWorkspace": 50 }, "showOngoingRuns": false, "editor": { "kind": "vscode" }, "keybindings": {}, "recentWorkspaces": recents })
}

#[test]
fn no_workspace_and_no_recents() {
    let mut model = Model::without_workspace(now());
    hello(&mut model);
    reply(&mut model, Then::AppState, app_state(json!([])));
    snapshot("workspaces_empty", &model);
}

#[test]
fn recent_and_pinned_workspaces() {
    let mut model = busy();
    chars(&mut model, "gw");
    reply(
        &mut model,
        Then::AppState,
        app_state(json!([
            { "path": "/home/dev/shop", "lastOpenedAt": "2026-10-10T10:00:00.000Z" },
            { "path": "/home/dev/api", "lastOpenedAt": "2026-10-02T10:00:00.000Z", "pinned": true },
            { "path": "/home/dev/blog", "lastOpenedAt": "2026-09-20T10:00:00.000Z" },
        ])),
    );
    snapshot("workspaces", &model);
}

// ---------------------------------------------------------------- doctor

#[test]
fn doctor() {
    let mut model = busy();
    chars(&mut model, "gd");
    reply(
        &mut model,
        Then::Doctor,
        json!([
            { "id": "claude", "label": "Claude Code", "group": "harness", "runner": true, "optional": false,
              "installed": true, "version": "2.1.0" },
            { "id": "copilot", "label": "GitHub Copilot", "group": "harness", "runner": true, "optional": true,
              "installed": false },
            { "id": "git", "label": "git", "group": "support", "runner": false, "optional": false,
              "installed": true, "version": "2.47.0" },
            { "id": "gh", "label": "GitHub CLI", "group": "support", "runner": false, "optional": true,
              "installed": true, "version": "2.60.0", "notes": ["not signed in: run `gh auth login`"] },
        ]),
    );
    snapshot("doctor", &model);
}

// ------------------------------------------------------------ run detail

/// The live run's manifest: a plan, a fix loop on its second round, a sign-off.
fn live_manifest() -> Value {
    json!({ "runId": RUN, "name": "checkout flow", "workflow": "feature", "status": "running",
        "startedAt": "2026-10-10T10:00:00.000Z",
        "worktree": { "path": ".whiphand/worktrees/checkout", "branch": "whiphand/checkout" },
        "steps": [
            { "id": "plan", "kind": "agent", "status": "done", "startedAt": "2026-10-10T10:00:00.000Z", "endedAt": "2026-10-10T10:01:10.000Z" },
            { "id": "fix-cycle", "kind": "loop", "status": "running", "iterations": 2, "maxIterations": 3 },
            { "id": "execute", "kind": "agent", "loopId": "fix-cycle", "iteration": 1, "status": "done" },
            { "id": "tests", "kind": "command", "loopId": "fix-cycle", "iteration": 1, "status": "done", "verdict": "fail" },
            { "id": "execute", "kind": "agent", "loopId": "fix-cycle", "iteration": 2, "status": "running" },
            { "id": "tests", "kind": "command", "loopId": "fix-cycle", "status": "pending" },
            { "id": "sign-off", "kind": "approval", "status": "pending" },
        ],
        "artifacts": [
            { "name": "plan.md", "path": "/home/dev/shop/.whiphand/runs/x/plan.md" },
            { "name": "fix-cycle/1/tests.log", "path": "/home/dev/shop/.whiphand/runs/x/fix-cycle/1/tests.log" },
        ] })
}

fn log_lines() -> Value {
    json!([
        "2026-10-10T10:00:00.000Z  1  run:start  -  run started: workflow 'feature', source project",
        "2026-10-10T10:00:00.100Z  2  step:start  plan  step started (agent, runner=claude, mode=interactive)",
        "2026-10-10T10:01:10.000Z  3  step:done  plan  done, exit code 0",
        "2026-10-10T10:01:10.100Z  4  loop:start  -  loop 'fix-cycle' started, up to 3 iteration(s)",
        "2026-10-10T10:01:10.200Z  5  step:start  execute  step started (agent, runner=claude, mode=headless)",
        "2026-10-10T10:02:00.000Z  6  step:progress:tool  execute  Edit src/cart.ts",
        "2026-10-10T10:02:30.000Z  7  step:start  tests  step started (command)",
        "2026-10-10T10:02:31.000Z  8  step:log:stdout  tests  \u{1b}[32m✓\u{1b}[0m 41 passed",
        "2026-10-10T10:02:31.100Z  9  step:log:stderr  tests  \u{1b}[31m✗\u{1b}[0m cart totals round to cents",
        "2026-10-10T10:02:32.000Z  10  step:done  tests  done, exit code 1",
        "2026-10-10T10:03:00.000Z  11  step:start  execute  step started (agent, runner=claude, mode=headless)",
        "2026-10-10T10:04:00.000Z  12  step:progress:text  execute  Rounding with Math.round(x * 100) / 100 now.",
    ])
}

/// The live run open on its detail, its log loaded.
fn live_detail() -> Model {
    let mut model = busy();
    key(&mut model, KeyCode::Enter);
    reply(&mut model, Then::Run(RUN.into()), live_manifest());
    reply(
        &mut model,
        Then::RunLog {
            run_id: RUN.into(),
            page: LogPage::Tail,
        },
        json!({ "lines": log_lines(), "startByte": 0, "atStart": true }),
    );
    model
}

#[test]
fn run_detail_log() {
    snapshot("detail_log", &live_detail());
}

#[test]
fn run_detail_events_errors_only() {
    let mut model = live_detail();
    key(&mut model, KeyCode::Char('3'));
    snapshot("detail_events", &model);
    key(&mut model, KeyCode::Char('1'));
    key(&mut model, KeyCode::Char('f'));
    snapshot("detail_errors", &model);
}

#[test]
fn run_detail_asks_before_cancelling_and_prompts_a_rename() {
    let mut model = live_detail();
    key(&mut model, KeyCode::Char('c'));
    snapshot("detail_confirm_cancel", &model);
    key(&mut model, KeyCode::Esc);
    key(&mut model, KeyCode::Char('R'));
    key(&mut model, KeyCode::Left);
    snapshot("detail_rename", &model);
}

#[test]
fn run_detail_one_steps_log_with_a_collapsed_loop() {
    let mut model = live_detail();
    // The cursor sits on the running execute; filter to it, fold the loop.
    key(&mut model, KeyCode::Enter);
    key(&mut model, KeyCode::Up);
    key(&mut model, KeyCode::Char('h'));
    snapshot("detail_filtered", &model);
}

/// The live run with what its agent steps spent: claude's tokens on `plan`
/// and both rounds of `execute`, and copilot's premium requests on `review`.
fn spend_manifest() -> Value {
    let mut manifest = live_manifest();
    let steps = manifest["steps"].as_array_mut().unwrap();
    steps[0]["progress"] = json!({ "turns": 1, "costUsd": 1.2, "inputTokens": 120,
        "cacheReadTokens": 84_210, "cacheWriteTokens": 21_154, "outputTokens": 3_402,
        "modelUsage": {
            "claude-opus-4-5": { "inputTokens": 100, "cacheReadTokens": 84_210, "cacheWriteTokens": 21_154, "outputTokens": 3_300, "costUsd": 1.18 },
            "claude-haiku-4-5": { "inputTokens": 20, "outputTokens": 102, "costUsd": 0.02 },
        } });
    steps[2]["progress"] = json!({ "turns": 6, "costUsd": 0.31, "inputTokens": 40,
        "cacheReadTokens": 52_000, "outputTokens": 1_800 });
    steps[4]["progress"] = json!({ "turns": 3, "costUsd": 0.12, "inputTokens": 12,
        "cacheReadTokens": 9_444, "outputTokens": 640,
        "modelUsage": { "claude-sonnet-4-5": { "inputTokens": 12, "cacheReadTokens": 9_444, "outputTokens": 640, "costUsd": 0.12 } } });
    steps.insert(
        6,
        json!({ "id": "review", "kind": "agent", "runner": "copilot", "status": "done",
            "progress": { "turns": 2, "premiumRequests": 1 } }),
    );
    manifest
}

#[test]
fn run_detail_shows_each_steps_spend_and_the_run_total() {
    let mut model = live_detail();
    reply(&mut model, Then::Run(RUN.into()), spend_manifest());
    snapshot("detail_spend", &model);
    // Enter on the running execute: its log alone.
    key(&mut model, KeyCode::Enter);
    snapshot("detail_spend_filtered", &model);
}

#[test]
fn run_detail_costs() {
    let mut model = live_detail();
    reply(&mut model, Then::Run(RUN.into()), spend_manifest());
    key(&mut model, KeyCode::Char('2'));
    snapshot("detail_costs", &model);
}

#[test]
fn run_detail_costs_without_spend() {
    let mut model = live_detail();
    key(&mut model, KeyCode::Char('2'));
    assert!(render(&model, (80, 24)).contains("No spend reported for this run."));
}

#[test]
fn run_detail_artifacts() {
    let mut model = live_detail();
    key(&mut model, KeyCode::Char('4'));
    snapshot("detail_artifacts", &model);
    key(&mut model, KeyCode::Enter);
    let name = "plan.md".to_string();
    reply(
        &mut model,
        Then::ArtifactStat {
            owner: ArtifactOwner::Detail,
            run_id: RUN.into(),
            name: name.clone(),
        },
        json!({ "size": 300, "mtimeMs": 1.0 }),
    );
    reply(
        &mut model,
        Then::Artifact {
            owner: ArtifactOwner::Detail,
            run_id: RUN.into(),
            name,
        },
        json!({ "size": 300, "mtimeMs": 1.0, "content":
            "# Plan: checkout totals\n\nRound **once**, at the end, with `Math.round`.\n\n## Steps\n\n1. Fix `cartTotal`\n2. Add a test for 0.1 + 0.2\n\n```ts\nexport const cents = (x: number) => Math.round(x * 100) / 100;\n```\n\n> Ask before touching tax.\n" }),
    );
    snapshot("detail_artifact_markdown", &model);
}

#[test]
fn run_detail_diff() {
    let mut model = live_detail();
    key(&mut model, KeyCode::Char('5'));
    reply(
        &mut model,
        Then::Diff(RUN.into()),
        json!({ "files": [
            { "path": "src/cart.ts", "status": "modified", "additions": 2, "deletions": 1, "binary": false,
              "patch": "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -1,3 +1,4 @@\n export function cartTotal(items) {\n-  return items.reduce((s, i) => s + i.price, 0);\n+  const sum = items.reduce((s, i) => s + i.price, 0);\n+  return Math.round(sum * 100) / 100;\n }\n" },
            { "path": "src/cart.test.ts", "status": "added", "additions": 5, "deletions": 0, "binary": false, "patch": "+test" },
            { "path": "logo.png", "status": "modified", "additions": 0, "deletions": 0, "binary": true },
        ] }),
    );
    snapshot("detail_diff", &model);
}

#[test]
fn a_foreign_runs_detail_says_it_is_read_only() {
    let mut model = busy();
    key(&mut model, KeyCode::Down);
    key(&mut model, KeyCode::Enter);
    reply(
        &mut model,
        Then::RunLog {
            run_id: "20261010-095500-c3d4".into(),
            page: LogPage::Tail,
        },
        json!({ "lines": log_lines(), "startByte": 4096, "atStart": false }),
    );
    snapshot("detail_foreign", &model);
}

#[test]
fn a_failed_stages_run_says_where_it_stopped() {
    let mut model = busy();
    let manifest = json!({ "runId": "20261009-170000-e5f6", "workflow": "develop", "status": "failed",
        "startedAt": "2026-10-09T17:00:00.000Z", "endedAt": "2026-10-09T18:02:10.000Z",
        "steps": [
            { "id": "plan", "status": "done" },
            { "id": "build", "kind": "stages", "status": "failed", "total": 3, "attempt": 2, "exhausted": true,
              "currentStage": { "id": "02-api", "title": "Add API routes", "index": 2 },
              "startedStages": { "01-schema": { "title": "Schema", "index": 1, "maxAttempts": 2 },
                                 "02-api": { "title": "Add API routes", "index": 2, "maxAttempts": 2 } } },
            { "id": "implement", "loopId": "build", "iteration": 1, "stage": "01-schema", "status": "done",
              "startedAt": "2026-10-09T17:01:00.000Z", "endedAt": "2026-10-09T17:20:00.000Z", "progress": { "turns": 12, "costUsd": 0.84 } },
            { "id": "accept", "kind": "approval", "loopId": "build", "iteration": 1, "stage": "01-schema", "status": "done" },
            { "id": "implement", "loopId": "build", "iteration": 1, "stage": "02-api", "status": "done" },
            { "id": "accept", "kind": "approval", "loopId": "build", "iteration": 1, "stage": "02-api", "status": "done", "verdict": "fail" },
            { "id": "implement", "loopId": "build", "iteration": 2, "stage": "02-api", "status": "failed" },
        ],
        "artifacts": [] });
    key(&mut model, KeyCode::Down);
    key(&mut model, KeyCode::Down);
    key(&mut model, KeyCode::Enter);
    reply(
        &mut model,
        Then::Run("20261009-170000-e5f6".into()),
        manifest,
    );
    reply(
        &mut model,
        Then::RunLog {
            run_id: "20261009-170000-e5f6".into(),
            page: LogPage::Tail,
        },
        json!({ "lines": [], "startByte": 0, "atStart": true }),
    );
    snapshot("detail_stages_failed", &model);
}

// ------------------------------------------------------------------ new run

fn agent_json(yaml: &str) -> Value {
    let workflow = whiphand_core::schema::parse_workflow(yaml).unwrap();
    whiphand_core::jsval::to_json(&whiphand_core::engine::workflow_js::workflow_to_js(
        &workflow,
    ))
}

fn new_run() -> Model {
    let mut model = busy();
    key(&mut model, KeyCode::Char('n'));
    let feature = agent_json(
        r#"
name: feature
description: Plan with me, build it, review it.
inputs:
  feature: { required: true, prompt: "What are we building?", multiline: true }
  branch: { required: false, default: main, prompt: "Target branch", remember: true }
steps:
  - id: plan
    runner: claude
    mode: interactive
    writes: false
    inputs: [attachments]
    output: plan.md
    prompt: p
  - id: fix
    kind: loop
    until: tests
    max_iterations: 3
    steps:
      - id: tests
        kind: command
        run: npm test
        verdict: true
  - id: lint
    kind: command
    run: npm run lint
    enabled: false
"#,
    );
    let entries = json!([
        { "name": "feature", "path": "/home/dev/shop/.whiphand/workflows/feature.yaml",
          "source": "project", "workflow": feature },
        { "name": "bugfix", "path": "/home/dev/.whiphand/workflows/bugfix.yaml",
          "source": "global", "workflow": agent_json("name: bugfix\ndescription: Reproduce, fix, verify.\nsteps:\n  - id: a\n    kind: command\n    run: 'true'\n") },
        { "name": "old", "path": "/home/dev/shop/.whiphand/workflows/old.yaml",
          "source": "project", "error": "steps: required" },
    ]);
    reply(&mut model, Then::Workflows(1), entries);
    model
}

#[test]
fn new_run_picker() {
    snapshot("new_run_picker", &new_run());
}

#[test]
fn new_run_form() {
    let mut model = new_run();
    key(&mut model, KeyCode::Enter);
    snapshot("new_run_form", &model);
    // Start with the required input empty; then type into it.
    chars(&mut model, "s");
    key(&mut model, KeyCode::Enter);
    chars(&mut model, "Checkout flow");
    key(&mut model, KeyCode::Enter);
    chars(&mut model, "with saved cards");
    snapshot("new_run_editing", &model);
}

// ------------------------------------------------------------------ manual

fn sign_off(model: &mut Model) {
    let request = json!({
        "stepId": "sign-off", "kind": "approval", "title": "Ship it?",
        "instructions": "Review the diff and the findings before this goes any further.\n\n- tests pass\n- **no** new warnings",
        "choices": ["continue", "retry", "abort"],
        "capture": { "kind": "review", "label": "Feedback", "requiredFor": ["retry"], "perFile": true },
        "context": { "artifacts": [{ "id": "review", "path": ".whiphand/runs/20261010-100000-a1b2/review.md" }],
                     "diff": "diff --git a/src/cart.ts b/src/cart.ts\n" },
        "defaultChoice": "continue",
        "stage": { "stagesId": "build", "id": "two", "title": "Checkout", "index": 2, "total": 3, "attempt": 2, "maxAttempts": 3 },
    });
    let params =
        serde_json::from_value(json!({ "jobId": "j1", "runId": RUN, "request": request })).unwrap();
    update(model, Msg::Agent(Notification::ManualRequest(params)));
    reply(
        model,
        Then::ManualDiff("j1".into()),
        json!({ "files": [
            { "path": "src/cart.ts", "status": "modified", "additions": 2, "deletions": 1, "binary": false,
              "patch": "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -10,3 +10,4 @@ export function total(items: Item[]) {\n   let sum = 0;\n-  for (const i of items) sum += i.price;\n+  for (const i of items) sum += i.price * i.qty;\n+  // quantities, not lines\n   return sum;\n" },
            { "path": "src/cart.test.ts", "status": "added", "additions": 12, "deletions": 0, "binary": false },
        ] }),
    );
    model.toast = None;
}

#[test]
fn a_sign_off_over_the_run() {
    let mut model = live_detail();
    sign_off(&mut model);
    snapshot("manual_sign_off", &model);
    // Feedback written, the patch of the first file with a comment on it.
    key(&mut model, KeyCode::Char('i'));
    chars(&mut model, "Quantities need a test.");
    key(&mut model, KeyCode::Esc);
    key(&mut model, KeyCode::Char('j'));
    key(&mut model, KeyCode::Char('j'));
    key(&mut model, KeyCode::Enter);
    chars(&mut model, "Name it lineTotal.");
    snapshot("manual_commenting", &model);
}

#[test]
fn manual_artifact_markdown() {
    let mut model = live_detail();
    sign_off(&mut model);
    key(&mut model, KeyCode::Char('j'));
    key(&mut model, KeyCode::Enter);
    reply(
        &mut model,
        Then::ArtifactStat {
            owner: ArtifactOwner::Manual {
                job_id: "j1".into(),
            },
            run_id: RUN.into(),
            name: "review.md".into(),
        },
        json!({ "size": 120, "mtimeMs": 1.0 }),
    );
    reply(
        &mut model,
        Then::Artifact {
            owner: ArtifactOwner::Manual {
                job_id: "j1".into(),
            },
            run_id: RUN.into(),
            name: "review.md".into(),
        },
        json!({ "content": "# Review\n\nThe cart total now counts **quantities**.\n\n## Findings\n\n- tests pass\n- `total()` is *still* pure\n", "size": 120, "mtimeMs": 1.0 }),
    );
    snapshot("manual_artifact_markdown", &model);
}

// ------------------------------------------------------------- workflows

fn workflows() -> Model {
    let mut model = Model::new("/home/dev/shop".into(), now());
    hello(&mut model);
    reply(&mut model, Then::Runs, json!([]));
    chars(&mut model, "gf");
    let steps = |runner: &str| {
        json!([
            { "id": "plan", "runner": runner, "model": "opus", "mode": "interactive", "writes": false,
              "output": "plan.md", "prompt": "Plan {{ inputs.feature }}" },
            { "id": "fix", "kind": "loop", "until": "tests", "max_iterations": 3, "steps": [
                { "id": "execute", "runner": runner, "mode": "headless", "writes": true,
                  "output": "execute.md", "prompt": "Do it" },
                { "id": "tests", "kind": "command", "run": "npm test", "verdict": true },
            ] },
            { "id": "sign-off", "kind": "approval", "title": "Ship it?", "instructions": "Look first." },
        ])
    };
    reply(
        &mut model,
        Then::WorkflowList("/home/dev/shop".into()),
        json!([
            { "name": "feature", "path": "/home/dev/shop/.whiphand/workflows/feature.yaml", "source": "project",
              "workflow": { "name": "feature", "description": "Plan, build and sign off a feature.",
                "inputs": { "feature": { "required": true, "prompt": "What?" },
                            "branch": { "required": false, "default": "main" } },
                "steps": steps("claude") } },
            { "name": "broken", "path": "/home/dev/shop/.whiphand/workflows/broken.yaml", "source": "project",
              "error": "step 'plan': runner is required" },
            { "name": "feature", "path": "/home/dev/.whiphand/workspaces/shop/workflows/feature.yaml", "source": "workspace",
              "shadowed": true, "workflow": { "name": "feature", "steps": steps("codex") } },
            { "name": "notes", "path": "/home/dev/.whiphand/workspaces/shop/workflows/notes.yaml", "source": "workspace",
              "workflow": { "name": "notes", "steps": steps("claude") } },
            { "name": "feature", "path": "/home/dev/.config/whiphand/workflows/feature.yaml", "source": "global",
              "shadowed": true, "workflow": { "name": "feature", "steps": steps("codex") } },
        ]),
    );
    model
}

#[test]
fn the_workflows_and_a_preview() {
    snapshot("workflows", &workflows());
}

#[test]
fn a_draft_that_did_not_pass() {
    let mut model = workflows();
    key(&mut model, KeyCode::Char('e'));
    update(
        &mut model,
        Msg::Edited(Ok("name: feature\nsteps: []\n".into())),
    );
    reply(
        &mut model,
        Then::WorkflowValidated("/home/dev/shop".into()),
        json!({ "problems": ["a workflow needs at least one step"], "fieldProblems": [
            { "stepId": "plan", "field": "runner", "phrase": "required", "message": "runner is required" },
        ] }),
    );
    snapshot("workflow_problems", &model);
}

// -------------------------------------------------------------- settings

fn settings() -> Model {
    let mut model = Model::new("/home/dev/shop".into(), now());
    hello(&mut model);
    model.log_path = Some("/home/dev/.local/share/whiphand/tui.log".into());
    chars(&mut model, "gs");
    let config = |retained: Value| {
        json!({ "defaults": { "runner": "claude" }, "on_findings": "loop", "loop": { "max_iterations": 3 },
                "artifacts_dir": ".whiphand/runs",
                "runs": { "max_retained": retained, "auto_name": false, "max_attachment_mb": 25 } })
    };
    let global_layer = json!({ "config": { "on_findings": "loop", "runs": { "max_retained": 50 } },
        "path": "/home/dev/.config/whiphand/config.yaml", "exists": true });
    reply(
        &mut model,
        Then::Config(None),
        json!({ "config": config(json!(50)), "global": global_layer }),
    );
    reply(
        &mut model,
        Then::Config(Some("/home/dev/shop".into())),
        json!({ "config": config(json!(20)), "global": global_layer,
            "project": { "config": { "runs": { "max_retained": 20 } },
                         "path": "/home/dev/shop/.whiphand/config.yaml", "exists": true } }),
    );
    reply(
        &mut model,
        Then::Models,
        json!({
            "claude": { "source": "live", "models": [
                { "id": "opus", "label": "Opus", "resolves": "claude-opus-5-5" },
                { "id": "sonnet", "label": "Sonnet" } ] },
            "codex": { "source": "fallback", "note": "codex is not signed in; showing the built-in list",
                       "models": [{ "id": "gpt-5" }] },
            "copilot": { "source": "unavailable", "models": [] },
        }),
    );
    model
}

#[test]
fn every_settings_pane() {
    let mut model = settings();
    snapshot("settings_workspace", &model);
    key(&mut model, KeyCode::Tab);
    snapshot("settings_global", &model);
    key(&mut model, KeyCode::Tab);
    snapshot("settings_tui", &model);
    key(&mut model, KeyCode::Tab);
    snapshot("settings_models", &model);
}

#[test]
fn opening_a_folder_by_its_path() {
    let mut model = Model::without_workspace(now());
    hello(&mut model);
    reply(&mut model, Then::AppState, app_state(json!([])));
    key(&mut model, KeyCode::Char('a'));
    chars(&mut model, "~/src/shop");
    snapshot("workspaces_open_path", &model);
}

#[test]
fn the_help_overlay_scrolled() {
    let mut model = busy();
    key(&mut model, KeyCode::Char('?'));
    for _ in 0..12 {
        key(&mut model, KeyCode::Char('j'));
    }
    snapshot("help_scrolled", &model);
}
