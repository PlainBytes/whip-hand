//! A parsed workflow as the JS object `parseWorkflow` returns: zod rebuilds
//! every object in its schema's key order (the shared step fields first, then
//! `kind`, then the kind's own; `kind` first for loops and stages), with
//! absent optional fields left out. The run's `workflow.yaml` snapshot is that
//! object, stringified, so the order is the snapshot's.

use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::types::{
    AgentStep, Capture, CommandStep, ContextDiff, ContextSetting, ManualDefault, ManualStep,
    McpServerDef, McpSettings, OnFindings, PluginSettings, Restriction, Step, Workflow,
    WorktreeSetting,
};

fn strings(v: &[String]) -> JsValue {
    JsValue::Arr(v.iter().map(JsValue::from).collect())
}

fn on_findings(o: OnFindings) -> &'static str {
    match o {
        OnFindings::Report => "report",
        OnFindings::Loop => "loop",
        OnFindings::Interactive => "interactive",
    }
}

fn base(
    o: &mut JsObject,
    id: &str,
    inputs: &Option<Vec<String>>,
    verdict: Option<bool>,
    enabled: Option<bool>,
) {
    o.set("id", id);
    if let Some(i) = inputs {
        o.set("inputs", strings(i));
    }
    if let Some(v) = verdict {
        o.set("verdict", v);
    }
    if let Some(e) = enabled {
        o.set("enabled", e);
    }
}

fn opt<T: Into<JsValue>>(o: &mut JsObject, key: &str, v: Option<T>) {
    if let Some(v) = v {
        o.set(key, v);
    }
}

fn agent(s: &AgentStep) -> JsObject {
    let mut o = JsObject::new();
    base(&mut o, &s.id, &s.inputs, s.verdict, s.enabled);
    o.set("kind", "agent");
    opt(&mut o, "actor", s.actor.clone());
    opt(&mut o, "runner", s.runner.clone());
    opt(&mut o, "model", s.model.clone());
    opt(&mut o, "fallback_model", s.fallback_model.clone());
    o.set("mode", s.mode.as_str());
    o.set("writes", s.writes);
    o.set("prompt", s.prompt.as_str());
    o.set("output", s.output.as_str());
    if let Some(p) = &s.allow_paths {
        o.set("allow_paths", strings(p));
    }
    opt(&mut o, "allow_commits", s.allow_commits);
    opt(&mut o, "effort", s.effort.map(|e| e.as_str()));
    opt(&mut o, "harvest_timeout_ms", s.harvest_timeout_ms);
    opt(&mut o, "timeout_ms", s.timeout_ms);
    opt(&mut o, "max_budget_usd", s.max_budget_usd);
    if let Some(m) = &s.mcp {
        o.set("mcp", mcp_to_js(m));
    }
    if let Some(p) = &s.plugins {
        o.set("plugins", plugins_to_js(p));
    }
    if let Some(c) = &s.context {
        o.set("context", context_to_js(c));
    }
    if let Some(t) = &s.tools {
        o.set(
            "tools",
            JsValue::Arr(t.iter().map(|t| JsValue::from(t.as_str())).collect()),
        );
    }
    o
}

/// `context:` as written: `none`, or the mapping with only the keys it had.
fn context_to_js(c: &ContextSetting) -> JsValue {
    let ContextSetting::Pack {
        inputs,
        diff,
        tests,
    } = c
    else {
        return JsValue::from("none");
    };
    let mut o = JsObject::new();
    opt(&mut o, "inputs", inputs.map(|i| i.as_str()));
    if let Some(d) = diff {
        o.set(
            "diff",
            match d {
                ContextDiff::Off => JsValue::from(false),
                ContextDiff::On { max_kb: None } => JsValue::from(true),
                ContextDiff::On { max_kb: Some(kb) } => {
                    let mut m = JsObject::new();
                    m.set("max_kb", *kb);
                    JsValue::Obj(m)
                }
            },
        );
    }
    opt(&mut o, "tests", tests.map(|t| t.as_str()));
    JsValue::Obj(o)
}

fn string_map(m: &crate::js::Record<String>) -> JsValue {
    JsValue::Obj(JsObject::from_iter(
        m.iter().map(|(k, v)| (k.to_string(), JsValue::from(v))),
    ))
}

fn server_to_js(d: &McpServerDef) -> JsValue {
    let mut o = JsObject::new();
    match d {
        McpServerDef::Stdio { command, args, env } => {
            o.set("command", command.as_str());
            if let Some(a) = args {
                o.set("args", strings(a));
            }
            if let Some(e) = env {
                o.set("env", string_map(e));
            }
        }
        McpServerDef::Remote { kind, url, headers } => {
            o.set("type", kind.as_str());
            o.set("url", url.as_str());
            if let Some(h) = headers {
                o.set("headers", string_map(h));
            }
        }
    }
    JsValue::Obj(o)
}

fn restriction_to_js(o: &mut JsObject, r: &Option<Restriction>) {
    match r {
        Some(Restriction::Allow(names)) => o.set("allow", strings(names)),
        Some(Restriction::Deny(names)) => o.set("deny", strings(names)),
        None => {}
    }
}

fn mcp_to_js(m: &McpSettings) -> JsValue {
    let mut o = JsObject::new();
    if let Some(servers) = &m.servers {
        let mut rec = JsObject::new();
        for (k, d) in servers.iter() {
            rec.set(k, server_to_js(d));
        }
        o.set("servers", rec);
    }
    restriction_to_js(&mut o, &m.restriction);
    JsValue::Obj(o)
}

