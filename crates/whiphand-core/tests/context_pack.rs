//! A step's context pack reaches its prompt, and `step:start` says how big it is and
//! what it cut. A dry run builds the pack (all but the diff) and records the spawn as a
//! real run would.

mod common;

use common::{Plain, big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::runner::{RunOptions, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

const WORKFLOW: &str = r#"
name: packed
context: { diff: { max_kb: 1 } }
steps:
  - { id: review, kind: agent, runner: claude, mode: headless, writes: false, prompt: Review it., output: review.md, verdict: true }
  - { id: plain, kind: agent, runner: claude, mode: headless, writes: false, prompt: p, output: plain.md, context: none }
"#;

#[test]
fn the_pack_goes_into_the_prompt_and_its_size_into_step_start() {
    big_stack(|| async {
        let d = repo();
        std::fs::write(d.path().join("f"), "changed\n").unwrap();
        let result = run_workflow(
            &RunOptions {
                workflow: parse_workflow(WORKFLOW).unwrap(),
                workdir: d.path().to_string_lossy().into_owned(),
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
                restriction_overrides: None,
            },
            &Plain,
        )
        .await
        .unwrap();
        assert!(result.ok);
        let events =
            std::fs::read_to_string(std::path::Path::new(&result.run_dir).join("events.ndjson"))
                .unwrap();
        let line = |ty: &str, step: &str| -> serde_json::Value {
            let found = events
                .lines()
                .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["event"].clone())
                .find(|e| e["type"] == ty && e["stepId"] == step);
            found.unwrap_or_else(|| panic!("no {ty} for {step}: {events}"))
        };
        let start = line("step:start", "review");
        let pack = &start["contextPack"];
        assert!(pack["bytes"].as_u64().unwrap() > 0, "{start}");
        // A dry run leaves the repository alone: no diff gathered, nothing degraded.
        assert!(pack.get("truncated").is_none(), "{start}");
        assert!(!events.contains("run:degraded"), "{events}");
        let spawn = line("step:spawn", "review");
        let prompt = spawn["spec"]["files"][0]["content"].as_str().unwrap();
        assert!(
            prompt.contains("## Working diff\n\nNot gathered in a dry run"),
            "{prompt}"
        );
        // The prompt ends with what to produce: task, pack, verdict, artifact.
        let at = |needle: &str| {
            prompt
                .find(needle)
                .unwrap_or_else(|| panic!("no {needle:?} in {prompt}"))
        };
        assert!(at("Review it.") < at("## Working diff"), "{prompt}");
        assert!(at("## Working diff") < at("VERDICT: PASS"), "{prompt}");
        assert!(
            prompt.ends_with(&format!(
                "Write your 'review.md' artifact to: .whiphand/runs/{}/review.md",
                start_run_id(&events)
            )),
            "{prompt}"
        );

        let start = line("step:start", "plain");
        assert!(start.get("contextPack").is_none(), "{start}");
        let spawn = line("step:spawn", "plain").to_string();
        assert!(!spawn.contains("## Working diff"), "{spawn}");
    });
}

fn start_run_id(events: &str) -> String {
    let first: serde_json::Value = serde_json::from_str(events.lines().next().unwrap()).unwrap();
    first["event"]["runId"].as_str().unwrap().to_string()
}
