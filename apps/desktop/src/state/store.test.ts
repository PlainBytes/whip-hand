import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  findWorkspaceMemory, jobInWorkspace, liveStageProgress, ongoingJobs, draftHasContent, selectDraft, useAppStore, waitingRunIds, type JobState,
} from './store.ts';
import type { WhiphandEvent } from '../shared/types.ts';
import { EMPTY_APP_STATE } from '../test/app-state.ts';
import { isPreview } from '../lib/run-tabs.ts';
import { rememberThumbnail } from '../lib/draft-thumbnails.ts';
import { fromPosix } from '../../../../packages/test-support/src/paths.ts';

/** A JobState with the fields these selector tests do not care about filled in. */
function baseJob(jobId: string): JobState {
  return {
    jobId, finished: false, stepOrder: [], steps: {}, currentExecution: {}, events: [], logTail: [], logRows: [], activityTail: [], hasNarrated: false,
    ptyActive: true, ptyDataBuffer: [], ptyDataBaseIndex: 0, ptyDataTrimmed: false, ptyExited: false,
  };
}

function resetStore(): void {
  useAppStore.setState({
    workspacePath: null,
    workspaceIdentityKey: null,
    agentStatus: 'connecting',
    workflows: [],
    runs: [],
    doctorResult: null,
    config: null,
    jobs: {},
    appState: null,
    restoreDone: false,
    page: 'runs',
    filesDirty: false,
    drafts: {},
    tabs: [],
    activeTabKey: null,
  });
}

describe('setWorkspacePath', () => {
  beforeEach(() => resetStore());

  it('clears the previous workspace\'s cached data', () => {
    useAppStore.setState({
      workspacePath: '/ws/a',
      runs: [{ runId: 'r1', runDir: '/ws/a/.whiphand/runs/r1', status: 'succeeded' }],
      workflows: [{ name: 'feature', path: '/ws/a/.whiphand/workflows/feature.yaml', source: 'project' }],
      config: {
        config: {} as never,
        global: { config: {}, path: '/g/config.yaml', exists: false },
        project: { config: {}, path: '/ws/a/.whiphand/config.yaml', exists: true },
      },
    });

    useAppStore.getState().setWorkspacePath('/ws/b');

    const state = useAppStore.getState();
    expect(state.workspacePath).toBe('/ws/b');
    expect(state.runs).toEqual([]);
    expect(state.workflows).toEqual([]);
    expect(state.config).toBeNull();
  });

  it('keeps state the doctor RPC, the guard and Activity depend on', () => {
    const jobs = { j1: { ...baseJob('j1'), workdir: '/ws/a' } };
    useAppStore.setState({
      workspacePath: '/ws/a',
      doctorResult: [{
        id: 'claude', label: 'Claude Code', group: 'harness',
        runner: true, optional: false, installed: true,
      }],
      jobs,
      filesDirty: true,
    });

    useAppStore.getState().setWorkspacePath('/ws/b');

    const state = useAppStore.getState();
    expect(state.doctorResult).not.toBeNull();
    expect(state.jobs.j1).toBeDefined();
    // The guard has to run before the switch, so clearing this here would
    // silently bypass it.
    expect(state.filesDirty).toBe(true);
  });

  it('is a no-op when the path is already open', () => {
    const runs = [{ runId: 'r1', runDir: '/ws/a/.whiphand/runs/r1', status: 'succeeded' }];
    useAppStore.setState({ workspacePath: '/ws/a', runs });

    // openWorkspace re-adopts the agent's canonical path on every open,
    // including of the workspace already open.
    useAppStore.getState().setWorkspacePath('/ws/a');

    expect(useAppStore.getState().runs).toBe(runs);
  });
});

describe('job workspace attribution', () => {
  beforeEach(() => resetStore());

  it('tags a job at startRun, before any notification arrives', () => {
    useAppStore.getState().noteJobWorkspace('j1', '/ws/a');
    expect(useAppStore.getState().jobs.j1.workdir).toBe('/ws/a');
  });

  it('adopts the workdir carried on an whiphandEvent', () => {
    useAppStore.getState().applyWhiphandEvent({
      jobId: 'j1', workdir: '/ws/a', ts: '2026-01-01T00:00:00Z',
      event: { type: 'run:start', runId: 'r1', workflow: 'demo' },
    });
    expect(useAppStore.getState().jobs.j1.workdir).toBe('/ws/a');
  });

  it('does not restatus a visible run from another workspace', () => {
    const runs = [{ runId: 'r1', runDir: '/ws/a/.whiphand/runs/r1', status: 'running' }];
    useAppStore.setState({ workspacePath: '/ws/a', runs });

    useAppStore.getState().applyRunStateChanged({
      jobId: 'j2', runId: 'r1', workdir: '/ws/elsewhere', status: 'failed',
    });

    expect(useAppStore.getState().runs[0].status).toBe('running');
  });

  it('filters waiting run ids by workspace', () => {
    const jobs = {
      here: {
        ...baseJob('here'), runId: 'r1', workdir: '/ws/a',
        awaiting: { stepId: 's', reason: 'permission' as const },
      },
      elsewhere: {
        ...baseJob('elsewhere'), runId: 'r2', workdir: '/ws/b',
        awaiting: { stepId: 's', reason: 'permission' as const },
      },
    };
    expect(waitingRunIds(jobs, { path: '/ws/a' })).toEqual(new Set(['r1']));
    expect(waitingRunIds(jobs)).toEqual(new Set(['r1', 'r2']));
  });
});

