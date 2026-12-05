/**
 * The PlainBytes split view: two panes in one hairline frame (`pb-split`)
 * with a divider that always shows and can be dragged. The side pane
 * (`pb-pane--side`) sits on `surface-sunken` like the app sidebar; the main
 * pane is `surface`. Each pane starts with its own PaneHeader and scrolls only
 * its body, so there is no gap, no second frame and no rounded panel between
 * them.
 *
 * Narrow (600px and under) there is no split: the side pane fills the width
 * until `showMain`, then the main pane replaces it and its PaneHeader starts
 * with "← Files" (provided through PaneBackContext). The main pane is
 * unmounted rather than hidden while the side pane shows, and Back is the
 * parent's `onBack`: the parent owns the selection and any unsaved-draft
 * guard, so it decides whether Back goes back now or asks first.
 */
import { useMemo, type ReactNode } from 'react';
import { SPLIT_NARROW_MAX_WIDTH, useNarrowLayout } from '../lib/use-narrow-layout.ts';
import { PaneBackContext, type PaneBack } from './PaneHeader.tsx';
import { ResizablePane } from './ResizablePane.tsx';

export interface SplitViewProps {
  side: ReactNode;
  main: ReactNode;
  /** localStorage key of the side pane's width. */
  storageKey: string;
  /** Side pane width before the first drag. */
  defaultSize?: number;
  /** Accessible name of the divider. */
  label?: string;
  /** Narrow only: true when the main pane has something to show. */
  showMain: boolean;
  /** Narrow only: back from the main pane to the side pane. */
  onBack: () => void;
  /** Narrow only: the back button's label, after the arrow. */
  backLabel?: string;
  'data-testid'?: string;
}

const FILL = { flex: 1, width: '100%', minWidth: 0, minHeight: 0 } as const;

export function SplitView({
  side, main, storageKey, defaultSize = 280, label, showMain, onBack, backLabel = 'Files',
  'data-testid': testId,
}: SplitViewProps) {
  const narrow = useNarrowLayout(SPLIT_NARROW_MAX_WIDTH);
  const back = useMemo<PaneBack>(() => ({ label: backLabel, onBack }), [backLabel, onBack]);

  if (!narrow) {
    return (
      <div className="pb-split" data-testid={testId} style={FILL}>
        <ResizablePane
          storageKey={storageKey}
          defaultSize={defaultSize}
          label={label}
          paneClassName="pb-pane pb-pane--side"
        >
          {side}
        </ResizablePane>
        <div className="pb-pane pb-pane--main">{main}</div>
      </div>
    );
  }

  if (!showMain) {
    return (
      <div className="pb-split" data-testid={testId} style={FILL}>
        <div className="pb-pane pb-pane--side" data-testid="tree-preview-tree" style={FILL}>
          {side}
        </div>
      </div>
    );
  }

  return (
    <div className="pb-split" data-testid={testId} style={FILL}>
      <div className="pb-pane pb-pane--main" data-testid="tree-preview-detail" style={FILL}>
        <PaneBackContext.Provider value={back}>{main}</PaneBackContext.Provider>
      </div>
    </div>
  );
}
