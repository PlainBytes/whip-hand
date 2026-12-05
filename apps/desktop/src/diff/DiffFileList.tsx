/**
 * The changed-files rail: what a pull request puts down its left edge.
 *
 * A flat list in git's own order, not a FileTree. A tree is right for browsing
 * a workspace, where the shape of the directories is the thing you are
 * navigating; here the shape is noise and the *list of what changed* is the
 * whole point. Dimming the directory and keeping the basename bright gets the
 * grouping across without spending a row on every folder.
 *
 * The `+n −m` counts come from core's numstat pass, never from parsing the
 * patch — so a file whose patch a size cap dropped still shows honest numbers.
 */
import { useState, type KeyboardEvent } from 'react';
import { Text } from '@fluentui/react-components';
import type { DiffFileEntry, DiffStatus } from './types.ts';
import { ChangeCounts } from './DiffFileView.tsx';

/** Single letters, as git and every review tool write them. */
const STATUS_LETTER: Record<DiffStatus, string> = {
  added: 'A', modified: 'M', deleted: 'D', renamed: 'R',
};

const STATUS_COLOR: Record<DiffStatus, string> = {
  added: 'var(--signal-ok)',
  modified: 'var(--ink-muted)',
  deleted: 'var(--signal-fail)',
  renamed: 'var(--ink-muted)',
};

const STATUS_LABEL: Record<DiffStatus, string> = {
  added: 'added', modified: 'modified', deleted: 'deleted', renamed: 'renamed',
};

export interface DiffFileListProps {
  files: DiffFileEntry[];
  selectedPath: string | null;
  onSelect: (path: string) => void;
  /** How many files core's cap dropped, if any. */
  filesTruncated?: number;
  /**
   * Paths that already have a draft comment. The only way to see, without
   * clicking through every file, what you have already said.
   */
  commentedPaths?: ReadonlySet<string>;
}

const VISUALLY_HIDDEN = {
  position: 'absolute', width: 1, height: 1, margin: -1, padding: 0, border: 0,
  overflow: 'hidden', clip: 'rect(0 0 0 0)', whiteSpace: 'nowrap',
} as const;

/**
 * The changed files as PlainBytes tree rows at depth 0: the folder muted and
 * cut from the left when the rail is narrow, the name whole, and on the right
 * the counts and the status letter (`pb-tree__meta`). One tab stop: Up, Down,
 * Home and End move between rows; Enter or Space opens one.
 */
export function DiffFileList({
  files, selectedPath, onSelect, filesTruncated, commentedPaths,
}: DiffFileListProps) {
  const additions = files.reduce((sum, f) => sum + f.additions, 0);
  const deletions = files.reduce((sum, f) => sum + f.deletions, 0);
  /** The row that last had focus; it keeps the tab stop. */
  const [focused, setFocused] = useState<string | null>(null);
  const tabbable = [focused, selectedPath].find(p => p !== null && files.some(f => f.path === p)) ?? files[0]?.path;

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>, index: number, path: string): void {
    let next = -1;
    switch (event.key) {
      case 'ArrowDown': next = Math.min(index + 1, files.length - 1); break;
      case 'ArrowUp': next = Math.max(index - 1, 0); break;
      case 'Home': next = 0; break;
      case 'End': next = files.length - 1; break;
      case 'Enter':
      case ' ':
        event.preventDefault();
        onSelect(path);
        return;
      default: return;
    }
    event.preventDefault();
    const row = event.currentTarget.parentElement?.children[next] as HTMLElement | undefined;
    row?.focus();
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', minHeight: 0 }}>
      <div
        data-testid="diff-summary"
        className="wh-section-label"
      >
        <span>{files.length} {files.length === 1 ? 'file' : 'files'} changed</span>
        <span className="pb-tree__meta" style={{ marginLeft: 0 }}>
          <ChangeCounts additions={additions} deletions={deletions} />
        </span>
      </div>

      <div role="listbox" aria-label="Changed files" className="pb-tree" style={{ overflow: 'auto', minHeight: 0, paddingTop: 0 }}>
        {files.map((file, index) => {
          const cut = file.path.lastIndexOf('/');
          const dir = cut === -1 ? '' : file.path.slice(0, cut + 1);
          const name = file.path.slice(cut + 1);
          const selected = file.path === selectedPath;
          const commented = commentedPaths?.has(file.path) === true;
          return (
            <div
              key={file.path}
              role="option"
              aria-selected={selected}
              tabIndex={file.path === tabbable ? 0 : -1}
              title={file.path}
              data-testid={`diff-file-${file.path}`}
              className="pb-tree__row"
              onClick={() => onSelect(file.path)}
              onFocus={() => setFocused(file.path)}
              onKeyDown={event => onKeyDown(event, index, file.path)}
              // Positioned so the visually hidden label below is laid out
              // inside its row. Without it the label is positioned against the
              // page, the rail's overflow no longer clips it, and a long list
              // stretches the document into a blank, scrollable region.
              style={{ position: 'relative', fontFamily: 'var(--font-mono)' }}
            >
              <span style={{ display: 'flex', minWidth: 0 }}>
                {dir && <span className="pb-panehead__dir"><bdi dir="ltr">{dir}</bdi></span>}
                <span style={{ flex: 'none', whiteSpace: 'nowrap' }}>{name}</span>
              </span>
              <span style={VISUALLY_HIDDEN}>
                {` ${STATUS_LABEL[file.status]}${commented ? ', commented' : ''}`}
              </span>
              <span className="pb-tree__meta" style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                {commented && (
                  <span
                    aria-hidden="true"
                    data-testid={`diff-file-commented-${file.path}`}
                    style={{ width: 6, height: 6, borderRadius: 'var(--radius-xs)', background: 'var(--indigo)' }}
                  />
                )}
                {file.binary ? 'bin' : <span>+{file.additions} −{file.deletions}</span>}
                {/* Decorative: the row's accessible name carries the status as a word. */}
                <span aria-hidden="true" style={{ width: '1ch', fontWeight: 600, color: STATUS_COLOR[file.status] }}>
                  {STATUS_LETTER[file.status]}
                </span>
              </span>
            </div>
          );
        })}
      </div>

      {filesTruncated !== undefined && filesTruncated > 0 && (
        <Text
          data-testid="diff-files-truncated"
          size={200}
          style={{ padding: '4px 12px', color: 'var(--ink-muted)' }}
        >
          …and {filesTruncated} more files, not listed.
        </Text>
      )}
    </div>
  );
}