describe('useAppStore reducers', () => {
  beforeEach(() => resetStore());

  it('applyWhiphandEvent upserts a step on step:start and marks it running', () => {
    useAppStore.getState().applyWhiphandEvent({
      jobId: 'j1',
      event: { type: 'step:start', stepId: 'plan', kind: 'agent', runner: 'claude', model: 'opus', mode: 'headless' },
      ts: '2026-01-01T00:00:00Z',
    });

    const job = useAppStore.getState().jobs.j1;
    expect(job.stepOrder).toEqual(['plan']);
    expect(job.steps.plan).toMatchObject({
      id: 'plan', runner: 'claude', model: 'opus', mode: 'headless', status: 'running',
    });
    expect(job.finished).toBe(false);
  });

  it('applyWhiphandEvent finalizes an in-flight step when the run is cancelled', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j-cancel',
      event: { type: 'step:start', stepId: 'plan', kind: 'agent', runner: 'claude', mode: 'headless' },
      ts: '2026-01-01T00:00:00Z',
    });
    applyWhiphandEvent({
      jobId: 'j-cancel',
      event: { type: 'run:cancelled', runId: 'r1' },
      ts: '2026-01-01T00:00:30Z',
    });

    const step = useAppStore.getState().jobs['j-cancel'].steps['plan'];
    // Mirrors RunJournal in core: a run that is over can have no step in flight.
    expect(step.status).toBe('interrupted');
    expect(step.endedAt).toBe('2026-01-01T00:00:30Z');
  });

  it('applyWhiphandEvent blames the run:error step as failed and interrupts the others', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    for (const stepId of ['plan', 'implement']) {
      applyWhiphandEvent({
        jobId: 'j-err',
        event: { type: 'step:start', stepId, kind: 'agent', runner: 'claude', mode: 'headless' },
        ts: '2026-01-01T00:00:00Z',
      });
    }
    applyWhiphandEvent({
      jobId: 'j-err',
      event: { type: 'run:error', stepId: 'plan', message: 'session exited with code 1' },
      ts: '2026-01-01T00:00:30Z',
    });

    const { steps } = useAppStore.getState().jobs['j-err'];
    expect(steps['plan'].status).toBe('failed');
    expect(steps['implement'].status).toBe('interrupted');
  });

  it('applyWhiphandEvent leaves already-terminal steps alone when the run ends', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j-done',
      event: { type: 'step:start', stepId: 'plan', kind: 'agent', runner: 'claude', mode: 'headless' },
      ts: '2026-01-01T00:00:00Z',
    });
    applyWhiphandEvent({
      jobId: 'j-done',
      event: { type: 'step:done', stepId: 'plan', exitCode: 0 },
      ts: '2026-01-01T00:00:10Z',
    });
    applyWhiphandEvent({
      jobId: 'j-done',
      event: { type: 'run:done', runId: 'r1', ok: true },
      ts: '2026-01-01T00:00:20Z',
    });

    const step = useAppStore.getState().jobs['j-done'].steps['plan'];
    expect(step.status).toBe('done');
    expect(step.endedAt).toBe('2026-01-01T00:00:10Z');
  });

  it('applyWhiphandEvent upserts an unknown stepId without crashing (ptyStarted-before-step:start case)', () => {
    // The interactive on_findings triage flow can emit step:artifact for a
    // stepId ('triage') that never got a step:start — must not throw, and
    // must create a sane default entry.
    useAppStore.getState().applyWhiphandEvent({
      jobId: 'j1',
      event: { type: 'step:artifact', stepId: 'triage', path: '/tmp/triage.md' },
      ts: '2026-01-01T00:00:01Z',
    });

    const job = useAppStore.getState().jobs.j1;
    expect(job.steps.triage).toMatchObject({ id: 'triage', status: 'pending', artifact: '/tmp/triage.md' });
  });

  it('resolves a workspace-relative artifact path against the job workdir, so it reads like the manifest\'s', () => {
    const apply = useAppStore.getState().applyWhiphandEvent;
    apply({
      jobId: 'j-rel', workdir: '/ws/proj',
      event: { type: 'step:artifact', stepId: 'plan', path: '.whiphand/runs/r1/plan.md' }, ts: 't1',
    });
    expect(useAppStore.getState().jobs['j-rel'].steps.plan.artifact).toBe(fromPosix('/ws/proj/.whiphand/runs/r1/plan.md'));
  });

  it('resolves against a Windows-shaped workdir into its native form', () => {
    const apply = useAppStore.getState().applyWhiphandEvent;
    apply({
      jobId: 'j-win', workdir: 'C:\\Proj',
      event: { type: 'step:artifact', stepId: 'plan', path: '.whiphand/runs/r1/plan.md' }, ts: 't1',
    });
    expect(useAppStore.getState().jobs['j-win'].steps.plan.artifact).toBe('C:\\Proj\\.whiphand\\runs\\r1\\plan.md');
  });

  it('keeps an absolute artifact path where it points (in the host\'s form), and a relative one when no workdir is known yet', () => {
    const apply = useAppStore.getState().applyWhiphandEvent;
    apply({
      jobId: 'j-abs', workdir: '/ws/proj',
      event: { type: 'step:artifact', stepId: 'plan', path: '/elsewhere/plan.md' }, ts: 't1',
    });
    apply({
      jobId: 'j-nowd', event: { type: 'step:artifact', stepId: 'plan', path: '.whiphand/runs/r1/plan.md' }, ts: 't1',
    });
    expect(useAppStore.getState().jobs['j-abs'].steps.plan.artifact).toBe(fromPosix('/elsewhere/plan.md'));
    expect(useAppStore.getState().jobs['j-nowd'].steps.plan.artifact).toBe('.whiphand/runs/r1/plan.md');
  });

  it('applyWhiphandEvent drives status through spawn -> artifact -> verdict -> done, and run:done marks the job finished', () => {
    const apply = useAppStore.getState().applyWhiphandEvent;
    apply({ jobId: 'j1', event: { type: 'run:start', runId: 'r1', workflow: 'demo' }, ts: 't0' });
    apply({
      jobId: 'j1',
      event: { type: 'step:start', stepId: 'review', kind: 'agent', runner: 'claude', mode: 'headless' },
      ts: 't1',
    });
    apply({
      jobId: 'j1',
      event: {
        type: 'step:spawn', stepId: 'review', phase: 'main',
        spec: { argv: ['claude'], cwd: '/ws', env: {}, interactive: false },
      },
      ts: 't2',
    });
    apply({ jobId: 'j1', event: { type: 'step:artifact', stepId: 'review', path: '/ws/review.md' }, ts: 't3' });
    apply({ jobId: 'j1', event: { type: 'step:verdict', stepId: 'review', verdict: 'pass' }, ts: 't4' });
    apply({ jobId: 'j1', event: { type: 'step:done', stepId: 'review', exitCode: 0 }, ts: 't5' });
    apply({ jobId: 'j1', event: { type: 'run:done', runId: 'r1', ok: true }, ts: 't6' });

    const job = useAppStore.getState().jobs.j1;
    expect(job.runId).toBe('r1');
    expect(job.steps.review).toMatchObject({
      status: 'done', exitCode: 0, artifact: '/ws/review.md', verdict: 'pass', startedAt: 't1', endedAt: 't5',
    });
    expect(job.finished).toBe(true);
    expect(job.events).toHaveLength(7);
  });

  it('applyWhiphandEvent marks a step failed on non-zero exit and records run:error message', () => {
    const apply = useAppStore.getState().applyWhiphandEvent;
    apply({
      jobId: 'j1',
      event: { type: 'step:start', stepId: 'plan', kind: 'agent', runner: 'claude', mode: 'headless' },
      ts: 't0',
    });
    apply({ jobId: 'j1', event: { type: 'step:done', stepId: 'plan', exitCode: 1 }, ts: 't1' });
    apply({ jobId: 'j1', event: { type: 'run:error', stepId: 'plan', message: 'boom' }, ts: 't2' });

    const job = useAppStore.getState().jobs.j1;
    expect(job.steps.plan.status).toBe('failed');
    expect(job.finished).toBe(true);
    expect(job.errorMessage).toBe('boom');
  });

  it('applyWhiphandEvent blames the run:error step even after a clean step:done', () => {
    // The tail of a step — the read-only guard, the artifact assertion — runs
    // after its child exits, so step:done reports 0 for a step that then fails.
    const apply = useAppStore.getState().applyWhiphandEvent;
    apply({
      jobId: 'j1',
      event: { type: 'step:start', stepId: 'plan', kind: 'agent', runner: 'claude', mode: 'interactive' },
      ts: 't0',
    });
    apply({ jobId: 'j1', event: { type: 'step:done', stepId: 'plan', exitCode: 0 }, ts: 't1' });
    apply({
      jobId: 'j1',
      event: { type: 'run:error', stepId: 'plan', message: "read-only step 'plan' modified the tree: M a.ts" },
      ts: 't2',
    });

    const job = useAppStore.getState().jobs.j1;
    expect(job.steps.plan.status).toBe('failed');
    expect(job.steps.plan.exitCode).toBe(0);
    expect(job.steps.plan.endedAt).toBe('t1'); // step:done already knew when it ended
  });

  it('applyRunStateChanged sets job status and merges into a matching runs list entry', () => {
    useAppStore.getState().setRuns([
      { runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'running' },
      { runId: 'r2', runDir: '/ws/.whiphand/runs/r2', status: 'succeeded' },
    ]);

    useAppStore.getState().applyRunStateChanged({ jobId: 'j1', runId: 'r1', status: 'succeeded' });

    const state = useAppStore.getState();
    expect(state.jobs.j1).toMatchObject({ jobId: 'j1', runId: 'r1', status: 'succeeded' });
    expect(state.runs.find(r => r.runId === 'r1')?.status).toBe('succeeded');
    expect(state.runs.find(r => r.runId === 'r2')?.status).toBe('succeeded'); // unaffected: different runId
  });

  it('applyStepLog appends lines and caps the tail at 2000', () => {
    const apply = useAppStore.getState().applyStepLog;
    for (let i = 0; i < 2005; i += 1) {
      apply({ jobId: 'j1', stream: 'stdout', line: `line ${i}` });
    }
    const job = useAppStore.getState().jobs.j1;
    expect(job.logTail).toHaveLength(2000);
    expect(job.logTail[0].line).toBe('line 5'); // oldest 5 lines evicted
    expect(job.logTail.at(-1)?.line).toBe('line 2004');
  });

  it('applyPtyStarted sets ptyActive/ptyStepId/cols/rows and applyPtyExit clears ptyActive', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    expect(useAppStore.getState().jobs.j1).toMatchObject({
      ptyActive: true, ptyStepId: 'triage', ptyCols: 80, ptyRows: 24,
    });

    useAppStore.getState().applyPtyExit({ jobId: 'j1', exitCode: 0 });
    expect(useAppStore.getState().jobs.j1.ptyActive).toBe(false);
  });

  it('applyPtyResized follows the new size and leaves buffer, exit and awaiting state alone', () => {
    const s = useAppStore.getState;
    s().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    s().applyPtyData({ jobId: 'j1', data: 'aGVsbG8=' });
    s().applyPtyAwait({ jobId: 'j1', stepId: 'triage', awaiting: true, reason: 'turn' });
    const before = s().jobs.j1;

    s().applyPtyResized({ jobId: 'j1', cols: 160, rows: 45 });

    expect(s().jobs.j1).toEqual({ ...before, ptyCols: 160, ptyRows: 45 });
  });

  it('applyPtyResized keeps an exit already seen', () => {
    const s = useAppStore.getState;
    s().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    s().applyPtyExit({ jobId: 'j1', exitCode: 0, reason: 'ended' });

    s().applyPtyResized({ jobId: 'j1', cols: 160, rows: 45 });

    expect(s().jobs.j1).toMatchObject({ ptyActive: false, ptyExited: true, ptyExitReason: 'ended', ptyCols: 160 });
  });

  it('applyPtyResized ignores an unknown job and a job with no PTY session', () => {
    const s = useAppStore.getState;
    s().applyStepLog({ jobId: 'headless', stream: 'stdout', line: 'x' });
    const jobs = s().jobs;

    s().applyPtyResized({ jobId: 'nope', cols: 160, rows: 45 });
    s().applyPtyResized({ jobId: 'headless', cols: 160, rows: 45 });

    expect(s().jobs).toBe(jobs);
    expect(s().jobs.nope).toBeUndefined();
  });

  it('applyPtyExit sets ptyExited and records the exit code', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyExit({ jobId: 'j1', exitCode: 3 });

    expect(useAppStore.getState().jobs.j1).toMatchObject({ ptyExited: true, ptyExitCode: 3 });
  });

  it('applyPtyExit records why the session ended, so the UI can tell a deliberate close from a crash', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'plan', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyExit({ jobId: 'j1', exitCode: 0, reason: 'ended' });

    expect(useAppStore.getState().jobs.j1.ptyExitReason).toBe('ended');
  });

  it('applyPtyAwait records what the session is waiting for, and clears when it works again', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'plan', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyAwait({ jobId: 'j1', stepId: 'plan', awaiting: true, reason: 'permission' });
    expect(useAppStore.getState().jobs.j1.awaiting).toEqual({ stepId: 'plan', reason: 'permission' });

    useAppStore.getState().applyPtyAwait({ jobId: 'j1', stepId: 'plan', awaiting: false });
    expect(useAppStore.getState().jobs.j1.awaiting).toBeUndefined();
  });

  it('a new session and a finished one both drop a stale awaiting flag', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'first', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyAwait({ jobId: 'j1', stepId: 'first', awaiting: true, reason: 'turn' });
    useAppStore.getState().applyPtyExit({ jobId: 'j1', exitCode: 0, reason: 'ended' });
    expect(useAppStore.getState().jobs.j1.awaiting).toBeUndefined();

    useAppStore.getState().applyPtyAwait({ jobId: 'j1', stepId: 'first', awaiting: true, reason: 'turn' });
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'second', cols: 80, rows: 24 });
    expect(useAppStore.getState().jobs.j1.awaiting).toBeUndefined();
  });

  it('applyPtyData buffers chunks for a job in arrival order, so a not-yet-mounted terminal loses nothing', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: 'aGVsbG8=' });
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: 'IHdvcmxk' });

    expect(useAppStore.getState().jobs.j1.ptyDataBuffer).toEqual(['aGVsbG8=', 'IHdvcmxk']);
  });

  it('applyPtyStarted resets the ptyData buffer and exit state for a fresh session', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'first', cols: 80, rows: 24 });
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: 'aGVsbG8=' });
    useAppStore.getState().applyPtyExit({ jobId: 'j1', exitCode: 0, reason: 'ended' });

    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'second', cols: 80, rows: 24 });

    expect(useAppStore.getState().jobs.j1).toMatchObject({
      ptyDataBuffer: [], ptyDataBaseIndex: 0, ptyDataTrimmed: false, ptyExited: false, ptyExitCode: undefined,
    });
    expect(useAppStore.getState().jobs.j1.ptyExitReason).toBeUndefined();
  });

  it('applyPtyData trims from the front once the buffer exceeds its size cap, advancing ptyDataBaseIndex and setting ptyDataTrimmed', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });

    // Each chunk is 1,000,000 chars; the cap is 2,000,000 — a 3rd chunk must
    // push the total over the cap and force the oldest chunk out.
    const chunk = (id: string) => id.repeat(1_000_000 / id.length);
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: chunk('a') });
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: chunk('b') });
    expect(useAppStore.getState().jobs.j1.ptyDataTrimmed).toBe(false);
    expect(useAppStore.getState().jobs.j1.ptyDataBaseIndex).toBe(0);

    useAppStore.getState().applyPtyData({ jobId: 'j1', data: chunk('c') });

    const job = useAppStore.getState().jobs.j1;
    expect(job.ptyDataBuffer).toEqual([chunk('b'), chunk('c')]); // oldest ('a') trimmed from the front
    expect(job.ptyDataBaseIndex).toBe(1); // buffer[0] is now absolute chunk index 1
    expect(job.ptyDataTrimmed).toBe(true);
  });

  it('applyPtyData never drops the single newest chunk, even if it alone exceeds the cap', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    const huge = 'x'.repeat(3_000_000);

    useAppStore.getState().applyPtyData({ jobId: 'j1', data: huge });

    const job = useAppStore.getState().jobs.j1;
    expect(job.ptyDataBuffer).toEqual([huge]);
    expect(job.ptyDataBaseIndex).toBe(0);
    expect(job.ptyDataTrimmed).toBe(false); // nothing was actually dropped — the lone chunk was kept as-is
  });

  it('ptyDataTrimmed stays true once set for the session, even if later chunks bring the total back under the cap threshold logic', () => {
    useAppStore.getState().applyPtyStarted({ jobId: 'j1', stepId: 'triage', cols: 80, rows: 24 });
    const chunk = (id: string) => id.repeat(1_000_000 / id.length);
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: chunk('a') });
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: chunk('b') });
    useAppStore.getState().applyPtyData({ jobId: 'j1', data: chunk('c') }); // triggers the first trim

    useAppStore.getState().applyPtyData({ jobId: 'j1', data: 'small' }); // small chunk, no further trim needed

    expect(useAppStore.getState().jobs.j1.ptyDataTrimmed).toBe(true);
  });
});

