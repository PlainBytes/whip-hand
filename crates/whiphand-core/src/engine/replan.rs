//! The words a replan round says to the planning loop and to a stage built again
//! (pure text; the runner decides who hears them).

use crate::template::Stage;

/// What a planning-loop agent is told for one replan round, in this order: who rejected
/// what, where the feedback is, that it outranks the plan, what stays as it is, and the
/// state of the tree.
///
/// `accepted` holds the stage files already accepted and committed, in stage order.
pub fn replan_note(
    stage: &Stage,
    gate: &str,
    feedback: Option<&str>,
    accepted: &[String],
) -> String {
    let mut parts = vec![format!(
        "A human rejected stage {} of {} ('{}') at '{gate}'.",
        stage.index, stage.total, stage.title
    )];
    parts.push(match feedback {
        Some(path) => format!("Their feedback is at {path}."),
        None => "They left no feedback.".to_string(),
    });
    parts.push(
        "The feedback outranks the current plan: rework the plan from this stage on to follow it."
            .to_string(),
    );
    parts.push(if accepted.is_empty() {
        "No stage has been accepted and committed yet.".to_string()
    } else {
        format!(
            "These stages are already accepted and committed, so their stage files must stay as they are: {}.",
            accepted.join(", ")
        )
    });
    parts.push(
        "The rejected attempt's changes are still uncommitted in the working tree.".to_string(),
    );
    parts.join(" ")
}

/// What the implementer of a stage built again after a replan is told.
pub fn rebuilt_stage_note() -> String {
    "This stage was replanned after a human rejected it. The stage file is the reworked plan. The previous attempt's changes are in the working tree.".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> Stage {
        Stage {
            index: 2,
            total: 4,
            id: "02-x".into(),
            title: "Build X".into(),
            path: "plans/02-x.md".into(),
        }
    }

    #[test]
    fn note_with_feedback_and_several_accepted() {
        let note = replan_note(
            &stage(),
            "accept",
            Some("runs/r/accept.md"),
            &["plans/01-a.md".to_string(), "plans/00-z.md".to_string()],
        );
        assert_eq!(
            note,
            "A human rejected stage 2 of 4 ('Build X') at 'accept'. \
             Their feedback is at runs/r/accept.md. \
             The feedback outranks the current plan: rework the plan from this stage on to follow it. \
             These stages are already accepted and committed, so their stage files must stay as they are: plans/01-a.md, plans/00-z.md. \
             The rejected attempt's changes are still uncommitted in the working tree."
        );
    }

    #[test]
    fn note_without_feedback_and_no_accepted_stages() {
        let note = replan_note(&stage(), "accept", None, &[]);
        assert!(note.contains("They left no feedback."));
        assert!(note.contains("No stage has been accepted and committed yet."));
        assert!(!note.contains("must stay as they are"));
    }

    #[test]
    fn note_points_come_in_order() {
        let note = replan_note(&stage(), "g", Some("f.md"), &["plans/01-a.md".into()]);
        let at = |needle: &str| {
            note.find(needle)
                .unwrap_or_else(|| panic!("missing {needle}"))
        };
        let order = [
            at("rejected stage 2 of 4"),
            at("feedback is at f.md"),
            at("outranks the current plan"),
            at("plans/01-a.md"),
            at("still uncommitted"),
        ];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    }

    #[test]
    fn rebuilt_note_says_what_happened() {
        let note = rebuilt_stage_note();
        assert!(note.contains("replanned after a human rejected it"));
        assert!(note.contains("reworked plan"));
        assert!(note.contains("previous attempt's changes are in the working tree"));
    }
}
