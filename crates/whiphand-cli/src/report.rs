//! `whiphand report`: what each workflow's steps cost across the workspace's
//! runs, read from their `run.json` files and nothing else (docs/design.md,
//! "whiphand report"). No runner is called and nothing is written.
//!
//! One line per workflow and step id, summed over every run (dry runs left
//! out) and every execution row of the step in it:
//!
//! - **runs**: runs in which the step executed at least once.
//! - **spawns**: executions of the step: each row that ran (status not
//!   `pending`/`disabled`), plus one for a row a resume reset after it had
//!   already run (`attempted`). A loop's rounds and a stage's attempts are rows
//!   of their own, so they count.
//! - **retries**: the spawns that ran something again: every execution of a
//!   row inside a stage's second or later attempt (its own stage, or a stage
//!   among its `outerLoops`), and a row's re-run after a resume.
//! - **rejections**: `manual`/`approval` rows answered *retry* (verdict
//!   `fail`) or *abort* (failed with exit code 1).
//! - **fix rounds**: on a `loop` row, the rounds beyond the first
//!   (`iterations - 1`), summed; factory's `ci-loop` counts CI fix rounds.
//! - **cost, turns, tokens**: [`sum_rows`], the totals the run detail shows:
//!   cost counts every attempt (`earlierCostUsd`), tokens and turns the latest
//!   attempt of a reused row. A figure no execution reported is blank, never 0;
//!   one only some rows reported is marked `*` in the table.
//! - **usage_reported** (CSV): the executions whose row reported any usage.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::Value;
use whiphand_core::format::{format_tokens, format_usd};
use whiphand_core::js::{number_to_string, utf16_cmp};
use whiphand_core::jsval::{self, JsObject, ObjExt, to_json};
use whiphand_core::log_rows::sum_usage;
use whiphand_core::node_path;
use whiphand_core::run_tree::{StepRow, sum_rows};
use whiphand_core::store::runs::runs_dir;
use whiphand_core::store::schema::parse_manifest;
use whiphand_core::time::{date_parse, now_ms};

use crate::commands::{CmdResult, USAGE_ERROR, workspace_config};
use crate::io::{err_line, out_raw};

pub struct ReportArgs {
    pub since: Option<String>,
    pub workflow: Option<String>,
    pub csv: bool,
    pub dir: String,
}

/// `--since`: an ISO date or date-time (`2026-12-01`, read as UTC), or an age
/// back from `now_ms`: a whole number of hours, days or weeks (`12h`, `7d`, `2w`).
pub fn parse_since(text: &str, now_ms: f64) -> Option<f64> {
    let text = text.trim();
    for (unit, ms) in [
        ('h', 3_600_000.0),
        ('d', 86_400_000.0),
        ('w', 7.0 * 86_400_000.0),
    ] {
        if let Some(n) = text.strip_suffix(unit)
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(now_ms - n.parse::<f64>().ok()? * ms);
        }
    }
    date_parse(text)
}

/// One run as the report reads it.
pub struct ReportRun {
    pub run_id: String,
    pub workflow: String,
    pub started_ms: Option<f64>,
    pub dry_run: bool,
    pub rows: Vec<(StepRow, bool)>,
}

/// Reads one `run.json` the way the run readers do (`parse_manifest`);
/// `Err` says why it cannot be used.
pub fn read_run(run_dir: &Path, run_id: &str) -> Result<ReportRun, String> {
    let raw = fs::read(run_dir.join("run.json")).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "no run.json".to_string(),
        _ => format!("cannot read run.json ({e})"),
    })?;
    let json = jsval::parse(&String::from_utf8_lossy(&raw))
        .map_err(|_| "run.json is not valid JSON".to_string())?;
    let manifest =
        parse_manifest(&json).ok_or_else(|| "run.json is not a run manifest".to_string())?;
    Ok(report_run(&manifest, run_id))
}

fn report_run(manifest: &JsObject, run_id: &str) -> ReportRun {
    let json = to_json(&jsval::JsValue::Obj(manifest.clone()));
    let rows = json
        .get("steps")
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter_map(|v| {
                    let attempted = v.get("attempted") == Some(&Value::Bool(true));
                    StepRow::from_json(v).map(|r| (r, attempted))
                })
                .collect()
        })
        .unwrap_or_default();
    ReportRun {
        run_id: manifest
            .str_prop("runId")
            .map_or_else(|| run_id.to_string(), str::to_string),
        workflow: manifest.prop("workflow").to_js_string(),
        started_ms: manifest.str_prop("startedAt").and_then(date_parse),
        dry_run: manifest.prop("dryRun") == &jsval::JsValue::Bool(true),
        rows,
    }
}

