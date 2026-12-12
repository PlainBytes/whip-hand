//! `degradations.ts`: the closed set of things whiphand can lose without
//! stopping (invariant 7), and how one renders.

/// Every degradation id with its label, in declaration order.
pub const DEGRADATIONS: &[(&str, &str)] = &[
    (
        "git-guard",
        "Read-only tree guard off (not a git repository)",
    ),
    ("diff", "Step diff unavailable"),
    ("await-state", "Await-state unavailable for this runner"),
    ("hooks", "Runner hooks dropped"),
    ("retention", "Old run directories could not be pruned"),
    ("workspace-identity", "Workspace identity not canonicalized"),
    ("process-containment", "Process containment unavailable"),
    ("stopped-tree", "Stopped-tree snapshot unavailable"),
    ("posix-shell", "No POSIX shell found"),
    ("git-wrapper", "git is a .cmd wrapper"),
    (
        "git-ownership",
        "git refuses this repository (dubious ownership)",
    ),
    (
        "long-path",
        "Workspace path leaves little headroom under 260 characters",
    ),
    (
        "worktree-sync",
        "Worktree started from the local base, not its upstream",
    ),
    (
        "agent-restrictions",
        "Agent restriction not enforceable for this runner",
    ),
    ("usage", "Session usage unavailable"),
    ("context-pack", "Context pack without the diff"),
    (
        "tools",
        "Built-in tool allowlist not enforced for this runner",
    ),
    ("budget", "Step budget not enforced by this runner"),
    ("run-budget", "Run budget counts some spawns as $0"),
    (
        "fallback-model",
        "Fallback model not supported by this runner",
    ),
];

pub fn is_degradation_id(value: &str) -> bool {
    DEGRADATIONS.iter().any(|(id, _)| *id == value)
}

/// One rendered line: `<label> — <reason>`, with the step when it is step-scoped.
pub fn degradation_line(capability: &str, reason: &str, step_id: Option<&str>) -> String {
    let label = DEGRADATIONS
        .iter()
        .find(|(id, _)| *id == capability)
        .map_or(capability, |(_, label)| label);
    let step = step_id.map(|s| format!(" [{s}]")).unwrap_or_default();
    format!("{label}{step} — {reason}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_restrictions_is_a_degradation_that_renders_its_label() {
        assert!(is_degradation_id("agent-restrictions"));
        assert_eq!(
            degradation_line("agent-restrictions", "no flag", Some("plan")),
            "Agent restriction not enforceable for this runner [plan] — no flag"
        );
    }

    #[test]
    fn an_unknown_capability_renders_as_its_raw_id() {
        assert!(!is_degradation_id("from-the-future"));
        assert_eq!(
            degradation_line("from-the-future", "newer engine", None),
            "from-the-future — newer engine"
        );
    }

    #[test]
    fn tools_is_a_degradation_that_renders_its_label() {
        assert!(is_degradation_id("tools"));
        assert_eq!(
            degradation_line("tools", "not listed", Some("review")),
            "Built-in tool allowlist not enforced for this runner [review] — not listed"
        );
    }

    #[test]
    fn budget_is_a_degradation_that_renders_its_label() {
        assert!(is_degradation_id("budget"));
        assert_eq!(
            degradation_line("budget", "no USD cost", Some("fix")),
            "Step budget not enforced by this runner [fix] — no USD cost"
        );
    }

    #[test]
    fn fallback_model_is_a_degradation_that_renders_its_label() {
        assert!(is_degradation_id("fallback-model"));
        assert_eq!(
            degradation_line("fallback-model", "no flag", Some("review")),
            "Fallback model not supported by this runner [review] — no flag"
        );
    }
}
