//! `whiphand migrate`: rewrites a workflow file into the current format
//! without changing what it does.
//!
//! Each rule looks at the parsed document and answers with span edits (byte
//! ranges of the text and what replaces them). The edits are applied to the
//! text itself, so every byte outside them survives: comments, quoting, key
//! order, blank lines and line endings. After each rule the result is
//! validated again and must parse to the same [`Workflow`] as the input,
//! `version` aside; a rewrite that would change anything else is refused.
//!
//! The only rule today stamps `version: 1`. When a later format deprecates a
//! form, a rule that rewrites it joins [`RULES`].

use std::ops::Range;

use saphyr_parser::{Event, Parser};

use crate::raw::{Raw, parse_yaml};
use crate::schema::{WORKFLOW_FORMAT_VERSION, newer_format_problem, validate_workflow_draft};
use crate::types::Workflow;

/// A workflow rewritten into the current format.
#[derive(Clone, Debug, PartialEq)]
pub struct Migrated {
    /// The new file text.
    pub text: String,
    /// What changed, one line per rule that rewrote something.
    pub changes: Vec<String>,
}

/// Why a workflow was left as it is.
#[derive(Clone, Debug, PartialEq)]
pub enum MigrateRefusal {
    /// The text is not YAML; the parser's message.
    Yaml(String),
    /// The workflow does not validate; these are its problems.
    Invalid(Vec<String>),
    /// The file declares a newer format than this build reads: the upgrade problem.
    Newer(String),
    /// The file is valid, but a rewrite could not be made safely as it is written.
    Unsafe(String),
}

impl std::fmt::Display for MigrateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MigrateRefusal::Yaml(e) => write!(f, "YAML parse error: {e}"),
            MigrateRefusal::Invalid(problems) => {
                write!(f, "invalid workflow:\n  - {}", problems.join("\n  - "))
            }
            MigrateRefusal::Newer(problem) | MigrateRefusal::Unsafe(problem) => {
                f.write_str(problem)
            }
        }
    }
}

impl std::error::Error for MigrateRefusal {}

/// Rewrites a workflow file's text into the current format. `None` means the
/// file is already up to date.
pub fn migrate_workflow_text(text: &str) -> Result<Option<Migrated>, MigrateRefusal> {
    migrate_with(text, RULES)
}

/// One replacement: `range` (bytes of the text the rule saw) becomes `text`.
/// An empty range inserts.
#[derive(Clone, Debug, PartialEq)]
struct Edit {
    range: Range<usize>,
    text: String,
}

/// What one rule rewrites, and the line that tells the user about it.
#[derive(Clone, Debug, PartialEq)]
struct Change {
    description: String,
    edits: Vec<Edit>,
}

/// A rule: `None` when the document has nothing for it to rewrite.
type Rule = fn(&Document) -> Result<Option<Change>, MigrateRefusal>;

/// Applied in order, each to the result of the one before.
const RULES: &[Rule] = &[stamp_version];

/// A parsed node with its place in the text, in bytes.
#[derive(Clone, Debug)]
struct Node {
    /// At the node's anchor or tag when it has one, else its first byte.
    start: usize,
    end: usize,
    /// It carries an anchor (`&name`), so an alias elsewhere may repeat it.
    anchored: bool,
    /// Written in flow style (`{ ... }` or `[ ... ]`).
    flow: bool,
    value: NodeValue,
}

#[derive(Clone, Debug)]
enum NodeValue {
    Scalar(String),
    Seq(Vec<Node>),
    Map(Vec<(Node, Node)>),
    /// `*name`: repeats an anchored node.
    Alias,
}

impl Node {
    fn entries(&self) -> &[(Node, Node)] {
        match &self.value {
            NodeValue::Map(entries) => entries,
            _ => &[],
        }
    }

    #[cfg(test)]
    fn items(&self) -> &[Node] {
        match &self.value {
            NodeValue::Seq(items) => items,
            _ => &[],
        }
    }

    fn scalar(&self) -> Option<&str> {
        match &self.value {
            NodeValue::Scalar(s) => Some(s),
            _ => None,
        }
    }

    /// The value under a scalar key of a mapping.
    fn get(&self, key: &str) -> Option<&Node> {
        self.entries()
            .iter()
            .find(|(k, _)| k.scalar() == Some(key))
            .map(|(_, v)| v)
    }

