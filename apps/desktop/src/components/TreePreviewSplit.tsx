/**
 * The file tree and its preview, as one layout shared by the Files page, a
 * run's artifacts tab and the review overlay: a SplitView with the tree in the
 * side pane and the preview in the main pane.
 *
 * `detailTitle` heads the main pane on a phone, for a preview that has no
 * PaneHeader of its own yet; the header carries "← Files" either way.
 */
import type { ReactNode } from 'react';
import { useNarrowLayout, SPLIT_NARROW_MAX_WIDTH } from '../lib/use-narrow-layout.ts';
import { PaneHeader } from './PaneHeader.tsx';
import { SplitView } from './SplitView.tsx';

export interface TreePreviewSplitProps {
  tree: ReactNode;
  preview: ReactNode;
  /** True when a file (not a directory, not nothing) is open in the preview. */
  hasSelection: boolean;
  onBack: () => void;
  /** Narrow only: the open entry's name, shown beside "← Files". */
  detailTitle?: string;
  /** localStorage key of the wide layout's tree width. */
  storageKey: string;
  /** Wide only: the tree's width before the first drag. */
  defaultSize?: number;
}

export function TreePreviewSplit({
  tree, preview, hasSelection, onBack, detailTitle, storageKey, defaultSize,
}: TreePreviewSplitProps) {
  const narrow = useNarrowLayout(SPLIT_NARROW_MAX_WIDTH);
  return (
    <SplitView
      side={tree}
      main={
        <>
          {narrow && (detailTitle !== undefined
            ? <PaneHeader path={detailTitle} data-testid="tree-preview-title" />
            : <PaneHeader title="" />)}
          <div style={{ display: 'flex', flex: 1, minWidth: 0, minHeight: 0, padding: 8, overflow: 'hidden' }}>
            {preview}
          </div>
        </>
      }
      storageKey={storageKey}
      defaultSize={defaultSize}
      showMain={hasSelection}
      onBack={onBack}
    />
  );
}