/// One workflow and step id, summed over the runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub workflow: String,
    pub step: String,
    pub kind: String,
    pub runs: u64,
    pub spawns: u64,
    pub retries: u64,
    pub rejections: u64,
    /// `Some` for a loop only.
    pub fix_rounds: Option<u64>,
    /// The executions whose row reported any usage counter.
    pub usage_reported: u64,
    /// The counters the executions reported, as [`sum_rows`] adds them up.
    pub usage: JsObject,
    /// Step rows folded in, and of those how many reported each of [`COUNTERS`]:
    /// a counter some rows lack is a partial figure.
    pub rows: u64,
    pub counter_rows: [u64; 6],
    /// A row ran more than once (a resume, a findings retry): its turns and tokens
    /// are its latest attempt's, its cost every attempt's.
    pub reused: bool,
}

impl Line {
    /// Whether the figure for `COUNTERS[k]` leaves out some of the line's rows.
    pub fn partial(&self, k: usize) -> bool {
        self.counter_rows[k] > 0 && self.counter_rows[k] < self.rows
    }
}

fn ran(row: &StepRow) -> bool {
    !matches!(row.status.as_str(), "pending" | "disabled")
}

/// Inside a stage's second or later attempt, directly or further out.
fn in_stage_retry(row: &StepRow) -> bool {
    let own = row.stage.is_some() && row.iteration.unwrap_or(1.0) > 1.0;
    own || row
        .outer_loops
        .iter()
        .flatten()
        .any(|l| l.stage.is_some() && l.iteration > 1.0)
}

/// Every non-dry run's rows folded into one line per workflow and step id:
/// workflows by name, steps in the order they first appear (runs oldest first).
pub fn aggregate(runs: &[ReportRun]) -> Vec<Line> {
    let mut by_workflow: BTreeMap<&str, Vec<Line>> = BTreeMap::new();
    for run in runs.iter().filter(|r| !r.dry_run) {
        let lines = by_workflow.entry(&run.workflow).or_default();
        let mut seen: HashSet<String> = HashSet::new();
        for (row, attempted) in &run.rows {
            let kind = row.kind.as_deref().unwrap_or("agent");
            if kind == "stages" {
                continue;
            }
            let executions = u64::from(ran(row)) + u64::from(*attempted);
            if executions == 0 {
                continue;
            }
            let at = match lines.iter().position(|l| l.step == row.id) {
                Some(i) => i,
                None => {
                    lines.push(Line {
                        workflow: run.workflow.clone(),
                        step: row.id.clone(),
                        kind: kind.to_string(),
                        ..Line::default()
                    });
                    lines.len() - 1
                }
            };
            let line = &mut lines[at];
            if seen.insert(row.id.clone()) {
                line.runs += 1;
            }
            if kind == "loop" {
                let rounds = row.iterations.unwrap_or(0.0).max(1.0) as u64 - 1;
                *line.fix_rounds.get_or_insert(0) += rounds;
                continue;
            }
            line.spawns += executions;
            line.retries += if in_stage_retry(row) {
                executions
            } else {
                u64::from(*attempted && ran(row))
            };
            if matches!(kind, "manual" | "approval")
                && (row.verdict.as_deref() == Some("fail")
                    || (row.status == "failed" && row.exit_code == Some(1.0)))
            {
                line.rejections += 1;
            }
            let usage = sum_rows(std::slice::from_ref(row));
            line.rows += 1;
            for (k, key) in COUNTERS.iter().enumerate() {
                line.counter_rows[k] += u64::from(usage.prop(key).as_f64().is_some());
            }
            if !usage.is_empty() {
                line.usage_reported += executions;
            }
            line.reused |= *attempted || row.earlier_cost_usd.is_some();
            line.usage = sum_usage(&line.usage, &usage);
        }
    }
    by_workflow.into_values().flatten().collect()
}

/// The CSV's columns, in order.
pub const CSV_HEADER: [&str; 15] = [
    "workflow",
    "step",
    "kind",
    "runs",
    "spawns",
    "usage_reported",
    "retries",
    "gate_rejections",
    "fix_rounds",
    "cost_usd",
    "turns",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];

const COUNTERS: [&str; 6] = [
    "costUsd",
    "turns",
    "inputTokens",
    "outputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
];

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// A text cell (workflow, step, kind): one a spreadsheet would read as a formula
/// (`=`, `+`, `-`, `@`, tab, CR first, after any leading spaces, which some
/// spreadsheets trim) gets a leading `'` and quotes. Numeric columns never go
/// through here, so a number keeps its sign.
fn csv_text(text: &str) -> String {
    if text
        .trim_start_matches(' ')
        .starts_with(['=', '+', '-', '@', '\t', '\r'])
    {
        format!("\"'{}\"", text.replace('"', "\"\""))
    } else {
        csv_field(text)
    }
}

/// A sum to the micro-unit, so float noise (`0.30000000000000004`) never shows.
fn plain_number(n: f64) -> String {
    number_to_string((n * 1e6).round() / 1e6)
}