describe('app-state slice', () => {
  beforeEach(() => resetStore());

  it('starts unrestored with no appState and the runs page', () => {
    const s = useAppStore.getState();
    expect(s.appState).toBeNull();
    expect(s.restoreDone).toBe(false);
    expect(s.page).toBe('runs');
  });

  it('patchAppState shallow-merges onto a loaded state', () => {
    useAppStore.getState().setAppState(EMPTY_APP_STATE);
    useAppStore.getState().patchAppState({ theme: 'dark' });
    expect(useAppStore.getState().appState?.theme).toBe('dark');
    expect(useAppStore.getState().appState?.recentWorkspaces).toEqual([]);
  });

  it('rememberInputsLocal mirrors the agent-side rememberRun shape', () => {
    useAppStore.getState().setAppState(EMPTY_APP_STATE);
    useAppStore.getState().rememberInputsLocal('/ws', 'feature', { ticket: 'T-1' });
    const memory = useAppStore.getState().appState?.workspaces['/ws'];
    expect(memory?.lastWorkflow).toBe('feature');
    expect(memory?.lastInputs.feature).toEqual({ ticket: 'T-1' });
  });

  it('rememberInputsLocal keeps the work directory, and forgets it for the workspace root', () => {
    useAppStore.getState().setAppState(EMPTY_APP_STATE);
    useAppStore.getState().rememberInputsLocal('/ws', 'feature', {}, undefined, 'api');
    expect(useAppStore.getState().appState?.workspaces['/ws']?.lastSubdir).toBe('api');
    useAppStore.getState().rememberInputsLocal('/ws', 'feature', {});
    expect(useAppStore.getState().appState?.workspaces['/ws']).not.toHaveProperty('lastSubdir');
  });

  it('a new draft starts in the workspace\'s last work directory', () => {
    useAppStore.getState().setAppState({ ...EMPTY_APP_STATE, workspaces: { '/ws': { lastInputs: {}, lastSubdir: 'web' } } });
    const id = useAppStore.getState().createDraft({ workdir: '/ws' });
    expect(useAppStore.getState().drafts[id]?.subdir).toBe('web');
  });
});

describe('waitingRunIds', () => {
  it('names the runs whose live session is blocked on the human', () => {
    expect(waitingRunIds({
      a: { ...baseJob('a'), runId: 'run-a', awaiting: { stepId: 'plan', reason: 'permission' } },
      b: { ...baseJob('b'), runId: 'run-b' },
    })).toEqual(new Set(['run-a']));
  });

  it('ignores a finished job: a sidecar that died mid-session never sent its ptyExit', () => {
    expect(waitingRunIds({
      a: { ...baseJob('a'), runId: 'run-a', finished: true, awaiting: { stepId: 'plan', reason: 'turn' } },
    })).toEqual(new Set());
  });

  it('ignores a job with no runId yet: the runs grid has nothing to match it to', () => {
    expect(waitingRunIds({
      a: { ...baseJob('a'), awaiting: { stepId: 'plan', reason: 'turn' } },
    })).toEqual(new Set());
  });
});

describe('ongoingJobs', () => {
  it('excludes finished jobs', () => {
    const jobs = {
      a: { ...baseJob('a'), finished: true },
      b: { ...baseJob('b') },
    };
    expect(ongoingJobs(jobs).map(j => j.jobId)).toEqual(['b']);
  });

  it('sorts jobs waiting on the human before running ones', () => {
    const pendingManual = {
      stepId: 's', kind: 'approval' as const, title: 'Ship it?', instructions: '',
      choices: ['continue' as const, 'abort' as const], context: { artifacts: [] },
      defaultChoice: 'continue' as const,
    };
    const jobs = {
      a: { ...baseJob('a') },
      b: { ...baseJob('b'), awaiting: { stepId: 's', reason: 'permission' as const } },
      c: { ...baseJob('c'), pendingManual },
    };
    expect(ongoingJobs(jobs).map(j => j.jobId)).toEqual(['b', 'c', 'a']);
  });

  it('keeps arrival order stable within each group', () => {
    const jobs = {
      first: { ...baseJob('first') },
      second: { ...baseJob('second') },
      third: { ...baseJob('third') },
    };
    expect(ongoingJobs(jobs).map(j => j.jobId)).toEqual(['first', 'second', 'third']);
  });

  it('a job that starts waiting jumps to the top', () => {
    const jobs = {
      first: { ...baseJob('first') },
      second: { ...baseJob('second'), awaiting: { stepId: 's', reason: 'turn' as const } },
    };
    expect(ongoingJobs(jobs).map(j => j.jobId)).toEqual(['second', 'first']);
  });
});

// ---------------------------------------------------------------------------
// Loops and manual steps
// ---------------------------------------------------------------------------

describe('loop executions', () => {
  it('gives each iteration of a step its own row, keyed by execution', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    const jobId = 'j-loop';
    applyWhiphandEvent({
      jobId, event: { type: 'loop:start', loopId: 'fix', maxIterations: 3 }, ts: 't0',
    });
    for (const iteration of [1, 2]) {
      applyWhiphandEvent({
        jobId, event: { type: 'loop:iteration', loopId: 'fix', iteration, maxIterations: 3 }, ts: 't0',
      });
      applyWhiphandEvent({
        jobId,
        event: {
          type: 'step:start', stepId: 'execute', kind: 'agent', runner: 'claude',
          mode: 'headless', loopId: 'fix', iteration,
        },
        ts: 't1',
      });
      applyWhiphandEvent({
        jobId, event: { type: 'step:artifact', stepId: 'execute', path: `/r/iter-${iteration}/e.md` }, ts: 't2',
      });
      applyWhiphandEvent({ jobId, event: { type: 'step:done', stepId: 'execute', exitCode: 0 }, ts: 't3' });
    }
    applyWhiphandEvent({
      jobId, event: { type: 'loop:done', loopId: 'fix', iterations: 2, passed: true }, ts: 't4',
    });

    const job = useAppStore.getState().jobs[jobId];
    expect(job.stepOrder).toEqual(['fix', 'execute', 'execute#2']);
    expect(job.steps['execute'].artifact).toBe('/r/iter-1/e.md');
    expect(job.steps['execute#2'].artifact).toBe('/r/iter-2/e.md');
    expect(job.steps['execute#2'].iteration).toBe(2);
    expect(job.steps['execute#2'].loopId).toBe('fix');
    expect(job.steps['fix'].kind).toBe('loop');
    expect(job.steps['fix'].iterations).toBe(2);
    expect(job.steps['fix'].status).toBe('done');
  });

  it('routes a later event to the execution that started, not the first one', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    const jobId = 'j-route';
    for (const iteration of [1, 2]) {
      applyWhiphandEvent({
        jobId,
        event: { type: 'step:start', stepId: 'tests', kind: 'command', loopId: 'fix', iteration },
        ts: 't1',
      });
    }
    applyWhiphandEvent({ jobId, event: { type: 'step:verdict', stepId: 'tests', verdict: 'pass' }, ts: 't2' });

    const job = useAppStore.getState().jobs[jobId];
    expect(job.steps['tests'].verdict).toBeUndefined();
    expect(job.steps['tests#2'].verdict).toBe('pass');
  });

  it('records a command step kind so the UI can tell it from an agent turn', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j-kind', event: { type: 'step:start', stepId: 'tests', kind: 'command' }, ts: 't1',
    });
    expect(useAppStore.getState().jobs['j-kind'].steps['tests'].kind).toBe('command');
  });
});

