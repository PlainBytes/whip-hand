import { create } from 'zustand';
import type { ConnectionStatus, RunSummary } from '../agent/client.ts';
import type {
  ConfigGetResult,
  DoctorResult,
  JobStatus,
  ListMcpServersResult,
  ListModelsResult,
  ListPluginsResult,
  ListWorkflowsResult,
  WhiphandEventParams,
  PtyDataParams,
  PtyExitParams,
  PtyAwaitParams,
  AwaitReason,
  PtyStartedParams,
  PtyResizedParams,
  RunStateChangedParams,
  StepLogParams,
  ManualRequestParams,
  ManualResolvedParams,
  JobScrollback,
  JobSummary,
} from '../shared/protocol.gen.ts';
import type { LoopRef, ManualRequest, StepKind, StepMode, StepProgress, UsageReport } from '../shared/types.ts';
import { executionKey } from '../shared/execution-key.ts';
import { addDegradation, type RunDegradation } from '../lib/run-degradations.ts';
import {
  findWorkspaceKey, sameWorkspace, toNative, type WorkspaceRef,
} from '../shared/path-form.ts';
import type { AppState as AppStateData, RunRestrictionOverrides, WindowsPty } from '../shared/protocol.gen.ts';
import type { LogRow } from '../shared/log-rows.ts';
import {
  lastActionText, mergeUsage, nextSpawn, progressActionText, reportUsage, summarizeEvent, withoutUsage, type SpawnUsage,
} from '../shared/log-rows.ts';
import { preselect, type PendingAttachment, type RunAgain } from '../lib/new-run-draft.ts';
import { releaseThumbnail } from '../lib/draft-thumbnails.ts';
import { randomId } from '../lib/random-id.ts';
import {
  activateTab, adoptRunIds, closeTab, convertDraftTab, openDraftTab, openTab, pinTab, retargetTab, runTabTarget, withClosed, type AnyTab, type RunTabTarget,
} from '../lib/run-tabs.ts';

/**
 * Workflows, the runs list, per-job live state, doctor results, config, the
 * workspace path and agent status all live here — see JobState below for the
 * per-job shape that the whiphandEvent/runStateChanged/stepLog/ptyStarted/
 * ptyExit notifications reduce into.
 */

export interface StepState {
  /** The declared step id. Not unique once loops repeat a step — see `key`. */
  id: string;
  /** Unique per *execution*: 'execute' at the top level, 'execute#2' in a loop. */
  key: string;
  kind?: StepKind;
  /** id of the enclosing loop, when this execution happened inside one. */
  loopId?: string;
  /** 1-based iteration this execution belongs to; absent outside a loop. */
  iteration?: number;
  /**
   * Loops enclosing `loopId` itself, outermost first — absent or empty
   * outside nested loops. Mirrors the manifest row's own field (see
   * whiphand-core's store/journal.rs); a loop's own row carries it too,
   * identified by *its* enclosing loop exactly as a leaf step's row is.
   */
  outerLoops?: LoopRef[];
  /**
   * The stage file this execution ran under, when `loopId` names a `stages`
   * frame rather than a plain loop. Mirrors the manifest row's own field.
   */
  stage?: string;
  /**
   * id of the enclosing `stages` step, on a row seeded from the declared plan
   * (manifest only — no event carries it). What lets a body row that has not
   * run yet, and so has no `stage`, still sit under its stages step.
   */
  stagesId?: string;
  /** On a `stages` step's own row: how many stage files it found. */
  total?: number;
  /** On a `stages` step's own row: how many stages it finished, once it is done. */
  completed?: number;
  /** On a `stages` step's own row: the attempt number of `currentStage`. */
  attempt?: number;
  /** On a `stages` step's own row: how many attempts `currentStage` has in all. Absent on older manifests. */
  maxAttempts?: number;
  /** On a `stages` step's own row: stage ids accepted so far, in order. */
  completedStages?: string[];
  /** On a `stages` step's own row: the stage file its body is running against. */
  currentStage?: { id: string; title: string; index: number };
  /** On a `stages` step's own row: `currentStage` ran out of retries and went to triage. */
  exhausted?: boolean;
  /** On a `stages` step's own row: each rejection that sent the run back to its replan loop, in order. */
  replans?: Array<{ stageId: string; gate: string; target: string }>;
  /**
   * On a `stages` step's own row: every stage started so far, by stage id —
   * title, position and attempt budget. Mirrors the manifest row's own field,
   * which is what lets a stage finished before the page opened keep its name.
   * Absent on manifests recorded before it existed.
   */
  startedStages?: Record<string, { title: string; index: number; maxAttempts?: number }>;
  /** On a loop's own row: how many iterations it has run so far. */
  iterations?: number;
  /**
   * On a loop's own row: the iteration budget, so the stepper can say "2 of 3".
   * Optional — a manifest written before the budget was recorded has none, and
   * the loop header simply drops the "of N" half.
   */
  maxIterations?: number;
  runner?: string;
  model?: string;
  mode?: StepMode;
  status: 'pending' | 'running' | 'done' | 'failed' | 'interrupted' | 'disabled';
  exitCode?: number;
  artifact?: string;
  verdict?: 'pass' | 'fail';
  startedAt?: string;
  endedAt?: string;
  /** Total ms this row spent waiting (closed waits). Absent until it has waited; see activeMs. */
  waitedMs?: number;
  /** When the wait still open began; absent when not waiting. */
  waitingSince?: string;
  /**
   * Summary of what a headless step is doing, folded from step:progress.
   * Mirrors the manifest's own progress field, so a step card reads the same
   * whether the run is live (events) or being reviewed later (manifest).
   */
  progress?: UsageReport & { lastAction?: string };
  /**
   * What earlier attempts of this row cost, in USD, that `progress` (the latest
   * attempt's) no longer shows. Mirrors the manifest row's field (RunJournal's
   * carry_cost); counted into every spend total, as a step's budget counts it.
   */
  earlierCostUsd?: number;
  /**
   * This execution's usage spawn by spawn, so an interactive step's harvest
   * adds to its session while a spawn's own running totals replace each
   * other. Set by the first usage report, moved on by step:spawn, cleared at
   * step:start. Kept in lockstep with RunJournal.foldProgress.
   */
  spawnUsage?: SpawnUsage;
  /**
   * Which of the engine's two spawns this execution is on right now, from
   * step:spawn. Only interactive steps ever reach 'harvest' — the pass that
   * reads the session back and writes the artifact — and that is the whole
   * reason this is recorded: see lib/step-phase.ts. Cleared at step:done,
   * because a finished step is on no phase at all.
   */
  phase?: 'main' | 'harvest';
  /**
   * Set on a row the store had to guess into existence: an event for this
   * step/loop id arrived with no `currentExecution` mapping (or, failing
   * that, no prior execution of this id at all), so the row's `status` here
   * is not to be trusted — see `mergeSteps` in RunDetailPage.tsx, which
   * overlays every other live field but keeps the disk status for a row
   * marked `inferred`. Cleared by the next authoritative status event for the
   * same row (step:start, step:done, step:verdict, step:skipped, loop:start,
   * loop:done, or finalizeRunningSteps).
   */
  inferred?: boolean;
}

/** One line of the running step's live feed: an agent's transcript, or a command and its output. */
export interface ActivityLine {
  stepId: string;
  text: string;
  /** Which stream a command's output line came from. */
  stream?: 'stdout' | 'stderr';
  /** Set on a command step's lines, whose spaces and line breaks the page keeps. */
  command?: boolean;
}

// executionKey is imported from shared/execution-key.ts and re-exported here so
// existing importers of this module (e.g. RunDetailPage.tsx) are unaffected.
export { executionKey };

export interface LogLine {
  stream: 'stdout' | 'stderr';
  line: string;
}

