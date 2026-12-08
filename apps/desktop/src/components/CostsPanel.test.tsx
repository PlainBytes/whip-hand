import { describe, expect, it } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { CostsPanel } from './CostsPanel.tsx';
import { costReport } from '../lib/spend.ts';
import { step } from '../test/step-fixture.ts';

const cells = (table: HTMLElement, row: number) =>
  within(within(table).getAllByRole('row')[row]).getAllByRole('cell').map(cell => cell.textContent);

describe('CostsPanel', () => {
  it('lists the total, each model and each step, with a dash for what nobody reported', () => {
    render(<CostsPanel report={costReport([
      step({ id: 'plan', status: 'done', runner: 'claude', model: 'opus', progress: {
        turns: 1, costUsd: 0.5, inputTokens: 1_000, outputTokens: 200,
        modelUsage: { opus: { inputTokens: 1_000, outputTokens: 200, costUsd: 0.5 } },
      } }),
      step({ id: 'check', status: 'done', runner: 'copilot', progress: { turns: 2, premiumRequests: 3 } }),
    ])} />);
    expect([...screen.getByTestId('costs-total').children].map(c => c.textContent)).toEqual([
      'Cost$0.50', 'Input tokens1k', 'Cache read tokens—', 'Cache write tokens—', 'Output tokens200',
      'All tokens1.2k', 'Premium requests3',
    ]);
    expect(cells(screen.getByRole('table', { name: 'By model' }), 1))
      .toEqual(['opus', '$0.50', '1k', '—', '—', '200']);
    const steps = screen.getByRole('table', { name: 'By step' });
    expect(cells(steps, 1)).toEqual(['plan', 'claude / opus', '$0.50', '1', '1k', '—', '—', '200', '—']);
    expect(cells(steps, 2)).toEqual(['check', 'copilot / —', '—', '2', '—', '—', '—', '—', '3']);
    expect(screen.getByText(/Cache reads re-count the conversation context/)).toBeInTheDocument();
  });

  it('leaves out the premium requests total and the model table when there are none', () => {
    render(<CostsPanel report={costReport([step({ id: 'plan', status: 'done', progress: { costUsd: 0.5 } })])} />);
    expect(screen.getByTestId('costs-total')).not.toHaveTextContent('Premium');
    expect(screen.queryByRole('table', { name: 'By model' })).not.toBeInTheDocument();
  });

  it('says so when no spend was reported', () => {
    render(<CostsPanel report={costReport([step({ id: 'plan', status: 'pending' })])} />);
    expect(screen.getByTestId('empty-state')).toHaveTextContent('No spend reported for this run.');
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
  });
});