describe('manual steps', () => {
  const request = {
    stepId: 'sign', kind: 'approval' as const, title: 'Ship it?', instructions: 'Look.',
    choices: ['continue' as const, 'abort' as const], context: { artifacts: [] },
    defaultChoice: 'continue' as const,
  };

  it('parks the job on a request and clears it when answered', () => {
    const { applyManualRequest, applyManualResolved } = useAppStore.getState();
    applyManualRequest({ jobId: 'j-man', runId: 'r1', request });
    expect(useAppStore.getState().jobs['j-man'].pendingManual).toEqual(request);
    expect(useAppStore.getState().jobs['j-man'].runId).toBe('r1');

    applyManualResolved({ jobId: 'j-man', stepId: 'sign', choice: 'continue' });
    expect(useAppStore.getState().jobs['j-man'].pendingManual).toBeUndefined();
  });

  it('a resolve naming a different step does not dismiss the live card', () => {
    const { applyManualRequest, applyManualResolved } = useAppStore.getState();
    applyManualRequest({ jobId: 'j-stale', request });
    applyManualResolved({ jobId: 'j-stale', stepId: 'some-earlier-step' });
    expect(useAppStore.getState().jobs['j-stale'].pendingManual).toEqual(request);
  });

  it('a run that ends while parked leaves no card behind', () => {
    const { applyManualRequest, applyWhiphandEvent } = useAppStore.getState();
    applyManualRequest({ jobId: 'j-end', request });
    applyWhiphandEvent({ jobId: 'j-end', event: { type: 'run:cancelled', runId: 'r1' }, ts: 't1' });
    expect(useAppStore.getState().jobs['j-end'].pendingManual).toBeUndefined();
  });

  it('counts as waiting on the human, like an interactive session does', () => {
    const { applyManualRequest, applyRunStateChanged } = useAppStore.getState();
    applyRunStateChanged({ jobId: 'j-wait', runId: 'run-wait', status: 'running' });
    applyManualRequest({ jobId: 'j-wait', runId: 'run-wait', request });
    expect(waitingRunIds(useAppStore.getState().jobs).has('run-wait')).toBe(true);
  });
});

describe('applyWhiphandEvent: headless step progress', () => {
  beforeEach(() => resetStore());

  const start = (stepId: string, iteration?: number) => ({
    jobId: 'j1', runId: 'r1', ts: '2026-09-06T10:00:00.000Z',
    event: {
      type: 'step:start' as const, stepId, kind: 'agent' as const,
      runner: 'claude', mode: 'headless' as const,
      ...(iteration ? { loopId: 'fix', iteration } : {}),
    },
  });
  const spawn = (stepId: string, phase: 'main' | 'harvest') => ({
    jobId: 'j1', runId: 'r1', ts: '2026-09-06T10:00:00.500Z',
    event: {
      type: 'step:spawn' as const, stepId, phase,
      spec: { argv: ['claude'], cwd: '/ws', env: {}, interactive: false },
    },
  });
  const progress = (stepId: string, p: unknown) => ({
    jobId: 'j1', runId: 'r1', ts: '2026-09-06T10:00:01.000Z',
    event: { type: 'step:progress' as const, stepId, progress: p as never },
  });

  it("records a tool call as the step's last action and in the activity feed", () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Edit', target: 'runner.ts' }));

    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress?.lastAction).toBe('Edit runner.ts');
    expect(job.activityTail).toEqual([{ stepId: 'impl', text: 'Edit runner.ts' }]);
  });

  it('keeps a long tool call whole in the feed and short as the last action', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    const target = 'x'.repeat(500);
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Bash', target }));

    const job = useAppStore.getState().jobs['j1'];
    expect(job.activityTail).toEqual([{ stepId: 'impl', text: `Bash ${target}` }]);
    expect(job.steps['impl'].progress?.lastAction).toBe(`Bash ${'x'.repeat(119)}…`);
  });

  it('shows prose in the feed but never as the last action', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(progress('impl', { kind: 'text', text: 'Looking at the runner' }));

    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress).toBeUndefined();
    expect(job.activityTail).toEqual([{ stepId: 'impl', text: 'Looking at the runner' }]);
  });

  it('folds counters onto the step without touching the feed', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(progress('impl', { kind: 'usage', turns: 5, costUsd: 0.3 }));

    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress).toEqual({ turns: 5, costUsd: 0.3 });
    expect(job.activityTail).toEqual([]);
  });

  it('folds claude token counts and per-model usage beside the cost', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Read', target: 'a.ts' }));
    const modelUsage = { 'claude-haiku-4-5': { inputTokens: 2, outputTokens: 4, costUsd: 0.01 } };
    applyWhiphandEvent(progress('impl', {
      kind: 'usage', turns: 1, costUsd: 0.01, inputTokens: 2, cacheReadTokens: 90, cacheWriteTokens: 8, outputTokens: 4, modelUsage,
    }));

    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress).toEqual({
      lastAction: 'Read a.ts', turns: 1, costUsd: 0.01, inputTokens: 2, cacheReadTokens: 90, cacheWriteTokens: 8, outputTokens: 4, modelUsage,
    });
  });

  it("adds a harvest's usage to its session's, while one spawn's reports replace each other", () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(spawn('impl', 'main'));
    applyWhiphandEvent(progress('impl', {
      kind: 'usage', inputTokens: 10, outputTokens: 20, modelUsage: { a: { inputTokens: 10, outputTokens: 20 } },
    }));
    applyWhiphandEvent(spawn('impl', 'harvest'));
    applyWhiphandEvent(progress('impl', { kind: 'usage', turns: 1, costUsd: 0.5, outputTokens: 1 }));
    applyWhiphandEvent(progress('impl', {
      kind: 'usage', turns: 2, costUsd: 0.75, inputTokens: 1, outputTokens: 2,
      modelUsage: { a: { outputTokens: 2, costUsd: 0.75 }, b: { inputTokens: 1 } },
    }));

    // The same figures RunJournal.foldProgress writes for these events.
    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress).toEqual({
      turns: 2, costUsd: 0.75, inputTokens: 11, outputTokens: 22,
      modelUsage: { a: { inputTokens: 10, outputTokens: 22, costUsd: 0.75 }, b: { inputTokens: 1 } },
    });
  });

  it("starts a new execution's usage over rather than adding the last one's", () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    for (const turns of [1, 2]) {
      applyWhiphandEvent(start('impl'));
      applyWhiphandEvent(spawn('impl', 'main'));
      applyWhiphandEvent(progress('impl', { kind: 'usage', turns, outputTokens: 5 }));
    }

    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress).toEqual({ turns: 2, outputTokens: 5 });
  });

  it("keeps a replaced attempt's cost in earlierCostUsd, as the journal does", () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    for (const costUsd of [0.5, 0.25]) {
      applyWhiphandEvent(start('impl'));
      applyWhiphandEvent(spawn('impl', 'main'));
      applyWhiphandEvent(progress('impl', { kind: 'usage', turns: 1, costUsd }));
    }
    // A report without cost restarts the row too; nothing more to carry then.
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(spawn('impl', 'main'));
    applyWhiphandEvent(progress('impl', { kind: 'usage', turns: 1 }));

    const row = useAppStore.getState().jobs['j1'].steps['impl'];
    expect(row.progress).toEqual({ turns: 1 });
    expect(row.earlierCostUsd).toBe(0.75);
  });

  it("keeps none of the last attempt's figures when a retry's session alone reports", () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(spawn('impl', 'main'));
    applyWhiphandEvent(progress('impl', { kind: 'usage', inputTokens: 10, outputTokens: 20, modelUsage: { a: { outputTokens: 20 } } }));
    applyWhiphandEvent(spawn('impl', 'harvest'));
    applyWhiphandEvent(progress('impl', { kind: 'usage', turns: 1, costUsd: 0.5, outputTokens: 1 }));
    // The same row again (a stage retry); its session exits non-zero, so no harvest.
    applyWhiphandEvent(start('impl'));
    applyWhiphandEvent(spawn('impl', 'main'));
    applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Edit' }));
    applyWhiphandEvent(progress('impl', { kind: 'usage', cacheReadTokens: 7, modelUsage: { b: { cacheReadTokens: 7 } } }));

    // The same figures RunJournal.foldProgress writes for these events.
    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress).toEqual({
      lastAction: 'Edit', cacheReadTokens: 7, modelUsage: { b: { cacheReadTokens: 7 } },
    });
  });

  it('caps the activity feed the way the log tail is capped', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl'));
    for (let i = 0; i < 2100; i++) {
      applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Read', target: `f${i}.ts` }));
    }
    const job = useAppStore.getState().jobs['j1'];
    expect(job.activityTail.length).toBe(2000);
    expect(job.activityTail.at(-1)).toEqual({ stepId: 'impl', text: 'Read f2099.ts' });
  });

  it('attaches progress to the current loop iteration, not an earlier one', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('impl', 1));
    applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Read', target: 'first.ts' }));
    applyWhiphandEvent(start('impl', 2));
    applyWhiphandEvent(progress('impl', { kind: 'tool', tool: 'Read', target: 'second.ts' }));

    const job = useAppStore.getState().jobs['j1'];
    expect(job.steps['impl'].progress?.lastAction).toBe('Read first.ts');
    expect(job.steps['impl#2'].progress?.lastAction).toBe('Read second.ts');
  });

  it('records the harvest phase, so a step can say it is writing its artifact', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('plan'));
    expect(useAppStore.getState().jobs['j1'].steps['plan'].phase).toBeUndefined();

    applyWhiphandEvent(spawn('plan', 'main'));
    expect(useAppStore.getState().jobs['j1'].steps['plan'].phase).toBe('main');

    applyWhiphandEvent(spawn('plan', 'harvest'));
    expect(useAppStore.getState().jobs['j1'].steps['plan'].phase).toBe('harvest');
  });

  it('drops the phase when the step finishes, so a done step is not still generating', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('plan'));
    applyWhiphandEvent(spawn('plan', 'harvest'));
    applyWhiphandEvent({
      jobId: 'j1', runId: 'r1', ts: '2026-09-06T10:00:02.000Z',
      event: { type: 'step:done' as const, stepId: 'plan', exitCode: 0 },
    });

    expect(useAppStore.getState().jobs['j1'].steps['plan'].phase).toBeUndefined();
  });

  it('starts a re-run clean rather than inheriting the last attempt\'s phase', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('plan', 1));
    applyWhiphandEvent(spawn('plan', 'harvest'));
    applyWhiphandEvent(start('plan', 2));

    expect(useAppStore.getState().jobs['j1'].steps['plan#2'].phase).toBeUndefined();
  });

  it('starts the feed over for each step, so it only shows the step running now', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('execute'));
    applyWhiphandEvent(progress('execute', { kind: 'tool', tool: 'Edit', target: 'runner.ts' }));
    applyWhiphandEvent(start('review'));

    expect(useAppStore.getState().jobs['j1'].activityTail).toEqual([]);
  });

  it('latches hasNarrated so the per-step reset cannot un-narrate the run', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('execute'));
    expect(useAppStore.getState().jobs['j1'].hasNarrated).toBe(false);

    applyWhiphandEvent(progress('execute', { kind: 'text', text: 'Reading the runner' }));
    expect(useAppStore.getState().jobs['j1'].hasNarrated).toBe(true);

    // The feed empties, but the run has still spoken — the Terminal tab must
    // not fall back to Logs in the gap before the next step's first line.
    applyWhiphandEvent(start('review'));
    expect(useAppStore.getState().jobs['j1'].hasNarrated).toBe(true);
  });

  it('does not narrate on counters alone, which never reach the feed', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent(start('execute'));
    applyWhiphandEvent(progress('execute', { kind: 'usage', turns: 3 }));

    expect(useAppStore.getState().jobs['j1'].hasNarrated).toBe(false);
  });
});

