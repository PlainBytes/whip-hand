//! `tools:` reaches every runner's spawn, and a step without it spawns as before. A dry
//! run records exactly what a real one spawns, through the same path.

mod common;

use common::{Plain, big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::runner::{RunOptions, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

async fn events_of(workflow: &str) -> String {
    let d = repo();
    let result = run_workflow(
        &RunOptions {
            workflow: parse_workflow(workflow).unwrap(),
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
    std::fs::read_to_string(std::path::Path::new(&result.run_dir).join("events.ndjson")).unwrap()
}

fn spawns(events: &str) -> Vec<&str> {
    events
        .lines()
        .filter(|l| l.contains(r#""type":"step:spawn""#))
        .collect()
}

fn tools_degraded(events: &str) -> bool {
    events
        .lines()
        .any(|l| l.contains(r#""type":"run:degraded""#) && l.contains(r#""capability":"tools""#))
}

#[test]
fn every_runner_spawns_with_the_steps_tools() {
    big_stack(|| async {
        let events = events_of(
            r#"
name: tools
mcp:
  allow: [docs]
  servers:
    docs: { command: docs-mcp }
steps:
  - { id: c, kind: agent, runner: claude, mode: headless, writes: false, prompt: p, output: c.md, tools: [read, search] }
  - { id: p, kind: agent, runner: copilot, mode: headless, writes: false, prompt: p, output: p.md, tools: [read, search] }
  - { id: o, kind: agent, runner: opencode, mode: headless, writes: false, prompt: p, output: o.md, tools: [read, search] }
  - { id: n, kind: agent, runner: claude, mode: headless, writes: false, prompt: p, output: n.md }
"#,
        )
        .await;
        let s = spawns(&events);
        assert_eq!(s.len(), 4, "{events}");
        assert!(
            s[0].contains(r#""--tools=Read,Grep,Glob,Write""#),
            "{}",
            s[0]
        );
        assert!(
            s[0].contains("--exclude-dynamic-system-prompt-sections"),
            "{}",
            s[0]
        );
        assert!(
            s[1].contains(r#""--available-tools=view,grep,rg,glob,edit,create,apply_patch,docs""#),
            "{}",
            s[1]
        );
        assert!(
            s[2].contains(r#"\"action\":\"shell\",\"resource\":\"*\",\"effect\":\"deny\""#),
            "{}",
            s[2]
        );
        assert!(
            !s[3].contains("--tools") && !s[3].contains("--exclude-dynamic"),
            "{}",
            s[3]
        );
        assert!(!tools_degraded(&events), "{events}");
    });
}