pub fn render_csv(lines: &[Line]) -> String {
    let mut out = format!("{}\n", CSV_HEADER.join(","));
    for l in lines {
        let is_loop = l.fix_rounds.is_some();
        let count = |n: u64| {
            if is_loop {
                String::new()
            } else {
                n.to_string()
            }
        };
        let mut fields = vec![
            csv_text(&l.workflow),
            csv_text(&l.step),
            csv_text(&l.kind),
            l.runs.to_string(),
            count(l.spawns),
            count(l.usage_reported),
            count(l.retries),
            count(l.rejections),
            l.fix_rounds.map(|n| n.to_string()).unwrap_or_default(),
        ];
        for key in COUNTERS {
            fields.push(
                l.usage
                    .prop(key)
                    .as_f64()
                    .map(plain_number)
                    .unwrap_or_default(),
            );
        }
        out.push_str(&fields.join(","));
        out.push('\n');
    }
    out
}

const TABLE_HEADER: [&str; 14] = [
    "workflow",
    "step",
    "kind",
    "runs",
    "spawns",
    "retries",
    "rejected",
    "fix rounds",
    "cost",
    "turns",
    "input",
    "output",
    "cache read",
    "cache write",
];

/// The usage cells of a line: `—` for a figure nobody reported, a trailing `*`
/// on one only some of its rows reported.
fn usage_cells(line: &Line, partial: impl Fn(usize) -> bool) -> Vec<String> {
    COUNTERS
        .iter()
        .enumerate()
        .map(|(k, key)| {
            let text = match line.usage.prop(key).as_f64() {
                None => return "—".to_string(),
                Some(v) if *key == "costUsd" => format_usd(v),
                Some(v) if *key == "turns" => number_to_string(v),
                Some(v) => format_tokens(v),
            };
            if partial(k) { format!("{text}*") } else { text }
        })
        .collect()
}

/// The readable table: a line per workflow and step, then the total.
pub fn render_table(lines: &[Line], runs: usize) -> String {
    if lines.is_empty() {
        return "No runs to report.\n".into();
    }
    let mut rows: Vec<Vec<String>> = vec![TABLE_HEADER.iter().map(|s| s.to_string()).collect()];
    let mut total = Line::default();
    for l in lines {
        let is_loop = l.fix_rounds.is_some();
        let count = |n: u64| {
            if is_loop {
                String::new()
            } else {
                n.to_string()
            }
        };
        let mut row = vec![
            l.workflow.clone(),
            l.step.clone(),
            l.kind.clone(),
            l.runs.to_string(),
            count(l.spawns),
            count(l.retries),
            count(l.rejections),
            l.fix_rounds.map(|n| n.to_string()).unwrap_or_default(),
        ];
        row.extend(usage_cells(l, |k| l.partial(k)));
        rows.push(row);
        total.rows += l.rows;
        for k in 0..COUNTERS.len() {
            total.counter_rows[k] += l.counter_rows[k];
        }
        total.reused |= l.reused;
        total.spawns += l.spawns;
        total.retries += l.retries;
        total.rejections += l.rejections;
        total.fix_rounds = Some(total.fix_rounds.unwrap_or(0) + l.fix_rounds.unwrap_or(0));
        total.usage = sum_usage(&total.usage, &l.usage);
    }
    let mut row = vec![
        "total".to_string(),
        String::new(),
        String::new(),
        runs.to_string(),
        total.spawns.to_string(),
        total.retries.to_string(),
        total.rejections.to_string(),
        total.fix_rounds.unwrap_or(0).to_string(),
    ];
    // A total leaves executions out where a line's own figure does, or where a
    // line that reported usage reported none of this counter (claude's tokens
    // beside copilot's cost). Lines with no usage at all (gates, commands) do not.
    let total_partial: Vec<bool> = (0..COUNTERS.len())
        .map(|k| {
            lines
                .iter()
                .any(|l| l.partial(k) || (l.usage_reported > 0 && l.counter_rows[k] == 0))
                && total.counter_rows[k] > 0
        })
        .collect();
    row.extend(usage_cells(&total, |k| total_partial[k]));
    rows.push(row);
    let partial = total_partial.iter().any(|p| *p);
    let widths: Vec<usize> = (0..TABLE_HEADER.len())
        .map(|c| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0))
        .collect();
    let mut out = String::new();
    let last = rows.len() - 1;
    for (i, r) in rows.iter().enumerate() {
        if i == last {
            let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
            out.push_str(rule.join("  ").trim_end());
            out.push('\n');
        }
        let cells: Vec<String> = r
            .iter()
            .enumerate()
            .map(|(c, cell)| {
                let pad = " ".repeat(widths[c] - cell.chars().count());
                // Names left, figures right.
                if c < 3 {
                    format!("{cell}{pad}")
                } else {
                    format!("{pad}{cell}")
                }
            })
            .collect();
        out.push_str(cells.join("  ").trim_end());
        out.push('\n');
    }
    out.push_str("— not reported (another runner, or a run from before usage was recorded)\n");
    if partial {
        out.push_str("* reported by only some of the step's executions\n");
    }
    if total.reused {
        out.push_str("turns and tokens: latest attempt of a resumed step; cost: every attempt\n");
    }
    out
}