describe('resumed runs', () => {
  it('picks up the run id from a resume, which has no run:start', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j-res', event: { type: 'run:resume', runId: 'r-res', workflow: 'cycle' }, ts: 't0',
    });

    expect(useAppStore.getState().jobs['j-res'].runId).toBe('r-res');
  });

  it('shows a skipped step as done rather than leaving it blank', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({ jobId: 'j-skip', event: { type: 'step:skipped', stepId: 'plan' }, ts: 't1' });

    // It did finish — in an earlier attempt. A pending pill would misreport it.
    expect(useAppStore.getState().jobs['j-skip'].steps['plan'].status).toBe('done');
  });

  it('keys a skipped loop-body step by its iteration', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j-skip2',
      event: { type: 'step:skipped', stepId: 'edit', loopId: 'fix', iteration: 2 },
      ts: 't1',
    });

    const job = useAppStore.getState().jobs['j-skip2'];
    expect(job.steps['edit#2'].status).toBe('done');
    expect(job.steps['edit#2'].loopId).toBe('fix');
  });
});

describe('degradations', () => {
  beforeEach(() => resetStore());

  it('folds run:degraded into the job, stamped with the event time', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j-deg', event: { type: 'run:degraded', capability: 'git-guard', reason: 'not a git repository' }, ts: 't1',
    });
    applyWhiphandEvent({
      jobId: 'j-deg', event: { type: 'run:degraded', capability: 'diff', reason: 'git unavailable', stepId: 'build' }, ts: 't2',
    });

    expect(useAppStore.getState().jobs['j-deg'].degradations).toEqual([
      { capability: 'git-guard', reason: 'not a git repository', at: 't1' },
      { capability: 'diff', reason: 'git unavailable', stepId: 'build', at: 't2' },
    ]);
  });

  it('de-duplicates on (capability, stepId), as the journal does', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    for (const [ts, reason] of [['t1', 'first'], ['t2', 'second']] as const) {
      applyWhiphandEvent({
        jobId: 'j-dup', event: { type: 'run:degraded', capability: 'diff', reason, stepId: 'loop-body' }, ts,
      });
    }
    applyWhiphandEvent({
      jobId: 'j-dup', event: { type: 'run:degraded', capability: 'diff', reason: 'other step', stepId: 'other' }, ts: 't3',
    });

    const degradations = useAppStore.getState().jobs['j-dup'].degradations ?? [];
    expect(degradations.map(d => [d.stepId, d.reason, d.at])).toEqual([
      ['loop-body', 'first', 't1'],
      ['other', 'other step', 't3'],
    ]);
  });

  it('leaves a job that never degraded without a list', () => {
    useAppStore.getState().applyWhiphandEvent({
      jobId: 'j-ok', event: { type: 'run:resume', runId: 'r', workflow: 'w' }, ts: 't0',
    });
    expect(useAppStore.getState().jobs['j-ok'].degradations).toBeUndefined();
  });
});

describe('a client attaching mid-step (F1/F2)', () => {
  beforeEach(() => resetStore());

  it('marks a wholly-guessed row inferred, so a merge downstream knows its status is not authoritative', () => {
    // No step:start ever seen for 'execute' — this client connected mid-step
    // and has no record of this stepId at all. The row it has to invent gets
    // the usual 'pending' default, but flagged as a guess: mergeSteps in
    // RunDetailPage.tsx is what actually keeps the disk's 'running' status
    // instead of this default (see RunDetailPage.test.tsx for that half).
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j1',
      event: { type: 'step:progress', stepId: 'execute', progress: { kind: 'usage', turns: 1 } },
      ts: 't1',
    });

    const step = useAppStore.getState().jobs.j1.steps.execute;
    expect(step.status).toBe('pending');
    expect(step.inferred).toBe(true);
  });

  it('routes a guessed event to the latest known execution of that id, not a fresh iteration-1 row', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    useAppStore.setState(state => ({
      jobs: {
        ...state.jobs,
        j1: {
          ...baseJob('j1'),
          stepOrder: ['fix', 'execute', 'execute#2'],
          steps: {
            fix: { id: 'fix', key: 'fix', kind: 'loop', status: 'running', iterations: 2 },
            execute: { id: 'execute', key: 'execute', status: 'done', loopId: 'fix', iteration: 1 },
            'execute#2': {
              id: 'execute', key: 'execute#2', status: 'running', loopId: 'fix', iteration: 2, startedAt: 't0',
            },
          },
          // No currentExecution mapping: this client never saw iteration 2's step:start.
        },
      },
    }));

    applyWhiphandEvent({
      jobId: 'j1',
      event: { type: 'step:progress', stepId: 'execute', progress: { kind: 'usage', turns: 1 } },
      ts: 't1',
    });

    const job = useAppStore.getState().jobs.j1;
    // Iteration 1's row is untouched...
    expect(job.steps.execute.status).toBe('done');
    expect(job.steps.execute.progress).toBeUndefined();
    // ...and the update landed on the currently-running iteration instead.
    expect(job.steps['execute#2'].progress).toEqual({ turns: 1 });
    expect(job.steps['execute#2'].status).toBe('running');
  });

  it('an authoritative step:done clears a previously-inferred row\'s guessed flag', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j1',
      event: { type: 'step:progress', stepId: 'execute', progress: { kind: 'usage', turns: 1 } },
      ts: 't0',
    });
    expect(useAppStore.getState().jobs.j1.steps.execute.inferred).toBe(true);

    applyWhiphandEvent({ jobId: 'j1', event: { type: 'step:done', stepId: 'execute', exitCode: 0 }, ts: 't1' });

    expect(useAppStore.getState().jobs.j1.steps.execute.inferred).toBeUndefined();
    expect(useAppStore.getState().jobs.j1.steps.execute.status).toBe('done');
  });

  it('a loop:iteration with no loop:start seen creates an inferred loop row rather than crashing', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    applyWhiphandEvent({
      jobId: 'j1',
      event: { type: 'loop:iteration', loopId: 'fix', iteration: 2, maxIterations: 3 },
      ts: 't0',
    });

    const loop = useAppStore.getState().jobs.j1.steps.fix;
    expect(loop.inferred).toBe(true);
    expect(loop.iterations).toBe(2);
  });
});

describe('loop iteration budget', () => {
  it('remembers how many iterations a loop is allowed, not just how many it has run', () => {
    const { applyWhiphandEvent } = useAppStore.getState();
    const jobId = 'j-budget';
    applyWhiphandEvent({ jobId, event: { type: 'loop:start', loopId: 'fix', maxIterations: 3 }, ts: 't0' });
    applyWhiphandEvent({
      jobId, event: { type: 'loop:iteration', loopId: 'fix', iteration: 2, maxIterations: 3 }, ts: 't1',
    });

    // 'iteration 2' alone does not say whether the loop is nearly out of rope.
    const loop = useAppStore.getState().jobs[jobId].steps['fix'];
    expect(loop.maxIterations).toBe(3);
    expect(loop.iterations).toBe(2);
  });
});

// ---------------------------------------------------------------------------
// Stages
// ---------------------------------------------------------------------------