    /// The outermost anchored or alias node an edit of `range` would touch.
    fn shared_in(&self, range: &Range<usize>) -> Option<&Node> {
        let touches = if range.is_empty() {
            self.start <= range.start && range.start < self.end
        } else {
            range.start < self.end && self.start < range.end
        };
        if !touches {
            return None;
        }
        if self.anchored || matches!(self.value, NodeValue::Alias) {
            return Some(self);
        }
        match &self.value {
            NodeValue::Seq(items) => items.iter().find_map(|n| n.shared_in(range)),
            NodeValue::Map(entries) => entries
                .iter()
                .find_map(|(k, v)| k.shared_in(range).or_else(|| v.shared_in(range))),
            _ => None,
        }
    }
}

/// A workflow file's text and its parsed tree, for rules to read.
struct Document<'a> {
    text: &'a str,
    root: Node,
}

enum Frame {
    Seq(Node, Vec<Node>),
    Map(Node, Vec<(Node, Node)>, Option<Node>),
}

impl<'a> Document<'a> {
    fn parse(text: &'a str) -> Result<Self, MigrateRefusal> {
        // The parser counts characters; edits need bytes.
        let mut bytes: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        bytes.push(text.len());
        let at = |index: usize| bytes.get(index).copied().unwrap_or(text.len());

        let mut stack: Vec<Frame> = Vec::new();
        let mut root = None;
        for event in Parser::new_from_str(text) {
            let (event, span) = event.map_err(|e| MigrateRefusal::Yaml(e.to_string()))?;
            let (start, end) = (at(span.start.index()), at(span.end.index()));
            let open = |anchor: usize| Node {
                start,
                end,
                anchored: anchor > 0,
                flow: false,
                value: NodeValue::Alias,
            };
            let node = match event {
                Event::SequenceStart(anchor, _) => {
                    stack.push(Frame::Seq(open(anchor), Vec::new()));
                    continue;
                }
                Event::MappingStart(anchor, _) => {
                    stack.push(Frame::Map(open(anchor), Vec::new(), None));
                    continue;
                }
                Event::SequenceEnd | Event::MappingEnd => {
                    let (mut node, value) = match stack.pop() {
                        Some(Frame::Seq(node, items)) => (node, NodeValue::Seq(items)),
                        Some(Frame::Map(node, entries, _)) => (node, NodeValue::Map(entries)),
                        None => return Err(MigrateRefusal::Yaml("unbalanced collection".into())),
                    };
                    // A flow collection ends on its closing bracket; a block one ends empty.
                    node.flow = end > start;
                    node.end = end;
                    node.value = value;
                    node
                }
                Event::Scalar(value, _, anchor, _) => Node {
                    value: NodeValue::Scalar(value.into_owned()),
                    ..open(anchor)
                },
                Event::Alias(_) => open(0),
                _ => continue,
            };
            match stack.last_mut() {
                None => root = Some(node),
                Some(Frame::Seq(_, items)) => items.push(node),
                Some(Frame::Map(_, entries, key)) => match key.take() {
                    None => *key = Some(node),
                    Some(k) => entries.push((k, node)),
                },
            }
        }
        let root = root.ok_or_else(|| MigrateRefusal::Invalid(vec![NO_WORKFLOW.into()]))?;
        Ok(Document { text, root })
    }

    /// The file's line ending: CRLF when its first line ends with one.
    fn line_ending(&self) -> &'static str {
        match self.text.find('\n') {
            Some(i) if self.text[..i].ends_with('\r') => "\r\n",
            _ => "\n",
        }
    }
}

