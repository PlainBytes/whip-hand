//! `adapters/common.ts`: the pieces every runner adapter builds its spawns
//! from, so the adapters differ only where their CLIs genuinely do.
//!
//! A spawn spec is the JS object TS builds, `{ argv, cwd, env, interactive,
//! … }` in the order each adapter adds fields, because it is recorded
//! verbatim in `events.ndjson` (see `engine::spec` for the typed view).

use crate::jsval::ObjExt;
use crate::jsval::{JsObject, JsValue};
use crate::node_path;
use crate::obj;
use crate::path_form::{relative_within, to_fwd_abs, to_workspace};
use crate::run_ctx::RunCtx;
use crate::types::AgentStep;

/// `[flag, value]` when the value is set and non-empty, nothing otherwise.
pub fn flag_args(flag: &str, value: Option<&str>) -> Vec<String> {
    match value {
        Some(v) if !v.is_empty() => vec![flag.to_string(), v.to_string()],
        _ => Vec::new(),
    }
}

pub fn strings(items: &[String]) -> JsValue {
    JsValue::Arr(items.iter().map(JsValue::from).collect())
}

/// The run dir (native) when it lies outside the tree the runner starts in, so the
/// runner must be told it may read and write there. A worktree run is the case.
pub fn run_dir_outside(ctx: &RunCtx) -> Option<String> {
    relative_within(&ctx.workdir, &ctx.run_dir)
        .is_none()
        .then(|| ctx.run_dir.clone())
}

/// `--add-dir=<run dir>`, always in the `=` form: the flag is variadic and would
/// swallow the prompt that follows it.
pub fn add_dir_args(ctx: &RunCtx) -> Vec<String> {
    run_dir_outside(ctx)
        .map(|dir| format!("--add-dir={dir}"))
        .into_iter()
        .collect()
}

/// `{ argv, cwd: ctx.workdir, env, interactive }`. The session gets `WHIPHAND_BIN`, the
/// CLI's path, when one was found, so an agent can run `whiphand validate` and the like.
pub fn spawn_spec(ctx: &RunCtx, argv: &[String], interactive: bool, mut env: JsObject) -> JsObject {
    if let Some(bin) = &ctx.whiphand_bin {
        env.set(crate::whiphand_bin::ENV, to_fwd_abs(bin));
    }
    obj! { "argv" => strings(argv), "cwd" => ctx.workdir.as_str(), "env" => env, "interactive" => interactive }
}

/// One entry of a spec's `files`.
pub fn file(path: &str, content: &str) -> JsValue {
    JsValue::Obj(obj! { "path" => path, "content" => content })
}

/// A `files` entry holding credentials (MCP server definitions carry `env` and `headers`):
/// only the launcher sees its content. It is written private to the user, and the recorded
/// and broadcast copy of the spec drops the content (`spec::redact_spawn_event`).
pub fn secret_file(path: &str, content: &str) -> JsValue {
    JsValue::Obj(obj! { "path" => path, "content" => content, "secret" => true })
}

/// The step's session id, or the error naming the step.
pub fn require_session_id(step: &AgentStep, ctx: &RunCtx, missing: &str) -> Result<String, String> {
    match ctx.session_ids.get(&step.id) {
        Some(sid) if !sid.is_empty() => Ok(sid.clone()),
        _ => Err(format!("no session id {missing} for step '{}'", step.id)),
    }
}

/// The one argv sentence that points a runner at a prompt file.
pub fn prompt_pointer(file: &str, ctx: &RunCtx) -> String {
    format!(
        "Read and follow the instructions in {}",
        to_workspace(file, &ctx.workdir)
    )
}

/// LF line endings, so a file core writes has the same bytes on every platform.
pub fn lf(content: &str) -> String {
    content.replace("\r\n", "\n").replace('\r', "\n")
}

/// The step's artifact, where the engine will check for it: nested under its
/// loop and stage frames, so never just `<run dir>/<output>` inside one.
pub fn artifact_of(step: &AgentStep, ctx: &RunCtx) -> String {
    ctx.artifacts
        .get(&step.id)
        .cloned()
        .unwrap_or_else(|| node_path::join(&[&ctx.run_dir, &step.output]))
}

