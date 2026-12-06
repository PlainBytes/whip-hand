/**
 * The PlainBytes file tree (`pb-tree`) for the Files page and a run's
 * artifacts: 28px rows indented 16px a level, a twisty, a single-stroke icon
 * and the name, under a PaneHeader titled with the tree's label. Renders the
 * flat node map from use-file-tree, windowed so only the rows near the
 * viewport are in the DOM. Owns no data: the page passes state down so the
 * same nodes drive the preview pane.
 *
 * Keyboard: the tree is one tab stop (a roving tabindex on the focused row,
 * else the selected one, else the first). Up and Down move; Right opens a
 * folder, then steps into it; Left closes it, then steps to the parent; Home
 * and End jump to the ends; Enter or Space opens the row; a letter jumps to
 * the next name starting with it. F2 renames, Delete (Cmd+Backspace on a
 * Mac) deletes, and Shift+F10 or the context-menu key opens the row's menu,
 * as a right click does.
 *
 * Operations live on the rows rather than in a page toolbar. A toolbar has
 * to answer "which folder does this act on?" with selection state the user
 * cannot see; a row action answers it by being on the row. Each action is
 * labelled with its own target ("New file in docs"), so the label is the
 * answer even for a screen reader. The icon buttons show on hover and on the
 * selected row; they stay out of the tab order, since the keys and the menu
 * reach the same actions.
 *
 * Long file names are cut in the middle so the end and the extension stay;
 * folders end in an ellipsis. The full name is the row's tooltip. The tree
 * never scrolls sideways.
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from 'react';
import {
  Button, Menu, MenuDivider, MenuItem, MenuList, MenuPopover, Text, useRestoreFocusTarget,
} from '@fluentui/react-components';
import {
  ChevronDown16Regular,
  ChevronRight16Regular,
  ArrowCollapseAll16Regular,
  Delete16Regular,
  Document16Regular,
  DocumentAdd16Regular,
  Folder16Regular,
  FolderAdd16Regular,
  Rename16Regular,
} from '@fluentui/react-icons';
import { flattenVisible, visibleRowValue, type TreeNode, type TreeNodes, type VisibleTreeRow } from '../files/tree-model.ts';
import { spacerHeights, useVirtualRows, VIRTUAL_SCROLLER_PROPS } from '../lib/use-virtual-rows.ts';
import { DangerButton } from './DangerButton.tsx';
import { IS_MAC } from '../lib/keymap/chord.ts';
import { PaneHeader } from './PaneHeader.tsx';

/** Callbacks the row actions fire, each with the path of its own row. */
export interface FileTreeActions {
  /** Create a file inside this directory. */
  onCreateFile: (dirPath: string) => void;
  /** Create a folder inside this directory. */
  onCreateFolder: (dirPath: string) => void;
  onRename: (path: string) => void;
  onDelete: (path: string) => void;
}

/**
 * Where focus goes once a row operation is done and its dialog has closed:
 * the row for `path` (a renamed file under its new name), or, when `path` is
 * null or not in the tree, the row now standing where the focused one was
 * (the next one after a delete, or the last). A new object each time.
 */
export interface FocusRequest {
  path: string | null;
}

export interface FileTreeProps extends Partial<FileTreeActions> {
  root: string;
  nodes: TreeNodes;
  expanded: string[];
  selectedPath: string | null;
  /** See FocusRequest. Acted on only while focus is lost or in the tree. */
  focusRequest?: FocusRequest | null;
  onToggle: (path: string) => void;
  onSelect: (path: string) => void;
  /** The pane header's title and the tree's accessible name. */
  label?: string;
  /** A count for the header, such as the number of artifacts. */
  count?: number;
  /** More header actions, before collapse-all. */
  headerActions?: ReactNode;
}

const ROW_HEIGHT = 28;
/** Files longer than this are cut in the middle… */
const SPLIT_AFTER = 16;
/** …keeping this many characters at the end. */
const TAIL = 10;

/** Grapheme clusters where the runtime can find them, else code points. */
const segmenter = typeof Intl !== 'undefined' && 'Segmenter' in Intl
  ? new Intl.Segmenter(undefined, { granularity: 'grapheme' })
  : null;

/**
 * The name in characters as a reader counts them. Counting UTF-16 units
 * would cut an emoji, a flag or an accented letter in two at the seam.
 */
