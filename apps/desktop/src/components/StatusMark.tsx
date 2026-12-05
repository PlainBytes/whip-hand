import type { CSSProperties, ReactNode } from 'react';
import { PbSpinner } from './PbSpinner.tsx';

/**
 * A status as PlainBytes draws it (`@plainbytes/ui` StatusBadge): a square
 * mark, filled or hollow, and a word. The word carries the meaning; the
 * colour only helps scanning. Running is the hexagon spinner instead of a
 * mark. Never circles, never `magenta`.
 *
 *   running      indigo spinner
 *   ok           filled, signal-ok
 *   fail         filled, signal-fail
 *   wait         filled, signal-wait ("waiting on you", amber, may repeat)
 *   interrupted  hollow, signal-wait
 *   cancelled    hollow, ink-muted
 *   pending      hollow, ink-muted
 *   unknown      filled, ink-muted
 */
export type StatusTone = 'running' | 'ok' | 'fail' | 'wait' | 'interrupted' | 'cancelled' | 'pending' | 'unknown';

function Mark({ tone }: { tone: StatusTone }) {
  return tone === 'running'
    ? <PbSpinner />
    : <span className="pb-status__mark" aria-hidden />;
}

/**
 * A mark with its word beside it: the default, in rows and headers. `chip`
 * gives it a tinted ground where it must stand out on its own.
 */
export function StatusWord({ tone, chip, children, 'data-testid': testId }: {
  tone: StatusTone;
  chip?: boolean;
  children: ReactNode;
  'data-testid'?: string;
}) {
  return (
    <span className={`pb-status${chip ? ' pb-status--chip' : ''} is-${tone}`} data-testid={testId}>
      <Mark tone={tone} />
      {children}
    </span>
  );
}

/**
 * The mark alone, only where the word is already on the same control: a run
 * tab or a sidebar row whose accessible name and tooltip say the state, or
 * a step tile whose caption does. `aria-label` names it for a reader when
 * nothing else on the control does.
 */
export function StatusMark({ tone, 'aria-label': label, 'data-testid': testId, style }: {
  tone: StatusTone;
  'aria-label'?: string;
  'data-testid'?: string;
  style?: CSSProperties;
}) {
  return (
    <span
      className={`pb-status is-${tone}`}
      data-status={tone}
      data-testid={testId}
      style={style}
      {...(label ? { role: 'img', 'aria-label': label } : { 'aria-hidden': true })}
    >
      <Mark tone={tone} />
    </span>
  );
}