describe('stages executions', () => {
  beforeEach(() => resetStore());

  const jobId = 'j-stages';
  const apply = (event: WhiphandEvent, ts = 't0'): void =>
    useAppStore.getState().applyWhiphandEvent({ jobId, runId: 'r-stages', event, ts });

  /** One pass of the body — a `cycle` loop holding `execute`, then an `accept` gate — as the runner emits it. */
  function runStage(index: number, stageId: string, title: string): void {
    const frame = [{ id: 'build', iteration: 1, stage: stageId }];
    apply({ type: 'stages:item', id: 'build', index, total: 2, stageId, title, attempt: 1, maxAttempts: 3 });
    apply({
      type: 'loop:start', loopId: 'cycle', maxIterations: 3,
      parentLoopId: 'build', parentIteration: 1, parentStage: stageId,
    });
    apply({
      type: 'loop:iteration', loopId: 'cycle', iteration: 1, maxIterations: 3,
      parentLoopId: 'build', parentIteration: 1, parentStage: stageId,
    });
    apply({ type: 'step:start', stepId: 'execute', kind: 'agent', loopId: 'cycle', iteration: 1, outerLoops: frame });
    apply({ type: 'step:done', stepId: 'execute', exitCode: 0 });
    apply({
      type: 'loop:done', loopId: 'cycle', iterations: 1, passed: true,
      parentLoopId: 'build', parentIteration: 1, parentStage: stageId,
    });
    apply({ type: 'step:start', stepId: 'accept', kind: 'approval', loopId: 'build', iteration: 1, stage: stageId });
    apply({ type: 'step:done', stepId: 'accept', exitCode: 0 });
    apply({ type: 'stages:accepted', id: 'build', stageId });
  }

  it('gives each stage its own rows, including a loop inside the stage', () => {
    apply({ type: 'stages:start', id: 'build', total: 2 });
    runStage(1, '01-a', 'Schema');
    runStage(2, '02-b', 'Add API routes');

    const job = useAppStore.getState().jobs[jobId];
    expect(job.stepOrder).toEqual([
      'build',
      'cycle@01-a#1', 'build@01-a#1/execute#1', 'accept@01-a#1',
      'cycle@02-b#1', 'build@02-b#1/execute#1', 'accept@02-b#1',
    ]);
    // Two stages' cycle rows are two rows: stage 2's loop:done must not have
    // landed on stage 1's already-finished loop.
    expect(job.steps['cycle@01-a#1']).toMatchObject({ kind: 'loop', stage: '01-a', loopId: 'build', status: 'done' });
    expect(job.steps['cycle@02-b#1']).toMatchObject({ kind: 'loop', stage: '02-b', loopId: 'build', status: 'done' });
    expect(job.steps['accept@02-b#1']).toMatchObject({ stage: '02-b', loopId: 'build', iteration: 1 });
  });

  it('folds the stages events onto the stages step\'s own row', () => {
    apply({ type: 'stages:start', id: 'build', total: 2 }, 't0');
    runStage(1, '01-a', 'Schema');
    apply({
      type: 'stages:item', id: 'build', index: 2, total: 2, stageId: '02-b', title: 'Add API routes', attempt: 3, maxAttempts: 3,
    });
    apply({ type: 'stages:exhausted', id: 'build', stageId: '02-b', attempts: 3 });

    let row = useAppStore.getState().jobs[jobId].steps.build;
    expect(row).toMatchObject({
      kind: 'stages', status: 'running', startedAt: 't0', total: 2, attempt: 3, maxAttempts: 3,
      currentStage: { id: '02-b', title: 'Add API routes', index: 2 },
      completedStages: ['01-a'], exhausted: true,
      // The same shape core's journal persists, so live and reloaded rows agree.
      startedStages: {
        '01-a': { title: 'Schema', index: 1, maxAttempts: 3 },
        '02-b': { title: 'Add API routes', index: 2, maxAttempts: 3 },
      },
    });

    apply({ type: 'stages:accepted', id: 'build', stageId: '02-b' });
    apply({ type: 'stages:done', id: 'build', completed: 2 }, 't9');
    row = useAppStore.getState().jobs[jobId].steps.build;
    expect(row).toMatchObject({ status: 'done', completed: 2, endedAt: 't9', completedStages: ['01-a', '02-b'] });
    expect(row.exhausted).toBeUndefined();
  });

  it('records a stage replan and keeps a loop\'s earlier rounds', () => {
    apply({ type: 'loop:start', loopId: 'plan', maxIterations: 3 });
    apply({ type: 'loop:iteration', loopId: 'plan', iteration: 1, maxIterations: 3 });
    apply({ type: 'loop:done', loopId: 'plan', iterations: 1, passed: true });
    apply({ type: 'stages:start', id: 'build', total: 2 });
    apply({ type: 'stages:item', id: 'build', index: 1, total: 2, stageId: '01-a', title: 'Schema', attempt: 1 });
    apply({ type: 'stages:replan', id: 'build', stageId: '01-a', gate: 'review', target: 'plan' });

    let steps = useAppStore.getState().jobs[jobId].steps;
    expect(steps.build.replans).toEqual([{ stageId: '01-a', gate: 'review', target: 'plan' }]);
    expect(steps.build.currentStage).toBeUndefined();

    apply({ type: 'loop:start', loopId: 'plan', maxIterations: 3 });
    expect(useAppStore.getState().jobs[jobId].steps.plan.iterations).toBe(1);
    apply({ type: 'loop:iteration', loopId: 'plan', iteration: 2, maxIterations: 3 });
    apply({ type: 'loop:done', loopId: 'plan', iterations: 2, passed: true });
    steps = useAppStore.getState().jobs[jobId].steps;
    expect(steps.plan).toMatchObject({ iterations: 2, status: 'done' });
  });

  it('carries the stage on a step reused from an earlier attempt', () => {
    apply({ type: 'step:skipped', stepId: 'accept', loopId: 'build', iteration: 1, stage: '01-a' });
    expect(useAppStore.getState().jobs[jobId].steps['accept@01-a#1']).toMatchObject({ stage: '01-a', status: 'done' });
  });

  it('tracks where a live run is among its stages, and forgets it once the stages step is done', () => {
    apply({ type: 'stages:start', id: 'build', total: 7 });
    apply({ type: 'stages:item', id: 'build', index: 3, total: 7, stageId: '03-c', title: 'Add API routes', attempt: 1 });
    expect(useAppStore.getState().jobs[jobId].stageProgress).toEqual({
      stagesId: 'build', index: 3, total: 7, title: 'Add API routes', attempt: 1,
    });
    expect(liveStageProgress(useAppStore.getState().jobs).get('r-stages')).toEqual({ index: 3, total: 7 });

    apply({ type: 'stages:done', id: 'build', completed: 7 });
    expect(useAppStore.getState().jobs[jobId].stageProgress).toBeUndefined();
    expect(liveStageProgress(useAppStore.getState().jobs).has('r-stages')).toBe(false);
  });

  it('reports no live stage progress for a finished job or another workspace\'s', () => {
    useAppStore.setState({
      jobs: {
        live: { ...baseJob('live'), runId: 'r1', workdir: '/ws', stageProgress: { stagesId: 'b', index: 1, total: 2, title: 't', attempt: 1 } },
        done: { ...baseJob('done'), runId: 'r2', workdir: '/ws', finished: true, stageProgress: { stagesId: 'b', index: 1, total: 2, title: 't', attempt: 1 } },
        other: { ...baseJob('other'), runId: 'r3', workdir: '/elsewhere', stageProgress: { stagesId: 'b', index: 1, total: 2, title: 't', attempt: 1 } },
      },
    });
    expect([...liveStageProgress(useAppStore.getState().jobs, { path: '/ws' }).keys()]).toEqual(['r1']);
  });
});

describe('the same folder opened two ways is one workspace', () => {
  it('patches the visible run list for a runStateChanged whose workdir differs only by case and separators (Windows)', () => {
    const runs = [{ runId: 'r1', runDir: 'C:\\Proj\\.whiphand\\runs\\r1', status: 'running' }];
    useAppStore.setState({ workspacePath: 'C:\\Proj', runs });

    // The agent reports `c:/proj`: one workspace, however it was spelled.
    useAppStore.getState().applyRunStateChanged({
      jobId: 'j1', workdir: 'c:/proj', runId: 'r1', status: 'succeeded',
    } as never);
    expect(useAppStore.getState().runs[0].status).toBe('succeeded');
  });

  it('still ignores a notification for a genuinely different workspace', () => {
    const runs = [{ runId: 'r1', runDir: '/ws/a/.whiphand/runs/r1', status: 'running' }];
    useAppStore.setState({ workspacePath: '/ws/a', runs });
    useAppStore.getState().applyRunStateChanged({ jobId: 'j1', workdir: '/ws/b', runId: 'r1', status: 'succeeded' } as never);
    // Another folder on every host (case alone would not do: a Windows host folds it).
    expect(useAppStore.getState().runs[0].status).toBe('running');
  });
});