function characters(name: string): string[] {
  return segmenter ? Array.from(segmenter.segment(name), part => part.segment) : Array.from(name);
}

/** The name as the row draws it: whole, or a head that ellipsises and a fixed tail. */
function RowName({ node }: { node: TreeNode }) {
  const chars = node.kind === 'file' ? characters(node.name) : [];
  if (chars.length > SPLIT_AFTER) {
    return (
      <span className="pb-tree__name pb-tree__name--split">
        <span className="pb-tree__head">{chars.slice(0, -TAIL).join('')}</span>
        <span className="pb-tree__tail">{chars.slice(-TAIL).join('')}</span>
      </span>
    );
  }
  return <span className="pb-tree__name">{node.name}</span>;
}

/** The actions for one row, as icon buttons beside its name. */
function RowActions({ node, actions }: { node: TreeNode; actions: Partial<FileTreeActions> }) {
  const { onCreateFile, onCreateFolder, onRename, onDelete } = actions;
  // Clicks must not reach the row: on a folder the row toggles expansion,
  // so "New file" would also open the folder underneath the dialog.
  const act = (run?: (path: string) => void) => (event: MouseEvent) => {
    event.stopPropagation();
    run?.(node.path);
  };
  const button = (label: string, icon: React.JSX.Element, run: (path: string) => void) => (
    <Button
      appearance="subtle"
      size="small"
      icon={icon}
      aria-label={label}
      title={label}
      tabIndex={-1}
      onClick={act(run)}
    />
  );
  return (
    <span className="wh-tree__actions">
      {node.kind === 'dir' && onCreateFile && button(`New file in ${node.name}`, <DocumentAdd16Regular />, onCreateFile)}
      {node.kind === 'dir' && onCreateFolder && button(`New folder in ${node.name}`, <FolderAdd16Regular />, onCreateFolder)}
      {onRename && button(`Rename ${node.name}`, <Rename16Regular />, onRename)}
      {onDelete && (
        <DangerButton
          variant="subtle"
          size="small"
          icon={<Delete16Regular />}
          aria-label={`Delete ${node.name}`}
          title={`Delete ${node.name}`}
          tabIndex={-1}
          onClick={act(onDelete)}
        />
      )}
    </span>
  );
}

/**
 * The key that deletes a row. Delete everywhere, and on a Mac, whose laptops
 * have no forward-delete key, Cmd+Backspace as in Finder. Plain Backspace is
 * left alone: it is too easy to press by habit.
 */
export function isDeleteKey(event: { key: string; metaKey: boolean }, mac = IS_MAC): boolean {
  return event.key === 'Delete' || (mac && event.key === 'Backspace' && event.metaKey);
}

/** The delete key as the row menu shows it. */
export function deleteKeyLabel(mac = IS_MAC): string {
  return mac ? '⌘⌫' : 'Del';
}

function hasActions(actions: Partial<FileTreeActions>): boolean {
  return Boolean(actions.onCreateFile || actions.onCreateFolder || actions.onRename || actions.onDelete);
}

/** The row menu: the same actions as the buttons, for the keyboard and a right click. */
function RowMenu({
  node, actions, target, onClose,
}: {
  node: TreeNode;
  actions: Partial<FileTreeActions>;
  target: HTMLElement;
  /** `restoreFocus` is false when an action ran: it decides where focus goes next. */
  onClose: (restoreFocus: boolean) => void;
}) {
  const { onCreateFile, onCreateFolder, onRename, onDelete } = actions;
  // The click that runs an action also closes the menu: Fluent reports that
  // close after the item's onClick, once the action may have opened a dialog
  // that owns focus, so this close must not hand focus back to the row too.
  const acted = useRef(false);
  const run = (fn: (path: string) => void) => () => {
    acted.current = true;
    // The row takes focus before the action runs, so a dialog the action
    // opens hands focus back to the row when it closes (rows are restore
    // targets), not to this menu item, which is gone by then.
    target.focus();
    onClose(false);
    fn(node.path);
  };
  return (
    <Menu
      open
      positioning={{ target, position: 'below', align: 'start' }}
      onOpenChange={(_e, data) => { if (!data.open && !acted.current) onClose(true); }}
    >
      <MenuPopover>
        <MenuList>
          {node.kind === 'dir' && onCreateFile && (
            <MenuItem icon={<DocumentAdd16Regular />} onClick={run(onCreateFile)}>New file in {node.name}</MenuItem>
          )}
          {node.kind === 'dir' && onCreateFolder && (
            <MenuItem icon={<FolderAdd16Regular />} onClick={run(onCreateFolder)}>New folder in {node.name}</MenuItem>
          )}
          {onRename && (
            <MenuItem icon={<Rename16Regular />} secondaryContent="F2" onClick={run(onRename)}>Rename {node.name}</MenuItem>
          )}
          {onDelete && (
            <>
              <MenuDivider />
              <MenuItem
                icon={<Delete16Regular />}
                secondaryContent={deleteKeyLabel()}
                className="wh-menu-danger"
                onClick={run(onDelete)}
              >
                Delete {node.name}
              </MenuItem>
            </>
          )}
        </MenuList>
      </MenuPopover>
    </Menu>
  );
}

