import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { WorkspaceDot } from './WorkspaceDot.tsx';

describe('WorkspaceDot', () => {
  it('is a PlainBytes swatch, sized by the stylesheet unless asked', () => {
    const { container } = render(<WorkspaceDot path="/repos/alpha" />);
    const dot = container.firstChild as HTMLElement;
    expect(dot).toHaveClass('pb-swatch');
    expect(dot.style.width).toBe('');
    const big = render(<WorkspaceDot path="/repos/alpha" size={16} />).container.firstChild as HTMLElement;
    expect(big.style.width).toBe('16px');
  });

  it('paints one workspace one colour by its identity key, whatever path it was opened by', () => {
    const paint = (path: string) => (render(<WorkspaceDot path={path} identityKey="c:/program files/proj" />)
      .container.firstChild as HTMLElement).style.getPropertyValue('--cat');
    expect(paint('C:\\PROGRA~1\\Proj')).not.toBe('');
    expect(paint('C:\\PROGRA~1\\Proj')).toBe(paint('C:\\Program Files\\Proj'));
  });
});
