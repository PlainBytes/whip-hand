/**
 * What a pane shows before it has content (`@plainbytes/ui` EmptyState): a
 * 40px single-stroke glyph in `line-strong`, a 16px title that says what is
 * missing, one sentence on what to do, and at most one button. Centred in
 * the pane — the one place PlainBytes centres content — so it reads as the
 * pane's state rather than a stray label.
 */
import type { ReactNode } from 'react';

export interface EmptyStateProps {
  /**
   * A Fluent icon, drawn at 40px in `line-strong`. Omitted for a pane that
   * empties and refills while you watch it: a glyph that flashes in and out
   * on every step boundary draws far more attention than the state it
   * describes.
   */
  icon?: ReactNode;
  /** What is missing ("No changes"); left out when the sentence says it all. */
  title?: string;
  /** At most one button. */
  action?: ReactNode;
  children?: ReactNode;
}

export function EmptyState({ icon, title, action, children }: EmptyStateProps) {
  return (
    <div
      data-testid="empty-state"
      className="pb-empty"
      style={{
        // Fills the pane so "centred" means centred in the pane, not in the
        // text's own box. FilePreview's other early returns deliberately do
        // the opposite (alignSelf: flex-start) — they size to their content.
        flex: 1,
        minWidth: 0,
        minHeight: 0,
        alignSelf: 'stretch',
        alignContent: 'center',
        padding: 16,
      }}
    >
      {icon && (
        <span aria-hidden className="pb-empty__glyph" style={{ display: 'grid', placeItems: 'center', fontSize: 40 }}>
          {icon}
        </span>
      )}
      {title && <p className="pb-empty__title">{title}</p>}
      {children !== undefined && <p className="pb-empty__text">{children}</p>}
      {action}
    </div>
  );
}
