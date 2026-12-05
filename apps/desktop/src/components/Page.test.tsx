import { afterEach, describe, it, expect, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { Page } from './Page.tsx';

describe('Page', () => {
  it('renders the header outside the body so it cannot scroll with it', () => {
    render(<Page header={<span>Title</span>}><p>content</p></Page>);

    const header = screen.getByTestId('page-header');
    const body = screen.getByTestId('page-body');
    expect(header).toContainElement(screen.getByText('Title'));
    expect(body).toContainElement(screen.getByText('content'));
    expect(header).not.toContainElement(body);
    expect(body).not.toContainElement(header);
    expect(header.nextElementSibling).toBe(body);
  });

  it('fills the available height and pins a header with a hairline under it', () => {
    render(<Page header="Title">x</Page>);

    expect(screen.getByTestId('page')).toHaveStyle({ display: 'flex', flexDirection: 'column', height: '100%' });
    const header = screen.getByTestId('page-header');
    expect(header).toHaveStyle({ flexShrink: '0' });
    // Compared as strings: jsdom lower-cases custom-property names in computed styles.
    // The PlainBytes page head sits on the page's own ground: no fill, a hairline.
    expect(header.style.background).toBe('');
    expect(header.style.borderBottom.toLowerCase()).toBe('1px solid var(--line)');
    expect(header.style.position).not.toBe('sticky');
  });

  it('makes the body the scroll container by default', () => {
    render(<Page header="Title">x</Page>);

    expect(screen.getByTestId('page-body')).toHaveStyle({ flex: '1', overflow: 'auto', padding: '16px' });
  });

  it('lets a fill body lay out its own scrollers without scrolling itself', () => {
    render(<Page header="Title" body="fill">x</Page>);

    const body = screen.getByTestId('page-body');
    expect(body).toHaveStyle({ flex: '1', display: 'flex', flexDirection: 'column', padding: '16px' });
    expect(body).not.toHaveStyle({ overflow: 'auto' });
  });
});

describe('Page at narrow widths', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('tightens padding and lets the header wrap', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener() {}, removeEventListener() {} }));
    render(<Page header="Title">x</Page>);
    expect(screen.getByTestId('page-header')).toHaveStyle({ padding: '8px 12px', flexWrap: 'wrap' });
    expect(screen.getByTestId('page-body')).toHaveStyle({ padding: '12px' });
  });

  it('keeps the wide padding otherwise', () => {
    render(<Page header="Title">x</Page>);
    expect(screen.getByTestId('page-header')).toHaveStyle({ padding: '12px 16px' });
    expect(screen.getByTestId('page-body')).toHaveStyle({ padding: '16px' });
  });
});