interface RowProps {
  row: VisibleTreeRow;
  index: number;
  selected: boolean;
  open: boolean;
  tabbable: boolean;
  actions: Partial<FileTreeActions>;
  measure: (element: HTMLElement | null) => void;
  onActivate: (row: VisibleTreeRow) => void;
  onFocusRow: (value: string) => void;
  onContextMenu: (row: VisibleTreeRow, element: HTMLElement) => void;
}

function TreeRow({ row, index, selected, open, tabbable, actions, measure, onActivate, onFocusRow, onContextMenu }: RowProps) {
  const value = visibleRowValue(row);
  // Marks the row as a place focus may return to. Fluent's dialogs hand focus
  // back through tabster, which only remembers marked elements: without it a
  // dialog opened from the row menu would leave focus on the page body.
  const restoreTarget = useRestoreFocusTarget();
  const common = {
    ...restoreTarget,
    ref: measure,
    role: 'treeitem',
    className: 'pb-tree__row',
    'data-index': index,
    'data-value': value,
    'aria-level': row.level,
    'aria-setsize': row.setSize,
    'aria-posinset': row.posInSet,
    tabIndex: tabbable ? 0 : -1,
    onFocus: () => onFocusRow(value),
    style: { '--depth': row.level - 1 } as React.CSSProperties,
  };
  if (row.kind !== 'node') {
    return (
      <div {...common} aria-selected={false} style={{ ...common.style, cursor: 'default' }}>
        <span className="pb-tree__twisty" />
        <Text size={200} style={{ color: 'var(--ink-muted)', overflow: 'hidden', textOverflow: 'ellipsis' }}>
          {row.kind === 'error' ? `Could not open this folder: ${row.message}` : `…and ${row.count} more`}
        </Text>
      </div>
    );
  }
  const { node } = row;
  const dir = node.kind === 'dir';
  return (
    <div
      {...common}
      aria-selected={selected}
      aria-expanded={dir ? open : undefined}
      // The name alone: the action buttons inside must not read as part of it.
      aria-label={node.name}
      title={node.name}
      onClick={() => onActivate(row)}
      onContextMenu={event => {
        event.preventDefault();
        onContextMenu(row, event.currentTarget);
      }}
    >
      <span className="pb-tree__twisty" aria-hidden>
        {dir && (open ? <ChevronDown16Regular /> : <ChevronRight16Regular />)}
      </span>
      {dir
        ? <Folder16Regular className="pb-icon" aria-hidden style={{ flexShrink: 0 }} />
        : <Document16Regular className="pb-icon" aria-hidden style={{ flexShrink: 0 }} />}
      <RowName node={node} />
      {hasActions(actions) && <RowActions node={node} actions={actions} />}
    </div>
  );
}

