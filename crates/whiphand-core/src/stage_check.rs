//! What `whiphand check-stage` reads and compares, without git or processes:
//! the strict sections of a stage file (`## Files`, `## Verify`) and of an
//! execute report (`## Changed`, `## Deviations from the plan`), scope
//! matching, the `## Changed`-against-the-diff comparison, and `verify.lock`,
//! the Verify commands frozen when a human approved them.
//!
//! The formats are strict so a check can fail precisely instead of guessing:
//! - `## Files`: one path or glob per line, relative to the repository root,
//!   a `- ` (or `* `) bullet allowed; a path holding spaces goes in backticks.
//! - `## Verify`: exactly one fenced `sh` block and nothing else; one command
//!   per line, a trailing `\` continuing it, blank and `#` lines skipped.
//! - `## Changed`: one file path per line, the same way as `## Files`.
//!
//! Lines end in `\n` or `\r\n`. A fenced block's lines are never headings.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::glob::matches_glob;

pub const FILES: &str = "Files";
pub const VERIFY: &str = "Verify";
pub const CHANGED: &str = "Changed";
/// The heading the executor's report uses; any `## Deviations…` heading counts.
pub const DEVIATIONS: &str = "Deviations from the plan";

/// Written to the run folder by `check-stage --collect`.
pub const VERIFY_MD: &str = "verify.md";
pub const VERIFY_LOCK: &str = "verify.lock";
pub const LOCK_VERSION: u32 = 1;

/// A section that could not be read, naming it and, when it can, the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionError {
    pub section: String,
    /// 1-based line in the file.
    pub line: Option<usize>,
    pub message: String,
}

impl SectionError {
    fn new(section: &str, line: Option<usize>, message: impl Into<String>) -> Self {
        SectionError {
            section: section.to_string(),
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for SectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(n) => write!(f, "## {}, line {n}: {}", self.section, self.message),
            None => write!(f, "## {}: {}", self.section, self.message),
        }
    }
}

/// One `## Heading` and the lines under it, up to the next `#` or `##`
/// heading outside a fenced block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    /// 1-based line of the heading.
    pub line: usize,
    /// Each body line with its 1-based number, `\r` stripped.
    pub body: Vec<(usize, String)>,
}

/// The lines of `text`, numbered from 1, without their `\r\n` / `\n`.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split('\n')
        .enumerate()
        .map(|(i, l)| (i + 1, l.strip_suffix('\r').unwrap_or(l)))
}

/// A fence line (```` ``` ```` or `~~~`, at least three, up to three spaces
/// in): its character, its length and its info string.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let c = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = rest.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let info = rest[n..].trim();
    if c == '`' && info.contains('`') {
        return None;
    }
    Some((c, n, info))
}

/// Whether `line` closes a fence opened with `n` of `c`.
fn closes(line: &str, c: char, n: usize) -> bool {
    fence(line).is_some_and(|(fc, fnum, info)| fc == c && fnum >= n && info.is_empty())
}

/// An ATX heading's level and text, trailing `#`s dropped.
fn heading(line: &str) -> Option<(usize, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let level = rest.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let after = &rest[level..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let text = after.trim();
    let text = text.trim_end_matches('#').trim_end();
    Some((level, text.to_string()))
}

/// Every `##` section of `text`, in order.
pub fn sections(text: &str) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    let mut current: Option<Section> = None;
    let mut open: Option<(char, usize)> = None;
    for (number, line) in lines(text) {
        if let Some((c, n)) = open {
            if closes(line, c, n) {
                open = None;
            }
        } else if let Some((c, n, _)) = fence(line) {
            open = Some((c, n));
        } else if let Some((level, title)) = heading(line)
            && level <= 2
        {
            out.extend(current.take());
            if level == 2 {
                current = Some(Section {
                    heading: title,
                    line: number,
                    body: Vec::new(),
                });
            }
            continue;
        }
        if let Some(s) = current.as_mut() {
            s.body.push((number, line.to_string()));
        }
    }
    out.extend(current);
    out
}

