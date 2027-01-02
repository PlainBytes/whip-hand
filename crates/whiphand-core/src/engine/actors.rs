//! Turns each agent step's `actor:` into the `runner`, `model` and `effort` it names, once,
//! when a run starts. Everything after this sees only resolved steps, so the run's snapshot
//! records what it ran with and a resume does not follow later config changes.

use std::borrow::Cow;

use crate::config::WorkspaceConfig;
use crate::steps::disabled_ids;
use crate::types::{AgentStep, Step, Workflow};

/// `workflow` with every agent step given its runner and no `actor`. The step's own
/// `runner`, `model` and `effort` win over its actor's, and a step that names another runner
/// than its actor's takes nothing from the actor. With neither key, `defaults.runner`.
///
/// Refuses, one problem per step, an enabled step naming an actor `config` doesn't define. A
/// disabled one never runs, so it resolves as if it named none.
pub fn resolve_actors<'a>(
    workflow: &'a Workflow,
    config: &WorkspaceConfig,
) -> Result<Cow<'a, Workflow>, Vec<String>> {
    let mut resolved = Cow::Borrowed(workflow);
    if needs_resolving(&workflow.steps) {
        let disabled = disabled_ids(&workflow.steps);
        let mut problems = Vec::new();
        resolve_steps(&mut resolved.to_mut().steps, config, &mut |step, actor| {
            if !disabled.contains(&step.id) {
                let defined: Vec<&str> = config.actors.iter().map(|(name, _)| name).collect();
                problems.push(format!(
                    "step '{}': unknown actor '{actor}' (defined actors: {})",
                    step.id,
                    defined.join(", ")
                ));
            }
        });
        if !problems.is_empty() {
            return Err(problems);
        }
    }
    Ok(resolved)
}

fn needs_resolving(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step {
        Step::Agent(a) => a.actor.is_some() || a.runner.is_none(),
        Step::Loop(l) => needs_resolving(&l.steps),
        Step::Stages(s) => needs_resolving(&s.steps),
        _ => false,
    })
}

fn resolve_steps(
    steps: &mut [Step],
    config: &WorkspaceConfig,
    unknown: &mut impl FnMut(&AgentStep, &str),
) {
    for step in steps {
        match step {
            Step::Agent(a) => resolve_step(a, config, unknown),
            Step::Loop(l) => resolve_steps(&mut l.steps, config, unknown),
            Step::Stages(s) => resolve_steps(&mut s.steps, config, unknown),
            _ => {}
        }
    }
}

fn resolve_step(
    step: &mut AgentStep,
    config: &WorkspaceConfig,
    unknown: &mut impl FnMut(&AgentStep, &str),
) {
    let name = step.actor.take();
    let actor = name.as_deref().and_then(|name| {
        let actor = config.actors.get(name);
        if actor.is_none() {
            unknown(step, name);
        }
        actor
    });
    // Another harness's model and effort mean nothing to this step's runner.
    if let Some(actor) = actor.filter(|a| step.runner.as_ref().is_none_or(|r| *r == a.runner)) {
        step.runner = Some(actor.runner.clone());
        step.model = step.model.take().or_else(|| actor.model.clone());
        step.effort = step.effort.or(actor.effort);
    }
    if step.runner.is_none() {
        step.runner = Some(config.defaults.runner.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Actor, default_config};
    use crate::schema::parse_workflow;
    use crate::types::EffortLevel;

    fn config() -> WorkspaceConfig {
        let mut config = default_config();
        config.defaults.runner = "opencode".into();
        config.actors.insert(
            "reviewer".to_string(),
            Actor {
                runner: "copilot".into(),
                model: Some("actor-model".into()),
                effort: Some(EffortLevel::High),
            },
        );
        config
    }

    fn workflow(keys: &str) -> Workflow {
        parse_workflow(&format!(
            "name: w\nsteps:\n  - {{ id: a, {keys} mode: headless, writes: false, prompt: p, output: o }}\n"
        ))
        .unwrap()
    }

    type Resolved = (String, Option<String>, Option<EffortLevel>);

    fn resolved(keys: &str) -> Resolved {
        let workflow = workflow(keys);
        let out = resolve_actors(&workflow, &config()).unwrap();
        let Step::Agent(a) = &out.steps[0] else {
            panic!("an agent step")
        };
        assert_eq!(a.actor, None);
        (a.runner.clone().unwrap(), a.model.clone(), a.effort)
    }

    fn want(runner: &str, model: Option<&str>, effort: Option<EffortLevel>) -> Resolved {
        (runner.into(), model.map(str::to_string), effort)
    }

    #[test]
    fn an_actor_alone_supplies_all_three() {
        assert_eq!(
            resolved("actor: reviewer,"),
            want("copilot", Some("actor-model"), Some(EffortLevel::High))
        );
    }

    #[test]
    fn the_steps_model_and_effort_win() {
        assert_eq!(
            resolved("actor: reviewer, model: own,"),
            want("copilot", Some("own"), Some(EffortLevel::High))
        );
        assert_eq!(
            resolved("actor: reviewer, effort: low,"),
            want("copilot", Some("actor-model"), Some(EffortLevel::Low))
        );
    }

    #[test]
    fn a_different_step_runner_drops_the_actors_model_and_effort() {
        assert_eq!(
            resolved("actor: reviewer, runner: claude,"),
            want("claude", None, None)
        );
        assert_eq!(
            resolved("actor: reviewer, runner: claude, model: own,"),
            want("claude", Some("own"), None)
        );
    }

    #[test]
    fn the_same_step_runner_keeps_them() {
        assert_eq!(
            resolved("actor: reviewer, runner: copilot,"),
            want("copilot", Some("actor-model"), Some(EffortLevel::High))
        );
    }

    #[test]
    fn neither_key_uses_the_default_runner_with_the_steps_own_settings() {
        assert_eq!(resolved(""), want("opencode", None, None));
        assert_eq!(
            resolved("model: own, effort: max,"),
            want("opencode", Some("own"), Some(EffortLevel::Max))
        );
    }

    #[test]
    fn a_workflow_naming_every_runner_is_not_copied() {
        let workflow = workflow("runner: claude,");
        assert!(matches!(
            resolve_actors(&workflow, &config()),
            Ok(Cow::Borrowed(_))
        ));
    }

    #[test]
    fn unknown_actors_are_refused_only_on_enabled_steps_wherever_they_nest() {
        let workflow = parse_workflow(
            "name: w
steps:
  - id: l
    kind: loop
    until: c
    steps:
      - { id: a, actor: ghost, mode: headless, writes: true, prompt: p, output: o }
      - { id: c, kind: command, run: x, verdict: true }
  - { id: off, actor: gone, enabled: false, mode: headless, writes: false, prompt: p, output: o2 }
",
        )
        .unwrap();
        assert_eq!(
            resolve_actors(&workflow, &config()).unwrap_err(),
            [
                "step 'a': unknown actor 'ghost' (defined actors: planner, executor, reviewer, summarizer)"
            ]
        );
    }
}
