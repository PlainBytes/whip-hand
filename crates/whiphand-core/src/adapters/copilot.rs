//! The copilot adapter (`adapters/copilot.ts`).

use crate::adapters::common::{
    add_dir_args, artifact_of, file, flag_args, harvest_prompt, lf, prompt_pointer,
    require_session_id, secret_file, spawn_spec,
};
use crate::engine::guidance::interactive_guidance;
use crate::engine::step_files::{
    AWAIT_STATE, COPILOT_MCP_CONFIG, END_MARKER, HARVEST_PROMPT, PROMPT, copilot_plugin_path,
    step_file_path,
};
use crate::jsval::{self, JsObject, JsValue, ObjExt};
use crate::node_path;
use crate::obj;
use crate::path_form::{sh_quote, to_fwd_abs};
use crate::run_ctx::RunCtx;
use crate::store::markers::SUGGEST_PROMPT_NAME;
use crate::template::agent_prompt;
use crate::types::{AgentStep, BuiltinTool, StepMode};

/// `/exit` quits copilot cleanly.
pub const COPILOT_QUIT_SEQUENCE: &str = "/exit\r";

fn model_args(step: &AgentStep) -> Vec<String> {
    flag_args("--model", step.model.as_deref())
}

/// `--reasoning-effort`, the documented spelling; `--effort` is an undocumented alias.
fn effort_args(step: &AgentStep) -> Vec<String> {
    flag_args("--reasoning-effort", step.effort.map(|e| e.as_str()))
}

fn session_id(step: &AgentStep, ctx: &RunCtx) -> Result<String, String> {
    require_session_id(step, ctx, "minted")
}

/// Copilot's built-in tools by `tools:` name, in the order `--available-tools` lists
/// them. Which of them a session has depends on its model and OS (`edit` and `create`, or
/// `apply_patch`; `grep` or `rg`; `bash` or `powershell`), so every variant is named:
/// copilot only notes a name it does not know (a 1.0.121 session that had no
/// `write_bash` or `write_powershell`, which send input to a running shell, said so).
const COPILOT_TOOLS: [(&str, BuiltinTool); 22] = [
    ("view", BuiltinTool::Read),
    ("grep", BuiltinTool::Search),
    ("rg", BuiltinTool::Search),
    ("glob", BuiltinTool::Search),
    ("bash", BuiltinTool::Shell),
    ("read_bash", BuiltinTool::Shell),
    ("write_bash", BuiltinTool::Shell),
    ("stop_bash", BuiltinTool::Shell),
    ("list_bash", BuiltinTool::Shell),
    ("powershell", BuiltinTool::Shell),
    ("read_powershell", BuiltinTool::Shell),
    ("write_powershell", BuiltinTool::Shell),
    ("stop_powershell", BuiltinTool::Shell),
    ("list_powershell", BuiltinTool::Shell),
    ("edit", BuiltinTool::Edit),
    ("create", BuiltinTool::Edit),
    ("apply_patch", BuiltinTool::Edit),
    ("web_fetch", BuiltinTool::Web),
    ("task", BuiltinTool::Task),
    ("read_agent", BuiltinTool::Task),
    ("list_agents", BuiltinTool::Task),
    ("write_agent", BuiltinTool::Task),
];

/// `--available-tools=<list>` for a step with `tools:`; nothing otherwise, so its argv is
/// unchanged. The file-writing tools are always on it, because every step writes its
/// artifact with them (a read-only step only there, see `--allow-tool=write(...)`). An
/// interactive session and its harvest also keep the shell, since the session ends by
/// touching its marker, and `ask_user`. The list hides every tool it does not name, MCP
/// tools included, so it names the servers the step may use (`copilot_tool_servers`).
/// When those could not be listed the allowlist is left off, reported as a `tools`
/// degradation.
fn tools_args(step: &AgentStep, ctx: &RunCtx) -> Vec<String> {
    let Some(tools) = &step.tools else {
        return Vec::new();
    };
    let applied = ctx.applied.get(&step.id);
    if applied.is_some_and(|a| a.tools_unenforced.is_some()) {
        return Vec::new();
    }
    let interactive = step.mode == StepMode::Interactive;
    let mut names: Vec<&str> = COPILOT_TOOLS
        .iter()
        .filter(|(_, family)| {
            tools.contains(family)
                || *family == BuiltinTool::Edit
                || (interactive && *family == BuiltinTool::Shell)
        })
        .map(|(name, _)| *name)
        .collect();
    if interactive {
        names.push("ask_user");
    }
    names.extend(
        applied
            .into_iter()
            .flat_map(|a| &a.copilot_tool_servers)
            .map(String::as_str),
    );
    vec![format!("--available-tools={}", names.join(","))]
}

