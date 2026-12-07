//! `run`'s `--mcp` / `--plugins` values, `[STEP=]SPEC`, as core's
//! [`RunRestrictionOverrides`]. Whether a step exists, and whether `inherit` makes
//! sense for its target, is core's to say (`apply_restriction_overrides`).

use whiphand_core::engine::run_overrides::{
    RestrictionOverride, RunRestrictionOverrides, TargetOverride,
};

/// `None` when neither flag was given. An error is a usage error naming the value.
pub fn parse_restriction_flags(
    mcp: &[String],
    plugins: &[String],
) -> Result<Option<RunRestrictionOverrides>, String> {
    let mut overrides = RunRestrictionOverrides::default();
    for (flag, values) in [("--mcp", mcp), ("--plugins", plugins)] {
        for value in values {
            let refuse = |why: String| format!("{flag} '{value}': {why}");
            let (step, spec) = match value.split_once('=') {
                Some((step, spec)) => (Some(step), spec),
                None => (None, value.as_str()),
            };
            if step == Some("") {
                return Err(refuse("empty step name before '='".into()));
            }
            let parsed = parse_spec(spec).map_err(refuse)?;
            let target = match step {
                None => overrides.workflow.get_or_insert_default(),
                Some(id) => {
                    if overrides.steps.get(id).is_none() {
                        overrides
                            .steps
                            .insert(id.to_string(), TargetOverride::default());
                    }
                    overrides.steps.get_mut(id).expect("just inserted")
                }
            };
            let slot = if flag == "--mcp" {
                &mut target.mcp
            } else {
                &mut target.plugins
            };
            if slot.replace(parsed).is_some() {
                let whose = step.map_or("the workflow".to_string(), |id| format!("step '{id}'"));
                return Err(refuse(format!("{whose} is already overridden by {flag}")));
            }
        }
    }
    Ok((!overrides.is_empty()).then_some(overrides))
}

fn parse_spec(spec: &str) -> Result<RestrictionOverride, String> {
    match spec {
        "all" => return Ok(RestrictionOverride::All),
        "inherit" => return Ok(RestrictionOverride::Inherit),
        "none" => return Ok(RestrictionOverride::Allow(Vec::new())),
        _ => {}
    }
    let unknown =
        || format!("unknown SPEC '{spec}'; use all, inherit, none, allow:<names> or deny:<names>");
    let (mode, list) = spec.split_once(':').ok_or_else(unknown)?;
    let build = match mode {
        "allow" => RestrictionOverride::Allow,
        "deny" => RestrictionOverride::Deny,
        _ => return Err(unknown()),
    };
    if list.trim().is_empty() {
        return Err(format!(
            "'{mode}:' names nothing; use none for an empty allow list"
        ));
    }
    let names: Vec<String> = list.split(',').map(|n| n.trim().to_string()).collect();
    if names.iter().any(String::is_empty) {
        return Err(format!("empty name in '{spec}'"));
    }
    Ok(build(names))
}

#[cfg(test)]
mod tests {
    use super::*;
    use RestrictionOverride::{All, Allow, Deny, Inherit};

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|s| s.to_string()).collect()
    }

    fn parse(mcp: &[&str], plugins: &[&str]) -> Result<Option<RunRestrictionOverrides>, String> {
        parse_restriction_flags(&strings(mcp), &strings(plugins))
    }

    #[test]
    fn no_flags_is_no_overrides() {
        assert_eq!(parse(&[], &[]), Ok(None));
    }

    #[test]
    fn each_spec_parses_for_the_workflow_and_for_a_step() {
        for (spec, expected) in [
            ("all", All),
            ("inherit", Inherit),
            ("none", Allow(Vec::new())),
            ("allow:a, b ", Allow(strings(&["a", "b"]))),
            ("deny:a", Deny(strings(&["a"]))),
        ] {
            let workflow = parse(&[spec], &[]).unwrap().unwrap();
            assert_eq!(
                workflow.workflow.unwrap().mcp.as_ref(),
                Some(&expected),
                "{spec}"
            );
            assert!(workflow.steps.get("s").is_none());

            let step = parse(&[], &[&format!("s={spec}")]).unwrap().unwrap();
            assert_eq!(step.workflow, None, "{spec}");
            let target = step.steps.get("s").unwrap();
            assert_eq!(target.plugins.as_ref(), Some(&expected), "{spec}");
            assert_eq!(target.mcp, None, "{spec}");
        }
    }

    #[test]
    fn targets_and_kinds_combine() {
        let o = parse(&["all", "s=none"], &["s=all"]).unwrap().unwrap();
        assert_eq!(o.workflow.unwrap().mcp, Some(All));
        let s = o.steps.get("s").unwrap();
        assert_eq!(s.mcp, Some(Allow(Vec::new())));
        assert_eq!(s.plugins, Some(All));
    }

    #[test]
    fn the_step_is_everything_before_the_first_equals() {
        let o = parse(&["s=allow:a=b"], &[]).unwrap().unwrap();
        assert_eq!(
            o.steps.get("s").unwrap().mcp,
            Some(Allow(strings(&["a=b"])))
        );
    }

    #[test]
    fn usage_errors_name_the_value() {
        for (value, why) in [
            ("some", "unknown SPEC"),
            ("only:a", "unknown SPEC"),
            ("All", "unknown SPEC"),
            ("", "unknown SPEC"),
            ("s=", "unknown SPEC"),
            ("=all", "empty step name"),
            ("allow:", "use none"),
            ("s=deny: ", "use none"),
            ("allow:a,", "empty name"),
            ("deny:a,,b", "empty name"),
        ] {
            let message = parse(&[value], &[]).unwrap_err();
            assert!(message.contains(why), "{value}: {message}");
            assert!(
                message.starts_with(&format!("--mcp '{value}': ")),
                "{message}"
            );
        }
    }

    #[test]
    fn a_target_and_kind_given_twice_is_refused() {
        let message = parse(&["all", "none"], &[]).unwrap_err();
        assert!(
            message.starts_with("--mcp 'none': the workflow is already"),
            "{message}"
        );
        let message = parse(&[], &["s=all", "s=all"]).unwrap_err();
        assert!(
            message.starts_with("--plugins 's=all': step 's' is already"),
            "{message}"
        );
    }
}
