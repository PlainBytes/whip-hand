//! `fallback_model:` reaches claude as `--fallback-model`; copilot and opencode have no
//! such flag, so their steps run without it and report a `fallback-model` degradation.
//! A dry run: nothing is spawned, the spawn events carry the argv.

mod common;

use common::{Plain, big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::runner::{RunOptions, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

const WORKFLOW: &str = r#"
name: fallback
steps:
  - { id: c, kind: agent, runner: claude, mode: headless, writes: true, prompt: p, output: c.md, model: opus, fallback_model: sonnet }
  - { id: k, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: k.md, fallback_model: gpt-5 }
  - { id: o, kind: agent, runner: opencode, mode: headless, writes: true, prompt: p, output: o.md, fallback_model: a/b }
  - { id: n, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: n.md }
"#;

#[test]
fn only_claude_takes_the_fallback_model_and_the_others_report_it() {
    big_stack(|| async {
        let d = repo();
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
        let degraded: Vec<&str> = events
            .lines()
            .filter(|l| {
                l.contains(r#""type":"run:degraded""#)
                    && l.contains(r#""capability":"fallback-model""#)
            })
            .collect();
        assert_eq!(degraded.len(), 2, "{events}");
        assert!(degraded[0].contains(r#""stepId":"k""#), "{}", degraded[0]);
        assert!(
            degraded[0].contains("copilot has no fallback"),
            "{}",
            degraded[0]
        );
        assert!(degraded[1].contains(r#""stepId":"o""#), "{}", degraded[1]);
        assert!(
            degraded[1].contains("opencode has no fallback"),
            "{}",
            degraded[1]
        );
        let spawns: Vec<&str> = events
            .lines()
            .filter(|l| l.contains(r#""type":"step:spawn""#))
            .collect();
        assert_eq!(spawns.len(), 4, "{events}");
        assert!(
            spawns[0].contains(r#""--model","opus","--fallback-model","sonnet""#),
            "{}",
            spawns[0]
        );
        for spawn in &spawns[1..] {
            assert!(!spawn.contains("fallback"), "{spawn}");
        }
    });
}
