/**
 * A live count on a nav item or the phone's top bar, as PlainBytes sets
 * counts (`pb-side__count`): mono and muted, right of the label. When one of
 * those runs is waiting on the human it turns amber behind the square
 * "waiting" mark, so the urgency has a shape and not only a colour.
 * aria-hidden: the item's own name carries the number.
 */
export function NavCount({ count, urgent, 'data-testid': testId }: {
  count: number;
  urgent: boolean;
  'data-testid'?: string;
}) {
  return (
    <span
      aria-hidden
      className="pb-side__count"
      data-testid={testId}
      data-urgent={urgent ? 'true' : undefined}
      style={{
        display: 'inline-flex', alignItems: 'center', gap: 6,
        ...(urgent ? { color: 'var(--signal-wait)' } : null),
      }}
    >
      {urgent && <span className="pb-status__mark" style={{ background: 'var(--signal-wait)' }} />}
      {count}
    </span>
  );
}
