/**
 * The screen a decision gets when the run is blocked on a human.
 *
 * It takes the run page's tabs' place rather than floating over them, and that
 * is a correctness choice, not a styling one. Fluent's Dialog is a tabster
 * Modalizer, and RunDetailPage already keeps three of them mounted-but-closed
 * (cancel, rename, delete — each gated by the surrounding condition, not by
 * its own open state). A Dialog here would be a fourth, *open*, on top of
 * three inert ones: precisely the registration race App.tsx documents and goes
 * as far as enforcing an exclusion against. It would also stack with
 * FilePreview's own save-conflict dialog, which this pane can raise.
 *
 * The page hides the tabs with `display: none` rather than unmounting them —
 * a review can arrive while an artifact is open in edit mode, and throwing
 * those edits away is not this screen's business. That costs nothing here:
 * `display: none` is out of the tab order and out of the accessibility tree,
 * so there is still nothing behind to tab into, and so still nothing to trap.
 * Correctness out of the DOM instead of out of tabster.
 *
 * Escape deliberately does nothing. The run cannot proceed until this is
 * answered, so a keystroke that silently discarded the review would be data
 * loss wearing a convenience costume; leaving is the explicit button.
 *
 * The header is one row, and stays one row. Everything above the rail is space
 * taken from the change set, which is the thing this screen exists to show —
 * so the step's `instructions` hang off the badge as a tooltip rather than
 * occupying a block of their own. They are usually a sentence restating what
 * the rail already lists, and an author with something longer to say has the
 * artifacts for it.
 */
import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Button, Field, Text, Textarea, Tooltip,
} from '@fluentui/react-components';
import { ArrowLeft20Regular, ArrowClockwise16Regular } from '@fluentui/react-icons';
import { AttentionBadge } from '../components/AttentionBadge.tsx';
import { EmptyState } from '../components/EmptyState.tsx';
import { FilePreview, type DocContext } from '../components/FilePreview.tsx';
import { FileSystemProvider } from '../files/fs-context.tsx';
import type { FileSystemPort } from '../files/fs-port.ts';
import { DiffFileList } from '../diff/DiffFileList.tsx';
import { DiffFileView } from '../diff/DiffFileView.tsx';
import type { WorkingDiff } from '../diff/types.ts';
import { DIFF_SOURCE_ID, type ReviewRequest } from './model.ts';
import { SplitView } from '../components/SplitView.tsx';
import { PaneHeader } from '../components/PaneHeader.tsx';
import { SPLIT_NARROW_MAX_WIDTH, useNarrowLayout } from '../lib/use-narrow-layout.ts';
import type { FileComment, ManualChoice } from '../shared/types.ts';
import { errorMessage } from '../lib/error-message.ts';
import { PbSpinner } from '../components/PbSpinner.tsx';
import { PbMessageBar } from '../components/PbMessageBar.tsx';

/** The rail width the Files browser and the Artifacts tab both use. */
const RAIL_WIDTH = 320;


export interface ReviewOverlayProps {
  request: ReviewRequest;
  /** null while loading; `null` files means "not a git repo". */
  diff: WorkingDiff | null;
  diffLoading: boolean;
  diffError: string | null;
  onRefreshDiff: () => void;
  onClose: () => void;
  onResolve: (choice: ManualChoice, note?: string, comments?: FileComment[]) => Promise<void>;
  /** The artifact filesystem RunDetailPage already builds for this run. */
  fs: FileSystemPort;
  docContext?: DocContext;
}

