import {
  Popover,
  PopoverSurface,
  PopoverTrigger,
  Text,
} from '@fluentui/react-components';
import type { StepState } from '../../state/store.ts';
import { AttentionBadge } from '../AttentionBadge.tsx';
import { GENERATING_ARTIFACT_LABEL, isGeneratingArtifact } from '../../lib/step-phase.ts';
import type { LeafNode } from '../../lib/run-tree.ts';
import { metaLine, progressSummary, stepDuration } from './step-facts.ts';
import { UsageBreakdown } from './UsageBreakdown.tsx';
import { usageBreakdown, type UsageCounters } from '../../shared/log-rows.ts';
import type { StepAwaiting } from './types.ts';
import { StatusMark } from '../StatusMark.tsx';
import { Mono } from '../Mono.tsx';
import { Tag } from '../Tag.tsx';

/** The tile's state class; `wait` comes from the awaiting prop, not the status. */
const TILE_TONE: Partial<Record<StepState['status'], string>> = {
  done: 'ok', failed: 'fail', running: 'running', interrupted: 'interrupted',
};

export function StepStatusIcon({ status }: { status: StepState['status'] }) {
  switch (status) {
    case 'done':
      return <StatusMark tone="ok" aria-label="Done" />;
    case 'failed':
      return <StatusMark tone="fail" aria-label="Failed" />;
    case 'running':
      return <StatusMark tone="running" aria-label="Running" />;
    case 'interrupted':
      // Never a spinner: this step is over, it just never got to say how it
      // ended. A spinner here is what made abandoned runs look alive forever.
      return <StatusMark tone="interrupted" aria-label="Interrupted" />;
    case 'disabled':
      // No mark at all — a disabled step never ran, which is not the same
      // fact a hollow 'pending' mark tells: pending means "not yet",
      // disabled means "never".
      return null;
    default:
      return <StatusMark tone="pending" aria-label="Pending" />;
  }
}

/**
 * Everything known about one execution. The pill shows the headline; this is
 * what a click adds.
 */
export function StepDetails({ step, usage = step.progress }: {
  step: StepState;
  /** What the pill's spend is spelled from: a folded step's every execution. Defaults to this one's. */
  usage?: UsageCounters;
}) {
  const summary = step.progress ? progressSummary(step.progress, usage) : null;
  // What the pill's token figure is made of: here rather than on the pill,
  // which keeps to the totals.
  const breakdown = usage ? usageBreakdown(usage) : [];
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
      <Text>{metaLine(step)}</Text>
      <Text>
        {step.startedAt ?? '—'} {step.endedAt ? `→ ${step.endedAt}` : ''}
      </Text>
      {summary !== null && (
        <Text data-testid="step-progress" italic>{summary}</Text>
      )}
      {breakdown.length > 0 && <UsageBreakdown lines={breakdown} data-testid="step-usage-breakdown" />}
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        {step.exitCode !== undefined && <Text>exit {step.exitCode}</Text>}
        {step.verdict && (
          <Tag tone={step.verdict === 'pass' ? 'ok' : 'fail'}>verdict: {step.verdict}</Tag>
        )}
      </div>
    </div>
  );
}

/**
 * Every iteration of a folded step, oldest first. The pill speaks for the
 * newest one; this is where the history it stands in front of stays reachable.
 */
export function IterationHistory({ node, clock }: { node: LeafNode; clock: number }) {
  return (
    <ol
      data-testid={`step-history-${node.key}`}
      style={{ margin: 0, paddingLeft: 18, display: 'flex', flexDirection: 'column', gap: 2 }}
    >
      {node.executions.map((execution, index) => {
        const duration = stepDuration(execution, clock);
        return (
          <li key={execution.key}>
            <Text size={200}>
              iteration {execution.iteration ?? index + 1} · {execution.status}
              {duration === null ? '' : <> · <Mono>{duration}</Mono></>}
              {execution.verdict ? ` · ${execution.verdict.toUpperCase()}` : ''}
            </Text>
          </li>
        );
      })}
    </ol>
  );
}

interface PillProps {
  id: string;
  /**
   * The node's execution identity — see run-tree.ts's `StepNode.key`. Once
   * loops nest, two rounds can share `id`; every testid, ref lookup and
   * focus/awaiting comparison keys off this instead, so `id` is left free to
   * do nothing but label the pill.
   */
  nodeKey: string;
  ordinal: number;
  step: StepState;
  /** Second line under the id: what the step will use, or what it is. */
  meta: string;
  /** Right of the meta line: how long it has taken. */
  duration: string | null;
  /** Right of the duration: what it has spent, when the runner reported any. */
  spend?: string | null;
  /** How many times this step has run, when that is more than once. */
  runCount?: number;
  /** A loop's place in its budget — 'iteration 2 of 3'. Loops only. */
  iteration?: string | null;
  /** A stages step's accepted count — '2 of 7 accepted'. Stages steps only. */
  stagesCount?: string | null;
  isFocus: boolean;
  /** Set only on the one node — of possibly several sharing `id` — that is actually awaiting. */
  awaiting?: StepAwaiting;
  nodeRef?: (key: string, el: HTMLElement | null) => void;
  /**
   * Additional execution keys that resolve to this same pill — every folded
   * execution's own key, for a LeafNode whose `nodeKey` only names the first
   * one. A caller scrolling to "the currently running execution" (its own
   * key, e.g. `execute#2`) has to find this element the same way a caller
   * scrolling to "the step" (the bare id, via `resolveKey`) does.
   */
  extraKeys?: readonly string[];
  children: React.ReactNode;
}