fn prompt_of(step: &AgentStep, ctx: &RunCtx) -> Result<String, String> {
    agent_prompt(step, ctx).map_err(|e| e.0)
}

/// A single-quoted PowerShell string.
fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// One hook entry: copilot runs `bash` on POSIX and `powershell` on Windows.
/// Every command swallows its own failure and exits 0, because a failing
/// hook must never block the agent or deny a tool.
fn hook(bash: String, powershell: String) -> JsValue {
    JsValue::Arr(vec![JsValue::Obj(obj! {
        "type" => "command", "bash" => bash, "powershell" => powershell, "timeoutSec" => 5_i64,
    })])
}

/// The plugin `--plugin-dir` mounts for one session: hooks that keep the
/// step's await-state file in the body `parse_await_state` reads, as
/// claude's hooks do. `agentStop` is the end of the agent's turn;
/// `notification` carries `notification_type: permission_prompt` when a
/// tool waits for approval and `elicitation_dialog` when `ask_user` asks
/// the human something (`permissionRequest` is not used: it also fires for
/// tools a flag pre-approves). A submitted prompt or a tool that ran means
/// the human answered.
fn await_hooks(await_path: &str) -> Result<JsObject, String> {
    let sh = sh_quote(&to_fwd_abs(await_path))?;
    let ps = ps_quote(await_path);
    let turn = r#"{"r":"turn"}"#;
    // No `"` in a PowerShell command: Windows PowerShell drops embedded
    // double quotes from a native argument, leaving `{r:turn}`.
    let ps_turn = "'{_r_:_turn_}'.Replace('_', [char]34)";
    let clear = || {
        hook(
            format!("rm -f {sh} >/dev/null 2>&1; exit 0"),
            format!("try {{ [IO.File]::Delete({ps}) }} catch {{}}; exit 0"),
        )
    };
    Ok(obj! {
        "version" => 1_i64,
        "hooks" => obj! {
            "agentStop" => hook(
                format!("printf '{turn}' > {sh} 2>/dev/null; exit 0"),
                format!("try {{ [IO.File]::WriteAllText({ps}, {ps_turn}) }} catch {{}}; exit 0"),
            ),
            "notification" => hook(
                format!("cat > {sh} 2>/dev/null; exit 0"),
                format!("try {{ [IO.File]::WriteAllText({ps}, [Console]::In.ReadToEnd()) }} catch {{}}; exit 0"),
            ),
            "userPromptSubmitted" => clear(),
            "postToolUse" => clear(),
        },
    })
}

/// A workflow-defined server in copilot's `mcpServers` shape: `local` or `http`/`sse`,
/// with every tool of the server on.
fn copilot_server(def: &serde_json::Value) -> serde_json::Value {
    let mut o = def.as_object().cloned().unwrap_or_default();
    if o.contains_key("command") {
        o.insert("type".into(), "local".into());
        o.entry("args").or_insert_with(|| serde_json::json!([]));
    }
    o.insert("tools".into(), serde_json::json!(["*"]));
    serde_json::Value::Object(o)
}