export function ReviewOverlay({
  request, diff, diffLoading, diffError, onRefreshDiff, onClose, onResolve, fs, docContext,
}: ReviewOverlayProps) {
  const rootRef = useRef<HTMLDivElement | null>(null);
  const narrow = useNarrowLayout();
  /** The split view shows one pane at a time: the list must then carry the diff's state. */
  const splitNarrow = useNarrowLayout(SPLIT_NARROW_MAX_WIDTH);
  /** Narrow only: whether the detail (a diff or an artifact) is showing instead of the list. */
  const [detailOpen, setDetailOpen] = useState(false);

  const [sourceId, setSourceId] = useState<string>(() => request.sources[0]?.id ?? '');
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  /** Per-file comment drafts, keyed by path — a plain object so insertion order is "the order left". */
  const [comments, setComments] = useState<Record<string, string>>({});

  /**
   * A second question must not inherit the first one's draft — the same reset
   * ManualStepCard did, keyed on the review's own identity so a loop's next
   * iteration counts as a new question.
   */
  useEffect(() => {
    setSourceId(request.sources[0]?.id ?? '');
    setSelectedFile(null);
    setDetailOpen(false);
    setComments({});
  }, [request.key]);

  // Focus lands inside on open, so the keyboard is already here.
  useEffect(() => {
    rootRef.current?.focus();
  }, [request.key]);

  const source = request.sources.find(s => s.id === sourceId);
  const files = diff?.files ?? [];
  const activeFile = useMemo(
    () => files.find(f => f.path === selectedFile) ?? files[0],
    [files, selectedFile],
  );
  /** Loading, failed, not a repo, or no changes: there is no file to open. */
  const noDiffFile = diffLoading || diffError !== null || diff === null || activeFile === undefined;

  /** Blank drafts don't count as "commented" — they're not going in the artifact either. */
  const fileComments: FileComment[] = useMemo(
    () => Object.entries(comments)
      .filter(([, body]) => body.trim().length > 0)
      .map(([path, body]) => ({ path, body })),
    [comments],
  );
  const commentedPaths = useMemo(
    () => new Set(fileComments.map(c => c.path)),
    [fileComments],
  );

  function chooseSource(entry: ReviewRequest['sources'][number]): void {
    setSourceId(entry.id);
    // On a phone an artifact opens full width; the diff's own list is the list.
    if (entry.kind === 'artifact') setDetailOpen(true);
  }
  function chooseFile(path: string): void {
    setSelectedFile(path);
    setDetailOpen(true);
  }

  /** What the diff is doing when there is no file to show: one sentence, the same in either pane. */
  const diffStatus = diffLoading ? (
    <EmptyState action={<PbSpinner label="Reading the working tree…" />} />
  ) : diffError !== null ? (
    <PbMessageBar intent="error" data-testid="review-diff-error">Could not read the changes: {diffError}</PbMessageBar>
  ) : diff === null ? (
    // null means "not a git repo" — and only that. An empty list is
    // a different sentence, below.
    <EmptyState title="Not a git repository">This workspace isn&apos;t a git repository, so there is no diff to show.</EmptyState>
  ) : (
    <EmptyState>No changes in the working tree.</EmptyState>
  );

  const railContent = (
    <>
      <PaneHeader title="To review" />
      <div className="pb-pane__scroll">
        <div className="pb-tree" style={{ paddingBottom: 0 }}>
          {request.sources.map(entry => (
            <div
              key={entry.id}
              role="button"
              tabIndex={0}
              data-testid={`review-source-${entry.id}`}
              aria-pressed={entry.id === sourceId}
              className="pb-tree__row"
              onClick={() => chooseSource(entry)}
              onKeyDown={event => {
                if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault();
                  chooseSource(entry);
                }
              }}
              style={entry.id === sourceId ? { background: 'var(--surface-selected)' } : undefined}
            >
              <span className="pb-tree__name">{entry.label}</span>
              {entry.kind === 'diff' && diff !== null && (
                <span className="pb-tree__meta">{diff.files.length}</span>
              )}
            </div>
          ))}
        </div>

        {/*
          On a phone the list is all there is until a file is opened, and
          these states have no file to open: say what happened here, with
          Refresh, or the list would just be empty.
        */}
        {splitNarrow && source?.kind === 'diff' && noDiffFile && (
          <div
            data-testid="review-diff-status"
            style={{ padding: '12px 16px', display: 'flex', flexDirection: 'column', alignItems: 'flex-start', gap: 8 }}
          >
            {diffStatus}
            <Button
              appearance="secondary"
              icon={<ArrowClockwise16Regular />}
              data-testid="review-diff-refresh"
              disabled={diffLoading}
              title="Re-read the working tree"
              onClick={onRefreshDiff}
            >
              Refresh
            </Button>
          </div>
        )}
        {source?.kind === 'diff' && diff !== null && (
          <DiffFileList
            files={files}
            selectedPath={activeFile?.path ?? null}
            onSelect={chooseFile}
            filesTruncated={diff.filesTruncated}
            commentedPaths={commentedPaths}
          />
        )}
      </div>
    </>
  );
  const refresh = (
    <Button
      appearance="subtle"
      size="small"
      icon={<ArrowClockwise16Regular />}
      data-testid="review-diff-refresh"
      disabled={diffLoading}
      aria-label="Refresh"
      title="Re-read the working tree"
      onClick={onRefreshDiff}
    />
  );
  const mainContent = (
    <>
    {source === undefined ? (
      <EmptyState>Nothing was attached to this decision — read the instructions above.</EmptyState>
    ) : source.kind === 'artifact' ? (
      <FileSystemProvider fs={fs}>
        <FilePreview path={source.path} rootPath={request.root} onDirtyChange={() => {}} docContext={docContext} />
      </FileSystemProvider>
    ) : (
      /*
        Refresh is in every state's header, not only the happy path's: a
        failed read, a tree that changed under you, and an empty result are
        exactly the states where re-reading is the thing you want.
      */
      <div style={{ display: 'flex', flexDirection: 'column', flex: 1, minWidth: 0, minHeight: 0 }}>
        {noDiffFile ? (
          <>
            <PaneHeader title="Changes" actions={refresh} />
            <div style={{ padding: '12px 16px' }}>{diffStatus}</div>
          </>
        ) : (
          <>
            <DiffFileView file={activeFile} actions={refresh} />
            {request.capture?.perFile && (
              <div style={{ flexShrink: 0, padding: '8px 12px', borderTop: 'var(--hairline) solid var(--line)' }}>
                <FileCommentBox
                  key={activeFile.path}
                  path={activeFile.path}
                  value={comments[activeFile.path] ?? ''}
                  onChange={body => setComments(current => ({ ...current, [activeFile.path]: body }))}
                />
              </div>
            )}
          </>
        )}
      </div>
    )}
    </>
  );

  return (
    <div
      ref={rootRef}
      tabIndex={-1}
      data-testid="review-overlay"
      style={{ display: 'flex', flexDirection: 'column', flex: 1, minHeight: 0, outline: 'none' }}
    >
      <div
        style={{
          flexShrink: 0, display: 'flex', alignItems: 'center', gap: 12, flexWrap: 'wrap',
          paddingBottom: 8,
        }}
      >
        <Button
          appearance="secondary"
          icon={<ArrowLeft20Regular />}
          data-testid="review-close"
          onClick={onClose}
        >
          Back to run
        </Button>
        {/*
          The instructions hang off the badge rather than taking a block of
          their own. They are almost always one sentence restating what the
          rail already lists ("review the diff and the findings", beside a
          rail reading Changes / review.md), and this screen's whole point is
          vertical space for the change set. Focusable so the tooltip is not
          mouse-only, and `description` so a screen reader reads it as detail
          about the badge rather than as its name.
        */}
        <Tooltip content={request.instructions} relationship="description" withArrow>
          <span
            tabIndex={0}
            data-testid="review-instructions"
            style={{ display: 'inline-flex', borderRadius: 'var(--radius-s)' }}
          >
            <AttentionBadge label={request.badge} />
          </span>
        </Tooltip>
        <Text weight="semibold" size={400}>{request.title}</Text>
        {request.subtitle !== undefined && (
          <Text size={300} data-testid="review-subtitle" style={{ color: 'var(--colorNeutralForeground3)' }}>
            {request.subtitle}
          </Text>
        )}
      </div>

      <SplitView
        side={railContent}
        main={mainContent}
        storageKey="whiphand.review.railWidth"
        defaultSize={RAIL_WIDTH}
        label="Resize review list"
        showMain={detailOpen}
        onBack={() => setDetailOpen(false)}
        backLabel="To review"
        backName="Back to review"
      />

      <DecisionBar request={request} fileComments={fileComments} onResolve={onResolve} narrow={narrow} />
    </div>
  );
}

