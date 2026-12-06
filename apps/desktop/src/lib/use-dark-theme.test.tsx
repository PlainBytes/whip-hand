import { afterEach, describe, expect, it } from 'vitest';
import { useLayoutEffect } from 'react';
import { cleanup, render } from '@testing-library/react';
import { useDocumentTheme } from './use-dark-theme.ts';

function Themed({ dark }: { dark: boolean }) {
  useDocumentTheme(dark);
  return null;
}

/** Reads `data-theme` where the browser is about to paint: in a layout effect. */
function Probe({ seen }: { seen: string[] }) {
  useLayoutEffect(() => {
    seen.push(document.documentElement.dataset.theme ?? '');
  });
  return null;
}

afterEach(() => {
  cleanup();
  delete document.documentElement.dataset.theme;
});

describe('useDocumentTheme', () => {
  // The pb-* surfaces read data-theme while Fluent reads the theme object it
  // was rendered with: if data-theme lags a frame, that frame paints in two
  // themes at once, the flash a forced Light or Dark showed on launch.
  it('sets data-theme before the browser paints', () => {
    const seen: string[] = [];
    const { rerender } = render(<><Themed dark /><Probe seen={seen} /></>);
    rerender(<><Themed dark={false} /><Probe seen={seen} /></>);
    expect(seen).toEqual(['dark', 'light']);
  });
});
