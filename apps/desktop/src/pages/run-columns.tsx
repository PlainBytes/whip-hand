/**
 * The run table's shared shape: the workflow/run/status/started/duration
 * columns, and the formatting they need. Used by both the per-workspace Runs
 * grid and the cross-workspace Activity grid, which differ only in the
 * leading Workspace column.
 */
import {
  createTableColumn, Tooltip, tokens, type TableColumnDefinition, type TableColumnId,
} from '@fluentui/react-components';
import { BranchFork16Regular, LockClosed16Regular } from '@fluentui/react-icons';
import type { CSSProperties, JSX } from 'react';
import type { RunSummary } from '../agent/client.ts';
import { StatusBadge } from '../components/StatusBadge.tsx';
import { activeMs, formatElapsed } from '../shared/format.ts';

export type RecentRun = RunSummary & { workspace: string; identityKey?: string };

export const POLL_INTERVAL_MS = 5000;

/**
 * What to call a run in prose — a dialog title, an aria-label. The grid cell
 * shows both the name and the id; everywhere else one string has to do, and
 * the name is the one a human recognizes.
 */
export function runLabel(run: RunSummary): string {
  return run.name ?? run.runId;
}

const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

function parseWhen(value: unknown): Date | null {
  if (typeof value !== 'string') return null;
  const parsed = Date.parse(value);
  return Number.isNaN(parsed) ? null : new Date(parsed);
}

/**
 * When something happened, the PlainBytes way: `14:12` if it was today (in
 * local time), otherwise `26 Nov 2026`. Written out by hand rather than
 * through Intl, whose en-GB month names drift ("Sept"). `—` when unknown.
 */
export function formatStarted(startedAt: unknown, now: Date = new Date()): string {
  const when = parseWhen(startedAt);
  if (when === null) return '—';
  const today = when.getFullYear() === now.getFullYear()
    && when.getMonth() === now.getMonth()
    && when.getDate() === now.getDate();
  if (today) {
    return `${String(when.getHours()).padStart(2, '0')}:${String(when.getMinutes()).padStart(2, '0')}`;
  }
  return `${when.getDate()} ${MONTHS[when.getMonth()]} ${when.getFullYear()}`;
}

/**
 * formatStarted in mono, as times and dates are next to their words, with
 * the full local date and time on hover. The font size stays the caller's.
 */
export function StartedAt({ value }: { value: unknown }): JSX.Element {
  const when = parseWhen(value);
  return (
    <span style={MONO_WHEN} title={when === null ? undefined : when.toLocaleString()}>
      {formatStarted(value)}
    </span>
  );
}

const MONO_WHEN: CSSProperties = { fontFamily: 'var(--font-mono)', whiteSpace: 'nowrap' };

/** The run's active time — waits for the human, gates, stop-to-resume gaps and host suspend are not counted. */
export function formatDuration(run: RunSummary): string {
  // A run that never wrote endedAt (one still going, or one abandoned before
  // core could repair it) must not keep growing on every poll — fall back to
  // the last sign of life we have.
  const lastSeen = [run.endedAt, run.heartbeatAt, run.updatedAt]
    .find((v): v is string => typeof v === 'string');
  const end = lastSeen ? Date.parse(lastSeen) : Date.now();
  const ms = activeMs(run, end);
  return ms === null ? '—' : formatElapsed(ms);
}

/** Where a run is among a `stages` step's stage files — `stage 3/7` in the status cell. */
export interface StageProgress { index: number; total: number }

/**
 * A run's stage progress as its manifest records it: the stages step it
 * stopped in (or is still in) — one that is not done and has named a current
 * stage. A stages step that finished is no longer where the run is. The
 * summary is the manifest itself (see core's RunSummaryKnown), so `steps` is
 * there to read; anything malformed just reads as no progress.
 */
export function manifestStageProgress(run: RunSummary): StageProgress | undefined {
  if (!Array.isArray(run.steps)) return undefined;
  for (const step of run.steps as Array<Record<string, unknown>>) {
    if (step?.kind !== 'stages' || step.status === 'done' || step.status === 'disabled') continue;
    const current = step.currentStage as { index?: unknown } | undefined;
    if (typeof current?.index === 'number' && typeof step.total === 'number') {
      return { index: current.index, total: step.total };
    }
  }
  return undefined;
}

/** Live stage progress for a run if this app is watching it, else what its manifest records. */
export function runStageProgress(
  run: RunSummary, stages: ReadonlyMap<string, StageProgress>,
): StageProgress | undefined {
  return stages.get(run.runId) ?? manifestStageProgress(run);
}

/** An icon-column header: the glyph, named by a tooltip and an aria-label. */
function iconHeader(label: string, icon: JSX.Element) {
  return (
    <Tooltip relationship="label" content={label}>
      <span style={{ display: 'inline-flex' }}>{icon}</span>
    </Tooltip>
  );
}

/** The worktree glyph (with its branch/path tooltip) for a run that has one; nothing otherwise. */
export function WorktreeMarker({ run }: { run: RunSummary }) {
  if (!run.worktree) return null;
  return (
    <Tooltip
      relationship="description"
      content={(
        <>
          <div>Worktree on branch {run.worktree.branch}</div>
          <div>{run.worktree.path}</div>
          {run.worktree.continuedFrom && <div>Continued from run {run.worktree.continuedFrom}</div>}
        </>
      )}
    >
      <span style={{ display: 'inline-flex' }}><BranchFork16Regular aria-label="worktree" /></span>
    </Tooltip>
  );
}

