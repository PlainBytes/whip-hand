//! A single run's overrides of a workflow's `mcp:` / `plugins:` restrictions, patched
//! onto the parsed [`Workflow`] so [`restrictions::resolve`] needs no notion of them.
//!
//! [`restrictions::resolve`]: crate::engine::restrictions::resolve

use crate::js::Record;
use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::types::{McpSettings, PluginSettings, Restriction, Step, Workflow};

/// What one run sets for one kind (`mcp` or `plugins`) of one target.
#[derive(Clone, Debug, PartialEq)]
pub enum RestrictionOverride {
    /// No restriction, even where the workflow has one.
    All,
    /// Steps only: drop the step's own setting, so it uses the workflow's.
    Inherit,
    Allow(Vec<String>),
    Deny(Vec<String>),
}

impl RestrictionOverride {
    fn to_js(&self) -> JsValue {
        let (mode, names) = match self {
            RestrictionOverride::All => ("all", None),
            RestrictionOverride::Inherit => ("inherit", None),
            RestrictionOverride::Allow(names) => ("allow", Some(names)),
            RestrictionOverride::Deny(names) => ("deny", Some(names)),
        };
        let mut o = JsObject::new();
        o.set("mode", mode);
        if let Some(names) = names {
            let names: Vec<JsValue> = names.iter().map(JsValue::from).collect();
            o.set("names", names);
        }
        JsValue::Obj(o)
    }

    /// `None` for anything that is not one of the four modes.
    fn from_js(value: &JsValue) -> Option<RestrictionOverride> {
        let names = || {
            value
                .get("names")
                .as_arr()
                .unwrap_or(&[])
                .iter()
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect()
        };
        match value.get("mode").as_str()? {
            "all" => Some(RestrictionOverride::All),
            "inherit" => Some(RestrictionOverride::Inherit),
            "allow" => Some(RestrictionOverride::Allow(names())),
            "deny" => Some(RestrictionOverride::Deny(names())),
            _ => None,
        }
    }
}

/// The overrides of one target; `None` leaves that kind as the workflow wrote it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TargetOverride {
    pub mcp: Option<RestrictionOverride>,
    pub plugins: Option<RestrictionOverride>,
}

impl TargetOverride {
    fn is_empty(&self) -> bool {
        self.mcp.is_none() && self.plugins.is_none()
    }

    fn merge(&mut self, later: &TargetOverride) {
        if later.mcp.is_some() {
            self.mcp.clone_from(&later.mcp);
        }
        if later.plugins.is_some() {
            self.plugins.clone_from(&later.plugins);
        }
    }

    fn to_js(&self) -> JsValue {
        let mut o = JsObject::new();
        for (kind, value) in self.kinds() {
            o.set(kind, value.to_js());
        }
        JsValue::Obj(o)
    }

    fn from_js(value: &JsValue) -> TargetOverride {
        TargetOverride {
            mcp: RestrictionOverride::from_js(value.get("mcp")),
            plugins: RestrictionOverride::from_js(value.get("plugins")),
        }
    }

    /// The kinds this target sets, with the name problems use for each.
    fn kinds(&self) -> impl Iterator<Item = (&'static str, &RestrictionOverride)> {
        [("mcp", &self.mcp), ("plugins", &self.plugins)]
            .into_iter()
            .filter_map(|(kind, value)| value.as_ref().map(|v| (kind, v)))
    }
}

/// Everything one run overrides: the workflow's own settings, and single agent steps'
/// (keyed by step id).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunRestrictionOverrides {
    pub workflow: Option<TargetOverride>,
    pub steps: Record<TargetOverride>,
}

impl RunRestrictionOverrides {
    /// True when no target sets any kind.
    pub fn is_empty(&self) -> bool {
        self.workflow.as_ref().is_none_or(TargetOverride::is_empty)
            && self.steps.iter().all(|(_, target)| target.is_empty())
    }

    /// The manifest's `restrictionOverrides`. A target that sets no kind is left out.
    pub fn to_js(&self) -> JsValue {
        let mut o = JsObject::new();
        if let Some(target) = self.workflow.as_ref().filter(|t| !t.is_empty()) {
            o.set("workflow", target.to_js());
        }
        let mut steps = JsObject::new();
        for (id, target) in self.steps.iter().filter(|(_, t)| !t.is_empty()) {
            steps.set(id, target.to_js());
        }
        if !steps.is_empty() {
            o.set("steps", steps);
        }
        JsValue::Obj(o)
    }

