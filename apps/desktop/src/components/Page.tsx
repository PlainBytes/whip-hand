import type { ReactNode } from 'react';
import { useNarrowLayout } from '../lib/use-narrow-layout.ts';

/**
 * Icon convention for buttons placed in a Page header (or in a header-shaped
 * action row that doesn't use this component):
 * one verb -> one icon, everywhere in the app, so the same action never
 * looks different depending on which page it's on.
 *
 *   Edit                        -> Edit20Regular
 *   Save                        -> Save20Regular
 *   Cancel / dismiss an edit    -> Dismiss20Regular
 *   Stop a running thing        -> Stop20Regular      (distinct from Dismiss)
 *   Delete                      -> Delete20Regular
 *   Duplicate / Clone           -> Copy20Regular
 *   Create (untyped)            -> Add20Regular
 *   Create (typed)              -> DocumentAdd* / FolderAdd* (already in use)
 *   Go back                     -> ArrowLeft20Regular
 *   Refresh / re-check          -> ArrowClockwise20Regular
 *   Re-run something that finished -> Replay20Regular (not ArrowClockwise —
 *                                     that already means "refresh" here)
 *   End an interactive session  -> PlugDisconnected20Regular
 *   Start a run                 -> Play20Regular
 *   Discard a draft             -> Delete20Regular, on a secondary Button
 *                                  rather than a DangerButton: it asks before
 *                                  throwing away anything typed
 *
 * Delete (and other destructive actions) is always a DangerButton: filled
 * for page-header and confirm-dialog actions, subtle for list rows and
 * icon-only buttons.
 *
 * Sizing: 20px icons on default-size buttons, 16px icons on size="small"
 * buttons. A button whose label swaps while working (e.g. "Saving...")
 * swaps its icon slot to <PbSpinner /> for the duration instead
 * of adding a second one.
 *
 * Icons are imported directly at each call site (no shared re-export
 * module) — this comment is the source of truth for the convention.
 */

/**
 * A page: a header that never moves above a body that owns its scrolling.
 *
 * <main> in App.tsx does not scroll; each page renders into it through this
 * component. The header sits outside the scrolling region, so it cannot move
 * with the content — by construction, not by sticky-positioning tricks.
 *
 *  - `body="scroll"` (default): the body is the page's scroll container.
 *  - `body="fill"`: the body is a padded flex column with no overflow of its
 *    own, for pages that manage internal scrollers (Run Detail, Files).
 */
export function Page({
  header, body = 'scroll', children,
}: {
  header: ReactNode;
  body?: 'scroll' | 'fill';
  children: ReactNode;
}) {
  const narrow = useNarrowLayout();
  const bodyPadding = narrow ? 12 : 16;
  return (
    <div
      data-testid="page"
      style={{ display: 'flex', flexDirection: 'column', height: '100%', minHeight: 0 }}
    >
      <div
        data-testid="page-header"
        style={{
          flexShrink: 0,
          boxSizing: 'border-box',
          padding: narrow ? '8px 12px' : '12px 16px',
          // The PlainBytes page head: on the page's own ground, a hairline under.
          minHeight: narrow ? undefined : 56,
          borderBottom: '1px solid var(--line)',
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'flex-end',
          gap: 4,
          ...(narrow ? { flexWrap: 'wrap' as const } : null),
        }}
      >
        {header}
      </div>
      <div
        data-testid="page-body"
        data-body={body}
        style={
          body === 'scroll'
            ? { flex: 1, minHeight: 0, overflow: 'auto', padding: bodyPadding }
            : { flex: 1, minHeight: 0, display: 'flex', flexDirection: 'column', padding: bodyPadding }
        }
      >
        {children}
      </div>
    </div>
  );
}