/** The lock glyph for a locked run; nothing otherwise. */
export function LockedMarker({ run }: { run: RunSummary }) {
  if (!run.locked) return null;
  return (
    <Tooltip relationship="description" content="Locked">
      <span style={{ display: 'inline-flex' }}><LockClosed16Regular aria-label="locked" /></span>
    </Tooltip>
  );
}

const ICON_COLUMN_WIDTH = 48;

/**
 * Fluent sizes DataGrid columns equally by default, which would give the two
 * glyph columns as much room as Workflow. Both grids spread this onto each
 * header and body cell (`style={runColumnStyle(columnId)}`) so the icon
 * columns stay narrow and the rest share what is left. Fluent's own
 * `columnSizingOptions` only takes effect with resizable columns, which would
 * add drag handles nobody asked for.
 */
export function runColumnStyle(columnId: TableColumnId): CSSProperties | undefined {
  if (columnId !== 'worktree' && columnId !== 'locked') return undefined;
  return { flex: `0 0 ${ICON_COLUMN_WIDTH}px`, minWidth: ICON_COLUMN_WIDTH, maxWidth: ICON_COLUMN_WIDTH };
}

/**
 * The columns every run grid shares. `stages` is live stage progress by
 * runId (see the store's `liveStageProgress`), which wins over the manifest's
 * copy for a run this app is watching: a job hears a stage start at once, the
 * grid's poll only every few seconds.
 */
export function runColumns<T extends RunSummary>(
  waiting: ReadonlySet<string>, stages: ReadonlyMap<string, StageProgress> = new Map(),
): TableColumnDefinition<T>[] {
  return [
    createTableColumn<T>({
      columnId: 'workflow',
      renderHeaderCell: () => 'Workflow',
      // A run in a repository below the workspace names it under the workflow.
      renderCell: run => {
        const workflow = typeof run.workflow === 'string' ? run.workflow : '—';
        if (run.subdir === undefined) return workflow;
        return (
          <span style={{ display: 'flex', flexDirection: 'column', minWidth: 0 }}>
            <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{workflow}</span>
            <span
              data-testid={`run-subdir-${run.runId}`}
              style={{
                fontFamily: tokens.fontFamilyMonospace,
                fontSize: tokens.fontSizeBase100,
                color: tokens.colorNeutralForeground3,
              }}
            >
              {run.subdir}
            </span>
          </span>
        );
      },
    }),
    createTableColumn<T>({
      // Still 'runId': both grids address this column by that id.
      columnId: 'runId',
      renderHeaderCell: () => 'Run',
      // A named run leads with its name and keeps the id beneath it, dimmed:
      // the name is what a human recognizes, but the id is what `--resume`
      // and `whiphand rename-run` take, so it must stay readable and copyable.
      renderCell: run => (
        <span style={{ display: 'flex', alignItems: 'center', gap: 4, minWidth: 0 }}>
          {run.name === undefined ? run.runId : (
            <span style={{ display: 'flex', flexDirection: 'column', minWidth: 0 }}>
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {run.name}
              </span>
              <span style={{
                fontFamily: tokens.fontFamilyMonospace,
                fontSize: tokens.fontSizeBase100,
                color: tokens.colorNeutralForeground3,
              }}>
                {run.runId}
              </span>
            </span>
          )}
        </span>
      ),
    }),
    // The worktree and lock glyphs get columns of their own rather than
    // sitting in front of the run name, so names line up across every row.
    // Both show wherever a run appears — including the cross-workspace
    // Activity grid: a locked run reads as locked everywhere.
    createTableColumn<T>({
      columnId: 'worktree',
      renderHeaderCell: () => iconHeader('Worktree', <BranchFork16Regular />),
      renderCell: run => <WorktreeMarker run={run} />,
    }),
    createTableColumn<T>({
      columnId: 'locked',
      renderHeaderCell: () => iconHeader('Locked', <LockClosed16Regular />),
      renderCell: run => <LockedMarker run={run} />,
    }),
    createTableColumn<T>({
      columnId: 'status',
      renderHeaderCell: () => 'Status',
      // A live run blocked on the human still reads 'running' on disk. Swap the
      // pill people already scan rather than adding a column the grid must carry.
      //
      // A run inside a stages step reports progress in stages beside it —
      // `running · stage 3/7` — rather than leaving a long staged run a bare
      // 'running' for an hour.
      renderCell: run => {
        const progress = runStageProgress(run, stages);
        return (
          <span style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
            <StatusBadge status={waiting.has(run.runId) ? 'waiting' : run.status} />
            {progress !== undefined && (
              <span data-testid={`run-stage-progress-${run.runId}`}>
                {` · stage ${progress.index}/${progress.total}`}
              </span>
            )}
          </span>
        );
      },
    }),
    createTableColumn<T>({
      columnId: 'started',
      renderHeaderCell: () => 'Started',
      renderCell: run => <StartedAt value={run.startedAt} />,
    }),
    createTableColumn<T>({
      columnId: 'duration',
      renderHeaderCell: () => 'Duration',
      renderCell: run => formatDuration(run),
    }),
  ];
}
