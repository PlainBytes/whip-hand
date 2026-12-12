//! The effective MCP and plugin policy of one agent step, decided in one place so every
//! adapter enforces the same answer.
//!
//! A step's `mcp:` / `plugins:` *replaces* the workflow's; they never merge. Servers the
//! workflow defines are never on unless a resolved `allow` names them.

use std::fmt;

use crate::adapters::harness_catalog::{McpList, PluginInfo, PluginList};
use crate::js::Record;
use crate::steps::flatten_steps;
use crate::types::{AgentStep, McpServerDef, Restriction, Step, Workflow};

/// One name in an MCP allowlist and where its definition comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum AllowedServer {
    /// Defined by the workflow's `mcp.servers`; whiphand supplies it.
    Workflow { name: String, def: McpServerDef },
    /// Not defined by the workflow: the harness is expected to have it already.
    Harness { name: String },
}

impl AllowedServer {
    pub fn name(&self) -> &str {
        match self {
            AllowedServer::Workflow { name, .. } | AllowedServer::Harness { name } => name,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum McpPolicy {
    /// Nothing restricted: the harness's servers as they are, no workflow servers added.
    #[default]
    Unrestricted,
    /// Exactly these servers (empty = none).
    Allow(Vec<AllowedServer>),
    /// The harness's servers minus these; no workflow servers are added.
    Deny(Vec<String>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum PluginPolicy {
    #[default]
    Unrestricted,
    Allow(Vec<String>),
    Deny(Vec<String>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepRestrictions {
    pub mcp: McpPolicy,
    pub plugins: PluginPolicy,
}

/// Step restriction if set, else the workflow's, else none.
fn pick<'a>(
    step: Option<&'a Restriction>,
    workflow: Option<&'a Restriction>,
) -> Option<&'a Restriction> {
    step.or(workflow)
}

pub fn resolve(workflow: &Workflow, step: &AgentStep) -> StepRestrictions {
    let wf_mcp = workflow.mcp.as_ref();
    let mcp_restriction = pick(
        step.mcp.as_ref().and_then(|m| m.restriction.as_ref()),
        wf_mcp.and_then(|m| m.restriction.as_ref()),
    );
    let mcp = match mcp_restriction {
        None => McpPolicy::Unrestricted,
        // `deny: []` excludes nothing, but as the step's setting it still replaces the
        // workflow's: that is how a step says "all" over a workflow restriction.
        Some(Restriction::Deny(names)) if names.is_empty() => McpPolicy::Unrestricted,
        Some(Restriction::Deny(names)) => McpPolicy::Deny(names.clone()),
        Some(Restriction::Allow(names)) => McpPolicy::Allow(
            names
                .iter()
                .map(|name| {
                    match wf_mcp
                        .and_then(|m| m.servers.as_ref())
                        .and_then(|s| s.get(name))
                    {
                        Some(def) => AllowedServer::Workflow {
                            name: name.clone(),
                            def: def.clone(),
                        },
                        None => AllowedServer::Harness { name: name.clone() },
                    }
                })
                .collect(),
        ),
    };
    let plugins = match pick(
        step.plugins.as_ref().and_then(|p| p.restriction.as_ref()),
        workflow
            .plugins
            .as_ref()
            .and_then(|p| p.restriction.as_ref()),
    ) {
        None => PluginPolicy::Unrestricted,
        Some(Restriction::Deny(n)) if n.is_empty() => PluginPolicy::Unrestricted,
        Some(Restriction::Allow(n)) => PluginPolicy::Allow(n.clone()),
        Some(Restriction::Deny(n)) => PluginPolicy::Deny(n.clone()),
    };
    StepRestrictions { mcp, plugins }
}

/// The policy of every agent step in the workflow (loops and stages included), by step id.
pub fn resolve_all(workflow: &Workflow) -> Record<StepRestrictions> {
    flatten_steps(&workflow.steps)
        .into_iter()
        .filter_map(|f| match f.step {
            Step::Agent(a) => Some((a.id.clone(), resolve(workflow, a))),
            _ => None,
        })
        .collect()
}

/// What a harness reports having, by name. Minimal until harness discovery supplies more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarnessServers {
    pub names: Vec<String>,
}

/// The servers a step ends up with once its policy meets the harness listing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effective {
    /// Workflow-defined servers whiphand must supply, in allowlist order.
    pub workflow: Vec<(String, McpServerDef)>,
    /// Harness servers that stay on, in listing order (allowlist order under `Allow`).
    pub harness: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingServers {
    pub step_id: String,
    pub servers: Vec<String>,
}

impl fmt::Display for MissingServers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "step '{}' allows MCP server(s) {} that the workflow does not define and the harness does not provide",
            self.step_id,
            self.servers
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

impl std::error::Error for MissingServers {}

pub fn apply(
    step_id: &str,
    policy: &McpPolicy,
    harness: &HarnessServers,
) -> Result<Effective, MissingServers> {
    match policy {
        McpPolicy::Unrestricted => Ok(Effective {
            workflow: Vec::new(),
            harness: harness.names.clone(),
        }),
        McpPolicy::Deny(denied) => Ok(Effective {
            workflow: Vec::new(),
            harness: harness
                .names
                .iter()
                .filter(|n| !denied.contains(n))
                .cloned()
                .collect(),
        }),
        McpPolicy::Allow(allowed) => {
            let mut out = Effective::default();
            let mut missing = Vec::new();
            for server in allowed {
                match server {
                    AllowedServer::Workflow { name, def } => {
                        out.workflow.push((name.clone(), def.clone()));
                    }
                    AllowedServer::Harness { name } if harness.names.contains(name) => {
                        out.harness.push(name.clone());
                    }
                    AllowedServer::Harness { name } => missing.push(name.clone()),
                }
            }
            if missing.is_empty() {
                Ok(out)
            } else {
                Err(MissingServers {
                    step_id: step_id.to_string(),
                    servers: missing,
                })
            }
        }
    }
}

/// What a restricted step's spawn carries, once the policy has met the harness listing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppliedRestrictions {
    /// Claude under an `allow`: the complete server set for the step, workflow servers
    /// first, then harness definitions copied from the listing. `None` = no exact set.
    pub mcp: Option<Vec<(String, serde_json::Value)>>,
    /// Claude under a `deny`: the servers whose tools are blocked.
    pub denied_mcp: Vec<String>,
    /// Runner ids of the plugins to switch off.
    pub disabled_plugins: Vec<String>,
    /// Copilot only: it takes servers to switch off, not a complete set.
    pub copilot_mcp: Option<CopilotMcp>,
    /// Opencode only: the `mcp` config entries (`None` = MCP unrestricted). Workflow servers
    /// carry their opencode definition; every other entry is `{ enabled: false }`.
    pub opencode_mcp: Option<Vec<(String, serde_json::Value)>>,
    /// `agent-restrictions` degradation reasons for the step, emitted before it spawns.
    pub degradations: Vec<String>,
    /// Copilot under `tools:` only: the MCP servers whose tools stay visible, since
    /// `--available-tools` hides every tool it does not name, MCP tools included.
    pub copilot_tool_servers: Vec<String>,
    /// Copilot under `tools:` only: why the allowlist is not applied (the step then gets
    /// copilot's default tools), reported as a `tools` degradation.
    pub tools_unenforced: Option<String>,
}

impl AppliedRestrictions {
    pub fn is_empty(&self) -> bool {
        self.mcp.is_none()
            && self.denied_mcp.is_empty()
            && self.disabled_plugins.is_empty()
            && self.copilot_mcp.is_none()
            && self.opencode_mcp.is_none()
            && self.degradations.is_empty()
            && self.copilot_tool_servers.is_empty()
            && self.tools_unenforced.is_none()
    }

    /// The step's one `agent-restrictions` reason. Journal and desktop keep the first event
    /// per (capability, step), so separate events would lose every reason after the first.
    pub fn degradation_reason(&self) -> Option<String> {
        (!self.degradations.is_empty()).then(|| self.degradations.join("; "))
    }
}

/// What a copilot spawn does about MCP servers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CopilotMcp {
    /// Workflow-defined servers to add (`--additional-mcp-config`).
    pub servers: Vec<(String, serde_json::Value)>,
    /// Servers to switch off one by one (`--disable-mcp-server`).
    pub disable: Vec<String>,
    /// Switch every builtin server off (`--disable-builtin-mcps`).
    pub disable_builtins: bool,
    /// Every server an `allow` names, workflow-defined or copilot's own. A read-only
    /// headless step approves their tools (`--allow-tool=<name>`), since `-p` refuses any
    /// tool no rule approves.
    pub allow: Vec<String>,
}

/// Copilot's builtin MCP servers, whether or not a listing shows them.
const COPILOT_BUILTINS: [&str; 2] = ["github-mcp-server", "githubiq"];

/// A copilot step's MCP flags, plus a degradation reason when an allowlist could not be
/// made exact. A deny needs no listing: every denied name is switched off.
pub fn copilot_mcp(
    step_id: &str,
    policy: &McpPolicy,
    listing: &McpList,
) -> Result<Option<(CopilotMcp, Option<String>)>, String> {
    use crate::adapters::harness_catalog::{CatalogSource, Origin};
    let push = |v: &mut Vec<String>, n: &str| {
        if !v.iter().any(|x| x == n) {
            v.push(n.to_string());
        }
    };
    match policy {
        McpPolicy::Unrestricted => Ok(None),
        McpPolicy::Deny(names) => {
            let mut out = CopilotMcp::default();
            for n in names {
                push(&mut out.disable, n);
            }
            Ok(Some((out, None)))
        }
        McpPolicy::Allow(allowed) => {
            let unavailable = listing.source == CatalogSource::Unavailable;
            let mut out = CopilotMcp::default();
            let mut missing = Vec::new();
            for a in allowed {
                push(&mut out.allow, a.name());
                match a {
                    AllowedServer::Workflow { name, def } => out.servers.push((
                        name.clone(),
                        serde_json::to_value(def).map_err(|e| e.to_string())?,
                    )),
                    AllowedServer::Harness { name }
                        if unavailable || listing.servers.iter().any(|s| &s.name == name) => {}
                    AllowedServer::Harness { name }
                        if COPILOT_BUILTINS.contains(&name.as_str()) => {}
                    AllowedServer::Harness { name } => missing.push(name.clone()),
                }
            }
            if !missing.is_empty() {
                return Err(MissingServers {
                    step_id: step_id.to_string(),
                    servers: missing,
                }
                .to_string());
            }
            if unavailable {
                let why = listing
                    .note
                    .as_ref()
                    .map(|n| format!(": {n}"))
                    .unwrap_or_default();
                return Ok(Some((
                    out,
                    Some(format!(
                        "MCP allowlist not exact: the servers copilot has configured could not be listed{why}, so none were switched off"
                    )),
                )));
            }
            let is_allowed = |n: &str| allowed.iter().any(|a| a.name() == n);
            let mut builtins: Vec<&str> = COPILOT_BUILTINS.to_vec();
            for s in &listing.servers {
                if s.origin == Origin::Builtin && !builtins.contains(&s.name.as_str()) {
                    builtins.push(&s.name);
                }
            }
            if builtins.iter().all(|b| !is_allowed(b)) {
                out.disable_builtins = true;
            }
            for s in &listing.servers {
                let builtin = builtins.contains(&s.name.as_str());
                if is_allowed(&s.name) || (builtin && out.disable_builtins) {
                    continue;
                }
                push(&mut out.disable, &s.name);
            }
            if !out.disable_builtins {
                for b in builtins {
                    if !is_allowed(b) {
                        push(&mut out.disable, b);
                    }
                }
            }
            Ok(Some((out, None)))
        }
    }
}

/// The MCP servers a copilot step with `tools:` keeps visible: `--available-tools` names
/// them too, or their tools would be hidden along with the built-ins the list leaves out.
/// An allow names its servers; any other policy needs the full listing (`None`, or one
/// read only from config files, counts as unavailable), so without it the reason is
/// returned instead and the step runs without the allowlist.
pub fn copilot_tool_servers(
    policy: &McpPolicy,
    listing: Option<&McpList>,
) -> Result<Vec<String>, String> {
    use crate::adapters::harness_catalog::{COPILOT_FILES_NOTE, CatalogSource};
    let mut out: Vec<String> = Vec::new();
    let mut push = |n: &str| {
        if !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
    };
    match policy {
        McpPolicy::Allow(allowed) => allowed.iter().for_each(|a| push(a.name())),
        McpPolicy::Unrestricted | McpPolicy::Deny(_) => {
            // A listing read from config files lacks plugin servers, whose tools the
            // allowlist would hide without notice: it counts as incomplete.
            let listing = match listing {
                Some(l)
                    if l.source != CatalogSource::Unavailable
                        && l.note.as_deref() != Some(COPILOT_FILES_NOTE) =>
                {
                    l
                }
                _ => {
                    let why = listing
                        .and_then(|l| l.note.as_ref())
                        .map(|n| format!(": {n}"))
                        .unwrap_or_default();
                    return Err(format!(
                        "tools allowlist not applied: copilot's --available-tools also hides MCP tools, and the servers copilot has configured could not be listed in full{why}"
                    ));
                }
            };
            let denied: &[String] = match policy {
                McpPolicy::Deny(names) => names,
                _ => &[],
            };
            COPILOT_BUILTINS
                .iter()
                .copied()
                .chain(listing.servers.iter().map(|s| s.name.as_str()))
                .filter(|n| !denied.iter().any(|d| d == n))
                .for_each(&mut push);
        }
    }
    Ok(out)
}

/// A workflow-defined server in opencode's `mcp` shape: `local` (command array plus
/// `environment`) or `remote` (`url` plus `headers`).
pub fn opencode_server(def: &McpServerDef) -> serde_json::Value {
    match def {
        McpServerDef::Stdio { command, args, env } => {
            let mut cmd = vec![command.clone()];
            cmd.extend(args.iter().flatten().cloned());
            let mut o = serde_json::json!({ "type": "local", "command": cmd });
            if let Some(env) = env {
                o["environment"] = serde_json::to_value(env).unwrap_or_default();
            }
            o
        }
        McpServerDef::Remote { url, headers, .. } => {
            let mut o = serde_json::json!({ "type": "remote", "url": url });
            if let Some(h) = headers {
                o["headers"] = serde_json::to_value(h).unwrap_or_default();
            }
            o
        }
    }
}

/// Server names and their definitions in a runner's own config shape.
type ServerEntries = Vec<(String, serde_json::Value)>;

/// An opencode step's `mcp` config entries, plus a degradation reason when an allowlist
/// could not be made exact. Opencode merges the config over the user's, so servers are
/// switched off by name: a deny needs no listing, an allowlist does.
pub fn opencode_mcp(
    step_id: &str,
    policy: &McpPolicy,
    listing: &McpList,
) -> Result<Option<(ServerEntries, Option<String>)>, String> {
    use crate::adapters::harness_catalog::CatalogSource;
    let off = || serde_json::json!({ "enabled": false });
    match policy {
        McpPolicy::Unrestricted => Ok(None),
        McpPolicy::Deny(names) => {
            let mut out: Vec<(String, serde_json::Value)> = Vec::new();
            for n in names {
                if !out.iter().any(|(k, _)| k == n) {
                    out.push((n.clone(), off()));
                }
            }
            Ok(Some((out, None)))
        }
        McpPolicy::Allow(allowed) => {
            let unavailable = listing.source == CatalogSource::Unavailable;
            let mut out: Vec<(String, serde_json::Value)> = Vec::new();
            let mut missing = Vec::new();
            for a in allowed {
                match a {
                    AllowedServer::Workflow { name, def } => {
                        out.push((name.clone(), opencode_server(def)))
                    }
                    AllowedServer::Harness { name }
                        if unavailable || listing.servers.iter().any(|s| &s.name == name) => {}
                    AllowedServer::Harness { name } => missing.push(name.clone()),
                }
            }
            if !missing.is_empty() {
                return Err(MissingServers {
                    step_id: step_id.to_string(),
                    servers: missing,
                }
                .to_string());
            }
            if unavailable {
                let why = listing
                    .note
                    .as_ref()
                    .map(|n| format!(": {n}"))
                    .unwrap_or_default();
                return Ok(Some((
                    out,
                    Some(format!(
                        "MCP allowlist not exact: the servers opencode has configured could not be listed{why}, so none were switched off"
                    )),
                )));
            }
            for s in &listing.servers {
                if !out.iter().any(|(k, _)| k == &s.name)
                    && !allowed.iter().any(|a| a.name() == s.name)
                {
                    out.push((s.name.clone(), off()));
                }
            }
            Ok(Some((out, None)))
        }
    }
}

/// `policy` with the `${NAME}` references of its workflow-defined servers filled in, or what
/// is missing. Only servers the step actually uses are looked at, and the secrets are read
/// only when one of them holds a reference. The result stays in memory for this spawn: the
/// resolved policy on the context, and so the snapshot, keep the references.
pub fn expand_mcp_references(
    step_id: &str,
    policy: &McpPolicy,
    secrets: impl FnOnce() -> Result<std::collections::BTreeMap<String, String>, String>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<McpPolicy, String> {
    use crate::secrets::{expand_server, server_uses_references};
    let McpPolicy::Allow(allowed) = policy else {
        return Ok(policy.clone());
    };
    let uses_references = allowed
        .iter()
        .any(|s| matches!(s, AllowedServer::Workflow { def, .. } if server_uses_references(def)));
    if !uses_references {
        return Ok(policy.clone());
    }
    let stored = secrets().map_err(|e| format!("step '{step_id}' needs secrets: {e}"))?;
    let lookup = |name: &str| stored.get(name).cloned().or_else(|| env(name));
    let mut out = Vec::with_capacity(allowed.len());
    let mut problems = Vec::new();
    for server in allowed {
        match server {
            AllowedServer::Workflow { name, def } => match expand_server(def, &lookup) {
                Ok(def) => out.push(AllowedServer::Workflow {
                    name: name.clone(),
                    def,
                }),
                Err(missing) => problems.push(format!(
                    "MCP server '{name}' needs {}",
                    missing
                        .iter()
                        .map(|m| format!("'{m}'"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
            },
            other => out.push(other.clone()),
        }
    }
    if problems.is_empty() {
        Ok(McpPolicy::Allow(out))
    } else {
        Err(format!(
            "step '{step_id}': {}, which is not set; add it to the workspace's secrets or the environment",
            problems.join("; ")
        ))
    }
}

/// The exact server set of a step under an `allow`; `None` under any other policy.
pub fn materialize_mcp(
    step_id: &str,
    policy: &McpPolicy,
    listing: &McpList,
) -> Result<Option<Vec<(String, serde_json::Value)>>, String> {
    use crate::adapters::harness_catalog::CatalogSource;
    let McpPolicy::Allow(allowed) = policy else {
        return Ok(None);
    };
    let needs_harness = allowed
        .iter()
        .any(|s| matches!(s, AllowedServer::Harness { .. }));
    if needs_harness && listing.source == CatalogSource::Unavailable {
        return Err(format!(
            "step '{step_id}' restricts MCP servers the harness provides, but the harness's servers could not be listed{}",
            listing
                .note
                .as_ref()
                .map(|n| format!(": {n}"))
                .unwrap_or_default()
        ));
    }
    let harness = HarnessServers {
        names: listing.servers.iter().map(|s| s.name.clone()).collect(),
    };
    let eff = apply(step_id, policy, &harness).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (name, def) in &eff.workflow {
        let value = serde_json::to_value(def).map_err(|e| e.to_string())?;
        out.push((name.clone(), value));
    }
    for name in &eff.harness {
        let server = listing.servers.iter().find(|s| &s.name == name);
        match server.and_then(|s| s.definition.clone()) {
            Some(def) => out.push((name.clone(), def)),
            None => {
                return Err(format!(
                    "step '{step_id}' allows MCP server '{name}', but its definition could not be read from the harness"
                ));
            }
        }
    }
    Ok(Some(out))
}

/// Does a policy name `plugin` (by runner id or by base name)?
fn names_plugin(names: &[String], p: &PluginInfo) -> bool {
    names
        .iter()
        .any(|n| n == &p.name || p.key.as_deref() == Some(n.as_str()))
}

/// The runner ids of the enabled plugins a policy switches off.
pub fn plugins_to_disable(
    step_id: &str,
    policy: &PluginPolicy,
    listing: &PluginList,
) -> Result<Vec<String>, String> {
    use crate::adapters::harness_catalog::CatalogSource;
    let id_of = |p: &PluginInfo| p.key.clone().unwrap_or_else(|| p.name.clone());
    match policy {
        PluginPolicy::Unrestricted => Ok(Vec::new()),
        PluginPolicy::Deny(names) => {
            let mut out: Vec<String> = Vec::new();
            for n in names {
                let hits: Vec<String> = listing
                    .plugins
                    .iter()
                    .filter(|p| names_plugin(std::slice::from_ref(n), p))
                    .map(id_of)
                    .collect();
                let hits = if hits.is_empty() {
                    vec![n.clone()]
                } else {
                    hits
                };
                for h in hits {
                    if !out.contains(&h) {
                        out.push(h);
                    }
                }
            }
            Ok(out)
        }
        PluginPolicy::Allow(names) => {
            if listing.source == CatalogSource::Unavailable {
                return Err(format!(
                    "step '{step_id}' allows only some plugins, but the harness's plugins could not be listed{}",
                    listing
                        .note
                        .as_ref()
                        .map(|n| format!(": {n}"))
                        .unwrap_or_default()
                ));
            }
            Ok(listing
                .plugins
                .iter()
                .filter(|p| p.enabled && !names_plugin(names, p))
                .map(id_of)
                .collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{McpSettings, PluginSettings};

    fn def(cmd: &str) -> McpServerDef {
        McpServerDef::Stdio {
            command: cmd.into(),
            args: None,
            env: None,
        }
    }

    fn mcp(r: Option<Restriction>, servers: &[&str]) -> McpSettings {
        let servers = (!servers.is_empty()).then(|| {
            servers
                .iter()
                .map(|n| (n.to_string(), def(n)))
                .collect::<Record<_>>()
        });
        McpSettings {
            servers,
            restriction: r,
        }
    }

    fn allow(names: &[&str]) -> Option<Restriction> {
        Some(Restriction::Allow(
            names.iter().map(|s| s.to_string()).collect(),
        ))
    }

    fn deny(names: &[&str]) -> Option<Restriction> {
        Some(Restriction::Deny(
            names.iter().map(|s| s.to_string()).collect(),
        ))
    }

    fn step() -> AgentStep {
        crate::adapters::common::test_support::step("claude", crate::types::StepMode::Headless)
    }

    fn workflow(m: Option<McpSettings>, p: Option<Restriction>) -> Workflow {
        let mut w = empty_workflow();
        w.mcp = m;
        w.plugins = p.map(|restriction| PluginSettings {
            restriction: Some(restriction),
        });
        w
    }

    fn empty_workflow() -> Workflow {
        Workflow {
            version: None,
            name: "w".into(),
            description: None,
            inputs: None,
            on_findings: None,
            worktree: None,
            mcp: None,
            plugins: None,
            context: None,
            budget: None,
            steps: Vec::new(),
        }
    }

    fn harness(names: &[&str]) -> HarnessServers {
        HarnessServers {
            names: names.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn names(p: &McpPolicy) -> Vec<&str> {
        match p {
            McpPolicy::Allow(v) => v.iter().map(AllowedServer::name).collect(),
            _ => panic!("not an allow policy: {p:?}"),
        }
    }

    #[test]
    fn neither_level_set_is_unrestricted() {
        let r = resolve(&workflow(None, None), &step());
        assert_eq!(r, StepRestrictions::default());
        assert_eq!(r.mcp, McpPolicy::Unrestricted);
        assert_eq!(r.plugins, PluginPolicy::Unrestricted);
    }

    #[test]
    fn workflow_servers_without_restriction_stay_unrestricted() {
        let r = resolve(&workflow(Some(mcp(None, &["docs"])), None), &step());
        assert_eq!(r.mcp, McpPolicy::Unrestricted);
    }

    #[test]
    fn workflow_allow_only() {
        let r = resolve(
            &workflow(Some(mcp(allow(&["docs", "github"]), &["docs"])), None),
            &step(),
        );
        assert_eq!(names(&r.mcp), ["docs", "github"]);
        let McpPolicy::Allow(v) = &r.mcp else {
            unreachable!()
        };
        assert_eq!(
            v[0],
            AllowedServer::Workflow {
                name: "docs".into(),
                def: def("docs")
            }
        );
        assert_eq!(
            v[1],
            AllowedServer::Harness {
                name: "github".into()
            }
        );
    }

    #[test]
    fn workflow_deny_only() {
        let r = resolve(&workflow(Some(mcp(deny(&["github"]), &[])), None), &step());
        assert_eq!(r.mcp, McpPolicy::Deny(vec!["github".into()]));
    }

    #[test]
    fn step_allow_overrides_workflow_deny() {
        let mut s = step();
        s.mcp = Some(mcp(allow(&["docs"]), &[]));
        let r = resolve(&workflow(Some(mcp(deny(&["docs"]), &["docs"])), None), &s);
        assert_eq!(names(&r.mcp), ["docs"]);
    }

    #[test]
    fn an_empty_deny_is_unrestricted_and_still_overrides_the_workflow() {
        let mut s = step();
        s.mcp = Some(mcp(deny(&[]), &[]));
        s.plugins = deny(&[]).map(|restriction| PluginSettings {
            restriction: Some(restriction),
        });
        let w = workflow(Some(mcp(allow(&["docs"]), &["docs"])), allow(&["p"]));
        assert_eq!(resolve(&w, &s), StepRestrictions::default());
        // The workflow's own empty deny is no restriction either.
        let w = workflow(Some(mcp(deny(&[]), &[])), deny(&[]));
        assert_eq!(resolve(&w, &step()), StepRestrictions::default());
    }

    #[test]
    fn every_degradation_of_a_step_lands_in_its_one_reason() {
        let mut a = AppliedRestrictions::default();
        assert_eq!(a.degradation_reason(), None);
        a.degradations = vec!["mcp not exact".into(), "plugins not applied".into()];
        assert_eq!(
            a.degradation_reason().as_deref(),
            Some("mcp not exact; plugins not applied")
        );
    }

    #[test]
    fn step_deny_overrides_workflow_allow() {
        let mut s = step();
        s.mcp = Some(mcp(deny(&["x"]), &[]));
        let r = resolve(&workflow(Some(mcp(allow(&["docs"]), &["docs"])), None), &s);
        assert_eq!(r.mcp, McpPolicy::Deny(vec!["x".into()]));
    }

    #[test]
    fn step_empty_allow_means_none_even_when_workflow_allows() {
        let mut s = step();
        s.mcp = Some(mcp(allow(&[]), &[]));
        let r = resolve(&workflow(Some(mcp(allow(&["docs"]), &["docs"])), None), &s);
        assert_eq!(r.mcp, McpPolicy::Allow(Vec::new()));
        let e = apply("s", &r.mcp, &harness(&["github"])).unwrap();
        assert_eq!(e, Effective::default());
    }

    #[test]
    fn step_with_no_restriction_inherits_workflow() {
        let mut s = step();
        s.mcp = Some(mcp(None, &[]));
        let r = resolve(&workflow(Some(mcp(deny(&["a"]), &[])), None), &s);
        assert_eq!(r.mcp, McpPolicy::Deny(vec!["a".into()]));
    }

    #[test]
    fn workflow_server_not_in_allowlist_is_absent() {
        let r = resolve(
            &workflow(Some(mcp(allow(&["github"]), &["docs", "pw"])), None),
            &step(),
        );
        let e = apply("s", &r.mcp, &harness(&["github"])).unwrap();
        assert!(e.workflow.is_empty());
        assert_eq!(e.harness, ["github"]);
    }

    #[test]
    fn workflow_servers_absent_under_deny() {
        let r = resolve(
            &workflow(Some(mcp(deny(&["github"]), &["docs"])), None),
            &step(),
        );
        let e = apply("s", &r.mcp, &harness(&["github", "other"])).unwrap();
        assert!(e.workflow.is_empty());
        assert_eq!(e.harness, ["other"]);
    }

    #[test]
    fn unrestricted_keeps_harness_and_adds_no_workflow_servers() {
        let e = apply("s", &McpPolicy::Unrestricted, &harness(&["a", "b"])).unwrap();
        assert_eq!(e.harness, ["a", "b"]);
        assert!(e.workflow.is_empty());
    }

    #[test]
    fn apply_errors_naming_step_and_missing_servers() {
        let r = resolve(
            &workflow(
                Some(mcp(allow(&["docs", "ghost", "gone"]), &["docs"])),
                None,
            ),
            &step(),
        );
        let err = apply("plan", &r.mcp, &harness(&["github"])).unwrap_err();
        assert_eq!(err.step_id, "plan");
        assert_eq!(err.servers, ["ghost", "gone"]);
        let msg = err.to_string();
        assert!(
            msg.contains("'plan'") && msg.contains("'ghost'") && msg.contains("'gone'"),
            "{msg}"
        );
    }

    #[test]
    fn apply_returns_exactly_the_allowed_set() {
        let r = resolve(
            &workflow(
                Some(mcp(allow(&["docs", "github-mcp-server"]), &["docs"])),
                None,
            ),
            &step(),
        );
        let e = apply("s", &r.mcp, &harness(&["github-mcp-server", "unlisted"])).unwrap();
        assert_eq!(e.workflow, [("docs".to_string(), def("docs"))]);
        assert_eq!(e.harness, ["github-mcp-server"]);
    }

    fn pl(r: Option<Restriction>) -> Option<PluginSettings> {
        Some(PluginSettings { restriction: r })
    }

    #[test]
    fn plugins_follow_the_same_precedence() {
        let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let w = |r| workflow(None, r);
        assert_eq!(
            resolve(&w(None), &step()).plugins,
            PluginPolicy::Unrestricted
        );
        assert_eq!(
            resolve(&w(allow(&["a"])), &step()).plugins,
            PluginPolicy::Allow(list(&["a"]))
        );
        assert_eq!(
            resolve(&w(deny(&["a"])), &step()).plugins,
            PluginPolicy::Deny(list(&["a"]))
        );
        let mut s = step();
        s.plugins = pl(allow(&["b"]));
        assert_eq!(
            resolve(&w(deny(&["b"])), &s).plugins,
            PluginPolicy::Allow(list(&["b"]))
        );
        s.plugins = pl(deny(&["b"]));
        assert_eq!(
            resolve(&w(allow(&["a"])), &s).plugins,
            PluginPolicy::Deny(list(&["b"]))
        );
        s.plugins = pl(allow(&[]));
        assert_eq!(
            resolve(&w(allow(&["a"])), &s).plugins,
            PluginPolicy::Allow(Vec::new())
        );
        s.plugins = pl(None);
        assert_eq!(
            resolve(&w(deny(&["a"])), &s).plugins,
            PluginPolicy::Deny(list(&["a"]))
        );
    }

    #[test]
    fn resolve_all_covers_agent_steps_only() {
        let mut w = workflow(Some(mcp(allow(&["docs"]), &["docs"])), None);
        let mut b = step();
        b.id = "b".into();
        b.mcp = Some(mcp(allow(&[]), &[]));
        w.steps = vec![Step::Agent(step()), Step::Agent(b)];
        let all = resolve_all(&w);
        assert_eq!(all.len(), 2);
        assert_eq!(names(&all.get("s").unwrap().mcp), ["docs"]);
        assert_eq!(all.get("b").unwrap().mcp, McpPolicy::Allow(Vec::new()));
        assert_eq!(resolve_all(&empty_workflow()).len(), 0);
        let mut plain = empty_workflow();
        plain.steps = vec![Step::Agent(step())];
        assert_eq!(
            resolve_all(&plain).get("s").unwrap(),
            &StepRestrictions::default()
        );
    }

    #[test]
    fn mcp_and_plugins_resolve_independently() {
        let mut w = workflow(Some(mcp(allow(&["docs"]), &["docs"])), None);
        w.plugins = pl(deny(&["p"]));
        let r = resolve(&w, &step());
        assert_eq!(names(&r.mcp), ["docs"]);
        assert_eq!(r.plugins, PluginPolicy::Deny(vec!["p".into()]));
    }

    // ---- materialize / plugins_to_disable ----

    use crate::adapters::harness_catalog::{CatalogSource, McpServer, Origin};

    fn listing(servers: &[(&str, Origin, bool)]) -> McpList {
        McpList {
            source: CatalogSource::Live,
            servers: servers
                .iter()
                .map(|(n, origin, with_def)| McpServer {
                    name: n.to_string(),
                    origin: *origin,
                    plugin: None,
                    enabled: None,
                    definition: with_def.then(|| serde_json::json!({ "command": n })),
                })
                .collect(),
            note: None,
        }
    }

    fn keys(v: &[(String, serde_json::Value)]) -> Vec<&str> {
        v.iter().map(|(k, _)| k.as_str()).collect()
    }

    #[test]
    fn allow_mixes_workflow_and_harness_definitions() {
        let w = workflow(Some(mcp(allow(&["docs", "github"]), &["docs"])), None);
        let r = resolve(&w, &step());
        let l = listing(&[
            ("github", Origin::User, true),
            ("other", Origin::User, true),
        ]);
        let out = materialize_mcp("s", &r.mcp, &l).unwrap().unwrap();
        assert_eq!(keys(&out), ["docs", "github"]);
        assert_eq!(out[0].1["command"], "docs");
        assert_eq!(out[1].1["command"], "github");
    }

    #[test]
    fn allow_none_is_an_empty_set_and_needs_no_listing() {
        let r = resolve(&workflow(Some(mcp(allow(&[]), &[])), None), &step());
        let mut l = listing(&[]);
        l.source = CatalogSource::Unavailable;
        assert_eq!(materialize_mcp("s", &r.mcp, &l).unwrap(), Some(vec![]));
    }

    fn referencing(name: &str, value: &str) -> AllowedServer {
        AllowedServer::Workflow {
            name: name.into(),
            def: McpServerDef::Stdio {
                command: "c".into(),
                args: None,
                env: Some([("K".to_string(), value.to_string())].into_iter().collect()),
            },
        }
    }

    fn env_of(def: &AllowedServer) -> String {
        let AllowedServer::Workflow {
            def: McpServerDef::Stdio { env: Some(env), .. },
            ..
        } = def
        else {
            panic!("{def:?}");
        };
        env.iter().next().unwrap().1.clone()
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn stored(
        pairs: &[(&str, &str)],
    ) -> Result<std::collections::BTreeMap<String, String>, String> {
        Ok(pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect())
    }

    #[test]
    fn the_workspace_store_beats_the_environment_which_beats_a_default() {
        let policy = McpPolicy::Allow(vec![
            referencing("a", "${BOTH}"),
            referencing("b", "${ENV_ONLY}"),
            referencing("c", "${NEITHER:-fallback}"),
            referencing("d", "${BOTH:-fallback}"),
        ]);
        let env = |k: &str| matches!(k, "BOTH" | "ENV_ONLY").then(|| format!("env-{k}"));
        let McpPolicy::Allow(out) =
            expand_mcp_references("s", &policy, || stored(&[("BOTH", "stored")]), &env).unwrap()
        else {
            panic!();
        };
        assert_eq!(env_of(&out[0]), "stored");
        assert_eq!(env_of(&out[1]), "env-ENV_ONLY");
        assert_eq!(env_of(&out[2]), "fallback");
        assert_eq!(env_of(&out[3]), "stored");
    }

    #[test]
    fn a_missing_reference_names_step_server_and_variable_but_no_value() {
        let policy = McpPolicy::Allow(vec![
            referencing("ok", "${HAVE}"),
            referencing("docs", "${GONE}"),
        ]);
        let e = expand_mcp_references("build", &policy, || stored(&[("HAVE", "VALUE")]), &no_env)
            .unwrap_err();
        assert!(
            e.contains("'build'") && e.contains("'docs'") && e.contains("'GONE'"),
            "{e}"
        );
        assert!(!e.contains("VALUE"), "{e}");
    }

    #[test]
    fn the_store_is_not_read_unless_a_used_server_holds_a_reference() {
        let boom = || -> Result<std::collections::BTreeMap<String, String>, String> {
            panic!("the store was read")
        };
        let literal = McpPolicy::Allow(vec![referencing("a", "literal")]);
        assert_eq!(
            expand_mcp_references("s", &literal, boom, &no_env).unwrap(),
            literal
        );
        let denied = McpPolicy::Deny(vec!["a".into()]);
        assert_eq!(
            expand_mcp_references("s", &denied, boom, &no_env).unwrap(),
            denied
        );
        assert_eq!(
            expand_mcp_references("s", &McpPolicy::Unrestricted, boom, &no_env).unwrap(),
            McpPolicy::Unrestricted
        );
    }

    #[test]
    fn an_unreadable_store_fails_only_a_step_that_needs_it() {
        let policy = McpPolicy::Allow(vec![referencing("a", "${X}")]);
        let e = expand_mcp_references("s", &policy, || Err("broken file".to_string()), &no_env)
            .unwrap_err();
        assert!(e.contains("'s'") && e.contains("broken file"), "{e}");
    }

    #[test]
    fn deny_builds_no_exact_set_and_needs_no_listing() {
        let r = resolve(&workflow(Some(mcp(deny(&["github"]), &[])), None), &step());
        let mut l = listing(&[("a", Origin::User, true)]);
        assert_eq!(materialize_mcp("s", &r.mcp, &l).unwrap(), None);
        l.source = CatalogSource::Unavailable;
        assert_eq!(materialize_mcp("s", &r.mcp, &l).unwrap(), None);
    }

    #[test]
    fn unrestricted_materializes_nothing() {
        assert_eq!(
            materialize_mcp("s", &McpPolicy::Unrestricted, &listing(&[])).unwrap(),
            None
        );
    }

    #[test]
    fn missing_allowed_server_names_step_and_server() {
        let r = resolve(&workflow(Some(mcp(allow(&["ghost"]), &[])), None), &step());
        let e = materialize_mcp("build", &r.mcp, &listing(&[])).unwrap_err();
        assert!(e.contains("'build'") && e.contains("'ghost'"), "{e}");
    }

    #[test]
    fn allowed_harness_server_without_a_definition_is_an_error() {
        let r = resolve(&workflow(Some(mcp(allow(&["x"]), &[])), None), &step());
        let e = materialize_mcp("s", &r.mcp, &listing(&[("x", Origin::User, false)])).unwrap_err();
        assert!(e.contains("'x'") && e.contains("definition"), "{e}");
    }

    #[test]
    fn allowing_a_harness_server_fails_when_the_listing_is_unavailable() {
        let r = resolve(&workflow(Some(mcp(allow(&["x"]), &[])), None), &step());
        let mut l = listing(&[]);
        l.source = CatalogSource::Unavailable;
        l.note = Some("no config".into());
        let e = materialize_mcp("s", &r.mcp, &l).unwrap_err();
        assert!(e.contains("no config"), "{e}");
    }

    fn plugin(name: &str, key: &str, enabled: bool) -> PluginInfo {
        PluginInfo {
            name: name.into(),
            origin: Origin::User,
            version: None,
            enabled,
            key: Some(key.into()),
        }
    }

    fn plugins(list: Vec<PluginInfo>) -> PluginList {
        PluginList {
            source: CatalogSource::Live,
            plugins: list,
            note: None,
        }
    }

    #[test]
    fn plugin_deny_resolves_base_names_and_passes_unknown_ids_through() {
        let l = plugins(vec![plugin("a", "a@m", true), plugin("b", "b@m", true)]);
        let p = PluginPolicy::Deny(vec!["a".into(), "c@m".into()]);
        assert_eq!(plugins_to_disable("s", &p, &l).unwrap(), ["a@m", "c@m"]);
    }

    #[test]
    fn plugin_allow_disables_every_other_enabled_plugin() {
        let l = plugins(vec![
            plugin("a", "a@m", true),
            plugin("b", "b@m", true),
            plugin("c", "c@m", false),
            plugin("d", "d@m", true),
        ]);
        let p = PluginPolicy::Allow(vec!["a".into(), "d@m".into()]);
        assert_eq!(plugins_to_disable("s", &p, &l).unwrap(), ["b@m"]);
        let none = PluginPolicy::Allow(vec![]);
        assert_eq!(
            plugins_to_disable("s", &none, &l).unwrap(),
            ["a@m", "b@m", "d@m"]
        );
    }

    #[test]
    fn plugin_allow_fails_when_the_listing_is_unavailable() {
        let mut l = plugins(vec![]);
        l.source = CatalogSource::Unavailable;
        let e = plugins_to_disable("s", &PluginPolicy::Allow(vec![]), &l).unwrap_err();
        assert!(e.contains("'s'"), "{e}");
    }

    // ---- copilot ----

    fn flags(
        policy: &McpPolicy,
        l: &McpList,
    ) -> Result<Option<(CopilotMcp, Option<String>)>, String> {
        copilot_mcp("s", policy, l)
    }

    #[test]
    fn copilot_allow_disables_the_rest_and_the_builtins() {
        let w = workflow(Some(mcp(allow(&["a", "docs"]), &["docs"])), None);
        let r = resolve(&w, &step());
        let l = listing(&[
            ("a", Origin::User, true),
            ("b", Origin::User, true),
            ("github-mcp-server", Origin::Builtin, false),
        ]);
        let (m, d) = flags(&r.mcp, &l).unwrap().unwrap();
        assert_eq!(d, None);
        assert_eq!(m.disable, ["b"]);
        assert!(m.disable_builtins);
        assert_eq!(keys(&m.servers), ["docs"]);
        assert_eq!(m.allow, ["a", "docs"]);
    }

    #[test]
    fn copilot_allow_of_one_builtin_disables_the_others_singly() {
        let r = resolve(
            &workflow(Some(mcp(allow(&["githubiq"]), &[])), None),
            &step(),
        );
        let l = listing(&[
            ("githubiq", Origin::Builtin, false),
            ("github-mcp-server", Origin::Builtin, false),
        ]);
        let (m, _) = flags(&r.mcp, &l).unwrap().unwrap();
        assert!(!m.disable_builtins);
        assert_eq!(m.disable, ["github-mcp-server"]);
    }

    #[test]
    fn copilot_deny_disables_exactly_the_denied_names() {
        let r = resolve(&workflow(Some(mcp(deny(&["a"]), &[])), None), &step());
        let mut l = listing(&[("a", Origin::User, true), ("b", Origin::User, true)]);
        l.source = CatalogSource::Unavailable;
        let (m, d) = flags(&r.mcp, &l).unwrap().unwrap();
        assert_eq!((m.disable, d), (vec!["a".to_string()], None));
        assert!(!m.disable_builtins && m.servers.is_empty() && m.allow.is_empty());
    }

    #[test]
    fn copilot_allow_on_an_unavailable_listing_degrades_instead_of_failing() {
        let r = resolve(
            &workflow(Some(mcp(allow(&["x", "docs"]), &["docs"])), None),
            &step(),
        );
        let mut l = listing(&[]);
        l.source = CatalogSource::Unavailable;
        l.note = Some("no cli".into());
        let (m, d) = flags(&r.mcp, &l).unwrap().unwrap();
        assert!(m.disable.is_empty() && !m.disable_builtins);
        assert_eq!(keys(&m.servers), ["docs"]);
        let d = d.unwrap();
        assert!(
            d.contains("could not be listed") && d.contains("no cli"),
            "{d}"
        );
    }

    #[test]
    fn copilot_missing_allowed_server_is_an_error() {
        let r = resolve(&workflow(Some(mcp(allow(&["ghost"]), &[])), None), &step());
        let e = flags(&r.mcp, &listing(&[("a", Origin::User, true)])).unwrap_err();
        assert!(e.contains("'s'") && e.contains("'ghost'"), "{e}");
    }

    // ---- opencode ----

    #[test]
    fn opencode_allow_translates_workflow_servers_and_disables_the_rest() {
        let mut w = workflow(Some(mcp(allow(&["docs", "gh"]), &["docs"])), None);
        w.mcp.as_mut().unwrap().servers.as_mut().unwrap().insert(
            "docs".into(),
            McpServerDef::Stdio {
                command: "docs-mcp".into(),
                args: Some(vec!["--x".into()]),
                env: Some([("K".to_string(), "v".to_string())].into_iter().collect()),
            },
        );
        let r = resolve(&w, &step());
        let l = listing(&[("gh", Origin::User, true), ("other", Origin::User, true)]);
        let (out, d) = opencode_mcp("s", &r.mcp, &l).unwrap().unwrap();
        assert!(d.is_none());
        assert_eq!(keys(&out), ["docs", "other"]);
        assert_eq!(out[0].1["type"], "local");
        assert_eq!(out[0].1["command"], serde_json::json!(["docs-mcp", "--x"]));
        assert_eq!(out[0].1["environment"]["K"], "v");
        assert_eq!(out[1].1, serde_json::json!({ "enabled": false }));
    }

    #[test]
    fn opencode_remote_server_keeps_url_and_headers() {
        let v = opencode_server(&McpServerDef::Remote {
            kind: crate::types::McpRemoteKind::Http,
            url: "https://x".into(),
            headers: Some([("A".to_string(), "b".to_string())].into_iter().collect()),
        });
        assert_eq!(
            v,
            serde_json::json!({ "type": "remote", "url": "https://x", "headers": { "A": "b" } })
        );
    }

    #[test]
    fn opencode_deny_only_disables_the_named_servers() {
        let r = resolve(&workflow(Some(mcp(deny(&["x"]), &[])), None), &step());
        let mut l = listing(&[]);
        l.source = CatalogSource::Unavailable;
        let (out, d) = opencode_mcp("s", &r.mcp, &l).unwrap().unwrap();
        assert!(d.is_none());
        assert_eq!(
            out,
            vec![("x".to_string(), serde_json::json!({ "enabled": false }))]
        );
    }

    #[test]
    fn opencode_allow_degrades_on_an_unavailable_listing_and_fails_on_a_missing_server() {
        let r = resolve(&workflow(Some(mcp(allow(&["x"]), &[])), None), &step());
        let mut l = listing(&[]);
        l.source = CatalogSource::Unavailable;
        let (out, d) = opencode_mcp("s", &r.mcp, &l).unwrap().unwrap();
        assert!(out.is_empty() && d.unwrap().contains("could not be listed"));
        let e = opencode_mcp("s", &r.mcp, &listing(&[("a", Origin::User, true)])).unwrap_err();
        assert!(e.contains("'x'"), "{e}");
    }

    #[test]
    fn a_copilot_tools_list_keeps_the_servers_the_step_may_use() {
        let mut unavailable = listing(&[]);
        unavailable.source = CatalogSource::Unavailable;
        unavailable.note = Some("no config".into());
        // An allow names its servers and needs no listing.
        let r = resolve(
            &workflow(Some(mcp(allow(&["docs", "gh"]), &["docs"])), None),
            &step(),
        );
        assert_eq!(copilot_tool_servers(&r.mcp, None).unwrap(), ["docs", "gh"]);
        assert_eq!(
            copilot_tool_servers(&McpPolicy::Allow(vec![]), Some(&unavailable)).unwrap(),
            Vec::<String>::new()
        );
        // Otherwise every listed server and copilot's builtins, minus a deny.
        let l = listing(&[("a", Origin::User, false), ("b", Origin::User, false)]);
        assert_eq!(
            copilot_tool_servers(&McpPolicy::Unrestricted, Some(&l)).unwrap(),
            ["github-mcp-server", "githubiq", "a", "b"]
        );
        assert_eq!(
            copilot_tool_servers(
                &McpPolicy::Deny(vec!["a".into(), "githubiq".into()]),
                Some(&l)
            )
            .unwrap(),
            ["github-mcp-server", "b"]
        );
        // Without a listing the allowlist can't keep them, so it is not applied.
        for listed in [None, Some(&unavailable)] {
            let why = copilot_tool_servers(&McpPolicy::Unrestricted, listed).unwrap_err();
            assert!(why.contains("could not be listed"), "{why}");
        }
        let why = copilot_tool_servers(&McpPolicy::Unrestricted, Some(&unavailable)).unwrap_err();
        assert!(why.ends_with(": no config"), "{why}");
        // Read from config files only, the listing lacks plugin servers: not enough either.
        let mut from_files = listing(&[("a", Origin::User, false)]);
        from_files.note = Some(crate::adapters::harness_catalog::COPILOT_FILES_NOTE.into());
        for policy in [McpPolicy::Unrestricted, McpPolicy::Deny(vec!["a".into()])] {
            let why = copilot_tool_servers(&policy, Some(&from_files)).unwrap_err();
            assert!(why.contains("in full"), "{why}");
        }
        // An allow still needs no listing at all.
        let allow = McpPolicy::Allow(vec![AllowedServer::Harness { name: "a".into() }]);
        assert_eq!(
            copilot_tool_servers(&allow, Some(&from_files)).unwrap(),
            ["a"]
        );
    }
}
