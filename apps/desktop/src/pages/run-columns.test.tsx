import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import type { RunSummary } from '../agent/client.ts';
import { formatStarted, runColumns, StartedAt } from './run-columns.tsx';

// Local times, so the cases hold in any time zone the tests run in.
const NOW = new Date(2026, 10, 26, 18, 30);
const at = (...parts: [number, number, number, number?, number?]) => new Date(...(parts as [number, number, number, number, number])).toISOString();

describe('formatStarted', () => {
  it.each([
    ['today, as a time', at(2026, 10, 26, 14, 12), '14:12'],
    ['today, padded', at(2026, 10, 26, 9, 5), '09:05'],
    ['today, just after midnight', at(2026, 10, 26, 0, 0), '00:00'],
    ['yesterday, just before midnight, as a date', at(2026, 10, 25, 23, 59), '25 Nov 2026'],
    ['earlier this year', at(2026, 0, 3, 8, 0), '3 Jan 2026'],
    ['September as Sep', at(2026, 8, 14, 12, 0), '14 Sep 2026'],
    ['another year', at(2025, 11, 31, 22, 0), '31 Dec 2025'],
    ['the same day and month of another year', at(2025, 10, 26, 14, 12), '26 Nov 2025'],
  ])('%s', (_name, value, expected) => {
    expect(formatStarted(value, NOW)).toBe(expected);
  });

  it.each([
    ['missing', undefined],
    ['not a string', 1764170000000],
    ['not a date', 'yesterday'],
  ])('writes a dash when the value is %s', (_name, value) => {
    expect(formatStarted(value, NOW)).toBe('—');
  });
});

describe('StartedAt', () => {
  it('shows the date in mono with the full local time on hover', () => {
    const value = at(2025, 10, 26, 14, 12);
    render(<StartedAt value={value} />);
    const shown = screen.getByText('26 Nov 2025');
    expect(shown.style.fontFamily).toBe('var(--font-mono)');
    expect(shown.title).toBe(new Date(value).toLocaleString());
  });

  it('shows a dash with no tooltip when the value is unknown', () => {
    render(<StartedAt value={null} />);
    expect(screen.getByText('—').title).toBe('');
  });
});

describe('the duration column', () => {
  it('sets the duration in mono', () => {
    const run = {
      runId: 'r1', runDir: '/ws/.whiphand/runs/r1', status: 'succeeded', workflow: 'demo',
      startedAt: '2026-01-01T00:00:00Z', endedAt: '2026-01-01T00:01:30Z',
    } as RunSummary;
    const column = runColumns<RunSummary>(new Set()).find(c => c.columnId === 'duration')!;
    render(<>{column.renderCell(run)}</>);
    expect(screen.getByText('1m 30s').style.fontFamily).toBe('var(--font-mono)');
  });
});