export interface JobState {
  jobId: string;
  /**
   * Absolute workspace path the job was started in, carried on its
   * notifications so a job from another workspace never drives this
   * workspace's window title or run rows. An *untagged* job counts as
   * belonging to no workspace: both writers (noteJobWorkspace at startRun,
   * and the notifications themselves) tag before any event can arrive, so
   * the only way to be untagged is to predate this field.
   */
  workdir?: string;
  /**
   * That workspace's identity key, from the agent, which is what "is this the
   * open workspace" compares when both sides have one (see `jobInWorkspace`).
   * The webview cannot canonicalize a path itself, so it never computes one.
   */
  identityKey?: string;
  runId?: string;
  /**
   * The run's display label, learned from run:start/run:resume. Kept on the
   * job so a notification can say "OAuth support" rather than a timestamp
   * without a round-trip to read the run's marker file.
   */
  runName?: string;
  /** Status as reported by the last runStateChanged notification seen, if any. */
  status?: JobStatus;
  /**
   * True when `status` was last set from a job summary snapshot
   * (applyJobSummaries) rather than a live runStateChanged notification. A
   * summary-sourced status can still be replaced by a fresher summary — the
   * whole point of re-fetching listJobs on reconnect is to learn a status
   * this client missed the live notification for — and so can a live
   * 'running', once a fresher summary reports the run actually ended: a job
   * never goes from terminal back to running. See applyJobSummaries.
   */
  statusFromSummary?: boolean;
  /** True once a run:done / run:error / run:cancelled whiphandEvent has been seen for this job. */
  finished: boolean;
  errorMessage?: string;
  /** Execution keys in the order they first appeared. */
  stepOrder: string[];
  /** Keyed by execution key, not step id. */
  steps: Record<string, StepState>;
  /**
   * stepId -> the execution key its later events (artifact, verdict, done)
   * belong to. Set by step:start, which is the only event carrying iteration.
   */
  currentExecution: Record<string, string>;
  /** Set while a manual/approval step is waiting on this human. */
  pendingManual?: ManualRequest;
  /**
   * Where the run is among a `stages` step's stage files, from the latest
   * `stages:item` — what the runs grid and the sidebar say instead of a raw
   * step count. Cleared by `stages:done`: once the stages step is over, the
   * run is no longer "in stage 7 of 7".
   */
  stageProgress?: { stagesId: string; index: number; total: number; title: string; attempt: number };
  /**
   * Every audit whiphandEvent this job has seen, in arrival order — the Logs
   * tab's audit spine. `step:log` is deliberately excluded (see applyWhiphandEvent):
   * this array is unbounded, and a chatty step's output would otherwise grow
   * it without limit for the life of the process.
   */
  events: WhiphandEventParams[];
  logTail: LogLine[];
  /**
   * `step:log` whiphandEvents only, as LogRow — the merged Logs tab's output
   * half. Capped like logTail, and for the same reason. Merging this with
   * `events` (mapped through core's log-rows.ts summarizeEvent) and sorting by
   * `seq` reproduces exactly what run.log holds on disk — see RunDetailPage.
   */
  logRows: LogRow[];
  /**
   * Live feed of the step running now: an agent step's transcript, or a
   * command step's command line and output. Live-only by design: the run
   * manifest persists each step's summary, not its prose, so this is gone on
   * reload — which is why nothing but the feed itself depends on it. Capped
   * like logTail, and for the same reason, and cleared at every step:start so
   * it only ever shows the step running now; each line carries its own step id.
   */
  activityTail: ActivityLine[];
  /** The step:start the feed belongs to, so an event replay can tell whether it is still current. */
  activityStart?: { stepId: string; ts: string };
  /**
   * True once anything in this run has reported a line. Latched: activityTail
   * empties at every step:start, and without this the Terminal tab would fall
   * back to Logs in the gap between one step's last line and the next step's
   * first.
   */
  hasNarrated: boolean;
  ptyActive: boolean;
  ptyStepId?: string;
  /**
   * The PTY's live size: set by ptyStarted, then followed through ptyResized.
   * A snapshot or summary for the same step replaces it (it may carry a
   * resize this client missed while disconnected); one for another step never does.
   */
  ptyCols?: number;
  ptyRows?: number;
  /**
   * base64 ptyData chunks in arrival order, buffered here (not just handed
   * to a live subscriber) because TerminalPanel may not be mounted yet when
   * they arrive — AgentClientProvider's central subscription applies them
   * unconditionally, and the panel replays whatever's already here on mount
   * before continuing to track new arrivals. Reset on the next ptyStarted.
   * Capped by total size (see PTY_DATA_BUFFER_CAP_CHARS) by trimming from the
   * front — ptyDataBaseIndex/ptyDataTrimmed below record that so a panel
   * replaying this buffer (on mount, or catching up after a trim while
   * mounted) can tell which absolute chunk index buffer[0] now is, and
   * whether to show a "truncated" marker.
   */
  ptyDataBuffer: string[];
  /** Absolute index (into the untrimmed chunk sequence) that ptyDataBuffer[0] represents. Reset to 0 on the next ptyStarted. */
  ptyDataBaseIndex: number;
  /** True once ptyDataBuffer has been trimmed at least once for the current session (drives the panel's "earlier output truncated" marker). */
  ptyDataTrimmed: boolean;
  /** True once a ptyExit notification has been seen for the current PTY session. */
  ptyExited: boolean;
  ptyExitCode?: number;
  /** 'ended' when whiphand closed the session deliberately, so the UI can say so instead of reporting a meaningless exit 0. */
  ptyExitReason?: 'exit' | 'ended';
  /**
   * Set while the live interactive session is blocked on the human. Keyed by
   * step so a flag raised by an earlier step can never decorate the current one.
   * Cleared on ptyStarted and ptyExit.
   */
  awaiting?: { stepId: string; reason: AwaitReason };
  /**
   * What this run has lost and carried on without (invariant 7), folded from
   * `run:degraded` and de-duplicated exactly as core's RunJournal does, so the
   * run view can say so instead of leaving it to the Logs tab. Absent until
   * the first one.
   */
  degradations?: readonly RunDegradation[];
}

const LOG_TAIL_CAP = 2000;
/** Same budget as logTail, and for the same reason — see JobState.logRows. */
const LOG_ROWS_CAP = LOG_TAIL_CAP;
/** The activity feed is lines too, so the same line budget suits it. */
const ACTIVITY_TAIL_CAP = LOG_TAIL_CAP;

// Cap on ptyDataBuffer's total size, approximated by summed base64 string
// length (no need to decode just to size it — base64 runs ~4/3 the size of
// the underlying bytes, so this is comfortably in the right ballpark).
// Unlike logTail's fixed line count, a byte-ish budget suits pty output
// better: chunk sizes vary wildly (a single keystroke vs. a full repaint).
const PTY_DATA_BUFFER_CAP_CHARS = 2_000_000; // ~2MB of base64 text per job

/**
 * Summed chunk length per buffer array, so appending stays O(chunks appended)
 * instead of re-summing the whole ~2MB buffer on every chunk. Keyed by the
 * array itself: every write makes a new array, and an array this map has not
 * seen (a snapshot merge, a test fixture) is summed once on first use.
 */
const ptyBufferChars = new WeakMap<readonly string[], number>();

function charsOf(buffer: readonly string[]): number {
  let total = ptyBufferChars.get(buffer);
  if (total === undefined) {
    total = buffer.reduce((sum, chunk) => sum + chunk.length, 0);
    ptyBufferChars.set(buffer, total);
  }
  return total;
}

/**
 * Appends pty chunks in arrival order, then trims from the front until the
 * total size is back under the cap (but never drops the newest chunk, even if
 * that one chunk alone exceeds the cap). Trimming once after the whole batch
 * keeps exactly what trimming after each chunk would: the longest suffix that
 * fits.
 *
 * A non-zero seq on the FIRST chunk a job ever sees means output was produced
 * before this client was listening — an attach partway through a run. Filing
 * it at index 0 would misalign every later replay, so the buffer starts at the
 * chunk's real absolute position and says it is incomplete.
 */
function appendPtyChunks(
  job: JobState, chunks: readonly { data: string; seq?: number }[],
): Pick<JobState, 'ptyDataBuffer' | 'ptyDataBaseIndex' | 'ptyDataTrimmed'> {
  const first = chunks[0];
  const joiningLate = job.ptyDataBuffer.length === 0 && typeof first?.seq === 'number' && first.seq > 0;
  const startIndex = joiningLate ? first.seq! : job.ptyDataBaseIndex;
  const buffer = job.ptyDataBuffer.concat(chunks.map(chunk => chunk.data));
  let total = charsOf(job.ptyDataBuffer);
  for (const chunk of chunks) total += chunk.data.length;
  let start = 0;
  while (total > PTY_DATA_BUFFER_CAP_CHARS && start < buffer.length - 1) {
    total -= buffer[start].length;
    start += 1;
  }
  const kept = start === 0 ? buffer : buffer.slice(start);
  ptyBufferChars.set(kept, total);
  return {
    ptyDataBuffer: kept,
    ptyDataBaseIndex: startIndex + start,
    ptyDataTrimmed: job.ptyDataTrimmed || start > 0 || joiningLate,
  };
}

/** One notification the high-rate queue (agent-context.tsx) holds back and applies in a batch. */
export type HighRateNotification =
  | { method: 'stepLog'; params: StepLogParams }
  | { method: 'ptyData'; params: PtyDataParams }
  | { method: 'whiphandEvent'; params: WhiphandEventParams };

/** A job mid-batch: its state so far, plus what the batch has yet to append to it. */
interface PendingAppends {
  job: JobState;
  logTail: LogLine[];
  logRows: LogRow[];
  activity: ActivityLine[];
  pty: { data: string; seq?: number }[];
}

function appendPending({ job, logTail, logRows, activity, pty }: PendingAppends): JobState {
  if (logTail.length === 0 && logRows.length === 0 && activity.length === 0 && pty.length === 0) return job;
  return {
    ...appendActivity(job, activity),
    ...(logTail.length === 0 ? {} : { logTail: appendCapped(job.logTail, logTail, LOG_TAIL_CAP) }),
    ...(logRows.length === 0 ? {} : { logRows: appendCapped(job.logRows, logRows, LOG_ROWS_CAP) }),
    ...(pty.length === 0 ? {} : appendPtyChunks(job, pty)),
  };
}

/** Appends to a capped tail in one copy, dropping the oldest entries past `cap`. */
function appendCapped<T>(tail: readonly T[], added: readonly T[], cap: number): T[] {
  const next = tail.concat(added);
  return next.length > cap ? next.slice(next.length - cap) : next;
}

function appendActivity(job: JobState, lines: readonly ActivityLine[]): JobState {
  if (lines.length === 0) return job;
  return { ...job, activityTail: appendCapped(job.activityTail, lines, ACTIVITY_TAIL_CAP) };
}

/** Whether the execution `stepId`'s events land on now is a command step's. */
function isCommandStep(job: JobState, stepId: string): boolean {
  const key = job.currentExecution[stepId];
  return key !== undefined && job.steps[key]?.kind === 'command';
}

/** The feed line for a `step:log` event, if it is a command step's; an agent step's output stays in the Logs tab. */
function commandOutputLine(job: JobState, event: WhiphandEventParams['event']): ActivityLine | undefined {
  if (event.type !== 'step:log' || !isCommandStep(job, event.stepId)) return undefined;
  return { stepId: event.stepId, text: event.line, stream: event.stream, command: true };
}