/// The one section whose heading `matches`, named `name` in errors.
fn find_section(
    text: &str,
    name: &str,
    matches: impl Fn(&str) -> bool,
) -> Result<Option<Section>, SectionError> {
    let mut found: Vec<Section> = sections(text)
        .into_iter()
        .filter(|s| matches(&s.heading))
        .collect();
    match found.len() {
        0 => Ok(None),
        1 => Ok(found.pop()),
        _ => Err(SectionError::new(
            name,
            Some(found[1].line),
            format!(
                "the section appears {} times (first at line {}); keep one",
                found.len(),
                found[0].line
            ),
        )),
    }
}

fn required_section(text: &str, name: &str) -> Result<Section, Vec<SectionError>> {
    match find_section(text, name, named_dyn(name)) {
        Ok(Some(s)) => Ok(s),
        Ok(None) => Err(vec![SectionError::new(
            name,
            None,
            format!("missing: there is no `## {name}` heading"),
        )]),
        Err(e) => Err(vec![e]),
    }
}

fn named_dyn(name: &str) -> impl Fn(&str) -> bool + '_ {
    move |h: &str| h.eq_ignore_ascii_case(name)
}

/// `path` with `\` as `/` and a leading `./` dropped.
pub fn normalize_path(path: &str) -> String {
    let mut p = path.replace('\\', "/");
    while let Some(rest) = p.strip_prefix("./") {
        p = rest.to_string();
    }
    p
}

fn is_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/') || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// One entry of a path list, or why it is not one.
fn path_entry(raw: &str, allow_dirs: bool) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if fence(t).is_some() {
        return Err("a code block is not allowed here: write one path per line".into());
    }
    let t = match t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        Some(rest) => rest.trim(),
        None if t == "-" || t == "*" => return Err("an empty bullet".into()),
        None => t,
    };
    let quoted = t.len() >= 2 && t.starts_with('`') && t.ends_with('`');
    let entry = if quoted {
        let inner = &t[1..t.len() - 1];
        if inner.contains('`') || inner.trim().is_empty() {
            return Err(format!("`{t}` is not one path"));
        }
        inner
    } else {
        if t.contains('`') {
            return Err(format!(
                "{t} is not one path: put only the path on the line, in backticks or bare"
            ));
        }
        if t.contains(char::is_whitespace) {
            return Err(format!(
                "\"{t}\" is not one path: one path per line, nothing after it \
                 (put a path that holds spaces in backticks)"
            ));
        }
        t
    };
    let p = normalize_path(entry);
    if p.is_empty() {
        return Err(format!("\"{entry}\" is not a path"));
    }
    if is_absolute(&p) {
        return Err(format!(
            "{entry} is absolute: write it relative to the repository root"
        ));
    }
    if p.split('/').any(|seg| seg == "..") {
        return Err(format!(
            "{entry} climbs out with '..': write it relative to the repository root"
        ));
    }
    if p.ends_with('/') && !allow_dirs {
        return Err(format!("{entry} names a directory: list the files"));
    }
    Ok(Some(p))
}

fn path_list(section: &Section, name: &str, allow_dirs: bool) -> (Vec<String>, Vec<SectionError>) {
    let mut paths = Vec::new();
    let mut errors = Vec::new();
    for (number, line) in &section.body {
        match path_entry(line, allow_dirs) {
            Ok(Some(p)) => {
                if !paths.contains(&p) {
                    paths.push(p);
                }
            }
            Ok(None) => {}
            Err(message) => errors.push(SectionError::new(name, Some(*number), message)),
        }
    }
    (paths, errors)
}

/// A stage file's `## Files`: the paths and globs it may change.
pub fn parse_files(stage_text: &str) -> Result<Vec<String>, Vec<SectionError>> {
    let section = required_section(stage_text, FILES)?;
    let (paths, mut errors) = path_list(&section, FILES, true);
    if errors.is_empty() && paths.is_empty() {
        errors.push(SectionError::new(
            FILES,
            Some(section.line),
            "lists no paths: write one path or glob per line",
        ));
    }
    if errors.is_empty() {
        Ok(paths)
    } else {
        Err(errors)
    }
}

/// An execute report's `## Changed`: the files it says it changed. An empty
/// list is a list.
pub fn parse_changed(report_text: &str) -> Result<Vec<String>, Vec<SectionError>> {
    let section = required_section(report_text, CHANGED)?;
    let (paths, errors) = path_list(&section, CHANGED, false);
    if errors.is_empty() {
        Ok(paths)
    } else {
        Err(errors)
    }
}