    /// Reads [`to_js`](Self::to_js) back; an absent value is no overrides.
    pub fn from_js(value: &JsValue) -> Self {
        let mut overrides = Self::default();
        let workflow = TargetOverride::from_js(value.get("workflow"));
        overrides.workflow = (!workflow.is_empty()).then_some(workflow);
        for (id, target) in value
            .get("steps")
            .as_obj()
            .into_iter()
            .flat_map(|o| o.iter())
        {
            let target = TargetOverride::from_js(target);
            if !target.is_empty() {
                overrides.steps.insert(id.to_string(), target);
            }
        }
        overrides
    }

    /// Per target and per kind, a value `later` sets replaces this one's; what `later`
    /// leaves unset is kept.
    pub fn merge(&mut self, later: &RunRestrictionOverrides) {
        if let Some(target) = later.workflow.as_ref().filter(|t| !t.is_empty()) {
            self.workflow
                .get_or_insert_with(TargetOverride::default)
                .merge(target);
        }
        for (id, target) in later.steps.iter().filter(|(_, t)| !t.is_empty()) {
            match self.steps.get_mut(id) {
                Some(current) => current.merge(target),
                None => self.steps.insert(id.to_string(), target.clone()),
            }
        }
    }
}

/// Patches `workflow` with `overrides`. All or nothing: on any problem every one is
/// returned and the workflow is not touched. `mcp.servers` is never changed. A target
/// that sets no kind is ignored, whatever its step id.
pub fn apply_restriction_overrides(
    workflow: &mut Workflow,
    overrides: &RunRestrictionOverrides,
) -> Result<(), Vec<String>> {
    // Patch a copy, so a problem found late cannot leave an earlier patch behind.
    let mut patched = workflow.clone();
    let mut problems = Vec::new();

    if let Some(target) = &overrides.workflow {
        for (kind, value) in target.kinds() {
            check_names("workflow", kind, value, &mut problems);
            if *value == RestrictionOverride::Inherit {
                problems.push(format!("workflow: {kind}: `inherit` applies to steps only"));
            }
        }
        patch_workflow(&mut patched, target);
    }

    for (id, target) in overrides.steps.iter() {
        let label = format!("step '{id}'");
        for (kind, value) in target.kinds() {
            check_names(&label, kind, value, &mut problems);
        }
        if target.is_empty() {
            continue;
        }
        match find_step_mut(&mut patched.steps, id) {
            Some(Step::Agent(agent)) => {
                if let Some(value) = &target.mcp {
                    agent.mcp = step_restriction(value).map(|restriction| McpSettings {
                        servers: None,
                        restriction: Some(restriction),
                    });
                }
                if let Some(value) = &target.plugins {
                    agent.plugins = step_restriction(value).map(|restriction| PluginSettings {
                        restriction: Some(restriction),
                    });
                }
            }
            Some(other) => {
                let found = other.kind();
                for (kind, _) in target.kinds() {
                    problems.push(format!(
                        "{label}: {kind}: only agent steps can be overridden, \
                         and this is a {found} step"
                    ));
                }
            }
            None => {
                for (kind, _) in target.kinds() {
                    problems.push(format!("{label}: {kind}: the workflow has no such step"));
                }
            }
        }
    }

    if !problems.is_empty() {
        return Err(problems);
    }
    *workflow = patched;
    Ok(())
}

fn check_names(label: &str, kind: &str, value: &RestrictionOverride, problems: &mut Vec<String>) {
    let (list, names) = match value {
        RestrictionOverride::Allow(names) => ("allow", names),
        RestrictionOverride::Deny(names) => ("deny", names),
        RestrictionOverride::All | RestrictionOverride::Inherit => return,
    };
    if names.iter().any(String::is_empty) {
        problems.push(format!(
            "{label}: {kind}: the {list} list has an empty name"
        ));
    }
}