/**
 * Splices a server-side transcript snapshot together with whatever this client
 * has already buffered from live notifications.
 *
 * Merging on ABSOLUTE indices, rather than replacing, is what makes attaching
 * mid-run a non-event: the socket starts delivering ptyData into the store the
 * moment it opens, the getJobScrollback response lands some milliseconds later
 * and is necessarily a little older, and the two windows have to be stitched
 * rather than one clobbering the other. Every chunk carries the `seq` the agent
 * assigned it, so "which absolute chunk is this" is never in doubt.
 *
 * Where the two ranges overlap, the LIVE buffer wins: it came from the same
 * stream, and preferring it keeps this function from depending on the snapshot
 * being a strict prefix.
 *
 * A gap between the ranges cannot be represented — the buffer is a flat array
 * with one base index — so the side holding the newer output is kept and the
 * result is marked trimmed, which is what draws the "earlier output truncated"
 * marker.
 */
export function mergeScrollback(
  existing: { buffer: string[]; baseIndex: number },
  snapshot: { chunks: string[]; baseIndex: number },
): { buffer: string[]; baseIndex: number; trimmed: boolean } {
  const exStart = existing.baseIndex;
  const exEnd = exStart + existing.buffer.length;
  const snStart = snapshot.baseIndex;
  const snEnd = snStart + snapshot.chunks.length;

  if (existing.buffer.length === 0) {
    return { buffer: [...snapshot.chunks], baseIndex: snStart, trimmed: snStart > 0 };
  }
  if (snapshot.chunks.length === 0) {
    return { buffer: existing.buffer, baseIndex: exStart, trimmed: exStart > 0 };
  }
  // Disjoint with a hole: keep whichever side ends later, and say so.
  if (snEnd < exStart) return { buffer: existing.buffer, baseIndex: exStart, trimmed: true };
  if (exEnd < snStart) return { buffer: [...snapshot.chunks], baseIndex: snStart, trimmed: true };

  const start = Math.min(exStart, snStart);
  const end = Math.max(exEnd, snEnd);
  const buffer: string[] = [];
  for (let i = start; i < end; i++) {
    buffer.push(
      i >= exStart && i < exEnd
        ? existing.buffer[i - exStart]!
        : snapshot.chunks[i - snStart]!,
    );
  }
  return { buffer, baseIndex: start, trimmed: start > 0 };
}

function emptyJob(jobId: string): JobState {
  return {
    jobId,
    finished: false,
    stepOrder: [],
    steps: {},
    currentExecution: {},
    events: [],
    logTail: [],
    logRows: [],
    activityTail: [],
  hasNarrated: false,
    ptyActive: false,
    ptyDataBuffer: [],
    ptyDataBaseIndex: 0,
    ptyDataTrimmed: false,
    ptyExited: false,
  };
}

/**
 * Upserts a step within a job, mirroring the journal's upsert_step in
 * whiphand-core's store/journal.rs: an event referencing a stepId never
 * seen before (e.g. the interactive on_findings loop's ptyStarted can arrive
 * for a synthetic 'triage' step with no prior step:start) creates a default
 * entry rather than throwing or being dropped.
 */
function upsertStep(
  job: JobState, stepId: string, patch: Partial<StepState>, iteration?: number, outerLoops?: LoopRef[],
  stage?: string,
): JobState {
  const key = executionKey(stepId, iteration, outerLoops, stage);
  const existing = job.steps[key];
  const step: StepState = existing
    ? { ...existing, ...patch }
    : { id: stepId, key, status: 'pending', ...patch };
  const stepOrder = existing ? job.stepOrder : [...job.stepOrder, key];
  return {
    ...job,
    stepOrder,
    steps: { ...job.steps, [key]: step },
    currentExecution: { ...job.currentExecution, [stepId]: key },
  };
}

/**
 * The execution `stepId`'s events should land on when `currentExecution` has
 * no mapping for it — the last matching key in `stepOrder`, mirroring core's
 * RunJournal.findStep ("the execution in flight, else the latest with that
 * id"). `undefined` when this id has no execution in the store at all yet, in
 * which case the caller has no choice but to guess a new one.
 */
function findLatestExecutionKey(job: JobState, stepId: string): string | undefined {
  for (let i = job.stepOrder.length - 1; i >= 0; i--) {
    const key = job.stepOrder[i];
    if (job.steps[key]?.id === stepId) return key;
  }
  return undefined;
}

/**
 * Patches whichever execution of `stepId` is currently in flight. Events after
 * step:start carry no iteration, so the mapping step:start recorded is the
 * only thing that knows which row they belong to.
 */
/**
 * Splits one progress report two ways: prose and tool calls go to the live
 * feed, counters and the last action onto the step's summary. Kept in lockstep
 * with RunJournal.foldProgress — prose is never a last action there either, so
 * a step that only talked shows no summary in the app or in the manifest.
 */
function applyProgress(job: JobState, stepId: string, progress: StepProgress): JobState {
  if (progress.kind === 'usage') {
    const key = job.currentExecution[stepId];
    const step = key === undefined ? undefined : job.steps[key];
    const { spawns, total } = reportUsage(step?.spawnUsage, progress);
    // A reused row (a stage retry, a resumed step) still holds the last
    // execution's figures: this execution's first report starts them over.
    const existing = step?.progress ?? {};
    const restart = step?.spawnUsage === undefined;
    const base = restart ? withoutUsage(existing) : existing;
    const patch: Partial<StepState> = { progress: mergeUsage(base, total), spawnUsage: spawns };
    // The replaced attempt's cost stays on record, as the journal's carry_cost keeps it.
    if (restart && typeof existing.costUsd === 'number' && existing.costUsd > 0) {
      patch.earlierCostUsd = (step?.earlierCostUsd ?? 0) + existing.costUsd;
    }
    return patchCurrent(job, stepId, patch);
  }

  const text = progress.kind === 'tool' ? progressActionText(progress) : progress.text;
  const withFeed = { ...appendActivity(job, [{ stepId, text }]), hasNarrated: true };
  if (progress.kind === 'text') return withFeed;

  const key = withFeed.currentExecution[stepId];
  const current = key === undefined ? undefined : withFeed.steps[key]?.progress;
  return patchCurrent(withFeed, stepId, { progress: { ...current, lastAction: lastActionText(progress) } });
}

/**
 * A step/loop id with no `currentExecution` mapping — this client never saw
 * (or has forgotten) that execution's own start event, most often because it
 * connected mid-step. Routes to the latest execution the store already knows
 * about instead of always guessing iteration 1 (F1), and marks whichever row
 * it lands on `inferred` (F2) so a merge downstream knows not to trust its
 * status over the disk's.
 */
function patchCurrent(job: JobState, stepId: string, patch: Partial<StepState>): JobState {
  const key = job.currentExecution[stepId];
  if (key !== undefined && job.steps[key] !== undefined) {
    return { ...job, steps: { ...job.steps, [key]: { ...job.steps[key], ...patch } } };
  }
  const fallbackKey = findLatestExecutionKey(job, stepId);
  if (fallbackKey === undefined) return upsertStep(job, stepId, { ...patch, inferred: true });
  return {
    ...job,
    steps: { ...job.steps, [fallbackKey]: { ...job.steps[fallbackKey], ...patch, inferred: true } },
    currentExecution: { ...job.currentExecution, [stepId]: fallbackKey },
  };
}

/**
 * Once the run is over no step can still be in flight. Without this a
 * cancelled or errored run leaves its last step spinning forever. Kept in
 * lockstep with the journal's finalize_running_steps in
 * whiphand-core's store/journal.rs, which does the same to run.json.
 */
function finalizeRunningSteps(job: JobState, ts: string, failedStepId?: string): JobState {
  // The blamed step failed outright, even when its own step:done already
  // reported a clean exit — a step's tail runs after its child exits, so
  // 'done' means "the process exited 0", not "the step succeeded". Same rule
  // as core, so the live view and the reloaded manifest agree.
  //
  // Deliberately not patchCurrent: that falls back to upsertStep when the key
  // is missing, inventing a phantom row for a run:error blaming a step that
  // never started.
  const blamedKey = failedStepId === undefined ? undefined : job.currentExecution[failedStepId];
  let steps = job.steps;
  if (blamedKey !== undefined && steps[blamedKey] !== undefined && steps[blamedKey].status !== 'failed') {
    steps = {
      ...steps,
      [blamedKey]: {
        ...steps[blamedKey],
        status: 'failed',
        endedAt: steps[blamedKey].endedAt ?? ts,
        inferred: undefined,
      },
    };
  }
  const stuck = job.stepOrder.filter(key => steps[key]?.status === 'running' && key !== blamedKey);
  if (stuck.length === 0) return steps === job.steps ? job : { ...job, steps };
  const next = { ...steps };
  for (const key of stuck) next[key] = { ...next[key], status: 'interrupted', endedAt: ts, inferred: undefined };
  return { ...job, steps: next };
}

/**
 * The identity a whiphandEvent can teach a job: its run id, run name and
 * workspace. Shared by reduceJobEvent and the high-rate batch, which handles
 * `step:log` without going through it.
 */
function adoptEventIdentity(job: JobState, params: WhiphandEventParams): JobState {
  const { event } = params;

  // The real agent includes runId on every whiphandEvent notification once the
  // run has one (not only on run:start) — pick it up from wherever it
  // first appears rather than requiring a run:start event specifically.
  // A resumed run emits run:resume instead of run:start, and carries the id
  // it is continuing — so it is just as good a place to learn the runId from.
  const runId = params.runId
    ?? (event.type === 'run:start' || event.type === 'run:resume' ? event.runId : undefined);
  if (runId && job.runId !== runId) job = { ...job, runId };
  // Only run:start/run:resume carry it, and a run is named before its first
  // step — so this lands before anything a notification could report on.
  if ((event.type === 'run:start' || event.type === 'run:resume')
    && event.name !== undefined && job.runName !== event.name) {
    job = { ...job, runName: event.name };
  }
  if (params.workdir && job.workdir !== params.workdir) job = { ...job, workdir: params.workdir };
  if (params.identityKey && job.identityKey !== params.identityKey) job = { ...job, identityKey: params.identityKey };
  return job;
}