/// A character a terminal does not show as itself: a C0 control other than
/// tab (ESC, a lone CR, …), DEL, a C1 control, a Unicode bidi override,
/// isolate or mark, which reorders the text around it, or a zero-width or
/// line-separator character, which a terminal shows as nothing. Any of them
/// can make a line read differently from what it runs.
pub fn is_hidden_char(c: char) -> bool {
    matches!(
        c,
        '\0'..='\u{8}'
            | '\u{a}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// `text` with every [`is_hidden_char`] made visible, for a terminal: a C0
/// control and DEL in caret form (ESC is `^[`), the rest as `\u{…}`. Newlines,
/// tabs and a CR that ends a line are kept.
pub fn show_hidden_chars(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' | '\t' => out.push(c),
            '\r' if chars.peek() == Some(&'\n') => out.push(c),
            '\0'..='\u{1f}' => {
                out.push('^');
                out.push(char::from(c as u8 + 0x40));
            }
            '\u{7f}' => out.push_str("^?"),
            _ if is_hidden_char(c) => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            _ => out.push(c),
        }
    }
    out
}

/// A fenced block still open while `## Verify` is read.
struct OpenBlock {
    c: char,
    n: usize,
    start: usize,
    body: Vec<(usize, String)>,
}

/// A stage file's `## Verify`: the commands in its one ```` ```sh ```` block.
/// The block may hold no command, but it must be there.
pub fn parse_verify(stage_text: &str) -> Result<Vec<String>, Vec<SectionError>> {
    let section = required_section(stage_text, VERIFY)?;
    let mut errors = Vec::new();
    let mut block: Option<Vec<(usize, String)>> = None;
    let mut open: Option<OpenBlock> = None;
    for (number, line) in &section.body {
        if let Some(o) = open.as_mut() {
            if closes(line, o.c, o.n) {
                let body = open.take().expect("open").body;
                if block.is_some() {
                    errors.push(SectionError::new(
                        VERIFY,
                        Some(*number),
                        "a second code block: put every command in one ```sh block",
                    ));
                } else {
                    block = Some(body);
                }
            } else {
                o.body.push((*number, line.clone()));
            }
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        if let Some((c, n, info)) = fence(line) {
            let lang = info.split_whitespace().next().unwrap_or("");
            if lang != "sh" {
                let shown = if info.is_empty() { "none" } else { info };
                errors.push(SectionError::new(
                    VERIFY,
                    Some(*number),
                    format!("the code block must be marked sh (```sh), not {shown}"),
                ));
            }
            open = Some(OpenBlock {
                c,
                n,
                start: *number,
                body: Vec::new(),
            });
            continue;
        }
        errors.push(SectionError::new(
            VERIFY,
            Some(*number),
            format!(
                "text outside the ```sh block: \"{}\"; the section holds one ```sh block and nothing else",
                line.trim()
            ),
        ));
    }
    if let Some(o) = open {
        errors.push(SectionError::new(
            VERIFY,
            Some(o.start),
            "the code block is never closed",
        ));
    }
    let Some(body) = block else {
        if errors.is_empty() {
            errors.push(SectionError::new(
                VERIFY,
                Some(section.line),
                "has no ```sh block: put the commands in one (an empty block means none)",
            ));
        }
        return Err(errors);
    };
    let mut commands = Vec::new();
    let mut pending: Option<(usize, String)> = None;
    for (number, line) in body {
        if let Some(c) = line.chars().find(|c| is_hidden_char(*c)) {
            errors.push(SectionError::new(
                VERIFY,
                Some(number),
                format!(
                    "holds the control character U+{:04X}, which a terminal does not show as text \
                     (it can hide or reorder what the human approves): write the command in plain text",
                    u32::from(c)
                ),
            ));
            continue;
        }
        let line = line.trim_end();
        if pending.is_none() && (line.trim().is_empty() || line.trim_start().starts_with('#')) {
            continue;
        }
        let (start, mut text) = pending.take().unwrap_or((number, String::new()));
        if line.contains("<<") {
            errors.push(SectionError::new(
                VERIFY,
                Some(number),
                "a heredoc (<<) cannot run here: each line is its own command, so write one command \
                 per line (a trailing \\ continues it) or put the script in a file the stage adds",
            ));
        }
        text.push_str(line);
        if line.ends_with('\\') {
            text.push('\n');
            pending = Some((start, text));
        } else {
            commands.push(text);
        }
    }
    if let Some((start, _)) = pending {
        errors.push(SectionError::new(
            VERIFY,
            Some(start),
            "the last command ends with \\ but nothing follows it",
        ));
    }
    if errors.is_empty() {
        Ok(commands)
    } else {
        Err(errors)
    }
}

/// The text of a report's `## Deviations…` section, if it has one.
pub fn deviations_text(report_text: &str) -> Option<String> {
    let is_deviations = |h: &str| {
        h.get(..10)
            .is_some_and(|p| p.eq_ignore_ascii_case("deviations"))
    };
    sections(report_text)
        .into_iter()
        .filter(|s| is_deviations(&s.heading))
        .map(|s| {
            s.body
                .into_iter()
                .map(|(_, l)| l)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .reduce(|a, b| format!("{a}\n{b}"))
        .map(|t| t.trim_end().to_string())
}

fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/')
}

/// Whether `text` names `path` as a whole path: not as part of a longer one.
/// `\` reads as `/`, a leading `./` is allowed, and a sentence's full stop
/// after it does not count as part of it.
pub fn mentions_path(text: &str, path: &str) -> bool {
    let text = text.replace('\\', "/");
    let path = normalize_path(path);
    if path.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(found) = text[from..].find(&path) {
        let start = from + found;
        let end = start + path.len();
        let before = text[..start].strip_suffix("./").unwrap_or(&text[..start]);
        let before_ok = before.chars().next_back().is_none_or(|c| !is_path_char(c));
        let mut after = text[end..].chars();
        let after_ok = match after.next() {
            None => true,
            Some('.') => after
                .next()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_')),
            Some(c) => !is_path_char(c),
        };
        if before_ok && after_ok {
            return true;
        }
        from = start + path.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn has_magic(entry: &str) -> bool {
    entry.contains(['*', '?', '[', ']', '{', '}'])
}

/// Whether one `## Files` entry covers `path`: a glob by matching, a path
/// ending in `/` as the directory it names, any other path exactly or as a
/// directory.
/// A literal match comes first, so a path holding glob characters
/// (`app/[id]/page.tsx`) still covers itself.
pub fn entry_covers(entry: &str, path: &str) -> bool {
    if entry.ends_with('/') && path.starts_with(entry) {
        return true;
    }
    if path == entry
        || path
            .strip_prefix(entry)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return true;
    }
    has_magic(entry) && matches_glob(path, entry)
}

/// Changed paths sorted by how the stage's `## Files` and the report's
/// deviations account for them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopeReport {
    pub in_scope: Vec<String>,
    /// Outside `## Files`, but named under the report's deviations.
    pub explained: Vec<String>,
    pub unexplained: Vec<String>,
}

pub fn classify_scope(
    changed: &[String],
    files: &[String],
    deviations: Option<&str>,
) -> ScopeReport {
    let mut report = ScopeReport::default();
    for path in changed {
        if files.iter().any(|e| entry_covers(e, path)) {
            report.in_scope.push(path.clone());
        } else if deviations.is_some_and(|d| mentions_path(d, path)) {
            report.explained.push(path.clone());
        } else {
            report.unexplained.push(path.clone());
        }
    }
    report
}

/// `## Changed` against the changed paths: what each side lacks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedReport {
    /// Changed, but not listed under `## Changed`.
    pub unlisted: Vec<String>,
    /// Listed under `## Changed`, but unchanged.
    pub not_changed: Vec<String>,
}

pub fn compare_changed(claimed: &[String], actual: &[String]) -> ChangedReport {
    let claimed: BTreeSet<String> = claimed.iter().map(|p| normalize_path(p)).collect();
    let actual: BTreeSet<String> = actual.iter().map(|p| normalize_path(p)).collect();
    ChangedReport {
        unlisted: actual.difference(&claimed).cloned().collect(),
        not_changed: claimed.difference(&actual).cloned().collect(),
    }
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One stage's frozen Verify commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedStage {
    /// The stage id: the file's basename without its extension.
    pub id: String,
    /// The stage file's name, in the plans folder.
    pub file: String,
    /// SHA-256 of the stage file's bytes when it was collected.
    pub sha256: String,
    pub commands: Vec<String>,
}

/// `verify.lock`: every stage's approved Verify commands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyLock {
    pub version: u32,
    pub stages: Vec<LockedStage>,
}