/// The MCP flags of a step with an MCP restriction, and the config file when the workflow
/// defines servers it allows; nothing for an unrestricted step, so its argv is unchanged.
/// The `=` forms keep the flags from swallowing the argument after them.
fn mcp_args(step: &AgentStep, ctx: &RunCtx) -> Result<(Vec<String>, Option<JsValue>), String> {
    let Some(mcp) = ctx
        .applied
        .get(&step.id)
        .and_then(|a| a.copilot_mcp.as_ref())
    else {
        return Ok((Vec::new(), None));
    };
    let mut flags = Vec::new();
    let mut entry = None;
    if !mcp.servers.is_empty() {
        let path = step_file_path(&ctx.run_dir, &step.id, COPILOT_MCP_CONFIG)?;
        let map: serde_json::Map<String, serde_json::Value> = mcp
            .servers
            .iter()
            .map(|(n, d)| (n.clone(), copilot_server(d)))
            .collect();
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": map }))
                .map_err(|e| e.to_string())?
        );
        flags.push(format!("--additional-mcp-config=@{}", to_fwd_abs(&path)));
        entry = Some(secret_file(&path, &text));
    }
    if mcp.disable_builtins {
        flags.push("--disable-builtin-mcps".to_string());
    }
    flags.extend(
        mcp.disable
            .iter()
            .map(|n| format!("--disable-mcp-server={n}")),
    );
    Ok((flags, entry))
}

fn json_text(value: JsObject) -> String {
    format!(
        "{}\n",
        jsval::stringify(&value.into(), Some(2)).unwrap_or_default()
    )
}

pub fn interactive(step: &AgentStep, ctx: &RunCtx) -> Result<JsObject, String> {
    let marker = step_file_path(&ctx.run_dir, &step.id, END_MARKER)?;
    let await_path = step_file_path(&ctx.run_dir, &step.id, AWAIT_STATE)?;
    let plugin = copilot_plugin_path(&ctx.run_dir, &step.id);
    let session_args = if ctx.is_resumed(&step.id) {
        vec![format!("--resume={}", session_id(step, ctx)?)]
    } else {
        vec!["--session-id".to_string(), session_id(step, ctx)?]
    };
    let prompt = step_file_path(&ctx.run_dir, &step.id, PROMPT)?;
    let mut argv = vec![
        "copilot".to_string(),
        "-i".into(),
        prompt_pointer(&prompt, ctx),
    ];
    argv.extend(session_args);
    argv.extend(model_args(step));
    argv.extend(effort_args(step));
    argv.extend(add_dir_args(ctx));
    if !step.writes {
        argv.push("--deny-tool=write".into());
    }
    argv.push("--allow-tool=shell(touch)".into());
    argv.push(format!("--plugin-dir={plugin}"));
    argv.extend(tools_args(step, ctx));
    let (mcp_flags, mcp_file) = mcp_args(step, ctx)?;
    argv.extend(mcp_flags);
    let guidance = interactive_guidance(step, ctx)?;
    let content = lf(&format!("{guidance}\n\n---\n\n{}", prompt_of(step, ctx)?));
    let manifest = obj! {
        "name" => "whiphand-await",
        "description" => "Tells whiphand when this session is waiting for you.",
        "version" => "1.0.0",
    };
    let mut spec = spawn_spec(ctx, &argv, true, JsObject::new());
    let mut files = vec![
        file(&prompt, &content),
        file(
            &node_path::join(&[&plugin, ".plugin", "plugin.json"]),
            &json_text(manifest),
        ),
        file(
            &node_path::join(&[&plugin, "hooks", "hooks.json"]),
            &json_text(await_hooks(&await_path)?),
        ),
    ];
    files.extend(mcp_file);
    spec.set("files", files);
    spec.set(
        "endSession",
        obj! { "markerPath" => marker.as_str(), "quitSequence" => COPILOT_QUIT_SEQUENCE },
    );
    spec.set("awaitState", obj! { "statePath" => await_path.as_str() });
    Ok(spec)
}

pub fn headless(step: &AgentStep, ctx: &RunCtx) -> Result<JsObject, String> {
    let artifact = artifact_of(step, ctx);
    let prompt = step_file_path(&ctx.run_dir, &step.id, PROMPT)?;
    let mut argv = vec![
        "copilot".to_string(),
        "-p".into(),
        prompt_pointer(&prompt, ctx),
    ];
    argv.extend(model_args(step));
    argv.extend(effort_args(step));
    argv.extend(add_dir_args(ctx));
    if step.writes {
        argv.push("--allow-all-tools".into());
    } else {
        argv.extend([
            "--allow-tool=shell".to_string(),
            "--allow-tool=url".into(),
            format!("--allow-tool=write({artifact})"),
        ]);
        // `-p` refuses any tool no rule approves, which would leave an allowed server
        // unusable; a write step's `--allow-all-tools` already covers them.
        argv.extend(
            ctx.applied
                .get(&step.id)
                .and_then(|a| a.copilot_mcp.as_ref())
                .into_iter()
                .flat_map(|m| &m.allow)
                .map(|n| format!("--allow-tool={n}")),
        );
    }
    argv.extend(
        [
            "--no-ask-user",
            "--output-format",
            "json",
            "--stream",
            "on",
            "--no-color",
        ]
        .map(String::from),
    );
    argv.extend(tools_args(step, ctx));
    let (mcp_flags, mcp_file) = mcp_args(step, ctx)?;
    argv.extend(mcp_flags);
    let text = lf(&prompt_of(step, ctx)?);
    let mut spec = spawn_spec(ctx, &argv, false, JsObject::new());
    let mut files = vec![file(&prompt, &text)];
    files.extend(mcp_file);
    spec.set("files", files);
    spec.set("progress", obj! { "format" => "copilot-jsonl" });
    Ok(spec)
}