/** A `step:log` event as the Logs tab's output row. */
function stepLogRow(params: WhiphandEventParams): LogRow {
  return { seq: params.seq ?? 0, ts: params.ts, ...summarizeEvent(params.event) };
}

/**
 * Reduces one whiphandEvent notification into the next JobState. Pure and
 * exported so applyEventReplay (see applyScrollbackSnapshot) can fold a whole
 * buffered stream through it without going through zustand's `set` once per
 * event — `applyWhiphandEvent` below is a thin wrapper over the same function.
 */
export function reduceJobEvent(job: JobState, params: WhiphandEventParams): JobState {
  const { event } = params;
  job = adoptEventIdentity(job, params);

  switch (event.type) {
    case 'run:start':
    case 'run:resume':
      break;
    case 'step:skipped':
      // Reused from an earlier attempt: it *is* done, it just did not run
      // again. Leaving it pending would misreport the run as further behind
      // than it is.
      job = upsertStep(job, event.stepId, {
        loopId: event.loopId,
        iteration: event.iteration,
        outerLoops: event.outerLoops,
        stage: event.stage,
        status: 'done',
        inferred: undefined,
      }, event.iteration, event.outerLoops, event.stage);
      break;
    case 'step:start':
      // A new step gets a clean feed: the tab narrates the step running now,
      // so lines from the step that just ended must not linger under it.
      // hasNarrated deliberately survives — see its declaration.
      job = { ...job, activityTail: [], activityStart: { stepId: event.stepId, ts: params.ts } };
      job = upsertStep(job, event.stepId, {
        kind: event.kind,
        loopId: event.loopId,
        iteration: event.iteration,
        outerLoops: event.outerLoops,
        stage: event.stage,
        runner: event.runner,
        model: event.model,
        mode: event.mode,
        status: 'running',
        startedAt: params.ts,
        endedAt: undefined,
        exitCode: undefined,
        artifact: undefined,
        verdict: undefined,
        phase: undefined,
        spawnUsage: undefined,
        inferred: undefined,
      }, event.iteration, event.outerLoops, event.stage);
      break;
    case 'step:spawn': {
      const key = job.currentExecution[event.stepId];
      const spawnUsage = nextSpawn(key === undefined ? undefined : job.steps[key]?.spawnUsage);
      job = patchCurrent(job, event.stepId, { phase: event.phase, ...(spawnUsage === undefined ? {} : { spawnUsage }) });
      if (isCommandStep(job, event.stepId)) {
        // A command step's argv is its shell and flags, then the command itself.
        job = appendActivity(job, [{ stepId: event.stepId, text: `$ ${event.spec.argv.at(-1) ?? ''}`, command: true }]);
        job = { ...job, hasNarrated: true };
      }
      break;
    }
    case 'step:artifact':
      // The event path is workspace-relative; the manifest the run page merges
      // this over holds resolved paths, so resolve it the same way.
      job = patchCurrent(job, event.stepId, {
        artifact: job.workdir === undefined ? event.path : toNative(event.path, job.workdir),
      });
      break;
    case 'step:progress':
      job = applyProgress(job, event.stepId, event.progress);
      break;
    case 'step:verdict':
      // Kept in lockstep with RunJournal.record: a verdict only reaches here
      // from a step that completed, so a `verdict: true` command exiting
      // non-zero reads as done-with-a-FAIL rather than as a broken step.
      job = patchCurrent(job, event.stepId, { verdict: event.verdict, status: 'done', inferred: undefined });
      break;
    case 'step:done':
      job = patchCurrent(job, event.stepId, {
        status: event.exitCode === 0 ? 'done' : 'failed',
        exitCode: event.exitCode,
        endedAt: params.ts,
        phase: undefined,
        inferred: undefined,
      });
      break;
    case 'step:manual':
    case 'step:manual-resolved':
      // Informational here: the answerable channel is the manualRequest /
      // manualResolved notification pair, which also reports a question torn
      // down by cancellation — something no whiphandEvent ever describes.
      break;
    case 'loop:start':
      // Identified the same way a leaf step's row is: by its id plus which
      // round of *its* enclosing loop this is — so a round of an outer loop
      // gets a fresh row for the inner loop rather than reusing the previous
      // round's, once that one is already 'done'. See core's manifest.ts.
      // Inside a stages body the parent is a stage frame, and `parentStage`
      // is what keeps stage 2's loop row off stage 1's.
      // A loop that starts again on the same row (a replan runs it a second
      // time) keeps the iterations it already recorded.
      job = upsertStep(job, event.loopId, {
        kind: 'loop', status: 'running', startedAt: params.ts,
        iterations: job.steps[executionKey(event.loopId, event.parentIteration, event.outerLoops, event.parentStage)]
          ?.iterations ?? 0,
        maxIterations: event.maxIterations, endedAt: undefined, verdict: undefined,
        loopId: event.parentLoopId, iteration: event.parentIteration, outerLoops: event.outerLoops,
        stage: event.parentStage, inferred: undefined,
      }, event.parentIteration, event.outerLoops, event.parentStage);
      break;
    case 'loop:iteration':
      job = patchCurrent(job, event.loopId, {
        iterations: event.iteration, maxIterations: event.maxIterations,
      });
      break;
    case 'loop:done':
      job = patchCurrent(job, event.loopId, {
        status: event.passed ? 'done' : 'failed',
        iterations: event.iterations,
        verdict: event.passed ? 'pass' : 'fail',
        endedAt: params.ts,
        inferred: undefined,
      });
      break;
    // Kept in lockstep with RunJournal.record's stages cases. A stages step
    // never nests inside a loop (schema.ts refuses it), so its own row is
    // always keyed by its bare id.
    case 'stages:start':
      // No `completedStages` here: a resumed run's job starts empty while its
      // manifest row already lists what earlier attempts accepted, and
      // RunDetailPage's mergeSteps unions the two rather than letting either win.
      job = upsertStep(job, event.id, {
        kind: 'stages', status: 'running', startedAt: params.ts, endedAt: undefined, total: event.total,
        inferred: undefined,
      });
      break;
    case 'stages:item': {
      const key = job.currentExecution[event.id] ?? findLatestExecutionKey(job, event.id);
      const started = key === undefined ? undefined : job.steps[key]?.startedStages;
      const budget = event.maxAttempts === undefined ? {} : { maxAttempts: event.maxAttempts };
      job = patchCurrent(job, event.id, {
        currentStage: { id: event.stageId, title: event.title, index: event.index },
        attempt: event.attempt, total: event.total, ...budget,
        startedStages: { ...started, [event.stageId]: { title: event.title, index: event.index, ...budget } },
      });
      job = {
        ...job,
        stageProgress: {
          stagesId: event.id, index: event.index, total: event.total, title: event.title, attempt: event.attempt,
        },
      };
      break;
    }
    case 'stages:accepted': {
      const key = job.currentExecution[event.id] ?? findLatestExecutionKey(job, event.id);
      const row = key === undefined ? undefined : job.steps[key];
      if (key === undefined || row === undefined) break;
      const accepted = row.completedStages ?? [];
      const next: StepState = {
        ...row,
        ...(accepted.includes(event.stageId) ? {} : { completedStages: [...accepted, event.stageId] }),
        // The stage that went to triage has now been accepted — nothing is
        // exhausted any more. Set explicitly, so the overlay onto the manifest
        // row clears the disk's copy too until the next poll agrees.
        ...(row.currentStage?.id === event.stageId ? { exhausted: undefined } : {}),
      };
      job = { ...job, steps: { ...job.steps, [key]: next } };
      break;
    }
    case 'stages:exhausted':
      job = patchCurrent(job, event.id, { exhausted: true });
      break;
    case 'stages:replan': {
      const key = job.currentExecution[event.id] ?? findLatestExecutionKey(job, event.id);
      const row = key === undefined ? undefined : job.steps[key];
      if (key === undefined || row === undefined) break;
      const next: StepState = {
        ...row,
        replans: [...(row.replans ?? []), { stageId: event.stageId, gate: event.gate, target: event.target }],
        ...(row.currentStage?.id === event.stageId ? { currentStage: undefined } : {}),
      };
      job = { ...job, steps: { ...job.steps, [key]: next } };
      break;
    }
    case 'stages:done':
      job = patchCurrent(job, event.id, {
        status: 'done', completed: event.completed, endedAt: params.ts, inferred: undefined,
      });
      if (job.stageProgress?.stagesId === event.id) job = { ...job, stageProgress: undefined };
      break;
    case 'guard:warning':
      break;
    case 'run:degraded': {
      const degradations = addDegradation(job.degradations, {
        capability: event.capability, reason: event.reason,
        ...(event.stepId === undefined ? {} : { stepId: event.stepId }), at: params.ts,
      });
      if (degradations !== job.degradations) job = { ...job, degradations };
      break;
    }
    case 'step:log': {
      job = { ...job, logRows: appendCapped(job.logRows, [stepLogRow(params)], LOG_ROWS_CAP) };
      const line = commandOutputLine(job, event);
      if (line !== undefined) job = appendActivity(job, [line]);
      break;
    }
    case 'step:artifact-missing':
    case 'step:timeout':
    case 'step:retry':
    case 'session:await':
    case 'session:ended':
    case 'step:pty-exit':
    case 'run:env':
    case 'step:tree-delta':
      break; // no per-field state to fold; the Logs tab reads these straight out of `events`
    // A run that is over is not waiting on anybody — drop the card in each
    // terminal case rather than inside finalizeRunningSteps, which returns
    // early when no step is in flight. Mirrors RunJournal.record in core.
    case 'run:done':
      job = finalizeRunningSteps({ ...job, finished: true, pendingManual: undefined }, params.ts);
      break;
    case 'run:error':
      // The blamed step failed outright; anything else still in flight was
      // merely cut short.
      job = finalizeRunningSteps(
        { ...job, finished: true, pendingManual: undefined, errorMessage: event.message },
        params.ts, event.stepId);
      break;
    case 'run:cancelled':
      job = finalizeRunningSteps({ ...job, finished: true, pendingManual: undefined }, params.ts);
      break;
  }

  // step:log already landed in logRows above; keeping it out of this
  // unbounded array is what keeps a chatty step's output from growing it
  // forever — see JobState.events.
  if (event.type !== 'step:log') job = { ...job, events: [...job.events, params] };
  return job;
}