fn plugins_to_js(p: &PluginSettings) -> JsValue {
    let mut o = JsObject::new();
    restriction_to_js(&mut o, &p.restriction);
    JsValue::Obj(o)
}

fn command(s: &CommandStep) -> JsObject {
    let mut o = JsObject::new();
    base(&mut o, &s.id, &s.inputs, s.verdict, s.enabled);
    o.set("kind", "command");
    o.set("run", s.run.as_str());
    opt(&mut o, "shell", s.shell.clone());
    opt(&mut o, "cwd", s.cwd.clone());
    if let Some(env) = &s.env {
        o.set(
            "env",
            JsObject::from_iter(env.iter().map(|(k, v)| (k.to_string(), JsValue::from(v)))),
        );
    }
    opt(&mut o, "timeout_ms", s.timeout_ms);
    if let Some(e) = &s.expect_exit {
        o.set(
            "expect_exit",
            JsValue::Arr(e.iter().map(|n| JsValue::from(*n)).collect()),
        );
    }
    opt(&mut o, "output", s.output.clone());
    o
}

fn manual(s: &ManualStep, kind: &str) -> JsObject {
    let mut o = JsObject::new();
    base(&mut o, &s.id, &s.inputs, s.verdict, s.enabled);
    o.set("kind", kind);
    o.set("title", s.title.as_str());
    o.set("instructions", s.instructions.as_str());
    opt(
        &mut o,
        "capture",
        s.capture.map(|c| match c {
            Capture::Note => "note",
            Capture::Review => "review",
        }),
    );
    opt(&mut o, "show_diff", s.show_diff);
    opt(
        &mut o,
        "default",
        s.default.map(|d| match d {
            ManualDefault::Continue => "continue",
            ManualDefault::Abort => "abort",
            ManualDefault::Ask => "ask",
        }),
    );
    if let Some(p) = &s.attest {
        o.set("attest", strings(p));
    }
    opt(&mut o, "output", s.output.clone());
    o
}

pub fn step_to_js(step: &Step) -> JsValue {
    JsValue::Obj(match step {
        Step::Agent(s) => agent(s),
        Step::Command(s) => command(s),
        Step::Manual(s) => manual(s, "manual"),
        Step::Approval(s) => manual(s, "approval"),
        Step::Loop(l) => {
            let mut o = JsObject::new();
            o.set("kind", "loop");
            o.set("id", l.id.as_str());
            o.set(
                "steps",
                JsValue::Arr(l.steps.iter().map(step_to_js).collect()),
            );
            o.set("until", l.until.as_str());
            opt(&mut o, "max_iterations", l.max_iterations);
            opt(&mut o, "on_exhausted", l.on_exhausted.map(on_findings));
            opt(&mut o, "enabled", l.enabled);
            o
        }
        Step::Stages(s) => {
            let mut o = JsObject::new();
            o.set("kind", "stages");
            o.set("id", s.id.as_str());
            o.set("items", s.items.as_str());
            o.set(
                "steps",
                JsValue::Arr(s.steps.iter().map(step_to_js).collect()),
            );
            opt(&mut o, "max_retries", s.max_retries);
            opt(&mut o, "replan", s.replan.as_deref());
            opt(&mut o, "enabled", s.enabled);
            o
        }
    })
}

fn worktree_to_js(setting: &WorktreeSetting) -> JsValue {
    match setting {
        WorktreeSetting::Disabled => JsValue::from(false),
        WorktreeSetting::Enabled { base, branch, sync }
            if base.is_none() && branch.is_none() && sync.is_none() =>
        {
            JsValue::from(true)
        }
        WorktreeSetting::Enabled { base, branch, sync } => {
            let mut o = JsObject::new();
            opt(&mut o, "base", base.clone());
            opt(&mut o, "branch", branch.clone());
            opt(&mut o, "sync", *sync);
            JsValue::Obj(o)
        }
    }
}

pub fn workflow_to_js(w: &Workflow) -> JsValue {
    let mut o = JsObject::new();
    opt(&mut o, "version", w.version);
    o.set("name", w.name.as_str());
    opt(&mut o, "description", w.description.clone());
    if let Some(inputs) = &w.inputs {
        let mut rec = JsObject::new();
        for (k, def) in inputs.iter() {
            let mut d = JsObject::new();
            d.set("required", def.required);
            opt(&mut d, "prompt", def.prompt.clone());
            opt(&mut d, "default", def.default.clone());
            opt(&mut d, "remember", def.remember);
            opt(&mut d, "multiline", def.multiline);
            rec.set(k, d);
        }
        o.set("inputs", rec);
    }
    opt(&mut o, "on_findings", w.on_findings.map(on_findings));
    if let Some(setting) = &w.worktree {
        o.set("worktree", worktree_to_js(setting));
    }
    if let Some(m) = &w.mcp {
        o.set("mcp", mcp_to_js(m));
    }
    if let Some(p) = &w.plugins {
        o.set("plugins", plugins_to_js(p));
    }
    if let Some(c) = &w.context {
        o.set("context", context_to_js(c));
    }
    if let Some(b) = &w.budget {
        let mut budget = JsObject::new();
        budget.set("usd", b.usd);
        o.set("budget", budget);
    }
    o.set(
        "steps",
        JsValue::Arr(w.steps.iter().map(step_to_js).collect()),
    );
    JsValue::Obj(o)
}
