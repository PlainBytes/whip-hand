import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { PbSpinner } from './PbSpinner.tsx';

describe('PbSpinner', () => {
  it('draws the hexagon at 16px and hides it from readers when it has no word', () => {
    const { container } = render(<PbSpinner />);
    const svg = container.querySelector('svg')!;
    expect(svg.getAttribute('class')).toBe('pb-spin pb-spin-hex');
    expect(svg).toHaveAttribute('aria-hidden', 'true');
    expect(svg.querySelectorAll('polygon')).toHaveLength(2);
  });

  it('names itself when the word is only for readers', () => {
    render(<PbSpinner size="m" aria-label="Running" />);
    const svg = screen.getByRole('img', { name: 'Running' });
    expect(svg.getAttribute('class')).toContain('pb-spin--m');
  });

  it('shows a word beside it as a status', () => {
    const { container } = render(<PbSpinner shape="rhombi" size="l" label="Connecting…" />);
    expect(screen.getByRole('status')).toHaveTextContent('Connecting…');
    const svg = container.querySelector('svg')!;
    expect(svg.getAttribute('class')).toBe('pb-spin pb-spin-rhombi pb-spin--l');
    expect(svg).toHaveAttribute('aria-hidden', 'true');
    expect(svg.querySelectorAll('path')).toHaveLength(3);
  });
});