/// Stamps `version: 1` as the first key of a file that has none, after any
/// leading comments, `---` marker and BOM.
fn stamp_version(doc: &Document) -> Result<Option<Change>, MigrateRefusal> {
    let root = &doc.root;
    if root.get("version").is_some() {
        return Ok(None);
    }
    if root.flow {
        return Err(MigrateRefusal::Unsafe(
            "the workflow is written as one flow mapping ({ ... }); write its top level in block style, one key per line, then migrate again".into(),
        ));
    }
    let Some((first, _)) = root.entries().first() else {
        return Ok(None);
    };
    let line_start = match doc.text[..first.start].rfind('\n') {
        Some(i) => i + 1,
        None if doc.text.starts_with('\u{feff}') => '\u{feff}'.len_utf8(),
        None => 0,
    };
    let indent = &doc.text[line_start..first.start];
    if !indent.bytes().all(|b| b == b' ') {
        return Err(MigrateRefusal::Unsafe(
            "the workflow's first key is not a plain 'key:' line (such as a '? key' entry); write it as 'key: value' on a line of its own, then migrate again".into(),
        ));
    }
    Ok(Some(Change {
        description: format!(
            "added 'version: {WORKFLOW_FORMAT_VERSION}', the format the file is written in"
        ),
        edits: vec![Edit {
            range: line_start..line_start,
            text: format!(
                "{indent}version: {WORKFLOW_FORMAT_VERSION}{}",
                doc.line_ending()
            ),
        }],
    }))
}

/// The problem for a file that is empty, comments only, or a bare null.
const NO_WORKFLOW: &str = "the file has no workflow in it";

/// Parses and validates `text` the way a run would (`parse_workflow`), as a
/// refusal when it fails.
fn validated(text: &str) -> Result<Workflow, MigrateRefusal> {
    let raw = parse_yaml(text).map_err(|e| MigrateRefusal::Yaml(e.to_string()))?;
    if matches!(raw, Raw::Null) {
        return Err(MigrateRefusal::Invalid(vec![NO_WORKFLOW.into()]));
    }
    if let Some(problem) = newer_format_problem(&raw) {
        return Err(MigrateRefusal::Newer(problem));
    }
    let result = validate_workflow_draft(&raw);
    match result.workflow {
        Some(workflow) if result.problems.is_empty() => Ok(workflow),
        _ => Err(MigrateRefusal::Invalid(result.problems)),
    }
}

/// What a workflow does: everything but the format version it declares.
fn meaning(workflow: &Workflow) -> Workflow {
    Workflow {
        version: None,
        ..workflow.clone()
    }
}

fn apply(text: &str, mut edits: Vec<Edit>) -> Result<String, MigrateRefusal> {
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    let bug = |what: &str| MigrateRefusal::Unsafe(format!("migrate: {what} (a Whiphand bug)"));
    if edits
        .windows(2)
        .any(|pair| pair[1].range.start < pair[0].range.end)
    {
        return Err(bug("a rule made overlapping edits"));
    }
    let mut out = text.to_string();
    for edit in edits.iter().rev() {
        let Range { start, end } = edit.range;
        if start > end
            || end > text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            return Err(bug("a rule edited outside the text"));
        }
        out.replace_range(start..end, &edit.text);
    }
    Ok(out)
}

