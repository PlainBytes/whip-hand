//! One run: the step tree beside its log, costs, events, artifacts and diff.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, List, ListState, Paragraph, Tabs};
use whiphand_core::format::{format_tokens, format_usd};
use whiphand_core::js::number_to_string;
use whiphand_core::jsval::ObjExt;
use whiphand_core::log_rows::total_tokens;
use whiphand_core::run_tree::{StepRow, cost_report, run_spend, stage_stop_sentence};

use crate::model::Model;
use crate::model::detail::{DiffState, Pane, RunDetail, Tab};
use crate::model::runs::row;
use crate::update::detail::is_foreign;
use crate::view::theme;
use crate::view::widgets::{artifact, diff, log, tree};

/// Below this width the tree goes above the tabs instead of beside them.
const SIDE_BY_SIDE: u16 = 100;

fn pane_block(title: Option<String>, focused: bool) -> Block<'static> {
    let block = match title {
        Some(t) => Block::bordered().title(t),
        None => Block::bordered(),
    };
    if focused {
        block.border_style(theme::bold())
    } else {
        block.border_style(theme::dim())
    }
}

fn header(model: &Model, d: &RunDetail, width: u16) -> Text<'static> {
    let Some(manifest) = &d.manifest else {
        return Text::from(Line::from(vec![
            Span::styled(d.run_id.clone(), theme::bold()),
            Span::styled("  loading…", theme::dim()),
        ]));
    };
    let job = model.job_for(&d.run_id).map(|(_, j)| j);
    let r = row(manifest, job, model.now_ms);
    let mut first = vec![Span::styled(
        r.name.clone().unwrap_or_else(|| r.run_id.clone()),
        theme::bold(),
    )];
    if r.name.is_some() {
        first.push(Span::styled(format!(" ({})", r.run_id), theme::dim()));
    }
    first.push(Span::raw(format!("  {}  ", r.workflow)));
    first.push(Span::styled(r.status.clone(), theme::status(&r.status)));
    first.push(Span::raw(format!("  {}", r.elapsed)));
    if r.waiting {
        first.push(Span::styled("  waiting on you", theme::waiting()));
    }
    // The run total: every step and iteration, after the time it took; after
    // "waiting on you" too, which must survive a narrow terminal. Only whole:
    // half a total reads as a different figure.
    if let Some(spend) = run_spend(&d.steps) {
        let total = Span::styled(format!("  {spend}"), theme::dim());
        let used: usize = first.iter().map(Span::width).sum();
        if used + total.width() <= usize::from(width) {
            first.push(total);
        }
    }
    if let Some(subdir) = manifest.get("subdir").and_then(|s| s.as_str()) {
        first.push(Span::styled(format!("  in {subdir}"), theme::dim()));
    }
    if let Some(branch) = manifest
        .pointer("/worktree/branch")
        .and_then(|b| b.as_str())
    {
        first.push(Span::styled(format!("  ⎇ {branch}"), theme::dim()));
    }
    if let Some(from) = manifest
        .pointer("/worktree/continuedFrom")
        .and_then(|b| b.as_str())
    {
        first.push(Span::styled(
            format!("  continued from run {from}"),
            theme::dim(),
        ));
    }
    if r.locked {
        first.push(Span::styled("  [locked]", theme::dim()));
    }
    let mut second = Vec::new();
    if is_foreign(model) {
        second.push(Span::styled(
            "owned by another whiphand process: read-only, refreshed every second",
            theme::warning_bar(),
        ));
    } else if let Some(stop) = stage_stop_sentence(&d.steps).filter(|_| r.status != "running") {
        second.push(Span::styled(stop, theme::error()));
    }
    Text::from(vec![Line::from(first), Line::from(second)])
}

pub fn render(model: &Model, frame: &mut Frame, area: Rect) {
    let Some(d) = &model.detail else {
        return;
    };
    let [head, body] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(area);
    frame.render_widget(Paragraph::new(header(model, d, head.width)), head);
    let (tree_area, tabs_area) = if body.width >= SIDE_BY_SIDE {
        let [t, r] =
            Layout::horizontal([Constraint::Percentage(36), Constraint::Min(0)]).areas(body);
        (t, r)
    } else {
        let lines = d.tree_lines().len() as u16 + 2;
        let [t, r] = Layout::vertical([
            Constraint::Max(lines.min(body.height * 2 / 5)),
            Constraint::Min(0),
        ])
        .areas(body);
        (t, r)
    };
    render_tree(model, d, frame, tree_area);
    render_tabs(d, frame, tabs_area);
}