/** A new run being filled in: everything the form holds that is worth keeping. */
export interface RunDraft {
  id: string;
  workdir: string;
  identityKey?: string;
  /** `refFor` form — `global:<name>` or bare `<name>`; null until a workflow is chosen. */
  workflowRef: string | null;
  values: Record<string, string>;
  name: string;
  dryRun: boolean;
  /**
   * The "Approve gates automatically" switch, sent as `startRun`'s `yes`: the
   * desktop's `whiphand run --yes`. Manual and approval steps take their default.
   */
  autoApprove: boolean;
  /** The person's choice for the selected workflow; null follows the workflow's default. */
  worktreeChoice: boolean | null;
  /**
   * A run id whose worktree the run continues in. Unlike `worktreeChoice` it is
   * not per workflow: changing workflow keeps it. Excludes `worktreeChoice`.
   */
  continueIn?: string | undefined;
  /**
   * The work directory: a repository below a workspace whose root is not one.
   * Absent is the workspace itself. Starts from the workspace's last choice.
   */
  subdir?: string | undefined;
  maxIterationsRaw: string;
  /** The `--max-cost` field as typed; absent or blank means the workflow's own `budget:`. */
  maxCostRaw?: string;
  /** MCP and plugin overrides for this run; absent when nothing is overridden. */
  restrictions?: RunRestrictionOverrides | undefined;
  attachments: PendingAttachment[];
  /**
   * The inputs the form filled in by itself (a workflow's remembered values and
   * defaults, or a run-again's), so "has the person typed anything" can tell
   * their edits from the starting point.
   */
  baselineValues: Record<string, string>;
  /** A run-again request that found no workflow list yet; the form applies it when the list arrives. */
  runAgain?: RunAgain | undefined;
  createdAt: number;
  updatedAt: number;
}

export type RunDraftPatch = Partial<Omit<RunDraft, 'id' | 'createdAt'>>;

export interface RunDraftInit {
  workdir: string;
  identityKey?: string;
  /** Wins over the workspace's remembered workflow when it names a usable one. */
  runAgain?: RunAgain;
  /** Continue in this run's worktree rather than start a new one. */
  continueIn?: string;
}

/** Whether closing the draft would lose something typed: an input edit, a name or an attachment. */
export function draftHasContent(draft: RunDraft): boolean {
  if (draft.name.trim() !== '' || draft.attachments.length > 0) return true;
  const keys = new Set([...Object.keys(draft.values), ...Object.keys(draft.baselineValues)]);
  for (const key of keys) {
    if ((draft.values[key] ?? '') !== (draft.baselineValues[key] ?? '')) return true;
  }
  return false;
}

/** Selector for one draft: `useAppStore(selectDraft(id))`. */
export const selectDraft = (id: string) => (state: Pick<AppState, 'drafts'>): RunDraft | undefined => state.drafts[id];

export interface AppState {
  workspacePath: string | null;
  /** The open workspace's identity key from the agent, when it sent one. */
  workspaceIdentityKey: string | null;
  setWorkspacePath: (path: string | null, identityKey?: string) => void;
  /**
   * Path a workspace switch is waiting to move to while the unsaved-edits
   * guard is up. Only here so App knows to mount the dialog; the promise it
   * settles lives in lib/workspace-switch.ts.
   */
  pendingWorkspaceSwitch: string | null;
  setPendingWorkspaceSwitch: (path: string | null) => void;

  agentStatus: ConnectionStatus;
  setAgentStatus: (status: ConnectionStatus) => void;
  /** What the agent's hello reported about its PTY backend; undefined off Windows or before hello. */
  agentWindowsPty: WindowsPty | undefined;
  setAgentWindowsPty: (windowsPty: WindowsPty | undefined) => void;

  workflows: ListWorkflowsResult;
  setWorkflows: (workflows: ListWorkflowsResult) => void;

  runs: RunSummary[];
  setRuns: (runs: RunSummary[]) => void;

  doctorResult: DoctorResult | null;
  setDoctorResult: (result: DoctorResult | null) => void;

  /**
   * Beside `doctorResult`, and for the same reason: `listModels` takes no
   * workdir either (see the RPC's doc comment), so this is a machine/account
   * fact, not a workspace one, and it survives a workspace switch exactly as
   * `doctorResult` does. Fetched once by use-harness-catalog.ts on the
   * workflow editor's first mount.
   */
  modelCatalog: ListModelsResult | null;
  setModelCatalog: (result: ListModelsResult | null) => void;

  /**
   * The runners' MCP servers and plugins, for the workflow editor's pickers.
   * Unlike `modelCatalog` these take a workdir (project-scoped servers and
   * plugins differ per workspace), so they are cleared on a workspace switch.
   */
  mcpCatalog: ListMcpServersResult | null;
  setMcpCatalog: (result: ListMcpServersResult | null) => void;
  pluginCatalog: ListPluginsResult | null;
  setPluginCatalog: (result: ListPluginsResult | null) => void;

  config: ConfigGetResult | null;
  setConfig: (config: ConfigGetResult | null) => void;

  jobs: Record<string, JobState>;
  /**
   * Tags a job with the workspace it was started in, at startRun, before any
   * notification for it can arrive. The notifications carry the same workdir;
   * this just closes the window between the two.
   */
  noteJobWorkspace: (jobId: string, workdir: string, identityKey?: string) => void;
  /**
   * Renaming a run writes a marker file, so nothing on the wire tells a live
   * job its label changed — `run:start` already went out with the old one.
   * The rename dialog calls this so the cached copy follows, including the
   * `undefined` that clearing a name produces: without it the stale name wins
   * the `manifest?.name ?? job?.runName` fallback forever.
   */
  setJobRunName: (jobId: string, runName: string | undefined) => void;
  applyWhiphandEvent: (params: WhiphandEventParams) => void;
  applyRunStateChanged: (params: RunStateChangedParams) => void;
  applyStepLog: (params: StepLogParams) => void;
  /**
   * Applies a window's worth of high-rate notifications (see HighRateNotification)
   * with one store write. applyStepLog and applyPtyData are this with one item.
   */
  applyHighRateBatch: (items: readonly HighRateNotification[]) => void;
  applyPtyStarted: (params: PtyStartedParams) => void;
  /**
   * Follows a resize of the job's PTY session. Only the size changes — the
   * buffer, exit and awaiting state stay. Ignored for an unknown job or one
   * with no PTY session.
   */
  applyPtyResized: (params: PtyResizedParams) => void;
  applyPtyData: (params: PtyDataParams) => void;
  applyPtyExit: (params: PtyExitParams) => void;
  applyPtyAwait: (params: PtyAwaitParams) => void;
  applyManualRequest: (params: ManualRequestParams) => void;
  applyManualResolved: (params: ManualResolvedParams) => void;

  /**
   * Seeds a job from the agent's server-side transcript. Used when a client
   * attaches to a run that started before it connected — the desktop after a
   * webview reload, or a browser opened mid-run.
   */
  applyScrollbackSnapshot: (jobId: string, snapshot: JobScrollback) => void;
  /**
   * Replays the agent's buffered whiphandEvent stream for a job (from
   * getJobScrollback's `events`, when the agent is new enough to send them)
   * into this client's own step/loop state. Fixes a client that attached
   * mid-step: without this, the first live event it sees for a step has no
   * `currentExecution` mapping to route by, because it never saw that step's
   * own step:start — see patchCurrent's fallback for what happens then.
   */
  applyEventReplay: (jobId: string, events: WhiphandEventParams[]) => void;
  /**
   * applyScrollbackSnapshot then applyEventReplay for each attached job, in
   * one store write — what a (re)connect does for every job it learns about.
   */
  applyJobSnapshots: (snapshots: readonly { jobId: string; snapshot: JobScrollback }[]) => void;
  /** Seeds jobs a client could not otherwise know about (see listJobs). */
  applyJobSummaries: (summaries: JobSummary[]) => void;

  appState: AppStateData | null;
  setAppState: (state: AppStateData | null) => void;
  patchAppState: (patch: Partial<AppStateData>) => void;
  restoreDone: boolean;
  setRestoreDone: () => void;
  page: string;
  setPage: (page: string) => void;
  rememberInputsLocal: (
    workspace: string, workflow: string, inputs: Record<string, string>, identityKey?: string, subdir?: string,
  ) => void;