/// The prompt goes in on stdin rather than as a file pointer: copilot narrates
/// reading a file ("Reading prompt.txt…") on stdout, which the capture would
/// take as the name. With no tools there is nothing else to narrate, and `-s`
/// leaves only the reply.
pub fn suggest_name(prompt: &str, ctx: &RunCtx, capture_path: &str) -> JsObject {
    let path = node_path::join(&[&ctx.run_dir, SUGGEST_PROMPT_NAME]);
    let argv: Vec<String> = [
        "copilot",
        "-s",
        "--model",
        "gpt-5-mini",
        "--available-tools=",
        "--no-ask-user",
        "--no-color",
    ]
    .map(String::from)
    .to_vec();
    let mut spec = spawn_spec(ctx, &argv, false, JsObject::new());
    spec.set("files", vec![file(&path, &lf(prompt))]);
    spec.set("stdinFile", path.as_str());
    spec.set(
        "capture",
        obj! { "path" => capture_path, "streams" => "stdout" },
    );
    spec
}

pub fn harvest(step: &AgentStep, ctx: &RunCtx) -> Result<JsObject, String> {
    let path = step_file_path(&ctx.run_dir, &step.id, HARVEST_PROMPT)?;
    let mut argv = vec![
        "copilot".to_string(),
        "-p".into(),
        prompt_pointer(&path, ctx),
        format!("--resume={}", session_id(step, ctx)?),
    ];
    // No `--model`: the resumed session keeps the model it ran with, which is
    // copilot's own fallback when the step's model was unavailable. Passing
    // that model again would fail the harvest outright.
    argv.extend(add_dir_args(ctx));
    argv.extend(
        [
            "--allow-all-tools",
            "--no-ask-user",
            "--output-format",
            "json",
            "--stream",
            "on",
            "--no-color",
        ]
        .map(String::from),
    );
    argv.extend(tools_args(step, ctx));
    let (mcp_flags, mcp_file) = mcp_args(step, ctx)?;
    argv.extend(mcp_flags);
    let mut spec = spawn_spec(ctx, &argv, false, JsObject::new());
    let mut files = vec![file(&path, &lf(&harvest_prompt(step, ctx)))];
    files.extend(mcp_file);
    spec.set("files", files);
    spec.set("progress", obj! { "format" => "copilot-jsonl" });
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::common::test_support::{argv, ctx, step};
    use crate::types::StepMode;

    fn builds(ctx: &RunCtx) -> Vec<Vec<String>> {
        let i_step = step("copilot", StepMode::Interactive);
        let h_step = step("copilot", StepMode::Headless);
        vec![
            argv(&interactive(&i_step, ctx).unwrap()),
            argv(&headless(&h_step, ctx).unwrap()),
            argv(&harvest(&h_step, ctx).unwrap()),
        ]
    }

    #[test]
    fn add_dir_is_present_only_when_the_run_dir_is_outside_the_tree() {
        let root = tempfile::tempdir().unwrap();
        let inside = ctx(root.path(), root.path());
        for argv in builds(&inside) {
            assert!(!argv.iter().any(|a| a.starts_with("--add-dir")), "{argv:?}");
        }
        let tree = root.path().join(".whiphand/worktrees/r1");
        let outside = ctx(root.path(), &tree);
        let want = format!("--add-dir={}", outside.run_dir);
        for argv in builds(&outside) {
            assert_eq!(argv.iter().filter(|a| **a == want).count(), 1, "{argv:?}");
            assert!(!argv.iter().any(|a| a == "--add-dir"), "{argv:?}");
        }
    }

    fn files_of(spec: &JsObject) -> Vec<(String, String)> {
        spec.prop("files")
            .as_arr()
            .unwrap()
            .iter()
            .map(|f| {
                let f = f.as_obj().unwrap();
                (
                    f.str_prop("path").unwrap().to_string(),
                    f.str_prop("content").unwrap().to_string(),
                )
            })
            .collect()
    }

    fn hooks_file(spec: &JsObject) -> JsObject {
        let (_, text) = files_of(spec)
            .into_iter()
            .find(|(p, _)| p.ends_with("hooks.json"))
            .unwrap();
        jsval::parse(&text).unwrap().as_obj().unwrap().clone()
    }

    #[test]
    fn effort_uses_the_documented_flag() {
        let root = tempfile::tempdir().unwrap();
        let ctx = ctx(root.path(), root.path());
        let mut s = step("copilot", StepMode::Headless);
        s.effort = Some(crate::types::EffortLevel::High);
        let argv = argv(&headless(&s, &ctx).unwrap());
        let at = argv.iter().position(|a| a == "--reasoning-effort").unwrap();
        assert_eq!(argv[at + 1], "high");
        assert!(!argv.iter().any(|a| a == "--effort"), "{argv:?}");
    }

    #[test]
    fn harvest_keeps_the_sessions_own_model() {
        let root = tempfile::tempdir().unwrap();
        let ctx = ctx(root.path(), root.path());
        let mut s = step("copilot", StepMode::Interactive);
        s.model = Some("gpt-5.6-sol".into());
        assert!(argv(&interactive(&s, &ctx).unwrap()).contains(&"gpt-5.6-sol".to_string()));
        let harvest = argv(&harvest(&s, &ctx).unwrap());
        assert!(!harvest.iter().any(|a| a == "--model"), "{harvest:?}");
        assert!(
            harvest.contains(&"--resume=sid-1".to_string()),
            "{harvest:?}"
        );
    }

    #[test]
    fn non_interactive_spawns_never_ask_the_user() {
        let root = tempfile::tempdir().unwrap();
        let ctx = ctx(root.path(), root.path());
        let h = step("copilot", StepMode::Headless);
        for argv in [
            argv(&headless(&h, &ctx).unwrap()),
            argv(&harvest(&h, &ctx).unwrap()),
            argv(&suggest_name("p", &ctx, "/tmp/cap")),
        ] {
            assert!(argv.contains(&"--no-ask-user".to_string()), "{argv:?}");
        }
    }

    #[test]
    fn suggest_name_reads_its_prompt_from_stdin_with_no_tools() {
        let root = tempfile::tempdir().unwrap();
        let ctx = ctx(root.path(), root.path());
        let spec = suggest_name("name it", &ctx, "/tmp/cap");
        let argv = argv(&spec);
        assert!(!argv.iter().any(|a| a == "-p"), "{argv:?}");
        assert!(argv.contains(&"-s".to_string()), "{argv:?}");
        assert!(argv.contains(&"--available-tools=".to_string()), "{argv:?}");
        let (path, content) = files_of(&spec).remove(0);
        assert_eq!(spec.str_prop("stdinFile"), Some(path.as_str()));
        assert_eq!(content, "name it");
    }

    #[test]
    fn interactive_mounts_the_await_hooks_plugin() {
        let root = tempfile::tempdir().unwrap();
        let ctx = ctx(root.path(), root.path());
        let spec = interactive(&step("copilot", StepMode::Interactive), &ctx).unwrap();
        let plugin = copilot_plugin_path(&ctx.run_dir, "s");
        let argv = argv(&spec);
        assert_eq!(
            argv.iter()
                .filter(|a| **a == format!("--plugin-dir={plugin}"))
                .count(),
            1,
            "{argv:?}"
        );
        let await_path = step_file_path(&ctx.run_dir, "s", AWAIT_STATE).unwrap();
        assert_eq!(
            spec.prop("awaitState")
                .as_obj()
                .unwrap()
                .str_prop("statePath"),
            Some(await_path.as_str())
        );
        let paths: Vec<String> = files_of(&spec).into_iter().map(|(p, _)| p).collect();
        assert!(paths.contains(&node_path::join(&[&plugin, ".plugin", "plugin.json"])));
        assert!(paths.contains(&node_path::join(&[&plugin, "hooks", "hooks.json"])));
        let hooks = hooks_file(&spec);
        let events = hooks.prop("hooks").as_obj().unwrap();
        let mut names: Vec<&str> = events.keys().collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "agentStop",
                "notification",
                "postToolUse",
                "userPromptSubmitted"
            ]
        );
        for (_, entries) in events.iter() {
            let entry = entries.as_arr().unwrap()[0].as_obj().unwrap();
            assert!(entry.str_prop("bash").unwrap().ends_with("; exit 0"));
            let ps = entry.str_prop("powershell").unwrap();
            assert!(ps.ends_with("; exit 0"));
            assert!(!ps.contains('"'), "{ps}");
        }
    }

    #[test]
    fn powershell_hooks_quote_the_native_path() {
        assert_eq!(ps_quote(r"C:\runs\it's"), r"'C:\runs\it''s'");
    }

    /// The hooks, run as copilot runs them on POSIX, leave bodies that
    /// `parse_await_state` reads as the states the frontend reports.
    #[cfg(unix)]
    #[test]
    fn bash_hooks_write_the_await_states() {
        use crate::engine::step_files::{AwaitReason, parse_await_state};
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let mut ctx = ctx(root.path(), root.path());
        ctx.run_dir = root.path().join("run dir's").to_str().unwrap().into();
        std::fs::create_dir_all(&ctx.run_dir).unwrap();
        let spec = interactive(&step("copilot", StepMode::Interactive), &ctx).unwrap();
        let hooks = hooks_file(&spec);
        let events = hooks.prop("hooks").as_obj().unwrap();
        let await_path = step_file_path(&ctx.run_dir, "s", AWAIT_STATE).unwrap();
        let run = |event: &str, stdin: &str| {
            let cmd = events.get(event).unwrap().as_arr().unwrap()[0]
                .as_obj()
                .unwrap()
                .str_prop("bash")
                .unwrap()
                .to_string();
            let mut child = std::process::Command::new("bash")
                .args(["-c", &cmd])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            // A hook that never reads its stdin may exit before the write.
            match child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
                other => other.unwrap(),
            }
            assert!(child.wait().unwrap().success(), "{event}");
        };
        let state = || {
            std::fs::read_to_string(&await_path)
                .ok()
                .and_then(|t| parse_await_state(&t))
        };
        run("agentStop", "{}");
        assert_eq!(state(), Some(AwaitReason::Turn));
        run("userPromptSubmitted", "{}");
        assert!(!std::path::Path::new(&await_path).exists());
        run(
            "notification",
            r#"{"title":"Permission needed","notification_type":"permission_prompt"}"#,
        );
        assert_eq!(state(), Some(AwaitReason::Permission));
        run("postToolUse", "{}");
        assert!(!std::path::Path::new(&await_path).exists());
        run("postToolUse", "{}");
        run(
            "notification",
            r#"{"title":"Question","notification_type":"elicitation_dialog"}"#,
        );
        assert_eq!(state(), Some(AwaitReason::Turn));
    }

    // ---- restrictions ----

    use crate::engine::restrictions::{AppliedRestrictions, CopilotMcp};
    use serde_json::json;

    fn restrict(ctx: &mut RunCtx, m: CopilotMcp) {
        ctx.applied.insert(
            "s".into(),
            AppliedRestrictions {
                copilot_mcp: Some(m),
                ..Default::default()
            },
        );
    }

    #[test]
    fn unrestricted_steps_carry_no_mcp_flags_or_files() {
        let root = tempfile::tempdir().unwrap();
        let c = ctx(root.path(), root.path());
        for argv in builds(&c) {
            assert!(!argv.iter().any(|a| a.contains("mcp")), "{argv:?}");
        }
        let h = headless(&step("copilot", StepMode::Headless), &c).unwrap();
        assert_eq!(files_of(&h).len(), 1);
    }

    #[test]
    fn allow_with_a_workflow_server_writes_the_config_and_disable_flags_on_every_spawn() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        restrict(
            &mut c,
            CopilotMcp {
                servers: vec![("docs".into(), json!({ "command": "docs-mcp" }))],
                disable: vec!["b".into()],
                disable_builtins: true,
                allow: vec!["docs".into()],
            },
        );
        let path = to_fwd_abs(&step_file_path(&c.run_dir, "s", COPILOT_MCP_CONFIG).unwrap());
        for (spec, last_is_prompt) in [
            (
                interactive(&step("copilot", StepMode::Interactive), &c).unwrap(),
                false,
            ),
            (
                headless(&step("copilot", StepMode::Headless), &c).unwrap(),
                false,
            ),
            (
                harvest(&step("copilot", StepMode::Headless), &c).unwrap(),
                false,
            ),
        ] {
            let _ = last_is_prompt;
            let a = argv(&spec);
            assert!(a.contains(&"--disable-mcp-server=b".to_string()), "{a:?}");
            assert!(a.contains(&"--disable-builtin-mcps".to_string()), "{a:?}");
            assert!(
                a.contains(&format!("--additional-mcp-config=@{path}")),
                "{a:?}"
            );
            assert!(!a.iter().any(|x| x == "--disable-mcp-server"), "{a:?}");
            let (_, body) = files_of(&spec)
                .into_iter()
                .find(|(p, _)| p.ends_with("copilot-mcp.json"))
                .expect("config in spec files");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            let names: Vec<&String> = v["mcpServers"].as_object().unwrap().keys().collect();
            assert_eq!(names, ["docs"]);
            assert_eq!(v["mcpServers"]["docs"]["type"], "local");
            assert_eq!(v["mcpServers"]["docs"]["tools"], json!(["*"]));
        }
    }

    /// `-p` can't ask, so a read-only step refuses every tool no rule approves. Allowed
    /// servers are approved there by name; elsewhere a person can approve, or a write
    /// step's `--allow-all-tools` already covers them.
    #[test]
    fn a_read_only_headless_step_pre_approves_exactly_its_allowed_servers() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        restrict(
            &mut c,
            CopilotMcp {
                servers: vec![("docs".into(), json!({ "command": "docs-mcp" }))],
                disable: vec!["b".into()],
                allow: vec!["docs".into(), "github-mcp-server".into()],
                ..Default::default()
            },
        );
        let approvals = |a: &[String]| -> Vec<String> {
            a.iter()
                .filter(|x| {
                    ["docs", "github-mcp-server", "b"]
                        .iter()
                        .any(|n| x.as_str() == format!("--allow-tool={n}"))
                })
                .cloned()
                .collect()
        };
        let mut read_only = step("copilot", StepMode::Headless);
        read_only.writes = false;
        assert_eq!(
            approvals(&argv(&headless(&read_only, &c).unwrap())),
            ["--allow-tool=docs", "--allow-tool=github-mcp-server"]
        );
        for a in builds(&c) {
            assert!(approvals(&a).is_empty(), "{a:?}");
        }
        let mut i_step = step("copilot", StepMode::Interactive);
        i_step.writes = false;
        assert!(approvals(&argv(&interactive(&i_step, &c).unwrap())).is_empty());
    }

    #[test]
    fn deny_adds_only_the_disable_flag() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        restrict(
            &mut c,
            CopilotMcp {
                disable: vec!["a".into()],
                ..Default::default()
            },
        );
        let base = builds(&ctx(root.path(), root.path()));
        for (with, without) in builds(&c).iter().zip(&base) {
            let extra: Vec<&String> = with.iter().filter(|x| !without.contains(x)).collect();
            assert_eq!(extra, ["--disable-mcp-server=a"]);
        }
        let h = headless(&step("copilot", StepMode::Headless), &c).unwrap();
        assert_eq!(files_of(&h).len(), 1);
    }

    #[test]
    fn remote_workflow_servers_keep_their_type() {
        let v = copilot_server(&json!({ "type": "http", "url": "https://x" }));
        assert_eq!(v["type"], "http");
        assert_eq!(v["tools"], json!(["*"]));
    }

    // ---- tools ----

    use crate::types::BuiltinTool;

    fn with_tools(mode: StepMode, writes: bool, tools: &[BuiltinTool]) -> AgentStep {
        let mut s = step("copilot", mode);
        s.writes = writes;
        s.tools = Some(tools.to_vec());
        s
    }

    fn available(argv: &[String]) -> Option<&str> {
        argv.iter()
            .find_map(|a| a.strip_prefix("--available-tools="))
    }

    const WRITE: &str = "edit,create,apply_patch";
    const SHELL: &str = "bash,read_bash,write_bash,stop_bash,list_bash,powershell,read_powershell,write_powershell,stop_powershell,list_powershell";

    #[test]
    fn a_step_without_tools_keeps_todays_argv() {
        let root = tempfile::tempdir().unwrap();
        let c = ctx(root.path(), root.path());
        for argv in builds(&c) {
            assert_eq!(available(&argv), None, "{argv:?}");
        }
        let prompt = prompt_pointer(&step_file_path(&c.run_dir, "s", PROMPT).unwrap(), &c);
        assert_eq!(
            argv(&headless(&step("copilot", StepMode::Headless), &c).unwrap()),
            [
                "copilot",
                "-p",
                prompt.as_str(),
                "--allow-all-tools",
                "--no-ask-user",
                "--output-format",
                "json",
                "--stream",
                "on",
                "--no-color",
            ]
        );
    }

    #[test]
    fn a_headless_step_with_tools_names_them_and_keeps_its_file_writing_tools() {
        let root = tempfile::tempdir().unwrap();
        let c = ctx(root.path(), root.path());
        let s = with_tools(
            StepMode::Headless,
            false,
            &[BuiltinTool::Search, BuiltinTool::Read],
        );
        let a = argv(&headless(&s, &c).unwrap());
        assert_eq!(available(&a), Some(&*format!("view,grep,rg,glob,{WRITE}")));
        // The read-only step still writes its artifact through the write rule.
        assert!(
            a.iter().any(|x| x.starts_with("--allow-tool=write(")),
            "{a:?}"
        );
        let s = with_tools(StepMode::Headless, true, &BuiltinTool::ALL);
        let a = argv(&headless(&s, &c).unwrap());
        assert_eq!(
            available(&a),
            Some(&*format!(
                "view,grep,rg,glob,{SHELL},{WRITE},web_fetch,task,read_agent,list_agents,write_agent"
            ))
        );
    }

    #[test]
    fn an_interactive_step_and_its_harvest_keep_the_shell_and_ask_user() {
        let root = tempfile::tempdir().unwrap();
        let c = ctx(root.path(), root.path());
        let s = with_tools(StepMode::Interactive, true, &[BuiltinTool::Read]);
        let want = format!("view,{SHELL},{WRITE},ask_user");
        for a in [
            argv(&interactive(&s, &c).unwrap()),
            argv(&harvest(&s, &c).unwrap()),
        ] {
            assert_eq!(available(&a), Some(want.as_str()), "{a:?}");
        }
    }

    #[test]
    fn the_list_names_the_mcp_servers_the_step_may_use() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        c.applied.insert(
            "s".into(),
            AppliedRestrictions {
                copilot_tool_servers: vec!["github-mcp-server".into(), "docs".into()],
                ..Default::default()
            },
        );
        let s = with_tools(StepMode::Headless, true, &[]);
        let a = argv(&headless(&s, &c).unwrap());
        assert_eq!(
            available(&a),
            Some(&*format!("{WRITE},github-mcp-server,docs"))
        );
    }

    #[test]
    fn an_unenforced_list_leaves_the_flag_off() {
        let root = tempfile::tempdir().unwrap();
        let mut c = ctx(root.path(), root.path());
        c.applied.insert(
            "s".into(),
            AppliedRestrictions {
                tools_unenforced: Some("servers could not be listed".into()),
                ..Default::default()
            },
        );
        let i = with_tools(StepMode::Interactive, true, &[BuiltinTool::Read]);
        let h = with_tools(StepMode::Headless, true, &[BuiltinTool::Read]);
        for a in [
            argv(&interactive(&i, &c).unwrap()),
            argv(&headless(&h, &c).unwrap()),
            argv(&harvest(&i, &c).unwrap()),
        ] {
            assert_eq!(available(&a), None, "{a:?}");
        }
    }
}