pub fn report(args: ReportArgs) -> CmdResult {
    let since = match &args.since {
        None => None,
        Some(text) => match parse_since(text, now_ms()) {
            Some(ms) => Some(ms),
            None => {
                err_line(&format!(
                    "✘ --since: expected a date (2026-12-01) or an age (12h, 7d, 2w), got '{text}'"
                ));
                return Ok(USAGE_ERROR);
            }
        },
    };
    let workdir = node_path::resolve(&args.dir);
    let config = workspace_config(&workdir)?;
    let dir = runs_dir(&workdir, &config);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    // Run ids are timestamp-prefixed: oldest first.
    names.sort_by(|a, b| utf16_cmp(a, b));
    let mut runs = Vec::new();
    for name in names {
        match read_run(&Path::new(&dir).join(&name), &name) {
            Ok(run) => runs.push(run),
            Err(why) => err_line(&format!("⚠ skipped run {name}: {why}")),
        }
    }
    runs.retain(|r| {
        !r.dry_run
            && args.workflow.as_ref().is_none_or(|w| &r.workflow == w)
            && since.is_none_or(|s| r.started_ms.is_some_and(|t| t >= s))
    });
    let lines = aggregate(&runs);
    if args.csv {
        out_raw(&render_csv(&lines));
    } else {
        out_raw(&render_table(&lines, runs.len()));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_since_reads_ages_and_dates() {
        let now = 1_000_000_000_000.0;
        assert_eq!(parse_since("12h", now), Some(now - 12.0 * 3_600_000.0));
        assert_eq!(parse_since("7d", now), Some(now - 7.0 * 86_400_000.0));
        assert_eq!(parse_since("2w", now), Some(now - 14.0 * 86_400_000.0));
        assert_eq!(
            parse_since("2026-12-01", now),
            date_parse("2026-12-01T00:00:00Z")
        );
        assert_eq!(
            parse_since("2026-12-01T10:00:00Z", now),
            date_parse("2026-12-01T10:00:00Z")
        );
        for bad in ["d", "-1d", "7x", "last week", ""] {
            assert_eq!(parse_since(bad, now), None, "{bad}");
        }
    }

    #[test]
    fn report_csv_quotes_and_rounds() {
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"x\""), "\"say \"\"x\"\"\"");
        for formula in ["=1+1", "+x", "-x", "@SUM(A1)", "\tx", "\rx"] {
            assert_eq!(csv_text(formula), format!("\"'{formula}\""));
        }
        assert_eq!(csv_text("=a\"b"), "\"'=a\"\"b\"");
        assert_eq!(csv_text("  =1+1"), "\"'  =1+1\"");
        assert_eq!(csv_text("plan"), "plan");
        assert_eq!(csv_text("a,b"), "\"a,b\"");
        assert_eq!(plain_number(0.1 + 0.2), "0.3");
    }

    #[test]
    fn report_total_is_partial_only_where_a_measured_line_is() {
        let agent = Line {
            step: "a".into(),
            kind: "agent".into(),
            spawns: 1,
            usage_reported: 1,
            usage: whiphand_core::obj! { "costUsd" => 1.0, "turns" => 2.0, "inputTokens" => 5.0 },
            rows: 1,
            counter_rows: [1, 1, 1, 0, 0, 0],
            ..Line::default()
        };
        let gate = Line {
            step: "g".into(),
            kind: "approval".into(),
            spawns: 1,
            rows: 1,
            ..Line::default()
        };
        // A gate reports nothing: the total is still complete.
        let text = render_table(&[agent.clone(), gate.clone()], 1);
        assert!(!text.contains('*'), "{text}");
        // A copilot line reports cost but no tokens: the token total leaves it out.
        let copilot = Line {
            step: "c".into(),
            spawns: 1,
            usage_reported: 1,
            usage: whiphand_core::obj! { "costUsd" => 0.5 },
            rows: 1,
            counter_rows: [1, 0, 0, 0, 0, 0],
            ..Line::default()
        };
        let text = render_table(&[agent, gate, copilot], 1);
        let total = text.lines().find(|l| l.starts_with("total")).unwrap();
        assert!(total.contains("$1.50 "), "{text}");
        assert!(total.contains(" 2* ") && total.contains(" 5*"), "{text}");
        assert!(text.contains("* reported by only some"), "{text}");
    }
}