fn patch_workflow(workflow: &mut Workflow, target: &TargetOverride) {
    // `Inherit` is a problem the caller has already recorded; it patches nothing.
    match &target.mcp {
        None | Some(RestrictionOverride::Inherit) => {}
        Some(RestrictionOverride::All) => {
            if let Some(mcp) = &mut workflow.mcp {
                mcp.restriction = None;
                if mcp.servers.is_none() {
                    workflow.mcp = None;
                }
            }
        }
        Some(value) => {
            workflow
                .mcp
                .get_or_insert(McpSettings {
                    servers: None,
                    restriction: None,
                })
                .restriction = step_restriction(value);
        }
    }
    match &target.plugins {
        None | Some(RestrictionOverride::Inherit) => {}
        Some(RestrictionOverride::All) => workflow.plugins = None,
        Some(value) => {
            workflow.plugins = Some(PluginSettings {
                restriction: step_restriction(value),
            });
        }
    }
}

/// The restriction a step's block holds for `value`; `None` means no block. `deny: []`
/// is how a step says "all" over a workflow restriction.
fn step_restriction(value: &RestrictionOverride) -> Option<Restriction> {
    match value {
        RestrictionOverride::All => Some(Restriction::Deny(Vec::new())),
        RestrictionOverride::Inherit => None,
        RestrictionOverride::Allow(names) => Some(Restriction::Allow(names.clone())),
        RestrictionOverride::Deny(names) => Some(Restriction::Deny(names.clone())),
    }
}

