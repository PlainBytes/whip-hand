/**
 * The one switch the phone layout keys off: viewport width, not host. A
 * narrow desktop window gets it too, and a wide browser tab does not.
 */
import { useSyncExternalStore } from 'react';

export const NARROW_MAX_WIDTH = 720;
/** Where a split view stops splitting (the PlainBytes SplitView rule). */
export const SPLIT_NARROW_MAX_WIDTH = 600;

const query = (maxWidth: number) => `(max-width: ${maxWidth}px)`;

/** jsdom (vitest) doesn't implement matchMedia, so there it is never narrow. */
function supported(): boolean {
  return typeof window !== 'undefined' && typeof window.matchMedia === 'function';
}

function subscriber(maxWidth: number) {
  return (onChange: () => void): (() => void) => {
    if (!supported()) return () => {};
    const mql = window.matchMedia(query(maxWidth));
    mql.addEventListener('change', onChange);
    return () => mql.removeEventListener('change', onChange);
  };
}

function snapshot(maxWidth: number) {
  return (): boolean => supported() && window.matchMedia(query(maxWidth)).matches;
}

const subscribers = new Map<number, ReturnType<typeof subscriber>>();
const snapshots = new Map<number, ReturnType<typeof snapshot>>();

/** True at or below `maxWidth` (default: the app-wide phone layout). */
export function useNarrowLayout(maxWidth: number = NARROW_MAX_WIDTH): boolean {
  // Stable per width, so useSyncExternalStore does not resubscribe each render.
  if (!subscribers.has(maxWidth)) {
    subscribers.set(maxWidth, subscriber(maxWidth));
    snapshots.set(maxWidth, snapshot(maxWidth));
  }
  return useSyncExternalStore(subscribers.get(maxWidth)!, snapshots.get(maxWidth)!, () => false);
}