fn migrate_with(text: &str, rules: &[Rule]) -> Result<Option<Migrated>, MigrateRefusal> {
    let before = meaning(&validated(text)?);
    let mut current = text.to_string();
    let mut changes = Vec::new();
    for rule in rules {
        let doc = Document::parse(&current)?;
        let Some(change) = rule(&doc)? else { continue };
        if change.edits.is_empty() {
            continue;
        }
        for edit in &change.edits {
            if let Some(node) = doc.root.shared_in(&edit.range) {
                let line = current[..node.start].matches('\n').count() + 1;
                return Err(MigrateRefusal::Unsafe(format!(
                    "line {line}: the rewrite would change a node with a YAML anchor or alias; write it out in full, then migrate again"
                )));
            }
        }
        let next = apply(&current, change.edits)?;
        let after = validated(&next).map_err(|e| {
            MigrateRefusal::Unsafe(format!(
                "migrate: the rewrite ({}) would leave the workflow invalid, so the file was left as it is (a Whiphand bug): {e}",
                change.description
            ))
        })?;
        if meaning(&after) != before {
            return Err(MigrateRefusal::Unsafe(format!(
                "migrate: the rewrite ({}) would change what the workflow does, so the file was left as it is (a Whiphand bug)",
                change.description
            )));
        }
        current = next;
        changes.push(change.description);
    }
    Ok((!changes.is_empty()).then_some(Migrated {
        text: current,
        changes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: &str = "steps:\n  - id: a\n    kind: command\n    run: echo a\n";
    const STAMPED: &str = "added 'version: 1', the format the file is written in";

    fn stamped(text: &str) -> String {
        let migrated = migrate_workflow_text(text).unwrap().unwrap();
        assert_eq!(migrated.changes, vec![STAMPED]);
        // Idempotent: the result is up to date.
        assert_eq!(migrate_workflow_text(&migrated.text).unwrap(), None);
        migrated.text
    }

    fn unsafe_reason(text: &str, rules: &[Rule]) -> String {
        match migrate_with(text, rules) {
            Err(MigrateRefusal::Unsafe(reason)) => reason,
            other => panic!("expected an unsafe refusal, got {other:?}"),
        }
    }

    #[test]
    fn stamps_version_first_in_a_plain_file() {
        let text = format!("name: w\n{STEPS}");
        assert_eq!(stamped(&text), format!("version: 1\nname: w\n{STEPS}"));
    }

    #[test]
    fn stamps_after_leading_comments_marker_and_bom() {
        let text = format!("# A workflow.\n\n# More.\nname: w # the name\n{STEPS}");
        assert_eq!(
            stamped(&text),
            format!("# A workflow.\n\n# More.\nversion: 1\nname: w # the name\n{STEPS}")
        );
        let text = format!("# c\n---\n# after\nname: w\n{STEPS}");
        assert_eq!(
            stamped(&text),
            format!("# c\n---\n# after\nversion: 1\nname: w\n{STEPS}")
        );
        let text = format!("\u{feff}name: w\n{STEPS}");
        assert_eq!(
            stamped(&text),
            format!("\u{feff}version: 1\nname: w\n{STEPS}")
        );
        let text = format!("\u{feff}# c\n---\nname: w\n{STEPS}");
        assert_eq!(
            stamped(&text),
            format!("\u{feff}# c\n---\nversion: 1\nname: w\n{STEPS}")
        );
    }

    #[test]
    fn keeps_crlf_a_missing_final_newline_and_the_root_indent() {
        let crlf = STEPS.replace('\n', "\r\n");
        let text = format!("# c\r\nname: w\r\n{crlf}");
        assert_eq!(
            stamped(&text),
            format!("# c\r\nversion: 1\r\nname: w\r\n{crlf}")
        );
        let text = format!("name: w\n{}", STEPS.trim_end());
        assert_eq!(
            stamped(&text),
            format!("version: 1\nname: w\n{}", STEPS.trim_end())
        );
        let indented: String = format!("name: w\n{STEPS}")
            .lines()
            .map(|l| format!("  {l}\n"))
            .collect();
        assert_eq!(stamped(&indented), format!("  version: 1\n{indented}"));
    }

    #[test]
    fn a_file_with_a_version_is_up_to_date() {
        let text = format!("name: w\nversion: 1\n{STEPS}");
        assert_eq!(migrate_workflow_text(&text).unwrap(), None);
    }

    #[test]
    fn refuses_a_flow_root_and_an_anchored_root() {
        let flow = "{ name: w, steps: [{ id: a, kind: command, run: echo a }] }\n";
        assert!(unsafe_reason(flow, RULES).contains("flow mapping"));
        let anchored = format!("--- &root\nname: w\n{STEPS}");
        assert_eq!(
            unsafe_reason(&anchored, RULES),
            "line 1: the rewrite would change a node with a YAML anchor or alias; write it out in full, then migrate again"
        );
        let anchored_key = format!("&k name: w\n{STEPS}");
        assert!(unsafe_reason(&anchored_key, RULES).contains("anchor or alias"));
    }

    #[test]
    fn refuses_yaml_errors_invalid_and_newer_files() {
        assert!(matches!(
            migrate_workflow_text("name: [w\n"),
            Err(MigrateRefusal::Yaml(_))
        ));
        assert_eq!(
            migrate_workflow_text("name: w\nsteps: []\nmodel: x\n"),
            Err(MigrateRefusal::Invalid(vec![
                "workflow: 'model' belongs on a step, not on the workflow".into()
            ]))
        );
        let newer = format!("version: 2\nname: w\n{STEPS}");
        assert_eq!(
            migrate_workflow_text(&newer),
            Err(MigrateRefusal::Newer(
                "workflow: this file uses workflow format version 2, but this Whiphand reads up to version 1 — upgrade Whiphand to use it".into()
            ))
        );
        // Keys a newer format may add do not bury the upgrade problem.
        assert!(matches!(
            migrate_workflow_text("version: 3\nname: w\nnew_key: x\n"),
            Err(MigrateRefusal::Newer(problem)) if problem.contains("version 3")
        ));
    }

    #[test]
    fn an_empty_or_comment_only_file_has_no_workflow_in_it() {
        for text in ["", "\n", "# only a comment\n", "---\n", "~\n"] {
            assert_eq!(
                migrate_workflow_text(text),
                Err(MigrateRefusal::Invalid(vec![NO_WORKFLOW.into()])),
                "{text:?}"
            );
        }
    }

    #[test]
    fn refuses_a_first_key_that_is_not_a_plain_key_line() {
        let text = format!("? name\n: w\n{STEPS}");
        let reason = unsafe_reason(&text, RULES);
        assert_eq!(
            reason,
            "the workflow's first key is not a plain 'key:' line (such as a '? key' entry); write it as 'key: value' on a line of its own, then migrate again"
        );
    }

    /// Renames step key `from` to `to` on every top-level step: the test
    /// stand-in for a later deprecation rule.
    fn rename_step_key(doc: &Document, from: &str, to: &str) -> Option<Change> {
        let edits: Vec<Edit> = doc
            .root
            .get("steps")?
            .items()
            .iter()
            .flat_map(Node::entries)
            .filter(|(k, _)| k.scalar() == Some(from))
            .map(|(k, _)| Edit {
                range: k.start..k.end,
                text: to.into(),
            })
            .collect();
        (!edits.is_empty()).then(|| Change {
            description: format!("renamed '{from}' to '{to}'"),
            edits,
        })
    }

    /// Rewrites a quoted `run` key as a plain one: same meaning, other bytes.
    fn respell_run(doc: &Document) -> Result<Option<Change>, MigrateRefusal> {
        Ok(rename_step_key(doc, "run", "run"))
    }

    fn rename_run(doc: &Document) -> Result<Option<Change>, MigrateRefusal> {
        Ok(rename_step_key(doc, "run", "cmd"))
    }

    fn rename_cwd(doc: &Document) -> Result<Option<Change>, MigrateRefusal> {
        Ok(rename_step_key(doc, "cwd", "shell"))
    }

    #[test]
    fn bytes_outside_the_edits_survive() {
        let text = "\
# Leading comment.
name: \"w\"   # quoted name
description: >-
  folded
  text

steps:
  - id: 'a'
    kind: command
    'run': \"echo a\" # same-line comment
  - kind: command # kind first
    id: b
    \"run\": |
      echo b
";
        let migrated = migrate_with(text, &[stamp_version, respell_run])
            .unwrap()
            .unwrap();
        assert_eq!(
            migrated.text,
            "\
# Leading comment.
version: 1
name: \"w\"   # quoted name
description: >-
  folded
  text

steps:
  - id: 'a'
    kind: command
    run: \"echo a\" # same-line comment
  - kind: command # kind first
    id: b
    run: |
      echo b
"
        );
        assert_eq!(migrated.changes, vec![STAMPED, "renamed 'run' to 'run'"]);
        assert_eq!(migrate_workflow_text(&migrated.text).unwrap(), None);
    }

    #[test]
    fn a_rewrite_that_breaks_or_changes_the_workflow_is_refused() {
        let text = format!("version: 1\nname: w\n{STEPS}");
        assert!(unsafe_reason(&text, &[rename_run]).contains("would leave the workflow invalid"));
        let text = format!("version: 1\nname: w\n{STEPS}    cwd: sub\n");
        assert!(
            unsafe_reason(&text, &[rename_cwd]).contains("would change what the workflow does")
        );
    }

    #[test]
    fn a_rewrite_inside_an_anchored_node_is_refused() {
        let text = "version: 1\nname: w\nsteps:\n  - &step\n    id: a\n    kind: command\n    run: echo a\n";
        assert_eq!(
            unsafe_reason(text, &[respell_run]),
            "line 4: the rewrite would change a node with a YAML anchor or alias; write it out in full, then migrate again"
        );
    }
}
