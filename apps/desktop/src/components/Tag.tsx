import type { CSSProperties, ReactNode } from 'react';

/**
 * A label that names a kind (`@plainbytes/ui` Tag): a step type, a flag, a
 * count. 20px tall, `radius-s`, lower case as the product writes it.
 *
 *   neutral  most tags: agent, command, disabled, ×3
 *   indigo   structure to notice: loop, stages, ends loop
 *   ok/fail/wait  only when the tag states an outcome: verdict, 2 problems
 *
 * `mono` for ids, versions and model names. At most three on one row; never
 * coloured by kind beyond these fills.
 */
export type TagTone = 'neutral' | 'indigo' | 'ok' | 'fail' | 'wait';

export function Tag({ tone = 'neutral', mono, children, style, 'data-testid': testId, 'aria-label': ariaLabel }: {
  tone?: TagTone;
  mono?: boolean;
  children: ReactNode;
  style?: CSSProperties;
  'data-testid'?: string;
  'aria-label'?: string;
}) {
  const cls = `pb-tag${tone === 'neutral' ? '' : ` pb-tag--${tone}`}${mono ? ' pb-tag--mono' : ''}`;
  return <span className={cls} style={style} data-testid={testId} aria-label={ariaLabel}>{children}</span>;
}