  /**
   * Run tabs on the Runs page; lib/draft-sync.ts saves them to the agent.
   * `activeTabKey` null is the fixed Runs list tab. The rules live in lib/run-tabs.ts.
   */
  tabs: AnyTab[];
  activeTabKey: string | null;
  openRunTab: (target: RunTabTarget, opts: { pin: boolean }) => void;
  pinTab: (key: string) => void;
  closeTab: (key: string) => void;
  /** The last run tabs closed, newest last, for tabs.reopenClosed. In memory only; drafts are never kept. */
  closedTabs: RunTabTarget[];
  /** Removes and returns the most recently closed run tab's target. */
  popClosedTab: () => RunTabTarget | undefined;
  /** Puts a target back as the newest closed tab, when its reopening was refused. */
  pushClosedTab: (target: RunTabTarget) => void;
  activateTab: (key: string | null) => void;
  /** Re-points a tab at another job or run — a job learning its runId, or a resume. */
  retargetTab: (key: string, target: RunTabTarget) => void;

  /** New runs being filled in, by id. Saved to the agent by lib/draft-sync.ts. */
  drafts: Record<string, RunDraft>;
  /** Preselects from `init.runAgain`, then the workspace's memory; no workflow while the list is not loaded. */
  createDraft: (init: RunDraftInit) => string;
  /** The patch may be a function of the current draft, for updates that build on it (attachments). */
  updateDraft: (id: string, patch: RunDraftPatch | ((draft: RunDraft) => RunDraftPatch)) => void;
  /** Releases the pasted-image thumbnails the draft holds. */
  deleteDraft: (id: string) => void;
  /** Opens the draft's tab, right of the active one, and activates it. */
  openDraftTab: (draftId: string) => void;
  /** Turns the draft's tab into the pinned tab of the run it started, and deletes the draft. */
  convertDraftTab: (draftId: string, target: RunTabTarget) => void;
  /** Closes the draft's tab and deletes the draft. */
  discardDraft: (draftId: string) => void;

  /**
   * True while the Files page holds an unsaved draft. It lives here rather
   * than in FilesPage because leaving the Files tab unmounts that page —
   * App.tsx has to be able to see the draft before it destroys it, and this
   * store is how every other cross-page concern is carried. FilesPage owns
   * the flag: it sets it from FilePreview's dirty reports and clears it on
   * unmount, so an unmount mid-edit can never leave it stuck true and wedge
   * tab switching for the rest of the session.
   */
  filesDirty: boolean;
  setFilesDirty: (value: boolean) => void;
}

/** applyScrollbackSnapshot's reduction, pure so a reconnect can seed every job in one write. */
function withScrollbackSnapshot(job: JobState, snapshot: JobScrollback): JobState {
  const next: JobState = { ...job };

  if (snapshot.pty) {
    const merged = mergeScrollback(
      { buffer: job.ptyDataBuffer, baseIndex: job.ptyDataBaseIndex },
      { chunks: snapshot.pty.chunks, baseIndex: snapshot.pty.baseIndex },
    );
    next.ptyDataBuffer = merged.buffer;
    next.ptyDataBaseIndex = merged.baseIndex;
    next.ptyDataTrimmed = merged.trimmed;
    next.ptyStepId = job.ptyStepId ?? snapshot.pty.stepId;
    // The snapshot's size is current for its step — it may include a resize
    // missed while disconnected — so it wins for that step; a snapshot of
    // another step never touches the live step's size.
    if (job.ptyStepId === undefined || job.ptyStepId === snapshot.pty.stepId) {
      next.ptyCols = snapshot.pty.cols;
      next.ptyRows = snapshot.pty.rows;
    }
    // Live notifications are always more current than a snapshot, so an
    // exit already seen here is never un-set by one that predates it.
    if (!job.ptyExited && snapshot.pty.exited) {
      next.ptyExited = true;
      next.ptyExitCode = snapshot.pty.exitCode;
      next.ptyExitReason = snapshot.pty.exitReason;
      next.ptyActive = false;
    } else if (!snapshot.pty.exited && !job.ptyExited) {
      next.ptyActive = true;
      next.awaiting = job.awaiting ?? snapshot.pty.awaiting;
    }
  }

  // Log lines carry no base index in this store, so there is nothing to
  // splice them on; seeding only an empty tail keeps live output — which is
  // strictly newer — from being duplicated or reordered.
  if (job.logTail.length === 0 && snapshot.logs.lines.length > 0) {
    next.logTail = snapshot.logs.lines.slice(-LOG_TAIL_CAP);
  }

  return next;
}

/** applyEventReplay's reduction, pure for the same reason as withScrollbackSnapshot. */
function withEventReplay(current: JobState, events: WhiphandEventParams[]): JobState {
  const jobId = current.jobId;

  // Fold from a blank slate that keeps identity and every pty/log/events/
  // logRows field as they are — reduceJobEvent reads some of these
  // (activityTail, currentExecution) but the fold's own copies of
  // `events`/`logRows` are discarded below (F8), never written back.
  let fold: JobState = {
    ...emptyJob(jobId),
    workdir: current.workdir, identityKey: current.identityKey, runId: current.runId, runName: current.runName,
    events: current.events, logTail: current.logTail, logRows: current.logRows,
    ptyActive: current.ptyActive, ptyStepId: current.ptyStepId,
    ptyCols: current.ptyCols, ptyRows: current.ptyRows,
    ptyDataBuffer: current.ptyDataBuffer, ptyDataBaseIndex: current.ptyDataBaseIndex,
    ptyDataTrimmed: current.ptyDataTrimmed, ptyExited: current.ptyExited,
    ptyExitCode: current.ptyExitCode, ptyExitReason: current.ptyExitReason,
    awaiting: current.awaiting,
  };
  for (const event of events) fold = reduceJobEvent(fold, event);

  // Idempotent on repeated reconnects: a live event this job already
  // processed with a seq past the end of what was just replayed (the same
  // attempt raced ahead of the getJobScrollback round trip) would otherwise
  // be lost — the fold above started from a blank slate and knows nothing
  // about it. Re-running it on top of the fold brings the result current
  // again without ever touching `current.events` itself.
  //
  // The bound must come from the last *seq'd* replayed event, not simply
  // `events.at(-1)`: a handler-direct run:error (see scrollback.ts's
  // mergeBySeq) has no seq and can legitimately be the last thing replayed
  // (runJobInBackground's catch sends it after the journal's own, seq'd
  // run:error/run:done). Using `events.at(-1)?.seq` there reads as
  // "nothing was replayed" and re-applies every live event this job ever
  // held — including the step:start the replay itself just finalized past —
  // right back on top of the fold.
  const lastReplayedSeq = events.findLast(e => e.seq !== undefined)?.seq;
  // A seq-less live event (a handler-direct run:error or guard:warning) can
  // never be proven to fall after lastReplayedSeq numerically, so it is
  // kept unless the replay already contains an equivalent one (same event
  // type and ts) — that would mean this exact event is what the replay
  // itself just folded in, and re-applying it a second time is what caused
  // the bug above for a run:error specifically.
  const replayedSeqless = new Set(
    events.filter(e => e.seq === undefined).map(e => `${e.event.type}:${e.ts}`),
  );
  const racedAhead = current.events.filter(e => (
    e.seq !== undefined
      ? lastReplayedSeq === undefined || e.seq > lastReplayedSeq
      : !replayedSeqless.has(`${e.event.type}:${e.ts}`)
  ));
  for (const event of racedAhead) fold = reduceJobEvent(fold, event);

  // A replay carries no step:log, so the rebuilt feed of a command step holds
  // no output. While the replay ends on the start the current feed belongs to,
  // the current one is the fuller of the two — unless it is still empty, when
  // the rebuilt one may hold the command line this client missed.
  const keepFeed = current.activityTail.length > 0
    && fold.activityStart !== undefined
    && fold.activityStart.stepId === current.activityStart?.stepId
    && fold.activityStart.ts === current.activityStart.ts
    && isCommandStep(fold, fold.activityStart.stepId);

  const next: JobState = {
    ...current,
    // listJobs leaves runId out until a run ends (the agent only records it
    // then), so for a client attaching mid-run the replayed run:start is the
    // only place it comes from. Without it RunDetailPage, which finds its
    // job by run id, never binds to the live session.
    runId: current.runId ?? fold.runId,
    runName: current.runName ?? fold.runName,
    steps: fold.steps,
    stepOrder: fold.stepOrder,
    currentExecution: fold.currentExecution,
    finished: fold.finished,
    errorMessage: fold.errorMessage,
    activityTail: keepFeed ? current.activityTail : fold.activityTail,
    activityStart: fold.activityStart,
    hasNarrated: current.hasNarrated || fold.hasNarrated,
    // Only cleared when the fold says the run actually ended — reduceJobEvent
    // never sets pendingManual itself either way, so this is the one field
    // the fold can only ever clear, never (re)populate.
    pendingManual: fold.finished ? undefined : current.pendingManual,
  };
  return next;
}

