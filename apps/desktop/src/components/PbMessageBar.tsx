import type { CSSProperties, ReactNode } from 'react';

/**
 * A band that says something about the whole view (`@plainbytes/ui`
 * MessageBar): a tint fill with `radius-m` corners, a square mark and a bold
 * word, then the sentence, then at most two actions on the right. No intent
 * icon and no coloured left border: the mark and the word carry it.
 *
 *   info     indigo tint: something to know ("Update available")
 *   success  ok tint: a result worth confirming ("Saved")
 *   warning  wait tint: the user must act or check ("Check this")
 *   error    fail tint: something broke; the sentence says what next
 *
 * `word` defaults to a plain word per intent; pass a better one where the
 * site knows it ("Agent stopped"). Errors are an alert so a reader hears
 * them as they appear; the rest are a polite status.
 */
export type PbMessageIntent = 'info' | 'success' | 'warning' | 'error';

const TONE: Record<PbMessageIntent, string> = {
  info: '',
  success: ' pb-msg--ok',
  warning: ' pb-msg--wait',
  error: ' pb-msg--fail',
};

const DEFAULT_WORD: Record<PbMessageIntent, string> = {
  info: 'Note',
  success: 'Done',
  warning: 'Check',
  error: 'Error',
};

export interface PbMessageBarProps {
  intent?: PbMessageIntent;
  word?: string;
  actions?: ReactNode;
  children?: ReactNode;
  style?: CSSProperties;
  'data-testid'?: string;
}

export function PbMessageBar({ intent = 'info', word, actions, children, style, 'data-testid': testId }: PbMessageBarProps) {
  return (
    <div
      className={`pb-msg${TONE[intent]}`}
      role={intent === 'error' ? 'alert' : 'status'}
      data-intent={intent}
      data-testid={testId}
      style={style}
    >
      <span className="pb-msg__word">{word ?? DEFAULT_WORD[intent]}</span>
      {children !== undefined && <span className="pb-msg__text">{children}</span>}
      {actions !== undefined && <span className="pb-msg__actions">{actions}</span>}
    </div>
  );
}