/// The prompt every resume-based harvest sends.
pub fn harvest_prompt(step: &AgentStep, ctx: &RunCtx) -> String {
    let path = to_workspace(&artifact_of(step, ctx), &ctx.workdir);
    format!(
        "Write the final '{}' artifact we agreed on in this conversation to {path}. \
         Write only the artifact content to that file, then reply with just: done",
        step.output
    )
}

#[cfg(test)]
pub(crate) mod test_support {
    use crate::jsval::{JsObject, ObjExt};
    use crate::run_ctx::RunCtx;
    use crate::types::{AgentStep, StepMode};

    /// A context whose tree is `tree` and whose run dir is `<root>/.whiphand/runs/r1`.
    pub fn ctx(root: &std::path::Path, tree: &std::path::Path) -> RunCtx {
        let root = root.to_str().unwrap();
        let mut ctx = RunCtx {
            workspace: root.into(),
            workdir: tree.to_str().unwrap().into(),
            run_id: "r1".into(),
            run_dir: format!("{root}/.whiphand/runs/r1"),
            run_slug: "r1".into(),
            ..RunCtx::default()
        };
        ctx.session_ids.insert("s".into(), "sid-1".into());
        ctx
    }

    pub fn step(runner: &str, mode: StepMode) -> AgentStep {
        AgentStep {
            id: "s".into(),
            inputs: None,
            verdict: None,
            enabled: None,
            actor: None,
            runner: Some(runner.into()),
            model: None,
            fallback_model: None,
            mode,
            writes: true,
            prompt: "p".into(),
            output: "out.md".into(),
            allow_paths: None,
            allow_commits: None,
            effort: None,
            harvest_timeout_ms: None,
            timeout_ms: None,
            max_budget_usd: None,
            mcp: None,
            plugins: None,
            context: None,
            tools: None,
        }
    }

    pub fn argv(spec: &JsObject) -> Vec<String> {
        spec.prop("argv")
            .as_arr()
            .unwrap()
            .iter()
            .map(|v| v.to_js_string())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::ctx;
    use super::*;

    #[test]
    fn the_run_dir_is_outside_only_when_the_tree_does_not_hold_it() {
        let root = tempfile::tempdir().unwrap();
        let inside = ctx(root.path(), root.path());
        assert_eq!(run_dir_outside(&inside), None);
        assert!(add_dir_args(&inside).is_empty());

        let tree = root.path().join(".whiphand/worktrees/r1");
        let outside = ctx(root.path(), &tree);
        assert_eq!(run_dir_outside(&outside), Some(outside.run_dir.clone()));
        assert_eq!(
            add_dir_args(&outside),
            vec![format!("--add-dir={}", outside.run_dir)]
        );
    }

    #[test]
    fn an_agent_session_gets_whiphand_bin_when_the_cli_was_found() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        let argv = vec!["claude".to_string()];
        for interactive in [true, false] {
            let spec = spawn_spec(&c, &argv, interactive, JsObject::new());
            assert!(spec.prop("env").get("WHIPHAND_BIN").is_undefined());
        }
        let bin = if cfg!(windows) {
            r"C:\w\whiphand.exe"
        } else {
            "/w/whiphand"
        };
        c.whiphand_bin = Some(bin.into());
        for interactive in [true, false] {
            let spec = spawn_spec(&c, &argv, interactive, obj! { "OTHER" => "y" });
            let env = spec.prop("env");
            assert_eq!(env.get("WHIPHAND_BIN").to_js_string(), to_fwd_abs(bin));
            assert_eq!(env.get("OTHER").to_js_string(), "y");
        }
    }

    #[test]
    fn a_nested_steps_harvest_names_its_framed_artifact() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        let step = super::test_support::step("claude", crate::types::StepMode::Interactive);
        assert!(harvest_prompt(&step, &c).contains(" .whiphand/runs/r1/out.md."));
        let nested = format!("{}/fix/iter-2/out.md", c.run_dir);
        c.artifacts.insert("s".into(), nested);
        let prompt = harvest_prompt(&step, &c);
        assert!(
            prompt.contains(" .whiphand/runs/r1/fix/iter-2/out.md."),
            "{prompt}"
        );
    }
}
