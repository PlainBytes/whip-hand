//! A copilot `tools:` allowlist hides MCP tools too, so without a listing of copilot's
//! servers it is left off and reported as a `tools` degradation; the step still runs.
//! `copilot` is a failing `sh` stub and its home is empty, so nothing can be listed.
#![cfg(unix)]

mod common;

use common::{Plain, big_stack, config, repo};
use tokio_util::sync::CancellationToken;
use whiphand_core::engine::runner::{RunOptions, run_workflow};
use whiphand_core::js::Record;
use whiphand_core::schema::parse_workflow;
use whiphand_core::types::Scope;

const WORKFLOW: &str = r#"
name: tools
steps:
  - { id: p, kind: agent, runner: copilot, mode: headless, writes: true, prompt: p, output: p.md, tools: [read] }
"#;

#[test]
fn an_unlisted_copilot_allowlist_is_left_off_and_reported() {
    let bin = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let stub = bin.path().join("copilot");
    std::fs::write(&stub, "#!/bin/sh\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // SAFETY: the only test in this binary, set before anything else runs.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("COPILOT_HOME", home.path());
    }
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
                l.contains(r#""type":"run:degraded""#) && l.contains(r#""capability":"tools""#)
            })
            .collect();
        assert_eq!(degraded.len(), 1, "{events}");
        assert!(degraded[0].contains(r#""stepId":"p""#), "{}", degraded[0]);
        assert!(
            degraded[0].contains("could not be listed"),
            "{}",
            degraded[0]
        );
        let spawn = events
            .lines()
            .find(|l| l.contains(r#""type":"step:spawn""#))
            .unwrap();
        assert!(!spawn.contains("--available-tools"), "{spawn}");
        assert!(spawn.contains("--allow-all-tools"), "{spawn}");
    });
}
