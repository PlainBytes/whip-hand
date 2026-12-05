/**
 * How a workspace presents itself: its short label, its colour, and the
 * order and filtering of the switcher's list. Pure and free of React so it
 * can be unit-tested directly.
 */
import type { RecentWorkspace } from '../shared/protocol.gen.ts';
import { sameWorkspace, type WorkspaceRef } from '../shared/path-form.ts';

/** The last path segment, tolerating trailing separators and either style. */
export function basename(path: string): string {
  return path.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || path;
}

/**
 * The PlainBytes identity colours (`cat-1` … `cat-8` from @plainbytes/ui's
 * tokens.css). They exist for exactly this, "which workspace", and are tuned
 * per theme so a square painted with one stays legible on either surface.
 * They are kept apart from the signal colours, so a workspace never reads as
 * "this workspace failed".
 */
const WORKSPACE_COLOR_VARS = [
  '--cat-1', '--cat-2', '--cat-3', '--cat-4',
  '--cat-5', '--cat-6', '--cat-7', '--cat-8',
] as const;

/**
 * FNV-1a over the string's UTF-16 code units. Math.imul keeps the multiply
 * exactly 32-bit, so a string yields the same colour on every platform and in
 * every session — no Date, no Math.random, no locale.
 */
function hashPath(path: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < path.length; i++) {
    h ^= path.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h;
}

/**
 * The CSS custom property name (not a resolved colour) for this workspace.
 * Hashes the agent's identity key when there is one, so a workspace is one
 * colour however it was spelled; the path is all an entry without a key has.
 */
export function workspaceColorVar(path: string, identityKey?: string): string {
  return WORKSPACE_COLOR_VARS[hashPath(identityKey ?? path) % WORKSPACE_COLOR_VARS.length];
}

/**
 * Pinned first, each block keeping the list's own recency order. The
 * persisted order stays pure recency (see the agent's touchRecent) — pinning
 * is presentation, and lives here.
 */
export function sortWorkspaces<T extends RecentWorkspace>(recents: readonly T[]): T[] {
  return [...recents.filter(r => r.pinned), ...recents.filter(r => !r.pinned)];
}

/**
 * Case-insensitive match on the label first, then anywhere in the path, so
 * typing a project name ranks its workspace above one that merely lives
 * under a directory of that name. Preserves the input order within each
 * rank, so a pinned-first list stays pinned-first.
 */
export function filterWorkspaces(
  recents: readonly RecentWorkspace[], query: string,
): RecentWorkspace[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...recents];
  const labelMatch = recents.filter(r => basename(r.path).toLowerCase().includes(q));
  const pathOnly = recents.filter(
    r => !basename(r.path).toLowerCase().includes(q) && r.path.toLowerCase().includes(q),
  );
  return [...labelMatch, ...pathOnly];
}

const isOpen = (entry: RecentWorkspace, open: WorkspaceRef | null) =>
  open !== null && sameWorkspace({ path: entry.path, identityKey: entry.identityKey }, open);

/** The most recently used workspace other than the open one, if any. */
export function previousWorkspace(
  recents: readonly RecentWorkspace[], open: WorkspaceRef | null,
): RecentWorkspace | undefined {
  return recents.find(r => !isOpen(r, open));
}

/** The Nth (1-based) pinned workspace in switcher order; undefined when absent or already open. */
export function nthPinnedWorkspace(
  recents: readonly RecentWorkspace[], n: number, open: WorkspaceRef | null,
): RecentWorkspace | undefined {
  const entry = sortWorkspaces(recents.filter(r => r.pinned))[n - 1];
  return entry === undefined || isOpen(entry, open) ? undefined : entry;
}