/// The step with `id` at any depth, loop and stage bodies included.
fn find_step_mut<'a>(steps: &'a mut [Step], id: &str) -> Option<&'a mut Step> {
    for step in steps {
        if step.id() == id {
            return Some(step);
        }
        let body = match step {
            Step::Loop(l) => &mut l.steps,
            Step::Stages(s) => &mut s.steps,
            _ => continue,
        };
        if let Some(found) = find_step_mut(body, id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::common::test_support;
    use crate::engine::restrictions::{
        AllowedServer, McpPolicy, PluginPolicy, resolve, resolve_all,
    };
    use crate::types::{CommandStep, LoopStep, McpServerDef, StagesStep, StepMode};

    use RestrictionOverride::{All, Allow, Deny, Inherit};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn server() -> McpServerDef {
        McpServerDef::Stdio {
            command: "s-server".into(),
            args: None,
            env: None,
        }
    }

    fn mcp(restriction: Restriction) -> McpSettings {
        McpSettings {
            servers: None,
            restriction: Some(restriction),
        }
    }

    fn plugins(restriction: Restriction) -> PluginSettings {
        PluginSettings {
            restriction: Some(restriction),
        }
    }

    fn agent(id: &str) -> Step {
        let mut step = test_support::step("claude", StepMode::Headless);
        step.id = id.into();
        Step::Agent(step)
    }

    /// `mcp: { allow: [a], servers: { s } }` and `plugins: { allow: [p] }`, with agent
    /// steps `plain`, `own` (its own `allow: []`), `looped` and `staged`, and a command.
    fn workflow() -> Workflow {
        let mut own = test_support::step("claude", StepMode::Headless);
        own.id = "own".into();
        own.mcp = Some(mcp(Restriction::Allow(Vec::new())));
        own.plugins = Some(plugins(Restriction::Allow(names(&["q"]))));
        let command = Step::Command(CommandStep {
            id: "cmd".into(),
            inputs: None,
            verdict: None,
            enabled: None,
            run: "true".into(),
            shell: None,
            cwd: None,
            env: None,
            timeout_ms: None,
            expect_exit: None,
            output: None,
        });
        let looped = Step::Loop(LoopStep {
            id: "loop".into(),
            steps: vec![agent("looped")],
            until: "looped".into(),
            max_iterations: None,
            on_exhausted: None,
            enabled: None,
        });
        let stages = Step::Stages(StagesStep {
            id: "stages".into(),
            items: "plain".into(),
            steps: vec![agent("staged")],
            max_retries: None,
            replan: None,
            enabled: None,
        });
        Workflow {
            version: None,
            name: "w".into(),
            description: None,
            inputs: None,
            on_findings: None,
            worktree: None,
            mcp: Some(McpSettings {
                servers: Some([("s".to_string(), server())].into_iter().collect()),
                restriction: Some(Restriction::Allow(names(&["a"]))),
            }),
            plugins: Some(plugins(Restriction::Allow(names(&["p"])))),
            context: None,
            budget: None,
            steps: vec![agent("plain"), Step::Agent(own), command, looped, stages],
        }
    }

    fn target(
        mcp: Option<RestrictionOverride>,
        plugins: Option<RestrictionOverride>,
    ) -> TargetOverride {
        TargetOverride { mcp, plugins }
    }

    fn for_workflow(t: TargetOverride) -> RunRestrictionOverrides {
        RunRestrictionOverrides {
            workflow: Some(t),
            ..Default::default()
        }
    }

    fn for_step(id: &str, t: TargetOverride) -> RunRestrictionOverrides {
        RunRestrictionOverrides {
            workflow: None,
            steps: [(id.to_string(), t)].into_iter().collect(),
        }
    }

    fn applied(overrides: &RunRestrictionOverrides) -> Workflow {
        let mut w = workflow();
        apply_restriction_overrides(&mut w, overrides).unwrap();
        w
    }

    fn mcp_of(w: &Workflow, id: &str) -> McpPolicy {
        resolve_all(w).get(id).unwrap().mcp.clone()
    }

    fn plugins_of(w: &Workflow, id: &str) -> PluginPolicy {
        resolve_all(w).get(id).unwrap().plugins.clone()
    }

    fn harness_allow(name: &str) -> McpPolicy {
        McpPolicy::Allow(vec![AllowedServer::Harness { name: name.into() }])
    }

    #[test]
    fn workflow_all_lifts_the_restriction_and_keeps_servers() {
        let w = applied(&for_workflow(target(Some(All), Some(All))));
        let block = w.mcp.as_ref().unwrap();
        assert!(block.servers.as_ref().unwrap().contains_key("s"));
        assert_eq!(block.restriction, None);
        assert_eq!(w.plugins, None);
        assert_eq!(mcp_of(&w, "plain"), McpPolicy::Unrestricted);
        assert_eq!(plugins_of(&w, "plain"), PluginPolicy::Unrestricted);
        // A step's own setting still replaces the workflow's.
        assert_eq!(mcp_of(&w, "own"), McpPolicy::Allow(Vec::new()));
        assert_eq!(plugins_of(&w, "own"), PluginPolicy::Allow(names(&["q"])));
    }

    #[test]
    fn workflow_all_drops_an_mcp_block_without_servers() {
        let mut w = workflow();
        w.mcp = Some(mcp(Restriction::Allow(names(&["a"]))));
        let all = for_workflow(target(Some(All), None));
        apply_restriction_overrides(&mut w, &all).unwrap();
        assert_eq!(w.mcp, None);
        assert_eq!(mcp_of(&w, "plain"), McpPolicy::Unrestricted);
        // And with no block at all there is nothing to add.
        apply_restriction_overrides(&mut w, &all).unwrap();
        assert_eq!(w.mcp, None);
    }

    #[test]
    fn workflow_allow_and_deny_set_the_lists() {
        let w = applied(&for_workflow(target(
            Some(Allow(names(&["s"]))),
            Some(Deny(names(&["x"]))),
        )));
        let Step::Agent(plain) = &w.steps[0] else {
            panic!("plain is an agent step");
        };
        let resolved = resolve(&w, plain);
        assert_eq!(
            resolved.mcp,
            McpPolicy::Allow(vec![AllowedServer::Workflow {
                name: "s".into(),
                def: server(),
            }])
        );
        assert_eq!(resolved.plugins, PluginPolicy::Deny(names(&["x"])));

        let w = applied(&for_workflow(target(
            Some(Deny(names(&["d"]))),
            Some(Allow(names(&["y"]))),
        )));
        assert!(w.mcp.as_ref().unwrap().servers.is_some());
        assert_eq!(mcp_of(&w, "plain"), McpPolicy::Deny(names(&["d"])));
        assert_eq!(plugins_of(&w, "plain"), PluginPolicy::Allow(names(&["y"])));
    }

    #[test]
    fn workflow_allow_and_deny_create_missing_blocks() {
        let mut w = workflow();
        w.mcp = None;
        w.plugins = None;
        let overrides = for_workflow(target(
            Some(Allow(names(&["a"]))),
            Some(Allow(names(&["p"]))),
        ));
        apply_restriction_overrides(&mut w, &overrides).unwrap();
        assert_eq!(mcp_of(&w, "plain"), harness_allow("a"));
        assert_eq!(plugins_of(&w, "plain"), PluginPolicy::Allow(names(&["p"])));
    }

    #[test]
    fn step_all_replaces_the_workflow_restriction() {
        let w = applied(&for_step("own", target(Some(All), Some(All))));
        assert_eq!(mcp_of(&w, "own"), McpPolicy::Unrestricted);
        assert_eq!(plugins_of(&w, "own"), PluginPolicy::Unrestricted);
        assert_eq!(w.mcp, workflow().mcp);
        assert_eq!(w.plugins, workflow().plugins);
        assert_eq!(mcp_of(&w, "plain"), harness_allow("a"));
    }

    #[test]
    fn step_inherit_falls_back_to_the_workflow() {
        let w = applied(&for_step("own", target(Some(Inherit), Some(Inherit))));
        assert_eq!(mcp_of(&w, "own"), harness_allow("a"));
        assert_eq!(plugins_of(&w, "own"), PluginPolicy::Allow(names(&["p"])));
    }

    #[test]
    fn step_allow_and_deny_set_the_lists_and_one_kind_leaves_the_other() {
        let w = applied(&for_step("own", target(Some(Deny(names(&["d"]))), None)));
        assert_eq!(mcp_of(&w, "own"), McpPolicy::Deny(names(&["d"])));
        assert_eq!(plugins_of(&w, "own"), PluginPolicy::Allow(names(&["q"])));

        let w = applied(&for_step("own", target(None, Some(Deny(names(&["x"]))))));
        assert_eq!(mcp_of(&w, "own"), McpPolicy::Allow(Vec::new()));
        assert_eq!(plugins_of(&w, "own"), PluginPolicy::Deny(names(&["x"])));

        let w = applied(&for_step(
            "plain",
            target(Some(Allow(names(&["b"]))), Some(Allow(names(&["y"])))),
        ));
        assert_eq!(mcp_of(&w, "plain"), harness_allow("b"));
        assert_eq!(plugins_of(&w, "plain"), PluginPolicy::Allow(names(&["y"])));
    }

    #[test]
    fn a_step_inside_a_loop_can_be_targeted() {
        let w = applied(&for_step("looped", target(Some(All), None)));
        assert_eq!(mcp_of(&w, "looped"), McpPolicy::Unrestricted);
        assert_eq!(mcp_of(&w, "staged"), harness_allow("a"));
    }

    #[test]
    fn a_step_inside_stages_can_be_targeted() {
        let w = applied(&for_step("staged", target(None, Some(All))));
        assert_eq!(plugins_of(&w, "staged"), PluginPolicy::Unrestricted);
        assert_eq!(plugins_of(&w, "looped"), PluginPolicy::Allow(names(&["p"])));
    }

    fn problems(overrides: &RunRestrictionOverrides) -> Vec<String> {
        let mut w = workflow();
        let found = apply_restriction_overrides(&mut w, overrides).unwrap_err();
        assert_eq!(w, workflow());
        found
    }

    fn assert_one(overrides: &RunRestrictionOverrides, target: &str, kind: &str) {
        let found = problems(overrides);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with(&format!("{target}: {kind}: ")),
            "{found:?}"
        );
    }

    #[test]
    fn each_problem_names_its_target_and_kind() {
        assert_one(
            &for_step("nope", target(Some(All), None)),
            "step 'nope'",
            "mcp",
        );
        assert_one(
            &for_step("cmd", target(None, Some(All))),
            "step 'cmd'",
            "plugins",
        );
        assert_one(
            &for_step("loop", target(Some(All), None)),
            "step 'loop'",
            "mcp",
        );
        assert_one(
            &for_workflow(target(Some(Inherit), None)),
            "workflow",
            "mcp",
        );
        assert_one(
            &for_workflow(target(None, Some(Inherit))),
            "workflow",
            "plugins",
        );
        assert_one(
            &for_workflow(target(Some(Allow(names(&["a", ""]))), None)),
            "workflow",
            "mcp",
        );
        assert_one(
            &for_step("plain", target(None, Some(Deny(names(&[""]))))),
            "step 'plain'",
            "plugins",
        );
    }

    #[test]
    fn all_problems_are_collected_and_nothing_is_applied() {
        let mut overrides = for_workflow(target(Some(All), Some(Inherit)));
        overrides
            .steps
            .insert("own".into(), target(Some(All), None));
        overrides
            .steps
            .insert("nope".into(), target(Some(All), Some(All)));
        // `problems` asserts the workflow is unchanged despite the valid overrides.
        assert_eq!(problems(&overrides).len(), 3);
    }

    #[test]
    fn is_empty_means_no_target_sets_a_kind() {
        assert!(RunRestrictionOverrides::default().is_empty());
        assert!(for_workflow(TargetOverride::default()).is_empty());
        assert!(for_step("nope", TargetOverride::default()).is_empty());
        assert!(!for_workflow(target(Some(All), None)).is_empty());
        assert!(!for_step("own", target(None, Some(All))).is_empty());
        let w = applied(&for_step("nope", TargetOverride::default()));
        assert_eq!(w, workflow());
    }

    #[test]
    fn merge_replaces_per_target_and_kind_and_keeps_the_rest() {
        let mut first = for_workflow(target(Some(All), Some(All)));
        first
            .steps
            .insert("own".into(), target(Some(All), Some(Inherit)));
        first.steps.insert("plain".into(), target(Some(All), None));

        let mut later = for_workflow(target(Some(Deny(names(&["d"]))), None));
        later
            .steps
            .insert("own".into(), target(None, Some(Allow(names(&["y"])))));
        later
            .steps
            .insert("looped".into(), target(Some(Inherit), None));
        first.merge(&later);

        assert_eq!(
            first.workflow,
            Some(target(Some(Deny(names(&["d"]))), Some(All)))
        );
        assert_eq!(
            first.steps.get("own"),
            Some(&target(Some(All), Some(Allow(names(&["y"])))))
        );
        assert_eq!(first.steps.get("plain"), Some(&target(Some(All), None)));
        assert_eq!(
            first.steps.get("looped"),
            Some(&target(Some(Inherit), None))
        );

        let w = applied(&first);
        assert_eq!(mcp_of(&w, "plain"), McpPolicy::Unrestricted);
        assert_eq!(mcp_of(&w, "own"), McpPolicy::Unrestricted);
        assert_eq!(plugins_of(&w, "own"), PluginPolicy::Allow(names(&["y"])));
        assert_eq!(mcp_of(&w, "staged"), McpPolicy::Deny(names(&["d"])));
    }

    #[test]
    fn merge_into_nothing_takes_the_later_value() {
        let mut first = RunRestrictionOverrides::default();
        first.merge(&for_workflow(TargetOverride::default()));
        assert_eq!(first, RunRestrictionOverrides::default());
        let later = for_workflow(target(None, Some(All)));
        first.merge(&later);
        assert_eq!(first, later);
    }

    #[test]
    fn the_manifest_value_has_the_documented_shape_and_round_trips() {
        let mut overrides = RunRestrictionOverrides {
            workflow: Some(target(Some(All), Some(Deny(names(&["p"]))))),
            ..Default::default()
        };
        overrides
            .steps
            .insert("a".into(), target(Some(Allow(Vec::new())), None));
        overrides
            .steps
            .insert("b".into(), target(None, Some(Inherit)));
        let value = overrides.to_js();
        assert_eq!(
            crate::jsval::stringify_compact(&value),
            r#"{"workflow":{"mcp":{"mode":"all"},"plugins":{"mode":"deny","names":["p"]}},"steps":{"a":{"mcp":{"mode":"allow","names":[]}},"b":{"plugins":{"mode":"inherit"}}}}"#
        );
        assert_eq!(RunRestrictionOverrides::from_js(&value), overrides);
    }

    #[test]
    fn empty_targets_are_not_recorded() {
        let mut overrides = RunRestrictionOverrides {
            workflow: Some(TargetOverride::default()),
            ..Default::default()
        };
        overrides
            .steps
            .insert("a".into(), TargetOverride::default());
        assert_eq!(crate::jsval::stringify_compact(&overrides.to_js()), "{}");
        assert_eq!(
            RunRestrictionOverrides::from_js(&JsValue::Undefined),
            RunRestrictionOverrides::default()
        );
    }
}