export const useAppStore = create<AppState>((set, get) => ({
  workspacePath: null,
  workspaceIdentityKey: null,
  pendingWorkspaceSwitch: null,
  setPendingWorkspaceSwitch: path => set({ pendingWorkspaceSwitch: path }),
  setWorkspacePath: (path, identityKey) => set(state => {
    // openWorkspace re-adopts the agent's canonical path even when reopening
    // the workspace already open (a Welcome card, an Activity row in this
    // workspace) — without this, every such click would blank the page and
    // refetch for nothing.
    // Strict on purpose: this is "already showing exactly this spelling", and a
    // different spelling of the same folder (`c:\\proj` vs the agent's `C:\\Proj`)
    // must still be adopted — that is the point of re-adopting the canonical path.
    if (state.workspacePath === path) {
      return state.workspaceIdentityKey === (identityKey ?? null) ? {} : { workspaceIdentityKey: identityKey ?? null };
    }
    // Clear rather than key by workspace: every consumer already refetches on
    // a workspacePath change, so keying would only retain every visited
    // workspace's data forever while keeping stale-but-plausible rows on
    // screen — the exact failure this is fixing. `doctorResult` and
    // `modelCatalog` survive (neither RPC takes a workdir), and so do `jobs`
    // (cross-workspace awareness needs them) and `filesDirty` (the guard has
    // to run *before* the switch; clearing it here would silently bypass it).
    return {
      workspacePath: path,
      workspaceIdentityKey: identityKey ?? null,
      runs: [],
      workflows: [],
      config: null,
      mcpCatalog: null,
      pluginCatalog: null,
      // The tabs stay open across workspaces, but the list of the workspace
      // just opened is what should show.
      activeTabKey: null,
    };
  }),

  agentStatus: 'connecting',
  setAgentStatus: status => set({ agentStatus: status }),
  agentWindowsPty: undefined,
  setAgentWindowsPty: windowsPty => set({ agentWindowsPty: windowsPty }),

  workflows: [],
  setWorkflows: workflows => set({ workflows }),

  runs: [],
  setRuns: runs => set({ runs }),

  doctorResult: null,
  setDoctorResult: doctorResult => set({ doctorResult }),

  modelCatalog: null,
  setModelCatalog: modelCatalog => set({ modelCatalog }),

  mcpCatalog: null,
  setMcpCatalog: mcpCatalog => set({ mcpCatalog }),
  pluginCatalog: null,
  setPluginCatalog: pluginCatalog => set({ pluginCatalog }),

  config: null,
  setConfig: config => set({ config }),

  jobs: {},

  noteJobWorkspace: (jobId, workdir, identityKey) => set(state => {
    const job = state.jobs[jobId] ?? emptyJob(jobId);
    if (job.workdir !== undefined && workdir !== undefined
      && sameWorkspace({ path: job.workdir, identityKey: job.identityKey }, { path: workdir, identityKey })) {
      // Already tagged as this workspace, possibly by a notification that got here first: keep its
      // spelling, but learn the key if it arrived without one.
      if (identityKey === undefined || job.identityKey !== undefined) return {};
      return { jobs: { ...state.jobs, [jobId]: { ...job, identityKey } } };
    }
    return { jobs: { ...state.jobs, [jobId]: { ...job, workdir, ...(identityKey === undefined ? {} : { identityKey }) } } };
  }),

  setJobRunName: (jobId, runName) => set(state => {
    const job = state.jobs[jobId] ?? emptyJob(jobId);
    if (job.runName === runName) return {};
    const next = { ...job };
    if (runName === undefined) delete next.runName;
    else next.runName = runName;
    return { jobs: { ...state.jobs, [jobId]: next } };
  }),

  applyWhiphandEvent: params => set(state => {
    const job = state.jobs[params.jobId] ?? emptyJob(params.jobId);
    return { jobs: { ...state.jobs, [params.jobId]: reduceJobEvent(job, params) } };
  }),

  applyRunStateChanged: params => set(state => {
    const job = state.jobs[params.jobId] ?? emptyJob(params.jobId);
    const updatedJob: JobState = {
      ...job,
      status: params.status,
      statusFromSummary: false,
      runId: params.runId ?? job.runId,
      workdir: params.workdir ?? job.workdir,
      identityKey: params.identityKey ?? job.identityKey,
    };
    // Run ids are a timestamp plus two random bytes, so two workspaces can
    // collide within the same second. Only patch the visible run list when
    // the notification is for the workspace it belongs to.
    const forThisWorkspace = params.workdir === undefined
      || (state.workspacePath !== null && sameWorkspace(
        { path: params.workdir, identityKey: updatedJob.identityKey },
        { path: state.workspacePath, identityKey: state.workspaceIdentityKey ?? undefined }));
    const runs = params.runId && forThisWorkspace
      ? state.runs.map(r => (r.runId === params.runId ? { ...r, status: params.status } : r))
      : state.runs;
    return { jobs: { ...state.jobs, [params.jobId]: updatedJob }, runs };
  }),

  applyManualRequest: params => set(state => {
    const job = state.jobs[params.jobId] ?? emptyJob(params.jobId);
    return {
      jobs: {
        ...state.jobs,
        [params.jobId]: {
          ...job,
          runId: params.runId ?? job.runId,
          pendingManual: params.request,
        },
      },
    };
  }),

  applyManualResolved: params => set(state => {
    const job = state.jobs[params.jobId];
    // Keyed by step so a late resolve for an earlier step cannot dismiss the
    // card the human is looking at now.
    if (!job || job.pendingManual?.stepId !== params.stepId) return {};
    return { jobs: { ...state.jobs, [params.jobId]: { ...job, pendingManual: undefined } } };
  }),

  applyStepLog: params => get().applyHighRateBatch([{ method: 'stepLog', params }]),

  applyHighRateBatch: items => set(state => {
    if (items.length === 0) return {};
    // Gathered per job in arrival order, then each job is written once: one
    // copy of `jobs`, and one of each array a job grows, however many lines
    // and chunks a 100ms window carried. The three kinds touch disjoint
    // fields, so per-job order within each kind is all that has to survive.
    const pending = new Map<string, PendingAppends>();
    const entry = (jobId: string) => {
      let found = pending.get(jobId);
      if (!found) {
        found = { job: state.jobs[jobId] ?? emptyJob(jobId), logTail: [], logRows: [], activity: [], pty: [] };
        pending.set(jobId, found);
      }
      return found;
    };
    for (const item of items) {
      const target = entry(item.params.jobId);
      switch (item.method) {
        case 'stepLog':
          target.logTail.push({ stream: item.params.stream, line: item.params.line });
          break;
        case 'ptyData':
          target.pty.push({ data: item.params.data, seq: item.params.seq });
          break;
        case 'whiphandEvent':
          if (item.params.event.type !== 'step:log') {
            // Not a high-rate kind: keep reduceJobEvent's full handling, in order.
            target.job = reduceJobEvent(appendPending(target), item.params);
            target.logRows = [];
            target.logTail = [];
            target.activity = [];
            target.pty = [];
            break;
          }
          target.job = adoptEventIdentity(target.job, item.params);
          target.logRows.push(stepLogRow(item.params));
          {
            const line = commandOutputLine(target.job, item.params.event);
            if (line !== undefined) target.activity.push(line);
          }
          break;
      }
    }
    const jobs = { ...state.jobs };
    for (const [jobId, target] of pending) jobs[jobId] = appendPending(target);
    return { jobs };
  }),

  applyPtyStarted: params => set(state => {
    const job = state.jobs[params.jobId] ?? emptyJob(params.jobId);
    return {
      jobs: {
        ...state.jobs,
        [params.jobId]: {
          ...job,
          ptyActive: true,
          ptyStepId: params.stepId,
          ptyCols: params.cols,
          ptyRows: params.rows,
          // Fresh session: whatever a prior session buffered/reported no longer applies.
          ptyDataBuffer: [],
          ptyDataBaseIndex: 0,
          ptyDataTrimmed: false,
          ptyExited: false,
          ptyExitCode: undefined,
          ptyExitReason: undefined,
          awaiting: undefined,
        },
      },
    };
  }),

  applyPtyResized: params => set(state => {
    const job = state.jobs[params.jobId];
    if (!job || job.ptyStepId === undefined) return state;
    if (job.ptyCols === params.cols && job.ptyRows === params.rows) return state;
    return {
      jobs: { ...state.jobs, [params.jobId]: { ...job, ptyCols: params.cols, ptyRows: params.rows } },
    };
  }),

  applyPtyData: params => get().applyHighRateBatch([{ method: 'ptyData', params }]),

  applyPtyAwait: params => set(state => {
    const job = state.jobs[params.jobId] ?? emptyJob(params.jobId);
    return {
      jobs: {
        ...state.jobs,
        [params.jobId]: {
          ...job,
          awaiting: params.awaiting && params.reason
            ? { stepId: params.stepId, reason: params.reason }
            : undefined,
        },
      },
    };
  }),

  applyPtyExit: params => set(state => {
    const job = state.jobs[params.jobId] ?? emptyJob(params.jobId);
    return {
      jobs: {
        ...state.jobs,
        [params.jobId]: {
          ...job,
          ptyActive: false,
          ptyExited: true,
          ptyExitCode: params.exitCode,
          ptyExitReason: params.reason,
          awaiting: undefined,
        },
      },
    };
  }),

  applyScrollbackSnapshot: (jobId, snapshot) => set(state => ({
    jobs: { ...state.jobs, [jobId]: withScrollbackSnapshot(state.jobs[jobId] ?? emptyJob(jobId), snapshot) },
  })),

  applyEventReplay: (jobId, events) => set(state => ({
    jobs: { ...state.jobs, [jobId]: withEventReplay(state.jobs[jobId] ?? emptyJob(jobId), events) },
  })),

  applyJobSnapshots: snapshots => set(state => {
    const jobs = { ...state.jobs };
    for (const { jobId, snapshot } of snapshots) {
      let job = withScrollbackSnapshot(jobs[jobId] ?? emptyJob(jobId), snapshot);
      // Absent from an older agent's response — see jobScrollbackSchema.
      if (snapshot.events) job = withEventReplay(job, snapshot.events);
      jobs[jobId] = job;
    }
    return { jobs };
  }),

  applyJobSummaries: summaries => set(state => {
    const jobs = { ...state.jobs };
    for (const summary of summaries) {
      const job = jobs[summary.jobId] ?? emptyJob(summary.jobId);
      // A live status is normally never overwritten: applyRunStateChanged (a
      // live runStateChanged notification) already knows more than this
      // snapshot can — see JobState.status. But a live 'running' is exactly
      // as stale as a summary-set one once a disconnect gap crosses the run's
      // actual end: frontend.ts only ever sends a live runStateChanged with
      // status 'running' (at run:start), so a client that watched the run
      // start live and then went dark for the rest of it is stuck exactly
      // like one that only ever saw 'running' from a summary. A job never
      // goes from a terminal status back to 'running' — a resume is a new
      // job — so once a fresher summary reports the run actually ended, it
      // must be able to replace a stale live 'running' too, not only one an
      // earlier summary itself set.
      const staleLiveRunning = job.status === 'running' && summary.status !== 'running';
      const statusIsLive = job.status !== undefined && !job.statusFromSummary && !staleLiveRunning;
      jobs[summary.jobId] = {
        ...job,
        finished: summary.status !== 'running',
        status: statusIsLive ? job.status : summary.status,
        statusFromSummary: statusIsLive ? job.statusFromSummary : true,
        runId: job.runId ?? summary.runId,
        runName: job.runName ?? summary.name,
        workdir: job.workdir ?? summary.workdir,
        identityKey: job.identityKey ?? summary.identityKey,
        ptyActive: job.ptyActive || summary.pty !== null,
        ptyStepId: job.ptyStepId ?? summary.pty?.stepId,
        // Same rule as withScrollbackSnapshot: the summary's size wins for
        // its own step, never for another one.
        ...(summary.pty && (job.ptyStepId === undefined || job.ptyStepId === summary.pty.stepId)
          ? { ptyCols: summary.pty.cols, ptyRows: summary.pty.rows }
          : {}),
        pendingManual: job.pendingManual ?? summary.pendingManual,
      };
    }
    return { jobs };
  }),


  appState: null,
  setAppState: appState => set({ appState }),
  patchAppState: patch => set(state => ({
    appState: state.appState ? { ...state.appState, ...patch } : state.appState,
  })),
  restoreDone: false,
  setRestoreDone: () => set({ restoreDone: true }),
  page: 'runs',
  setPage: page => set({ page }),
  rememberInputsLocal: (workspace, workflow, inputs, identityKey, subdir) => set(state => {
    if (!state.appState) return state;
    // Under whichever spelling the agent first recorded this workspace by.
    const key = findWorkspaceKey(state.appState.workspaces, { path: workspace, identityKey }) ?? workspace;
    // No `lastSubdir` is the workspace itself, as the agent records it.
    const { lastSubdir: _previous, ...memory } = state.appState.workspaces[key] ?? { lastInputs: {} };
    return {
      appState: {
        ...state.appState,
        workspaces: {
          ...state.appState.workspaces,
          [key]: {
            ...memory,
            ...(identityKey === undefined ? {} : { identityKey }),
            lastWorkflow: workflow,
            lastInputs: { ...memory.lastInputs, [workflow]: { ...inputs } },
            ...(subdir === undefined ? {} : { lastSubdir: subdir }),
          },
        },
      },
    };
  }),

  drafts: {},
  createDraft: init => {
    const { workflows, appState } = get();
    const memory = findWorkspaceMemory(appState, { path: init.workdir, identityKey: init.identityKey });
    const chosen = preselect(workflows, memory, init.runAgain);
    const now = Date.now();
    const id = randomId();
    const draft: RunDraft = {
      id,
      workdir: init.workdir,
      ...(init.identityKey === undefined ? {} : { identityKey: init.identityKey }),
      workflowRef: chosen?.workflowRef ?? null,
      values: chosen?.values ?? {},
      name: '',
      dryRun: false,
      autoApprove: false,
      worktreeChoice: null,
      ...(init.continueIn === undefined ? {} : { continueIn: init.continueIn }),
      ...(memory?.lastSubdir === undefined ? {} : { subdir: memory.lastSubdir }),
      maxIterationsRaw: '',
      attachments: [],
      baselineValues: chosen?.values ?? {},
      // Kept for the form to apply once the list arrives, when it was not there to consider now.
      ...(init.runAgain && !chosen && workflows.length === 0 ? { runAgain: init.runAgain } : {}),
      createdAt: now,
      updatedAt: now,
    };
    set(state => ({ drafts: { ...state.drafts, [id]: draft } }));
    return id;
  },
  updateDraft: (id, patch) => set(state => {
    const draft = state.drafts[id];
    if (!draft) return {};
    const changes = typeof patch === 'function' ? patch(draft) : patch;
    return { drafts: { ...state.drafts, [id]: { ...draft, ...changes, updatedAt: Date.now() } } };
  }),
  deleteDraft: id => {
    const draft = get().drafts[id];
    if (!draft) return;
    for (const item of draft.attachments) {
      if (item.pasted) releaseThumbnail(item.path);
    }
    set(state => {
      const { [id]: _removed, ...rest } = state.drafts;
      return { drafts: rest };
    });
  },

  discardDraft: id => {
    set(state => closeTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, id));
    get().deleteDraft(id);
  },
  openDraftTab: draftId => set(state => openDraftTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, draftId)),
  convertDraftTab: (draftId, target) => {
    set(state => convertDraftTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, draftId, target));
    get().deleteDraft(draftId);
  },

  tabs: [],
  activeTabKey: null,
  openRunTab: (target, opts) => set(state => {
    const adopted = adoptRunIds({ tabs: state.tabs, activeTabKey: state.activeTabKey }, state.jobs);
    return openTab(adopted, target, opts);
  }),
  pinTab: key => set(state => pinTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, key)),
  closeTab: key => set(state => {
    const closing = state.tabs.find(tab => tab.key === key);
    const next = closeTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, key);
    return closing?.kind === 'run'
      ? { ...next, closedTabs: withClosed(state.closedTabs, runTabTarget(closing)) }
      : next;
  }),
  closedTabs: [],
  popClosedTab: () => {
    const target = get().closedTabs.at(-1);
    if (target !== undefined) set(state => ({ closedTabs: state.closedTabs.slice(0, -1) }));
    return target;
  },
  pushClosedTab: target => set(state => ({ closedTabs: withClosed(state.closedTabs, target) })),
  activateTab: key => set(state => activateTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, key)),
  retargetTab: (key, target) => set(state => retargetTab({ tabs: state.tabs, activeTabKey: state.activeTabKey }, key, target)),

  filesDirty: false,
  setFilesDirty: filesDirty => set({ filesDirty }),
}));