describe('workspace identity keys', () => {
  beforeEach(() => resetStore());

  // One directory under two names only the agent can tell are the same: 8.3 short name and long form.
  const SHORT = 'C:\\PROGRA~1\\Proj';
  const LONG = 'C:\\Program Files\\Proj';
  const KEY = 'c:/program files/proj';

  it('keeps the open workspace\'s key alongside its path, and refreshes it without clearing the page', () => {
    const runs = [{ runId: 'r1', runDir: `${LONG}\\.whiphand\\runs\\r1`, status: 'running' }];
    useAppStore.getState().setWorkspacePath(LONG, KEY);
    expect(useAppStore.getState().workspaceIdentityKey).toBe(KEY);

    useAppStore.setState({ runs });
    useAppStore.getState().setWorkspacePath(LONG, 'c:/renamed');
    expect(useAppStore.getState().workspaceIdentityKey).toBe('c:/renamed');
    expect(useAppStore.getState().runs).toBe(runs);

    useAppStore.getState().setWorkspacePath('/other');
    expect(useAppStore.getState().workspaceIdentityKey).toBeNull();
  });

  it('recognises a job from an aliased workdir as this workspace, by key', () => {
    const workspace = { path: LONG, identityKey: KEY };
    expect(jobInWorkspace({ workdir: SHORT, identityKey: KEY }, workspace)).toBe(true);
    expect(jobInWorkspace({ workdir: SHORT, identityKey: 'c:/somewhere/else' }, workspace)).toBe(false);
  });

  it('falls back to comparing paths when either side has no key, and an untagged job belongs nowhere', () => {
    expect(jobInWorkspace({ workdir: 'c:/program files/proj' }, { path: LONG, identityKey: KEY })).toBe(true);
    expect(jobInWorkspace({ workdir: SHORT, identityKey: KEY }, { path: LONG })).toBe(false);
    expect(jobInWorkspace({ workdir: LONG }, { path: LONG })).toBe(true);
    expect(jobInWorkspace({}, { path: LONG, identityKey: KEY })).toBe(false);
  });

  it('adopts the key carried on a notification, and on the tag at startRun', () => {
    useAppStore.getState().noteJobWorkspace('j1', SHORT, KEY);
    expect(useAppStore.getState().jobs.j1).toMatchObject({ workdir: SHORT, identityKey: KEY });

    useAppStore.getState().applyWhiphandEvent({
      jobId: 'j2', workdir: SHORT, identityKey: KEY, ts: '2026-01-01T00:00:00Z',
      event: { type: 'run:start', runId: 'r1', workflow: 'demo' },
    });
    expect(useAppStore.getState().jobs.j2.identityKey).toBe(KEY);
  });

  it('fills in a key a job was tagged without, keeping its own spelling', () => {
    useAppStore.getState().noteJobWorkspace('j1', SHORT);
    useAppStore.getState().noteJobWorkspace('j1', SHORT, KEY);
    expect(useAppStore.getState().jobs.j1).toMatchObject({ workdir: SHORT, identityKey: KEY });
  });

  it('patches the visible run list for a runStateChanged from another spelling of this workspace', () => {
    const runs = [{ runId: 'r1', runDir: `${LONG}\\.whiphand\\runs\\r1`, status: 'running' }];
    useAppStore.setState({ workspacePath: LONG, workspaceIdentityKey: KEY, runs });

    useAppStore.getState().applyRunStateChanged({
      jobId: 'j1', workdir: SHORT, identityKey: KEY, runId: 'r1', status: 'succeeded',
    });
    expect(useAppStore.getState().runs[0].status).toBe('succeeded');
  });

  it('does not patch it for a different directory, even one whose spelling matches', () => {
    const runs = [{ runId: 'r1', runDir: `${LONG}\\.whiphand\\runs\\r1`, status: 'running' }];
    useAppStore.setState({ workspacePath: LONG, workspaceIdentityKey: KEY, runs });

    useAppStore.getState().applyRunStateChanged({
      jobId: 'j1', workdir: LONG, identityKey: 'c:/moved', runId: 'r1', status: 'failed',
    });
    expect(useAppStore.getState().runs[0].status).toBe('running');
  });

  it('filters waiting runs and stage progress by workspace identity', () => {
    const stage = { stagesId: 'b', index: 1, total: 2, title: 't', attempt: 1 };
    const jobs = {
      alias: {
        ...baseJob('alias'), runId: 'r1', workdir: SHORT, identityKey: KEY, stageProgress: stage,
        awaiting: { stepId: 's', reason: 'permission' as const },
      },
      other: {
        ...baseJob('other'), runId: 'r2', workdir: '/elsewhere', identityKey: '/elsewhere', stageProgress: stage,
        awaiting: { stepId: 's', reason: 'permission' as const },
      },
    };
    const here = { path: LONG, identityKey: KEY };
    expect(waitingRunIds(jobs, here)).toEqual(new Set(['r1']));
    expect([...liveStageProgress(jobs, here).keys()]).toEqual(['r1']);
    // No key on this side (an agent that predates them): only the path can be compared.
    expect(waitingRunIds(jobs, { path: LONG })).toEqual(new Set());
  });

  it('finds remembered inputs by identity, however the workspace was spelled when they were recorded', () => {
    useAppStore.getState().setAppState({
      ...EMPTY_APP_STATE,
      workspaces: { [SHORT]: { identityKey: KEY, lastWorkflow: 'feature', lastInputs: { feature: { ticket: 'T-1' } } } },
    });
    expect(findWorkspaceMemory(useAppStore.getState().appState, { path: LONG, identityKey: KEY })?.lastWorkflow).toBe('feature');
    expect(findWorkspaceMemory(useAppStore.getState().appState, { path: LONG })).toBeUndefined();

    useAppStore.getState().rememberInputsLocal(LONG, 'review', { pr: '42' }, KEY);
    const { workspaces } = useAppStore.getState().appState!;
    expect(Object.keys(workspaces)).toEqual([SHORT]);
    expect(workspaces[SHORT].lastInputs).toEqual({ feature: { ticket: 'T-1' }, review: { pr: '42' } });
  });

  it('seeds a job from a listJobs summary with its workspace and key', () => {
    useAppStore.getState().applyJobSummaries([{
      jobId: 'j1', workdir: SHORT, identityKey: KEY, status: 'running', pty: null,
    }]);
    expect(useAppStore.getState().jobs.j1).toMatchObject({ workdir: SHORT, identityKey: KEY });
  });
});

describe('run drafts', () => {
  beforeEach(() => resetStore());

  const entry = {
    name: 'ship', source: 'project' as const, path: '/ws/ship.yaml',
    workflow: { name: 'ship', inputs: { ticket: { required: true } }, steps: [] },
  };

  it('creates a blank draft when the workflow list is not loaded', () => {
    const id = useAppStore.getState().createDraft({ workdir: '/ws', identityKey: 'k' });
    expect(useAppStore.getState().drafts[id]).toMatchObject({
      id, workdir: '/ws', identityKey: 'k', workflowRef: null, values: {}, name: '', dryRun: false,
      autoApprove: false, worktreeChoice: null, maxIterationsRaw: '', attachments: [],
    });
  });

  it('preselects the remembered workflow when the list is loaded', () => {
    useAppStore.setState({
      workflows: [entry] as never,
      appState: { ...EMPTY_APP_STATE, workspaces: { '/ws': { lastWorkflow: 'ship', lastInputs: {} } } },
    });
    const id = useAppStore.getState().createDraft({ workdir: '/ws' });
    expect(useAppStore.getState().drafts[id].workflowRef).toBe('ship');
  });

  it('gives each draft its own id, and updates one without touching another', () => {
    const { createDraft, updateDraft } = useAppStore.getState();
    const a = createDraft({ workdir: '/ws' });
    const b = createDraft({ workdir: '/ws' });
    expect(a).not.toBe(b);
    updateDraft(a, { name: 'first', dryRun: true });
    updateDraft(b, draft => ({ name: `${draft.name}second` }));
    const { drafts } = useAppStore.getState();
    expect(drafts[a]).toMatchObject({ name: 'first', dryRun: true });
    expect(drafts[b].name).toBe('second');
    expect(drafts[a].updatedAt).toBeGreaterThanOrEqual(drafts[a].createdAt);
  });

  it('ignores an update to a draft that is gone', () => {
    useAppStore.getState().updateDraft('nope', { name: 'x' });
    expect(useAppStore.getState().drafts).toEqual({});
  });

  it('selects a draft by id', () => {
    const id = useAppStore.getState().createDraft({ workdir: '/ws' });
    expect(selectDraft(id)(useAppStore.getState())).toBe(useAppStore.getState().drafts[id]);
    expect(selectDraft('nope')(useAppStore.getState())).toBeUndefined();
  });

  it('deleting a draft revokes its pasted thumbnails, and only its own', () => {
    const revoked: string[] = [];
    const original = URL.revokeObjectURL;
    URL.revokeObjectURL = (url: string) => { revoked.push(url); };
    try {
      const { createDraft, updateDraft, deleteDraft } = useAppStore.getState();
      const a = createDraft({ workdir: '/ws' });
      const b = createDraft({ workdir: '/ws' });
      updateDraft(a, {
        attachments: [
          { key: 0, path: '/f' },
          { key: 1, path: '/stash/a/pasted-1.png', pasted: true },
        ],
      });
      updateDraft(b, { attachments: [{ key: 0, path: '/stash/b/pasted-1.png', pasted: true }] });
      rememberThumbnail('/stash/a/pasted-1.png', 'blob:a');
      rememberThumbnail('/stash/b/pasted-1.png', 'blob:b');
      expect(revoked).toEqual([]);
      deleteDraft(a);
      expect(revoked).toEqual(['blob:a']);
      expect(Object.keys(useAppStore.getState().drafts)).toEqual([b]);
      deleteDraft(a); // already gone: nothing more to release
      expect(revoked).toEqual(['blob:a']);
    } finally {
      URL.revokeObjectURL = original;
    }
  });
});