fn render_tree(model: &Model, d: &RunDetail, frame: &mut Frame, area: Rect) {
    let focused = d.pane == Pane::Tree;
    let block = pane_block(Some(" Steps ".into()), focused);
    let lines = tree::lines(d, model.now_ms);
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new("No steps recorded yet.")
                .style(theme::dim())
                .block(block),
            area,
        );
        return;
    }
    let highlight = if focused {
        theme::selected()
    } else {
        theme::bold()
    };
    let list = List::new(lines).block(block).highlight_style(highlight);
    let mut state = ListState::default().with_selected(Some(d.tree_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn tab_title(d: &RunDetail) -> Option<String> {
    // The Costs tab is the whole run's, whatever step the log is filtered to.
    if d.tab == Tab::Costs {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(step) = &d.filter_step {
        parts.push(format!("step {step}"));
    }
    if d.errors_only && matches!(d.tab, Tab::Log | Tab::Events) {
        parts.push("errors only".into());
    }
    (!parts.is_empty()).then(|| format!(" {} ", parts.join(" · ")))
}

fn render_tabs(d: &RunDetail, frame: &mut Frame, area: Rect) {
    let focused = d.pane == Pane::Tabs;
    let block = pane_block(tab_title(d), focused);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [bar, content] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
    let titles = Tab::ALL
        .iter()
        .enumerate()
        .map(|(i, t)| format!("{} {}", i + 1, t.title()));
    let selected = Tab::ALL.iter().position(|t| *t == d.tab).unwrap_or(0);
    frame.render_widget(
        Tabs::new(titles)
            .select(selected)
            .highlight_style(theme::selected()),
        bar,
    );
    match d.tab {
        Tab::Log | Tab::Events => render_log(d, frame, content),
        Tab::Costs => render_costs(d, frame, content),
        Tab::Artifacts => render_artifacts(d, frame, content),
        Tab::Diff => render_diff(d, frame, content),
    }
}

fn render_log(d: &RunDetail, frame: &mut Frame, area: Rect) {
    let rows = d.visible_log();
    if rows.is_empty() {
        let text = if !d.log.loaded {
            "Loading the log…"
        } else {
            "Nothing logged here yet."
        };
        frame.render_widget(Paragraph::new(text).style(theme::dim()), area);
        return;
    }
    let mut height = usize::from(area.height);
    let mut lines = Vec::new();
    let at_top = d.log_scroll + height >= rows.len();
    if at_top && (!d.log.at_start || d.loading_earlier) && height > 1 {
        lines.push(Line::styled(
            if d.loading_earlier {
                "loading earlier lines…"
            } else {
                "earlier lines in run.log: scroll up"
            },
            theme::dim(),
        ));
        height -= 1;
    }
    lines.extend(log::lines(
        &rows,
        d.log_scroll,
        height,
        d.tab == Tab::Events,
    ));
    frame.render_widget(Paragraph::new(lines), area);
}

/// Model names longer than this are cut, so the figures stay in 80 columns.
const MODEL_WIDTH: usize = 30;
/// Column widths of cost, input, cache read, cache write and output.
const MODEL_COLUMNS: [usize; 5] = [7, 7, 11, 12, 7];
/// The same with turns after the cost and premium requests at the end.
const STEP_COLUMNS: [usize; 7] = [7, 6, 7, 11, 12, 7, 8];

fn usd(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), format_usd)
}

fn tokens(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), format_tokens)
}

fn count(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), number_to_string)
}

fn columns<T: AsRef<str>>(lead: &str, cells: &[T], widths: &[usize]) -> String {
    let mut line = lead.to_string();
    for (cell, width) in cells.iter().zip(widths) {
        line.push_str(&format!("{:>width$}", cell.as_ref()));
    }
    line
}

