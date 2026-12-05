import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { PaneHeader } from './PaneHeader.tsx';
import { SplitView } from './SplitView.tsx';

function split(showMain: boolean, onBack = vi.fn()) {
  render(
    <SplitView
      side={<div>the side</div>}
      main={<><PaneHeader title="Preview" /><div>the main</div></>}
      storageKey="test.splitWidth"
      showMain={showMain}
      onBack={onBack}
      data-testid="split"
    />,
  );
  return onBack;
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

describe('SplitView', () => {
  it('wide: one frame, a sunken side pane, the divider, then the main pane', () => {
    split(false);
    const frame = screen.getByTestId('split');
    expect(frame).toHaveClass('pb-split');
    const side = screen.getByText('the side').parentElement!;
    const main = screen.getByText('the main').parentElement!;
    expect(side).toHaveClass('pb-pane', 'pb-pane--side');
    expect(main).toHaveClass('pb-pane', 'pb-pane--main');
    expect(side.nextElementSibling).toBe(screen.getByRole('separator'));
    expect(screen.getByRole('separator').nextElementSibling).toBe(main);
    expect(side).toHaveStyle({ width: '280px' });
    expect(screen.queryByRole('button', { name: 'Back to files' })).not.toBeInTheDocument();
  });

  describe('narrow', () => {
    const narrow = () => vi.stubGlobal('matchMedia', (q: string) => ({
      matches: q === '(max-width: 600px)', addEventListener() {}, removeEventListener() {},
    }));

    it('shows only the side pane until there is something to show', () => {
      narrow();
      split(false);
      expect(screen.getByText('the side')).toBeInTheDocument();
      expect(screen.queryByText('the main')).not.toBeInTheDocument();
      expect(screen.queryByRole('separator')).not.toBeInTheDocument();
    });

    it('replaces it with the main pane, whose header starts with ← Files', () => {
      narrow();
      const onBack = split(true);
      expect(screen.queryByText('the side')).not.toBeInTheDocument();
      const back = screen.getByRole('button', { name: 'Back to files' });
      expect(back).toHaveTextContent('Files');
      expect(back.closest('.pb-panehead')).toHaveTextContent('Preview');
      fireEvent.click(back);
      expect(onBack).toHaveBeenCalledOnce();
    });
  });
});
