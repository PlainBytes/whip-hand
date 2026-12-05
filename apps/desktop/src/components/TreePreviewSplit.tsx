/**
 * The file tree and its preview, as one layout shared by the Files page, a
 * run's artifacts tab and the review overlay: a SplitView with the tree in the
 * side pane and the preview in the main pane. Each pane brings its own
 * PaneHeader; on a phone the preview's header starts with "← Files".
 */
import type { ReactNode } from 'react';
import { SplitView } from './SplitView.tsx';

export interface TreePreviewSplitProps {
  tree: ReactNode;
  preview: ReactNode;
  /** True when a file (not a directory, not nothing) is open in the preview. */
  hasSelection: boolean;
  onBack: () => void;
  /** localStorage key of the wide layout's tree width. */
  storageKey: string;
  /** Wide only: the tree's width before the first drag. */
  defaultSize?: number;
}

export function TreePreviewSplit({ tree, preview, hasSelection, onBack, storageKey, defaultSize }: TreePreviewSplitProps) {
  return (
    <SplitView
      side={tree}
      main={preview}
      storageKey={storageKey}
      defaultSize={defaultSize}
      showMain={hasSelection}
      onBack={onBack}
    />
  );
}