/**
 * One step, self-describing: ordinal and status on top, what it uses and how
 * long it has taken underneath. Two lines rather than one so a collapsed panel
 * still answers "which tool, which model" without a click.
 */
export function StepPill({
  id, nodeKey, ordinal, step, meta, duration, spend, runCount, iteration, stagesCount, isFocus, awaiting, nodeRef,
  extraKeys, children,
}: PillProps) {
  const isDisabled = step.status === 'disabled';
  // The edge says the state (`@plainbytes/ui` Stepper): indigo running,
  // amber waiting on you, red failed; done and everything else keep the
  // hairline, so a finished run stays calm.
  const tone = awaiting !== undefined ? 'wait' : TILE_TONE[step.status] ?? 'pending';
  return (
    <Popover>
      <PopoverTrigger disableButtonEnhancement>
        <button
          type="button"
          className={`pb-step is-${tone}`}
          data-testid={`step-card-${nodeKey}`}
          data-current={isFocus ? 'true' : undefined}
          aria-current={isFocus ? 'step' : undefined}
          // An aria-label replaces the tile's text outright, so it has to
          // carry everything the two lines say: the status, which is only a
          // colour and a mark, and the meta line, which is the whole point
          // of the tile describing itself.
          aria-label={[
            `step ${ordinal}`,
            id,
            step.status,
            ...(isGeneratingArtifact(step) ? [GENERATING_ARTIFACT_LABEL] : []),
            ...(runCount === undefined ? [] : [`${runCount} iterations`]),
            ...(iteration ? [iteration] : []),
            ...(stagesCount ? [stagesCount] : []),
            meta,
            ...(duration === null ? [] : [duration]),
            ...(spend ? [spend] : []),
          ].join(', ')}
          ref={(el: HTMLButtonElement | null) => {
            nodeRef?.(nodeKey, el);
            extraKeys?.forEach(key => nodeRef?.(key, el));
          }}
          style={{
            // Dimming means "this will not run" and nothing more — every
            // other control stays exactly as live as it always was.
            opacity: isDisabled ? 0.55 : 1,
            // A track scrolls rather than wraps, so a tile keeps its width
            // instead of being squeezed to fit the row.
            flexShrink: 0,
          }}
        >
          <span className="pb-step__n" data-testid={`step-ordinal-${nodeKey}`}>{ordinal}</span>
          <StepStatusIcon status={step.status} />
          <span style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
            <span className="pb-step__name">{id}</span>
            {isDisabled && (
              <Tag data-testid={`step-disabled-${nodeKey}`}>disabled</Tag>
            )}
            {runCount !== undefined && (
              <Tag data-testid={`step-iterations-${nodeKey}`}>×{runCount}</Tag>
            )}
            {iteration && (
              <Tag data-testid={`loop-progress-${nodeKey}`}>{iteration}</Tag>
            )}
            {stagesCount && (
              <Tag data-testid={`stages-progress-${nodeKey}`}>{stagesCount}</Tag>
            )}
            {isGeneratingArtifact(step) && (
              <Tag data-testid={`step-phase-${nodeKey}`}>{GENERATING_ARTIFACT_LABEL}</Tag>
            )}
            {awaiting !== undefined && (
              <AttentionBadge label={awaiting.label} data-testid={`step-awaiting-${nodeKey}`} />
            )}
          </span>
          <span className="pb-step__meta" style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
            <span data-testid={`step-meta-${nodeKey}`}>{meta}</span>
            {duration !== null && (
              <span data-testid={`step-duration-${nodeKey}`}><Mono>{duration}</Mono></span>
            )}
            {/* Beside the duration, not behind a click: "how long and how
                much" is the pair you check on a run you left running. */}
            {spend && <span data-testid={`step-spend-${nodeKey}`}>{spend}</span>}
          </span>
        </button>
      </PopoverTrigger>
      <PopoverSurface data-testid={`step-popover-${nodeKey}`}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 8, minWidth: 200 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <StepStatusIcon status={step.status} />
            <Text weight="semibold">{id}</Text>
            <Text size={200} style={{ color: 'var(--colorNeutralForeground3)' }}>
              {/* "running" alone cannot tell the session apart from the pass
                  that writes the artifact after it — and those look very
                  different to someone wondering whether to keep waiting. */}
              {step.status}
              {isGeneratingArtifact(step) && ` · ${GENERATING_ARTIFACT_LABEL}`}
            </Text>
          </div>
          {children}
        </div>
      </PopoverSurface>
    </Popover>
  );
}