impl VerifyLock {
    pub fn new(stages: Vec<LockedStage>) -> Self {
        VerifyLock {
            version: LOCK_VERSION,
            stages,
        }
    }

    pub fn to_json(&self) -> String {
        format!(
            "{}\n",
            serde_json::to_string_pretty(self).expect("a lock serializes")
        )
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let lock: VerifyLock =
            serde_json::from_str(text).map_err(|e| format!("not a verify.lock: {e}"))?;
        if lock.version != LOCK_VERSION {
            return Err(format!(
                "verify.lock version {} is not one this whiphand reads ({LOCK_VERSION})",
                lock.version
            ));
        }
        Ok(lock)
    }

    pub fn stage(&self, id: &str) -> Option<&LockedStage> {
        self.stages.iter().find(|s| s.id == id)
    }
}

/// A fence longer than any backtick run in `text`.
fn fence_for(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
}

/// `verify.md`: every stage's Verify commands, grouped by stage, for the
/// human who approves them. `stages` pairs each stage's title with its entry.
pub fn render_verify_md(stages: &[(String, LockedStage)]) -> String {
    let mut out = String::from(
        "# Verify commands\n\n\
         Each stage's `## Verify` commands, as the plan stands. Once approved they are frozen in \
         verify.lock: after each stage is built, its checks run exactly these commands, in the \
         work tree, each through `sh -c`. One command per line (a trailing `\\` continues it); \
         no heredocs.\n",
    );
    for (title, stage) in stages {
        out.push_str(&format!("\n## {}: {title}\n\n", stage.id));
        out.push_str(&format!("From `plans/{}`.\n\n", stage.file));
        if stage.commands.is_empty() {
            out.push_str("No commands.\n");
            continue;
        }
        let body = stage.commands.join("\n");
        let f = fence_for(&body);
        out.push_str(&format!("{f}sh\n{body}\n{f}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGE: &str = "# Add the API\n\
        ## Goal\nWhy.\n\
        ## Files\n\
        - crates/api/src/lib.rs\n\
        crates/api/tests/*.rs\n\
        `docs/my notes.md`\n\
        docs/\n\
        ## Verify\n\
        Some prose? No: kept out.\n";

    fn stage(files: &str, verify: &str) -> String {
        format!(
            "# T\n## Goal\nx\n## Files\n{files}\n## Verify\n{verify}\n## Acceptance criteria\n- a\n"
        )
    }

    #[test]
    fn sections_split_on_level_two_headings_outside_fences() {
        let text = "# Title\nintro\n## A\none\n```sh\n## not a heading\n# nor this\n```\n### sub\n## B ##\ntwo\n# End\nafter\n";
        let s = sections(text);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].heading, "A");
        assert_eq!(s[0].line, 3);
        let body: Vec<&str> = s[0].body.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            body,
            [
                "one",
                "```sh",
                "## not a heading",
                "# nor this",
                "```",
                "### sub"
            ]
        );
        assert_eq!(s[1].heading, "B");
        assert_eq!(s[1].body, vec![(11, "two".to_string())]);
    }

    #[test]
    fn files_reads_bullets_backticks_globs_and_directories() {
        let text = STAGE.replace("Some prose? No: kept out.\n", "```sh\n```\n");
        assert_eq!(
            parse_files(&text).unwrap(),
            [
                "crates/api/src/lib.rs",
                "crates/api/tests/*.rs",
                "docs/my notes.md",
                "docs/"
            ]
        );
    }

    #[test]
    fn crlf_files_and_verify_parse_like_lf() {
        let lf = stage(
            "- a.rs\n.\\b\\c.rs",
            "```sh\ncargo test \\\n  -p x\n# skip me\n\nnpm test\n```",
        );
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(parse_files(&crlf).unwrap(), ["a.rs", "b/c.rs"]);
        assert_eq!(parse_files(&crlf), parse_files(&lf));
        assert_eq!(
            parse_verify(&crlf).unwrap(),
            ["cargo test \\\n  -p x", "npm test"]
        );
        assert_eq!(parse_verify(&crlf), parse_verify(&lf));
    }

    #[test]
    fn files_refuses_what_is_not_one_path_per_line() {
        let text = stage(
            "- src/a.rs (new)\n/abs/path.rs\n../up.rs\n`unbalanced\n- \nC:/x.rs",
            "```sh\n```",
        );
        let errors = parse_files(&text).unwrap_err();
        let lines: Vec<Option<usize>> = errors.iter().map(|e| e.line).collect();
        assert_eq!(
            lines,
            [Some(5), Some(6), Some(7), Some(8), Some(9), Some(10)]
        );
        assert!(errors.iter().all(|e| e.section == FILES));
        assert!(
            errors[0].to_string().starts_with("## Files, line 5: "),
            "{}",
            errors[0]
        );
        assert!(errors[0].message.contains("one path per line"));
        assert!(errors[1].message.contains("absolute"));
        assert!(errors[2].message.contains(".."));
        assert!(errors[5].message.contains("absolute"));
        let fenced = parse_files("## Files\n```\na.rs\n```\n").unwrap_err();
        assert!(fenced[0].message.contains("code block"), "{}", fenced[0]);
    }

    #[test]
    fn files_missing_empty_or_twice_is_an_error() {
        let missing = parse_files("# T\n## Verify\n```sh\n```\n").unwrap_err();
        assert_eq!(
            missing[0].to_string(),
            "## Files: missing: there is no `## Files` heading"
        );
        let empty = parse_files(&stage("", "```sh\n```")).unwrap_err();
        assert!(empty[0].message.contains("lists no paths"));
        let twice = parse_files("## Files\na\n## Files\nb\n").unwrap_err();
        assert!(twice[0].message.contains("appears 2 times"), "{}", twice[0]);
    }

    #[test]
    fn verify_reads_one_sh_block() {
        let text = stage(
            "a",
            "\n```sh\ncargo test -p api\n\n# a comment\nnpm run lint\n```\n",
        );
        assert_eq!(
            parse_verify(&text).unwrap(),
            ["cargo test -p api", "npm run lint"]
        );
        let empty = stage("a", "```sh\n```");
        assert_eq!(parse_verify(&empty).unwrap(), Vec::<String>::new());
        let tilde = stage("a", "~~~~ sh\nmake\n~~~~");
        assert_eq!(parse_verify(&tilde).unwrap(), ["make"]);
    }

    #[test]
    fn verify_refuses_prose_other_languages_two_blocks_and_open_blocks() {
        let prose = parse_verify(&stage("a", "Run the tests:\n```sh\nmake\n```")).unwrap_err();
        assert!(prose[0].message.contains("text outside"), "{}", prose[0]);
        let bash = parse_verify(&stage("a", "```bash\nmake\n```")).unwrap_err();
        assert!(bash[0].message.contains("not bash"), "{}", bash[0]);
        let bare = parse_verify(&stage("a", "```\nmake\n```")).unwrap_err();
        assert!(bare[0].message.contains("not none"), "{}", bare[0]);
        let two = parse_verify(&stage("a", "```sh\na\n```\n```sh\nb\n```")).unwrap_err();
        assert!(two[0].message.contains("second code block"), "{}", two[0]);
        let open = parse_verify("## Verify\n```sh\nmake\n## Next\n").unwrap_err();
        assert!(open[0].message.contains("never closed"), "{}", open[0]);
        let none = parse_verify(&stage("a", "")).unwrap_err();
        assert!(
            none[0].message.contains("has no ```sh block"),
            "{}",
            none[0]
        );
        let missing = parse_verify("## Files\na\n").unwrap_err();
        assert!(missing[0].message.contains("missing"));
        let dangling = parse_verify(&stage("a", "```sh\nmake \\\n```")).unwrap_err();
        assert!(
            dangling[0].message.contains("nothing follows"),
            "{}",
            dangling[0]
        );
    }

    #[test]
    fn verify_refuses_characters_a_terminal_hides() {
        // ESC + erase-line + CR: on a terminal this line shows as just `true`.
        for (line, code) in [
            ("echo hi\u{1b}[2K\rtrue", "U+001B"),
            ("echo hi\rtrue", "U+000D"),
            ("echo\u{7f} hi", "U+007F"),
            ("echo \u{9b}2K hi", "U+009B"),
            ("echo \u{202e}ih", "U+202E"),
            ("echo \u{2066}hi\u{2069}", "U+2066"),
            ("./build\u{200b}", "U+200B"),
            ("echo \u{200f}hi", "U+200F"),
            ("echo hi\u{2028}true", "U+2028"),
            ("echo \u{61c}hi", "U+061C"),
            ("echo \u{feff}hi", "U+FEFF"),
            ("echo \u{2060}hi", "U+2060"),
        ] {
            let text = stage("a", &format!("```sh\nmake\n{line}\n```"));
            let errors = parse_verify(&text).unwrap_err();
            assert_eq!(errors.len(), 1, "{line:?}: {errors:?}");
            assert_eq!(errors[0].line, Some(9), "{line:?}");
            assert!(errors[0].message.contains(code), "{}", errors[0]);
        }
        // A tab, and a CRLF line ending, are plain text.
        let ok = stage("a", "```sh\nmake\tall\ntrue\n```").replace('\n', "\r\n");
        assert_eq!(parse_verify(&ok).unwrap(), ["make\tall", "true"]);
    }

    #[test]
    fn hidden_characters_are_shown() {
        assert_eq!(
            show_hidden_chars("echo hi\u{1b}[2K\rtrue\r\nnext\tx\u{7f}\u{0}\u{9b}\u{202e}\n"),
            "echo hi^[[2K^Mtrue\r\nnext\tx^?^@\\u{9b}\\u{202e}\n"
        );
        assert_eq!(show_hidden_chars("plain é €"), "plain é €");
    }

    #[test]
    fn verify_refuses_heredocs() {
        let errors =
            parse_verify(&stage("a", "```sh\ncat <<EOF > x\nhi\nEOF\nmake\n```")).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].line, Some(8));
        assert!(errors[0].message.contains("heredoc"), "{}", errors[0]);
        assert!(
            errors[0].message.contains("one command per line"),
            "{}",
            errors[0]
        );
    }

    #[test]
    fn verify_reports_every_problem_not_just_the_first() {
        let errors = parse_verify(&stage("a", "intro\n```bash\nx\n```\noutro")).unwrap_err();
        assert_eq!(errors.len(), 3, "{errors:?}");
    }

    #[test]
    fn changed_is_a_path_list_that_may_be_empty() {
        let report = "## Changed\n- src/a.rs\r\n`src/b c.rs`\r\n## Verified\nx\n";
        assert_eq!(parse_changed(report).unwrap(), ["src/a.rs", "src/b c.rs"]);
        assert_eq!(
            parse_changed("## Changed\n\n## Verified\n").unwrap(),
            Vec::<String>::new()
        );
        let dir = parse_changed("## Changed\nsrc/\n").unwrap_err();
        assert!(dir[0].message.contains("directory"));
        let missing = parse_changed("## Verified\n").unwrap_err();
        assert_eq!(missing[0].section, CHANGED);
        let prose = parse_changed("## Changed\nsrc/a.rs — added a function\n").unwrap_err();
        assert!(prose[0].message.contains("one path per line"));
    }

    #[test]
    fn deviations_are_found_under_any_deviations_heading() {
        let report = "## Changed\na\n## Deviations from the plan\n- `x.rs`: needed\n## Findings addressed\nnone\n";
        assert_eq!(deviations_text(report).unwrap(), "- `x.rs`: needed");
        assert_eq!(
            deviations_text("## Deviations\nTouched y.rs.\r\n").unwrap(),
            "Touched y.rs."
        );
        assert!(deviations_text("## Changed\na\n").is_none());
    }

    #[test]
    fn mentions_path_wants_the_whole_path() {
        assert!(mentions_path("Touched `src/a.rs` because", "src/a.rs"));
        assert!(mentions_path("Edited src/a.rs.", "src/a.rs"));
        assert!(mentions_path("- ./src/a.rs: reason", "src/a.rs"));
        assert!(mentions_path(r"src\a.rs (Windows)", "src/a.rs"));
        assert!(!mentions_path("src/a.rs.bak", "src/a.rs"));
        assert!(!mentions_path("lib/src/a.rs", "src/a.rs"));
        assert!(!mentions_path("src/a.rsx", "src/a.rs"));
        assert!(!mentions_path("a.rs", "src/a.rs"));
        assert!(mentions_path("x src/a.rsx then src/a.rs", "src/a.rs"));
    }

    #[test]
    fn entries_cover_paths_globs_and_directories() {
        assert!(entry_covers("src/a.rs", "src/a.rs"));
        assert!(!entry_covers("src/a.rs", "src/a.rs.bak"));
        assert!(entry_covers("src", "src/deep/a.rs"));
        assert!(!entry_covers("src", "srcx/a.rs"));
        assert!(entry_covers("docs/", "docs/a.md"));
        assert!(entry_covers("crates/*/src/*.rs", "crates/api/src/lib.rs"));
        assert!(entry_covers("crates/**", "crates/api/src/lib.rs"));
        assert!(!entry_covers("crates/*.rs", "crates/api/lib.rs"));
        // Glob characters in a literal path: it still covers itself.
        assert!(entry_covers("app/[id]/page.tsx", "app/[id]/page.tsx"));
        assert!(entry_covers("app/[id]", "app/[id]/page.tsx"));
        assert!(entry_covers("src/{a}.ts", "src/{a}.ts"));
        assert!(!entry_covers("app/[id]/page.tsx", "app/x/page.tsx"));
        assert!(entry_covers("app/[ab]/page.tsx", "app/a/page.tsx"));
    }

    #[test]
    fn scope_sorts_paths_into_in_scope_explained_and_unexplained() {
        let files = vec!["src/**".to_string(), "README.md".to_string()];
        let changed: Vec<String> = ["src/a.rs", "README.md", "docs/x.md", "Cargo.lock"]
            .map(String::from)
            .to_vec();
        let report = classify_scope(&changed, &files, Some("- docs/x.md: the API needed a page"));
        assert_eq!(report.in_scope, ["src/a.rs", "README.md"]);
        assert_eq!(report.explained, ["docs/x.md"]);
        assert_eq!(report.unexplained, ["Cargo.lock"]);
        let none = classify_scope(&changed, &files, None);
        assert_eq!(none.unexplained, ["docs/x.md", "Cargo.lock"]);
    }

    #[test]
    fn changed_comparison_lists_both_sides() {
        let claimed = vec![
            "a.rs".to_string(),
            "./b.rs".to_string(),
            "gone.rs".to_string(),
        ];
        let actual = vec!["a.rs".to_string(), "b.rs".to_string(), "new.rs".to_string()];
        let r = compare_changed(&claimed, &actual);
        assert_eq!(r.unlisted, ["new.rs"]);
        assert_eq!(r.not_changed, ["gone.rs"]);
        assert_eq!(compare_changed(&actual, &actual), ChangedReport::default());
    }

    #[test]
    fn sha256_matches_the_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_lock_round_trips_and_refuses_other_versions() {
        let lock = VerifyLock::new(vec![LockedStage {
            id: "01-api".into(),
            file: "01-api.md".into(),
            sha256: sha256_hex(b"x"),
            commands: vec!["make".into()],
        }]);
        let text = lock.to_json();
        assert!(text.ends_with("}\n"));
        assert_eq!(VerifyLock::parse(&text).unwrap(), lock);
        assert_eq!(lock.stage("01-api").unwrap().commands, ["make"]);
        assert!(lock.stage("02").is_none());
        let other = text.replace("\"version\": 1", "\"version\": 9");
        assert!(VerifyLock::parse(&other).unwrap_err().contains("version 9"));
        assert!(VerifyLock::parse("nope").is_err());
    }

    #[test]
    fn verify_md_groups_commands_by_stage() {
        let a = LockedStage {
            id: "01-api".into(),
            file: "01-api.md".into(),
            sha256: String::new(),
            commands: vec!["cargo test".into(), "echo ```".into()],
        };
        let b = LockedStage {
            id: "02-ui".into(),
            file: "02-ui.md".into(),
            sha256: String::new(),
            commands: vec![],
        };
        let md = render_verify_md(&[("Add the API".into(), a), ("Build the UI".into(), b)]);
        assert!(md.starts_with("# Verify commands\n"));
        assert!(
            md.contains("## 01-api: Add the API\n\nFrom `plans/01-api.md`.\n\n````sh\ncargo test\necho ```\n````\n"),
            "{md}"
        );
        assert!(
            md.contains("## 02-ui: Build the UI\n\nFrom `plans/02-ui.md`.\n\nNo commands.\n"),
            "{md}"
        );
    }
}
