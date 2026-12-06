/**
 * Whether the app is currently rendering dark. Extracted from App.tsx so
 * anything that has to match the theme by value rather than by CSS token —
 * mermaid, which renders an SVG with baked-in colours — can read the same
 * answer the FluentProvider does.
 */
import { useEffect, useLayoutEffect, useState } from 'react';
import { useAppStore } from '../state/store.ts';

/** jsdom (vitest) doesn't implement matchMedia, so this degrades to light mode there. */
function usePrefersDarkMode(): boolean {
  const supported = typeof window !== 'undefined' && typeof window.matchMedia === 'function';
  const [prefersDark, setPrefersDark] = useState(
    () => supported && window.matchMedia('(prefers-color-scheme: dark)').matches,
  );

  useEffect(() => {
    if (!supported) return;
    const mql = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => setPrefersDark(mql.matches);
    mql.addEventListener('change', onChange);
    return () => mql.removeEventListener('change', onChange);
  }, [supported]);

  return prefersDark;
}

export function useDarkTheme(): boolean {
  const prefersDark = usePrefersDarkMode();
  const themePref = useAppStore(state => state.appState?.theme ?? 'system');
  return themePref === 'system' ? prefersDark : themePref === 'dark';
}

/**
 * Puts the resolved theme on <html> as `data-theme`, so the PlainBytes
 * tokens.css variables (the pb-* classes, the workspace `--cat-*` colours,
 * the highlight.js colours) match the Fluent theme, including when the user
 * forces Light or Dark instead of following the system.
 */
export function useDocumentTheme(dark: boolean): void {
  // A layout effect, not a passive one: it runs before the browser paints,
  // so no frame shows Fluent in one theme and the pb-* surfaces in the other.
  useLayoutEffect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  }, [dark]);
}