/// The Costs tab's text: the run total, then each model, then each step
/// execution. Never wrapped, so its length does not depend on the pane.
pub fn cost_lines(steps: &[StepRow]) -> Vec<Line<'static>> {
    let report = cost_report(steps);
    if report.is_empty() {
        return vec![Line::styled(
            "No spend reported for this run.",
            theme::dim(),
        )];
    }
    let total = |key: &str| report.total.prop(key).as_f64();
    let mut figures = vec![
        ("cost", usd(total("costUsd"))),
        ("input tokens", tokens(total("inputTokens"))),
        ("cache read tokens", tokens(total("cacheReadTokens"))),
        ("cache write tokens", tokens(total("cacheWriteTokens"))),
        ("output tokens", tokens(total("outputTokens"))),
        ("all tokens", tokens(total_tokens(&report.total))),
    ];
    if let Some(premium) = total("premiumRequests") {
        figures.push(("premium requests", number_to_string(premium)));
    }
    let mut lines = vec![Line::styled("Run total", theme::bold())];
    lines.extend(
        figures
            .into_iter()
            .map(|(label, value)| Line::raw(format!("  {label:<20}{value}"))),
    );
    lines.push(Line::styled(
        "Cache reads re-count the conversation context on every turn.",
        theme::dim(),
    ));

    if !report.models.is_empty() {
        let names: Vec<String> = report
            .models
            .iter()
            .map(|m| {
                if m.model.chars().count() <= MODEL_WIDTH {
                    m.model.clone()
                } else {
                    let head: String = m.model.chars().take(MODEL_WIDTH - 1).collect();
                    format!("{head}…")
                }
            })
            .collect();
        let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
        lines.push(Line::default());
        lines.push(Line::styled("By model", theme::bold()));
        lines.push(Line::styled(
            columns(
                &format!("  {:<width$}", ""),
                &["cost", "input", "cache read", "cache write", "output"],
                &MODEL_COLUMNS,
            ),
            theme::dim(),
        ));
        for (m, name) in report.models.iter().zip(&names) {
            lines.push(Line::raw(columns(
                &format!("  {name:<width$}"),
                &[
                    usd(m.cost_usd),
                    tokens(m.input_tokens),
                    tokens(m.cache_read_tokens),
                    tokens(m.cache_write_tokens),
                    tokens(m.output_tokens),
                ],
                &MODEL_COLUMNS,
            )));
        }
    }

    // Two lines a step: its name, runner and model would not fit beside
    // seven figures.
    lines.push(Line::default());
    lines.push(Line::styled("By step", theme::bold()));
    lines.push(Line::styled(
        columns(
            "  ",
            &[
                "cost",
                "turns",
                "input",
                "cache read",
                "cache write",
                "output",
                "premium",
            ],
            &STEP_COLUMNS,
        ),
        theme::dim(),
    ));
    for s in &report.steps {
        lines.push(Line::from(vec![
            Span::raw(s.label.clone()),
            Span::styled(
                format!(
                    "  {} · {}",
                    s.runner.as_deref().unwrap_or("—"),
                    s.model.as_deref().unwrap_or("—")
                ),
                theme::dim(),
            ),
        ]));
        lines.push(Line::raw(columns(
            "  ",
            &[
                usd(s.cost_usd),
                count(s.turns),
                tokens(s.input_tokens),
                tokens(s.cache_read_tokens),
                tokens(s.cache_write_tokens),
                tokens(s.output_tokens),
                count(s.premium_requests),
            ],
            &STEP_COLUMNS,
        )));
    }
    lines
}

fn render_costs(d: &RunDetail, frame: &mut Frame, area: Rect) {
    if d.manifest.is_none() {
        frame.render_widget(Paragraph::new("Loading…").style(theme::dim()), area);
        return;
    }
    let lines = cost_lines(&d.steps);
    // A refetch can shorten the report under a scrolled view.
    let scroll = d.costs_scroll.min(lines.len().saturating_sub(1) as u16);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), area);
}

fn render_artifacts(d: &RunDetail, frame: &mut Frame, area: Rect) {
    if let Some(view) = &d.artifact_view {
        artifact::render(view, "q", frame, area);
        return;
    }
    if d.artifacts.is_empty() {
        frame.render_widget(
            Paragraph::new("No artifacts yet.").style(theme::dim()),
            area,
        );
        return;
    }
    let items: Vec<Line> = d
        .artifacts
        .iter()
        .map(|(name, _)| Line::raw(name.clone()))
        .collect();
    let list = List::new(items).highlight_style(theme::selected());
    let mut state = ListState::default().with_selected(Some(d.artifact_cursor));
    frame.render_stateful_widget(list, area, &mut state);
}

fn render_diff(d: &RunDetail, frame: &mut Frame, area: Rect) {
    let diff = match &d.diff {
        None | Some(DiffState::Loading) => {
            frame.render_widget(
                Paragraph::new("Loading the diff…").style(theme::dim()),
                area,
            );
            return;
        }
        Some(DiffState::Failed(e)) => {
            frame.render_widget(Paragraph::new(e.clone()).style(theme::error()), area);
            return;
        }
        Some(DiffState::Loaded(None)) => {
            frame.render_widget(
                Paragraph::new("Not a git repository: nothing to diff.").style(theme::dim()),
                area,
            );
            return;
        }
        Some(DiffState::Loaded(Some(diff))) if diff.files.is_empty() => {
            frame.render_widget(Paragraph::new("No changes.").style(theme::dim()), area);
            return;
        }
        Some(DiffState::Loaded(Some(diff))) => diff,
    };
    let files = diff::file_lines(diff);
    let list_height = (files.len() as u16).min(area.height / 3).max(1);
    let [list_area, patch_area] =
        Layout::vertical([Constraint::Length(list_height), Constraint::Min(0)]).areas(area);
    let list = List::new(files).highlight_style(theme::selected());
    let mut state = ListState::default().with_selected(Some(d.diff_cursor));
    frame.render_stateful_widget(list, list_area, &mut state);
    if let Some(file) = diff.files.get(d.diff_cursor) {
        let block = Block::default()
            .borders(ratatui::widgets::Borders::TOP)
            .border_style(theme::dim());
        frame.render_widget(
            Paragraph::new(diff::patch_lines(file))
                .block(block)
                .scroll((d.diff_scroll, 0))
                .style(Style::new()),
            patch_area,
        );
    }
}
