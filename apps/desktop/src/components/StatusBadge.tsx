import { StatusWord, type StatusTone } from './StatusMark.tsx';

const STATUS_TONE: Record<string, StatusTone> = {
  running: 'running',
  succeeded: 'ok',
  failed: 'fail',
  cancelled: 'cancelled',
  interrupted: 'interrupted',
  // Not a run status on disk: the runs list substitutes it for a live run
  // whose session is blocked on the human.
  waiting: 'wait',
  unknown: 'unknown',
};

/** The word a status reads as; only `waiting` differs from its key. */
const STATUS_WORD: Record<string, string> = { waiting: 'waiting on you' };

/** A run or job status as a mark and its word, the same in RunsPage and RunDetailPage. */
export function StatusBadge({ status }: { status: string }) {
  return (
    <StatusWord tone={STATUS_TONE[status] ?? 'unknown'}>
      {STATUS_WORD[status] ?? status}
    </StatusWord>
  );
}