describe('draft tabs', () => {
  beforeEach(() => resetStore());

  it('opens a tab per draft, each active in turn, so three clicks give three tabs', () => {
    const { createDraft, openDraftTab } = useAppStore.getState();
    const ids = [createDraft({ workdir: '/ws' }), createDraft({ workdir: '/ws' }), createDraft({ workdir: '/ws' })];
    for (const id of ids) openDraftTab(id);
    const { tabs, activeTabKey } = useAppStore.getState();
    expect(tabs.map(tab => tab.kind)).toEqual(['draft', 'draft', 'draft']);
    expect(new Set(tabs.map(tab => tab.key)).size).toBe(3);
    expect(activeTabKey).toBe(ids[2]);
  });

  it('creates a draft and activates its tab without crypto.randomUUID (no secure context)', () => {
    const real = globalThis.crypto;
    vi.stubGlobal('crypto', { getRandomValues: real.getRandomValues.bind(real), randomUUID: undefined });
    try {
      const { createDraft, openDraftTab } = useAppStore.getState();
      const id = createDraft({ workdir: '/ws' });
      openDraftTab(id);
      const state = useAppStore.getState();
      expect(state.drafts[id]).toBeDefined();
      expect(state.activeTabKey).toBe(id);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('converting a draft swaps its tab for a pinned run tab in place and deletes the draft', () => {
    const { createDraft, openDraftTab, openRunTab, convertDraftTab } = useAppStore.getState();
    openRunTab({ workdir: '/ws', runId: 'r1' }, { pin: true });
    const id = createDraft({ workdir: '/ws' });
    openDraftTab(id);
    openRunTab({ workdir: '/ws', runId: 'r2' }, { pin: true });
    useAppStore.getState().activateTab(id);
    convertDraftTab(id, { workdir: '/ws', jobId: 'j1' });
    const state = useAppStore.getState();
    expect(state.tabs).toMatchObject([{ key: 'r1' }, { kind: 'run', key: 'j1', jobId: 'j1', preview: false }, { key: 'r2' }]);
    expect(state.activeTabKey).toBe('j1');
    expect(state.drafts[id]).toBeUndefined();
  });

  it('does not pull the person back when a draft they left is converted', () => {
    const { createDraft, openDraftTab, convertDraftTab } = useAppStore.getState();
    const a = createDraft({ workdir: '/ws' });
    const b = createDraft({ workdir: '/ws' });
    openDraftTab(a);
    openDraftTab(b);
    convertDraftTab(a, { workdir: '/ws', jobId: 'ja' });
    expect(useAppStore.getState().activeTabKey).toBe(b);
    convertDraftTab(b, { workdir: '/ws', jobId: 'jb' });
    expect(useAppStore.getState().tabs.map(tab => tab.key)).toEqual(['ja', 'jb']);
    expect(useAppStore.getState().activeTabKey).toBe('jb');
  });

  it('never lets the preview tab replace a draft tab', () => {
    const { createDraft, openDraftTab, openRunTab } = useAppStore.getState();
    const id = createDraft({ workdir: '/ws' });
    openDraftTab(id);
    openRunTab({ workdir: '/ws', runId: 'r1' }, { pin: false });
    openRunTab({ workdir: '/ws', runId: 'r2' }, { pin: false });
    expect(useAppStore.getState().tabs.map(tab => tab.key)).toEqual([id, 'r2']);
  });

  it('discarding closes the tab, deletes the draft and hands focus to a neighbour', () => {
    const { createDraft, openDraftTab, discardDraft } = useAppStore.getState();
    const a = createDraft({ workdir: '/ws' });
    const b = createDraft({ workdir: '/ws' });
    openDraftTab(a);
    openDraftTab(b);
    discardDraft(b);
    const state = useAppStore.getState();
    expect(state.tabs.map(tab => tab.key)).toEqual([a]);
    expect(state.activeTabKey).toBe(a);
    expect(Object.keys(state.drafts)).toEqual([a]);
  });

  it('keeps a run-again the list was not loaded for, on the draft', () => {
    const id = useAppStore.getState().createDraft({ workdir: '/ws', runAgain: { workflow: 'ship', inputs: { ticket: 'T' } } });
    expect(useAppStore.getState().drafts[id]!.runAgain).toEqual({ workflow: 'ship', inputs: { ticket: 'T' } });
  });

  describe('draftHasContent', () => {
    const draft = () => {
      const id = useAppStore.getState().createDraft({ workdir: '/ws' });
      return useAppStore.getState().drafts[id]!;
    };

    it('is false for an untouched draft', () => {
      expect(draftHasContent(draft())).toBe(false);
    });

    it('is true for a typed name, an attachment, or an input that differs from the baseline', () => {
      expect(draftHasContent({ ...draft(), name: 'x' })).toBe(true);
      expect(draftHasContent({ ...draft(), attachments: [{ key: 0, path: '/f' }] })).toBe(true);
      expect(draftHasContent({ ...draft(), baselineValues: { a: '1' }, values: { a: '2' } })).toBe(true);
    });

    it('is false when the inputs are exactly what the form filled in', () => {
      expect(draftHasContent({ ...draft(), baselineValues: { a: '1' }, values: { a: '1' } })).toBe(false);
      expect(draftHasContent({ ...draft(), name: '  ' })).toBe(false);
    });
  });
});

describe('run tabs', () => {
  beforeEach(() => resetStore());

  it('opens, pins and closes through the actions', () => {
    const { openRunTab, pinTab, closeTab } = useAppStore.getState();
    openRunTab({ workdir: '/ws/a', runId: 'r1' }, { pin: false });
    expect(useAppStore.getState().tabs).toMatchObject([{ key: 'r1', preview: true }]);
    pinTab('r1');
    expect(isPreview(useAppStore.getState().tabs[0]!)).toBe(false);
    closeTab('r1');
    expect(useAppStore.getState()).toMatchObject({ tabs: [], activeTabKey: null });
  });

  it('finds a job-only tab by runId once its job has learned one', () => {
    const { openRunTab } = useAppStore.getState();
    openRunTab({ workdir: '/ws/a', jobId: 'j1' }, { pin: true });
    useAppStore.setState({ jobs: { j1: { ...baseJob('j1'), runId: 'r1' } } });
    openRunTab({ workdir: '/ws/a', runId: 'r1' }, { pin: false });
    expect(useAppStore.getState().tabs).toHaveLength(1);
    expect(useAppStore.getState().activeTabKey).toBe('r1');
  });

  it('shows the Runs tab on a real workspace change and keeps every tab', () => {
    const { openRunTab, setWorkspacePath } = useAppStore.getState();
    setWorkspacePath('/ws/a');
    openRunTab({ workdir: '/ws/b', runId: 'r1' }, { pin: true });
    setWorkspacePath('/ws/b');
    expect(useAppStore.getState().activeTabKey).toBeNull();
    expect(useAppStore.getState().tabs).toHaveLength(1);
  });

  it('keeps the active tab when the same workspace is re-adopted', () => {
    const { openRunTab, setWorkspacePath } = useAppStore.getState();
    setWorkspacePath('/ws/a');
    openRunTab({ workdir: '/ws/a', runId: 'r1' }, { pin: true });
    setWorkspacePath('/ws/a');
    expect(useAppStore.getState().activeTabKey).toBe('r1');
  });
});

describe('agentWindowsPty', () => {
  it('starts undefined, takes a ConPTY report and clears again', () => {
    useAppStore.setState({ agentWindowsPty: undefined });
    expect(useAppStore.getState().agentWindowsPty).toBeUndefined();
    useAppStore.getState().setAgentWindowsPty({ backend: 'conpty', buildNumber: 26100 });
    expect(useAppStore.getState().agentWindowsPty).toEqual({ backend: 'conpty', buildNumber: 26100 });
    useAppStore.getState().setAgentWindowsPty(undefined);
    expect(useAppStore.getState().agentWindowsPty).toBeUndefined();
  });
});

describe('command step feed', () => {
  beforeEach(() => useAppStore.setState({ jobs: {} }));

  const envelope = (event: object, ts: string, seq: number) => (
    { jobId: 'j1', runId: 'r1', ts, seq, event: event as never }
  );
  const start = (stepId: string, kind: 'agent' | 'command', ts = 't1', seq = 1) => envelope(
    kind === 'agent' ? { type: 'step:start', stepId, kind, runner: 'claude', mode: 'headless' }
      : { type: 'step:start', stepId, kind }, ts, seq);
  const spawn = (stepId: string, command: string, seq = 2) => envelope({
    type: 'step:spawn', stepId, phase: 'main',
    spec: { argv: ['/bin/sh', '-c', command], cwd: '/ws', env: {}, interactive: false },
  }, `t${seq}`, seq);
  const log = (stepId: string, line: string, stream: 'stdout' | 'stderr' = 'stdout', seq = 3) => (
    envelope({ type: 'step:log', stepId, stream, line }, `t${seq}`, seq)
  );
  const job = () => useAppStore.getState().jobs['j1'];
  const texts = () => job().activityTail.map(entry => entry.text);
  const apply = (...events: ReturnType<typeof envelope>[]) => {
    for (const event of events) useAppStore.getState().applyWhiphandEvent(event);
  };
  const batch = (...events: ReturnType<typeof envelope>[]) => {
    useAppStore.getState().applyHighRateBatch(events.map(params => ({ method: 'whiphandEvent' as const, params })));
  };

  const run = [
    start('tests', 'command'), spawn('tests', 'npm test'),
    log('tests', '  indented', 'stdout', 3), log('tests', 'boom', 'stderr', 4),
  ];

  it('feeds the command and its output, the same through the reducer and the batch', () => {
    apply(...run);
    const reduced = job().activityTail;
    useAppStore.setState({ jobs: {} });
    batch(...run);

    expect(reduced).toEqual([
      { stepId: 'tests', text: '$ npm test', command: true },
      { stepId: 'tests', text: '  indented', stream: 'stdout', command: true },
      { stepId: 'tests', text: 'boom', stream: 'stderr', command: true },
    ]);
    expect(job().activityTail).toEqual(reduced);
    expect(job().hasNarrated).toBe(true);
  });

  it('leaves an agent step\'s output out of the feed', () => {
    apply(start('impl', 'agent'), log('impl', 'from the reducer'));
    batch(log('impl', 'from the batch'));

    expect(job().activityTail).toEqual([]);
    expect(job().logRows).toHaveLength(2);
  });

  it('keeps the output after step:done and clears it at the next step:start', () => {
    apply(...run, envelope({ type: 'step:done', stepId: 'tests', exitCode: 0 }, 't5', 5));
    expect(texts()).toEqual(['$ npm test', '  indented', 'boom']);

    apply(start('next', 'command', 't6', 6));
    expect(texts()).toEqual([]);
  });

  it('never holds more than 2000 lines', () => {
    apply(start('tests', 'command'), spawn('tests', 'yes'));
    batch(...Array.from({ length: 2100 }, (_, i) => log('tests', `line ${i}`, 'stdout', i + 3)));

    expect(job().activityTail).toHaveLength(2000);
    expect(texts().at(-1)).toBe('line 2099');
  });

  it('keeps the output through a replay of the same step, without duplicates', () => {
    apply(...run);
    // A replay holds no step:log.
    useAppStore.getState().applyEventReplay('j1', [start('tests', 'command'), spawn('tests', 'npm test')]);
    useAppStore.getState().applyEventReplay('j1', [start('tests', 'command'), spawn('tests', 'npm test')]);

    expect(texts()).toEqual(['$ npm test', '  indented', 'boom']);
  });

  it('takes the command line from the replay when this client missed the spawn', () => {
    apply(start('tests', 'command'));
    useAppStore.getState().applyEventReplay('j1', [start('tests', 'command'), spawn('tests', 'npm test')]);

    expect(texts()).toEqual(['$ npm test']);
  });

  it('drops the old output when the replay has moved on to a later step', () => {
    apply(...run);
    useAppStore.getState().applyEventReplay('j1', [
      start('tests', 'command'), spawn('tests', 'npm test'),
      envelope({ type: 'step:done', stepId: 'tests', exitCode: 0 }, 't5', 5),
      start('lint', 'command', 't6', 6), spawn('lint', 'npm run lint', 7),
    ]);

    expect(texts()).toEqual(['$ npm run lint']);
  });
});