export function FileTree(props: FileTreeProps) {
  const {
    root, nodes, expanded, selectedPath, focusRequest, onToggle, onSelect, label = 'Files', count, headerActions, ...actions
  } = props;
  const rootNode = nodes[root];

  // Flat and windowed: an expanded run's artifacts are thousands of rows,
  // and only the ones near the viewport are in the DOM.
  const rows = useMemo(() => flattenVisible(nodes, root, expanded), [nodes, root, expanded]);
  const indexByValue = useMemo(() => new Map(rows.map((row, i) => [visibleRowValue(row), i])), [rows]);
  const openSet = useMemo(() => new Set(expanded), [expanded]);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const virtual = useVirtualRows({
    count: rows.length,
    scrollRef,
    estimateSize: ROW_HEIGHT,
    getItemKey: index => visibleRowValue(rows[index]),
  });
  const { before, after } = spacerHeights(virtual);

  /** The row that last had focus; it keeps the tab stop. */
  const [focused, setFocused] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ node: TreeNode; target: HTMLElement } | null>(null);

  const tabbableIndex = (() => {
    if (focused !== null && indexByValue.has(focused)) return indexByValue.get(focused)!;
    if (selectedPath !== null && indexByValue.has(selectedPath)) return indexByValue.get(selectedPath)!;
    return 0;
  })();

  /**
   * The tree keeps one tab stop, and it must be a row that is in the DOM. When
   * the focused or selected row has scrolled out of the rendered window, the
   * first row in view takes it, or Tab would skip the whole tree. Not the
   * first rendered row: that is overscan above the view, and tabbing to it
   * would scroll the list.
   */
  const virtualItems = virtual.getVirtualItems();
  const scrollTop = virtual.scrollOffset ?? 0;
  const renderedTabStop = virtualItems.some(item => item.index === tabbableIndex)
    ? tabbableIndex
    : (virtualItems.find(item => item.start >= scrollTop) ?? virtualItems[0])?.index;

  /**
   * The row renders a frame or more after the scroll that brings it in; focus
   * it once it has. Bounded by time rather than frames, so a busy main thread
   * delays the focus instead of dropping it.
   */
  function focusRowWhenRendered(index: number, deadline = performance.now() + 1000): void {
    requestAnimationFrame(() => {
      const row = scrollRef.current?.querySelector<HTMLElement>(`[data-index="${index}"]`);
      if (row) row.focus();
      else if (performance.now() < deadline) focusRowWhenRendered(index, deadline);
    });
  }

  // Where the focused row last stood, kept after the row itself is gone.
  const lastFocusedIndex = useRef(0);
  useLayoutEffect(() => {
    if (focused !== null && indexByValue.has(focused)) lastFocusedIndex.current = indexByValue.get(focused)!;
  });

  // After an operation the dialog closes and hands focus back to a row that
  // may no longer exist, leaving it on the page body. Move it to the row the
  // page asked for once the dialog has gone: it plays a short exit animation
  // first, so wait for it frame by frame (within a second). Then act only if
  // focus is lost or still in the tree, never if the user went elsewhere.
  useEffect(() => {
    if (!focusRequest) return;
    const { path } = focusRequest;
    const target = path !== null && indexByValue.has(path)
      ? indexByValue.get(path)!
      : Math.min(lastFocusedIndex.current, rows.length - 1);
    if (target < 0) return;
    const deadline = performance.now() + 1000;
    let frame = 0;
    const attempt = () => {
      const dialogOpen = document.querySelector('[role="dialog"], [role="alertdialog"]') !== null;
      if (dialogOpen) {
        if (performance.now() < deadline) frame = requestAnimationFrame(attempt);
        return;
      }
      const active = document.activeElement;
      const lost = active === null || active === document.body;
      if (lost || scrollRef.current?.contains(active)) moveTo(target);
    };
    frame = requestAnimationFrame(attempt);
    return () => cancelAnimationFrame(frame);
    // Only a new request moves focus; rows changing on their own must not.
  }, [focusRequest]);

  function moveTo(index: number): void {
    if (index < 0 || index >= rows.length) return;
    setFocused(visibleRowValue(rows[index]));
    const rendered = scrollRef.current?.querySelector<HTMLElement>(`[data-index="${index}"]`);
    if (rendered) {
      rendered.focus();
      rendered.scrollIntoView?.({ block: 'nearest' });
      return;
    }
    virtual.scrollToIndex(index, { align: 'auto' });
    focusRowWhenRendered(index);
  }

  /** Click, Enter or Space: select the row; a folder also opens or closes. */
  function activate(row: VisibleTreeRow): void {
    if (row.kind !== 'node') return;
    setFocused(row.node.path);
    onSelect(row.node.path);
    if (row.node.kind === 'dir') onToggle(row.node.path);
  }

  function openMenu(row: VisibleTreeRow, element: HTMLElement): void {
    if (row.kind !== 'node') return;
    setFocused(row.node.path);
    onSelect(row.node.path);
    if (hasActions(actions)) setMenu({ node: row.node, target: element });
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    const rowElement = (event.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
    if (!rowElement || rowElement !== event.target) return;
    const index = Number(rowElement.dataset.index);
    const row = rows[index];
    if (!row) return;
    const node = row.kind === 'node' ? row.node : null;
    const isOpenDir = node?.kind === 'dir' && openSet.has(node.path);

    if (isDeleteKey(event)) {
      if (!node || !actions.onDelete) return;
      event.preventDefault();
      actions.onDelete(node.path);
      return;
    }

    switch (event.key) {
      case 'ArrowDown': moveTo(index + 1); break;
      case 'ArrowUp': moveTo(index - 1); break;
      case 'Home': moveTo(0); break;
      case 'End': moveTo(rows.length - 1); break;
      case 'ArrowRight':
        if (node?.kind !== 'dir') return;
        if (!isOpenDir) onToggle(node.path);
        else if (rows[index + 1]?.level > row.level) moveTo(index + 1);
        break;
      case 'ArrowLeft':
        if (isOpenDir) onToggle(node!.path);
        else if (row.parent !== undefined && indexByValue.has(row.parent)) moveTo(indexByValue.get(row.parent)!);
        else return;
        break;
      case 'Enter':
      case ' ':
        activate(row);
        break;
      case 'F2':
        if (!node || !actions.onRename) return;
        actions.onRename(node.path);
        break;
      case 'ContextMenu':
        openMenu(row, rowElement);
        break;
      case 'F10':
        if (!event.shiftKey) return;
        openMenu(row, rowElement);
        break;
      default: {
        // Type-ahead: the next row whose name starts with this letter.
        if (event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey) return;
        const letter = event.key.toLowerCase();
        for (let step = 1; step <= rows.length; step += 1) {
          const candidate = rows[(index + step) % rows.length];
          if (candidate.kind === 'node' && candidate.node.name.toLowerCase().startsWith(letter)) {
            moveTo((index + step) % rows.length);
            break;
          }
        }
      }
    }
    event.preventDefault();
  }

  // The root counts as expanded in useFileTree; it has no row to close.
  const openFolders = expanded.filter(path => path !== root);
  const collapseAll = () => {
    for (const path of openFolders) onToggle(path);
  };

  return (
    <>
      <PaneHeader
        title={label}
        meta={count}
        actions={(
          <>
            {headerActions}
            <Button
              appearance="subtle"
              size="small"
              icon={<ArrowCollapseAll16Regular />}
              aria-label="Collapse all folders"
              title="Collapse all folders"
              disabled={openFolders.length === 0}
              onClick={collapseAll}
            />
          </>
        )}
      />
      <div ref={scrollRef} {...VIRTUAL_SCROLLER_PROPS} className="pb-pane__scroll">
        {rootNode?.error ? (
          <Text size={200} style={{ display: 'block', padding: 12 }}>Could not open this folder: {rootNode.error}</Text>
        ) : (
          <div role="tree" aria-label={label} className="pb-tree" onKeyDown={onKeyDown}>
            <div role="none" aria-hidden="true" style={{ height: before }} />
            {virtualItems.map(item => {
              const row = rows[item.index];
              const value = visibleRowValue(row);
              return (
                <TreeRow
                  key={item.key}
                  row={row}
                  index={item.index}
                  selected={row.kind === 'node' && row.node.path === selectedPath}
                  open={openSet.has(value)}
                  tabbable={item.index === renderedTabStop}
                  actions={actions}
                  measure={virtual.measureElement}
                  onActivate={activate}
                  onFocusRow={setFocused}
                  onContextMenu={openMenu}
                />
              );
            })}
            <div role="none" aria-hidden="true" style={{ height: after }} />
          </div>
        )}
      </div>
      {menu && (
        <RowMenu
          node={menu.node}
          actions={actions}
          target={menu.target}
          onClose={restoreFocus => {
            const target = menu.target;
            setMenu(null);
            if (!restoreFocus) return;
            // Dismissed without an action. The menu has no trigger to hand
            // focus back to, so give it to the row, unless focus already
            // went somewhere (an outside click lands where it was aimed).
            requestAnimationFrame(() => {
              const active = document.activeElement;
              const lost = active === null || active === document.body;
              if (lost && target.isConnected) target.focus();
            });
          }}
        />
      )}
    </>
  );
}
