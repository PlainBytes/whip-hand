import type { CSSProperties, ReactNode } from 'react';

/**
 * Fluent's medium `Button` geometry — border 1px, padding `12px` horizontal,
 * 32px min-height — is what nav items already get for free from Fluent itself.
 * Every other sidebar row spreads this in explicitly so all five row types
 * share one rail instead of each hand-rolling its own numbers.
 */
export const SIDEBAR_ROW_STYLE: CSSProperties = {
  boxSizing: 'border-box',
  justifyContent: 'flex-start',
  // A property of the rail, not of any one row: Fluent's Button defaults to
  // `text-align: center` (the UA stylesheet, not an author rule — the
  // compiled button styles carry zero `text-align` declarations), and every
  // rail row that lands a text column narrower than its Button needs this to
  // keep its label on the shared label column instead of centred within it.
  textAlign: 'left',
  minHeight: 32,
  // The vertical padding is trimmed below Fluent's own 5px to leave room for
  // the 24px trailing slot without growing the row: 24 + 3·2 + 1·2 = 32px.
  // Horizontal stays 12px, matching Fluent's Button.
  padding: '3px 12px',
  border: '1px solid transparent',
  borderRadius: 'var(--radius-m)',
};

/**
 * An icon-only row for the collapsed rail: the 20px icon slot centred by
 * 5px of padding on each side, which with the 1px border makes a 32px square.
 * Spread after SIDEBAR_ROW_STYLE; the expanded row geometry is untouched.
 */
export const SIDEBAR_RAIL_ROW_STYLE: CSSProperties = {
  justifyContent: 'center',
  padding: 5,
  minWidth: 32,
};

/** Nav width when expanded. */
export const SIDEBAR_WIDTH_EXPANDED = 220;
/**
 * Nav width when collapsed: 8px padding + 32px row (see SIDEBAR_RAIL_ROW_STYLE)
 * + 8px padding + the nav's 1px right border, so the icon sits dead centre.
 */
export const SIDEBAR_WIDTH_COLLAPSED = 49;

/** Gap between rows within one block (a nav group, the ongoing-runs list). */
export const SIDEBAR_ROW_GAP = 2;
/** Gap between blocks (workspace switcher, nav groups, runs, remote indicator). */
export const SIDEBAR_GROUP_GAP = 12;

/**
 * The row's leading 20×20 slot, matching `.fui-Button__icon` so a dot's
 * centre lands on the same column as a nav icon's. Rendered with no
 * children, it is what puts a glyph-less row (the "+N more" row, or a job
 * with no workdir) on the same label column as its siblings.
 */
export function RowGlyph({ children }: { children?: ReactNode }) {
  return (
    <span
      aria-hidden
      style={{
        display: 'flex', alignItems: 'center', justifyContent: 'center',
        width: 20, height: 20, flexShrink: 0, marginRight: 6,
      }}
    >
      {children}
    </span>
  );
}

/**
 * The row's trailing 24×24 slot, flush to the content's right edge. It
 * right-aligns its child, so a trailing marker of any size ends on that edge,
 * the same one `NavCount` uses.
 */
export function RowTrailing({ children }: { children: ReactNode }) {
  return (
    <span
      aria-hidden
      style={{
        display: 'flex', alignItems: 'center', justifyContent: 'flex-end',
        width: 24, height: 24, flexShrink: 0, marginLeft: 'auto',
      }}
    >
      {children}
    </span>
  );
}