/**
 * Its own component so typing a note re-renders the bar and nothing else —
 * the diff pane beside it would otherwise re-parse its patch on every
 * keystroke.
 */
function DecisionBar({
  request, fileComments, onResolve, narrow,
}: {
  narrow: boolean;
  request: ReviewRequest;
  fileComments: FileComment[];
  onResolve: (choice: ManualChoice, note?: string, comments?: FileComment[]) => Promise<void>;
}) {
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState<ManualChoice | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setNote('');
    setBusy(null);
    setError(null);
  }, [request.key]);

  const capture = request.capture;
  const missingFor = (choice: ManualChoice): boolean =>
    capture !== undefined && capture.requiredFor.includes(choice) && note.trim().length === 0;

  async function resolve(choice: ManualChoice): Promise<void> {
    setBusy(choice);
    setError(null);
    try {
      await onResolve(
        choice,
        capture ? note.trim() : undefined,
        fileComments.length > 0 ? fileComments : undefined,
      );
    } catch (err) {
      setError(errorMessage(err));
      setBusy(null);
    }
  }

  return (
    <div
      data-testid="review-decision-bar"
      style={{
        flexShrink: 0, display: 'flex', flexDirection: 'column', gap: 8,
        paddingTop: 8,
        // On a phone the bar is the overlay's last flex row, so it stays
        // pinned under the scrolling list/diff; keep it above the home bar.
        ...(narrow ? { paddingBottom: 'env(safe-area-inset-bottom)', borderTop: '1px solid var(--colorNeutralStroke2)' } : null),
      }}
    >
      {error && (
        <PbMessageBar intent="error" data-testid="review-error">{error}</PbMessageBar>
      )}
      <div style={narrow ? { display: 'flex', flexDirection: 'column', gap: 8 } : { display: 'flex', alignItems: 'flex-end', gap: 12, flexWrap: 'wrap' }}>
        {capture && (
          <Field
            label={capture.label}
            required={capture.requiredFor.length > 0}
            hint={capture.requiredFor.length > 0 ? 'Saved as this step’s artifact.' : undefined}
            style={narrow ? { width: '100%' } : { flex: 1, minWidth: 240 }}
          >
            <Textarea
              value={note}
              rows={2}
              data-testid="review-note"
              onChange={(_e, data) => setNote(data.value)}
            />
          </Field>
        )}
        <div style={narrow ? { display: 'flex', flexDirection: 'column', gap: 8 } : { display: 'flex', alignItems: 'center', gap: 12, marginLeft: 'auto' }}>
          {/*
            Requesting changes is the consequential click, and the per-file
            comments are off-screen at that moment — so their count rides
            along right next to the button that sends them.
          */}
          {fileComments.length > 0 && (
            <Text size={200} data-testid="review-file-comment-count" style={{ color: 'var(--colorNeutralForeground3)' }}>
              {fileComments.length} file {fileComments.length === 1 ? 'comment' : 'comments'}
            </Text>
          )}
          <div style={{ display: 'flex', gap: 8 }}>
            {request.choices.map(choice => (
              <Button
                key={choice.value}
                appearance={choice.primary ? 'primary' : 'secondary'}
                data-testid={`review-choice-${choice.value}`}
                title={choice.hint}
                style={narrow ? { flex: 1, minWidth: 0 } : undefined}
                disabled={busy !== null || missingFor(choice.value)}
                icon={busy === choice.value ? <PbSpinner /> : undefined}
                onClick={() => void resolve(choice.value)}
              >
                {choice.label}
              </Button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}

/**
 * A per-file comment, collapsed to a one-line toggle by default and expanded
 * to a small `Textarea` on click — auto-expanded when the file already has a
 * comment, so it never hides feedback you have already left.
 */
function FileCommentBox({
  path, value, onChange,
}: { path: string; value: string; onChange: (body: string) => void }) {
  const [expanded, setExpanded] = useState(() => value.trim().length > 0);
  const narrow = useNarrowLayout();

  return (
    <div style={{ flexShrink: 0 }}>
      <Button
        appearance="subtle"
        size={narrow ? 'large' : 'small'}
        data-testid="review-comment-toggle"
        onClick={() => setExpanded(current => !current)}
        style={{
          width: '100%', justifyContent: 'flex-start', fontFamily: 'var(--fontFamilyMonospace)',
          ...(narrow ? { minHeight: 44, overflowWrap: 'anywhere' } : null),
        }}
      >
        {expanded ? '▾' : '▸'} Comment on <code>{path}</code>
      </Button>
      {expanded && (
        <Textarea
          value={value}
          rows={3}
          data-testid="review-file-comment"
          style={{ width: '100%' }}
          onChange={(_e, data) => onChange(data.value)}
        />
      )}
    </div>
  );
}
