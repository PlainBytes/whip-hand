import type { ReactNode } from 'react';
import { Button, Text } from '@fluentui/react-components';
import type { Step } from '../shared/types.ts';
import { isCommandStep, isContainerStep, isLoopStep, isStagesStep } from '../shared/steps.ts';
import { ATTACHMENTS_REF } from '../shared/attachments.ts';
import { Tag } from './Tag.tsx';

/** Kinds are neutral; the two that give a workflow its structure are indigo. */
const KIND_TONE = {
  agent: 'neutral', command: 'neutral', manual: 'neutral',
  approval: 'neutral', loop: 'indigo', stages: 'indigo',
} as const;

export interface StepSummaryProps {
  step: Step;
  /** Position label — a number at the top level. */
  ordinal: ReactNode;
  /** This step is named by an enclosing loop's `until:`. */
  endsLoop?: boolean;
  /** This step will not run — dimmed and badged, never both silently. */
  disabled?: boolean;
  /** Fires with the ids this step reads from, when its `reads:` chip is clicked. */
  onReadsClick?: (ids: string[]) => void;
  /** Fires with this step's own id, when its `writes:` chip is clicked. */
  onWritesClick?: (id: string) => void;
  /** Lit up because another card's chip named this one as a source or a dependent. */
  highlight?: 'source' | 'dependent';
  /** Save-time problems naming this step, shown only once Save has been tried at least once. */
  problemCount?: number;
}

function readsIds(step: Step): string[] {
  if (isContainerStep(step) || isCommandStep(step)) return [];
  return step.inputs ?? [];
}

const HIGHLIGHT_BACKGROUND: Record<'source' | 'dependent', string> = {
  source: 'var(--colorPaletteBlueBackground2)',
  dependent: 'var(--colorPaletteGreenBackground2)',
};

/**
 * The one line that says what a step is: used by the editor's collapsed
 * card. `reads:`/`writes:` are chips a click can highlight the neighbours
 * of; a `command` step shows `reads: —` (or `reads: attachments`) with its
 * templated `run:` line as the summary text instead, since `inputs:` is a
 * runtime no-op for one.
 */
export function StepSummary({
  step, ordinal, endsLoop, disabled, onReadsClick, onWritesClick, highlight, problemCount,
}: StepSummaryProps) {
  const writes = isContainerStep(step) ? undefined : step.output;
  const reads = readsIds(step);

  return (
    <div
      data-testid={`step-summary-${step.id}`}
      data-highlight={highlight}
      style={{
        display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', minWidth: 0,
        opacity: disabled ? 0.55 : 1,
        background: highlight ? HIGHLIGHT_BACKGROUND[highlight] : undefined,
        borderRadius: 'var(--radius-s)',
      }}
    >
      <Text size={200} style={{ minWidth: 18, textAlign: 'right', color: 'var(--colorNeutralForeground3)' }}>
        {ordinal}
      </Text>
      <Text weight="semibold" data-testid="step-summary-step-id">{step.id}</Text>
      <Tag tone={KIND_TONE[step.kind]}>{step.kind}</Tag>
      {!isContainerStep(step) && step.verdict && <Tag tone="ok">verdict</Tag>}
      {endsLoop && <Tag tone="indigo">ends loop</Tag>}
      {disabled && <Tag>disabled</Tag>}
      {!!problemCount && (
        <Tag tone="fail">
          {problemCount} problem{problemCount === 1 ? '' : 's'}
        </Tag>
      )}
      {isLoopStep(step) ? (
        <Text size={200} style={{ marginLeft: 'auto', color: 'var(--colorNeutralForeground3)' }}>
          until {step.until || '—'}
        </Text>
      ) : isStagesStep(step) ? (
        <Text size={200} style={{ marginLeft: 'auto', color: 'var(--colorNeutralForeground3)' }}>
          over {step.items || '—'}
        </Text>
      ) : isCommandStep(step) ? (
        <>
          {/* `attachments` is the one entry that means something on a
              command step: core counts it as reading the run's files, which
              the step reaches through $WHIPHAND_RUN_DIR/attachments. */}
          <Text size={200} style={{ color: 'var(--colorNeutralForeground3)' }}>
            reads: {step.inputs?.includes(ATTACHMENTS_REF) ? ATTACHMENTS_REF : '—'}
          </Text>
          <Text
            size={200}
            style={{
              marginLeft: 'auto', color: 'var(--colorNeutralForeground3)',
              overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', maxWidth: '50%',
            }}
          >
            {step.run}
          </Text>
        </>
      ) : (
        <span style={{ marginLeft: 'auto', display: 'flex', gap: 4, alignItems: 'center', minWidth: 0 }}>
          <Button
            appearance="transparent"
            size="small"
            data-testid={`reads-chip-${step.id}`}
            disabled={!onReadsClick || reads.length === 0}
            onClick={() => onReadsClick?.(reads)}
            style={{ minWidth: 0, color: 'var(--colorNeutralForeground3)' }}
          >
            reads: {reads.length > 0 ? reads.join(', ') : '—'}
          </Button>
          {writes && (
            <Button
              appearance="transparent"
              size="small"
              data-testid={`writes-chip-${step.id}`}
              disabled={!onWritesClick}
              onClick={() => onWritesClick?.(step.id)}
              style={{ minWidth: 0, color: 'var(--colorNeutralForeground3)' }}
            >
              writes: {writes}
            </Button>
          )}
        </span>
      )}
    </div>
  );
}
