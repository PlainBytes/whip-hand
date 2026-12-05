/**
 * "Someone is waiting on you": an amber chip with a filled mark and the
 * word, standing out on its own above a question or a review. Deliberately
 * not a StatusBadge, whose words are run statuses.
 */
import { StatusWord } from './StatusMark.tsx';

export interface AttentionBadgeProps {
  /** Badge register — from AWAIT_LABEL / manualLabel, never written inline. */
  label: string;
  'data-testid'?: string;
}

export function AttentionBadge({ label, 'data-testid': testId }: AttentionBadgeProps) {
  return <StatusWord tone="wait" chip data-testid={testId}>{label}</StatusWord>;
}