/**
 * Whether a job belongs to `workspace`. Compares identity keys when both sides
 * have one, so a workspace reached by another spelling (8.3 name, `subst` drive,
 * junction) still counts, and falls back to the paths otherwise. A job with no
 * workdir predates tagging and belongs to no workspace.
 */
export function jobInWorkspace(
  job: Pick<JobState, 'workdir' | 'identityKey'>, workspace: WorkspaceRef,
): boolean {
  return job.workdir !== undefined
    && sameWorkspace({ path: job.workdir, identityKey: job.identityKey }, workspace);
}

/** The remembered inputs for `workspace`, found by identity: the record is keyed by whichever spelling was seen first. */
export function findWorkspaceMemory(
  appState: AppStateData | null, workspace: WorkspaceRef,
): AppStateData['workspaces'][string] | undefined {
  if (!appState) return undefined;
  const key = findWorkspaceKey(appState.workspaces, workspace);
  return key === undefined ? undefined : appState.workspaces[key];
}

/** A job blocked on the human — an interactive session waiting for a turn, or a manual/approval step waiting for an answer. */
export function isWaitingJob(job: JobState): boolean {
  return job.awaiting !== undefined || job.pendingManual !== undefined;
}

/**
 * Jobs blocked on the human right now. A finished job's flag is stale by
 * definition — a sidecar that died mid-session never sent its ptyExit — so
 * filtering here keeps that harmless without JobState needing timestamps.
 */
export function waitingJobs(jobs: Record<string, JobState>): JobState[] {
  return Object.values(jobs).filter(job => !job.finished && isWaitingJob(job));
}

/**
 * Live jobs for the sidebar's "Ongoing runs" section: everything not yet
 * finished, waiting-on-the-human ones first. `Array.prototype.sort` is
 * stable, so within each of those two groups the order stays arrival order —
 * `Object.values`' own insertion order — rather than churning under the
 * cursor on every store update.
 */
export function ongoingJobs(jobs: Record<string, JobState>): JobState[] {
  return Object.values(jobs)
    .filter(job => !job.finished)
    .sort((a, b) => Number(isWaitingJob(b)) - Number(isWaitingJob(a)));
}

/**
 * runId -> where a live run is among its stages, for the run grids: a job
 * hears `stages:item` the moment a stage starts, well before the grid's next
 * manifest poll. Only unfinished jobs — a finished job's copy is stale, and
 * the manifest is authoritative for it. `workspace`, when given, keeps another
 * workspace's run from decorating this one's rows, as in `waitingRunIds`.
 */
export function liveStageProgress(
  jobs: Record<string, JobState>, workspace?: WorkspaceRef,
): Map<string, { index: number; total: number }> {
  const progress = new Map<string, { index: number; total: number }>();
  for (const job of Object.values(jobs)) {
    if (job.finished || job.runId === undefined || job.stageProgress === undefined) continue;
    if (workspace !== undefined && !jobInWorkspace(job, workspace)) continue;
    progress.set(job.runId, { index: job.stageProgress.index, total: job.stageProgress.total });
  }
  return progress;
}

/** runIds of runs blocked on the human — the runs list renders disk rows keyed by runId. */
/** `workspace`, when given, keeps another workspace's waiting run from decorating this one's rows. */
export function waitingRunIds(jobs: Record<string, JobState>, workspace?: WorkspaceRef): Set<string> {
  const ids = new Set<string>();
  for (const job of waitingJobs(jobs)) {
    if (workspace !== undefined && !jobInWorkspace(job, workspace)) continue;
    if (job.runId) ids.add(job.runId);
  }
  return ids;
}
