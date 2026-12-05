import { Badge, Button, Tooltip} from '@fluentui/react-components';
import { DismissFilled, PauseFilled } from '@fluentui/react-icons';
import { WorkspaceDot } from './WorkspaceDot.tsx';
import { RowGlyph, RowTrailing, SIDEBAR_ROW_GAP, SIDEBAR_ROW_STYLE } from './sidebar-row.tsx';
import { isWaitingJob, type JobState } from '../state/store.ts';
import { AWAIT_LABEL, manualLabel } from '../lib/await-copy.ts';
import { STATUS_BADGE_SIZE, STATUS_SPINNER_SIZE, WAITING_BADGE_COLOR } from '../lib/status-style.ts';
import { basename } from '../lib/workspace-identity.ts';
import { PbSpinner } from './PbSpinner.tsx';

/** Beyond this, the rest collapse into a single "+N more" row into Activity. */
const MAX_ROWS = 5;

function rowName(job: JobState): string {
  return job.runName ?? job.runId ?? '(starting…)';
}

/**
 * The precise wording for what a job is doing, shared by the tooltip and the
 * accessible name — `AWAIT_LABEL`/`manualLabel` are already the one place
 * this copy is centralised, so the row does not invent its own "waiting".
 */
export function stateLabel(job: JobState): string {
  const base = job.awaiting ? AWAIT_LABEL[job.awaiting.reason]
    : job.pendingManual ? manualLabel(job.pendingManual.kind)
    : 'running';
  // A long staged run says how far through its stages it is, the same
  // `stage 3/7` the run grids show.
  const stage = job.stageProgress;
  return stage === undefined ? base : `${base} · stage ${stage.index}/${stage.total}`;
}

/**
 * Whether two `ongoingJobs` lists draw the same rows: same jobs, same order,
 * and the same values for every field a row reads. Lets the Sidebar keep its
 * previous list across the pty chunks and log lines that give every job a new
 * identity without changing anything shown here.
 */
export function sameOngoingRows(a: readonly JobState[], b: readonly JobState[]): boolean {
  if (a.length !== b.length) return false;
  return a.every((job, i) => {
    const other = b[i];
    return job.jobId === other.jobId
      && job.runName === other.runName
      && job.runId === other.runId
      && job.workdir === other.workdir
      && job.identityKey === other.identityKey
      && job.awaiting === other.awaiting
      && job.pendingManual === other.pendingManual
      && job.stageProgress === other.stageProgress;
  });
}

export type RunStatus = 'running' | 'waiting' | 'failed';

/**
 * The row's trailing marker, mirroring the shape of `StepStatusIcon`: a
 * spinner while the run is live, and a filled circular badge once it's
 * waiting on the human (or failed). `failed` is not reachable from this list
 * today — `ongoingJobs` filters to `!job.finished`, so a failed run leaves
 * the sidebar the moment it fails — but is kept ready for if that selector
 * ever changes, and is exercised directly by tests. The markers stay
 * decorative: the row's accessible name already carries the state.
 */
export function RunStatusIcon({ status }: { status: RunStatus }) {
  switch (status) {
    case 'running':
      return <PbSpinner size={STATUS_SPINNER_SIZE} aria-label="Running" />;
    case 'waiting':
      return (
        <Badge appearance="filled" shape="circular" color={WAITING_BADGE_COLOR} size={STATUS_BADGE_SIZE} icon={<PauseFilled />} />
      );
    case 'failed':
      return (
        <Badge appearance="filled" shape="circular" color="danger" size={STATUS_BADGE_SIZE} icon={<DismissFilled />} />
      );
  }
}

export interface OngoingRunsProps {
  jobs: JobState[];
  onOpenRun: (job: JobState) => void;
  /** The cap keeps this section's height bounded; the overflow row is how the true count stays reachable. */
  onShowMore: () => void;
}

/**
 * Shared by every row in this list. `+N more` gets an empty `<RowGlyph>` of
 * its own, so it's the row's *content*, not just this button style, that
 * lines up with the run names above it.
 */
const ROW_STYLE = { ...SIDEBAR_ROW_STYLE, minWidth: 0 };

/**
 * Clickable rows for live jobs — running or blocked on the human — above the
 * Activity item, so switching to the one that needs attention doesn't
 * require a detour through the Activity grid. Purely derived from
 * `state.jobs` via the `ongoingJobs` selector; see Sidebar for the
 * preference that can hide this section entirely.
 */
export function OngoingRuns({ jobs, onOpenRun, onShowMore }: OngoingRunsProps) {
  if (jobs.length === 0) return null;
  const shown = jobs.slice(0, MAX_ROWS);
  const overflow = jobs.length - shown.length;

  return (
    <div
      role="group"
      aria-label="Ongoing runs"
      style={{ display: 'flex', flexDirection: 'column', gap: SIDEBAR_ROW_GAP }}
    >
      {shown.map(job => {
        const waiting = isWaitingJob(job);
        const name = rowName(job);
        const label = stateLabel(job);
        const workspace = job.workdir ? basename(job.workdir) : undefined;
        const tooltip = `${name} — ${label}${workspace ? ` · ${workspace}` : ''}`;
        return (
          <Tooltip key={job.jobId} content={tooltip} relationship="description">
            <Button
              appearance="subtle"
              aria-label={tooltip}
              onClick={() => onOpenRun(job)}
              style={ROW_STYLE}
            >
              <span style={{ display: 'flex', alignItems: 'center', width: '100%', minWidth: 0 }}>
                <RowGlyph>
                  {job.workdir && <WorkspaceDot path={job.workdir} identityKey={job.identityKey} />}
                </RowGlyph>
                <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', flex: 1, minWidth: 0 }}>
                  {name}
                </span>
                <RowTrailing>
                  <RunStatusIcon status={waiting ? 'waiting' : 'running'} />
                </RowTrailing>
              </span>
            </Button>
          </Tooltip>
        );
      })}
      {overflow > 0 && (
        <Button
          appearance="subtle"
          onClick={onShowMore}
          style={ROW_STYLE}
        >
          <span style={{ display: 'flex', alignItems: 'center', width: '100%', minWidth: 0 }}>
            <RowGlyph />
            <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', flex: 1, minWidth: 0 }}>
              +{overflow} more
            </span>
          </span>
        </Button>
      )}
    </div>
  );
}
