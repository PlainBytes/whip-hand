/**
 * The run page's Costs tab: what the run spent by total, by model and by step
 * execution. A figure nobody reported reads `—`, never 0.
 */
import { Text } from '@fluentui/react-components';
import { MoneyRegular } from '@fluentui/react-icons';
import type { CostReport } from '../lib/spend.ts';
import { formatTokens, formatUsd } from '../shared/format.ts';
import { totalTokens } from '../shared/log-rows.ts';
import { EmptyState } from './EmptyState.tsx';

function figure(n: number | undefined, format: (n: number) => string = String): string {
  return n === undefined ? '—' : format(n);
}

const usd = (n: number | undefined) => figure(n, formatUsd);
const tokens = (n: number | undefined) => figure(n, formatTokens);

const TOKEN_HEADS = ['Input', 'Cache read', 'Cache write', 'Output'];

/** One table in its own horizontal scroller, so a narrow window never scrolls the page sideways. */
function CostTable({ title, text, numbers, rows }: {
  title: string;
  /** Heads of the leading word columns, then of the right-aligned number columns. */
  text: string[];
  numbers: string[];
  rows: { key: string; text: string[]; numbers: string[] }[];
}) {
  return (
    <section style={{ display: 'flex', flexDirection: 'column', gap: 4, minWidth: 0 }}>
      <Text weight="semibold">{title}</Text>
      <div style={{ overflowX: 'auto' }}>
        <table className="pb-table wh-costs" aria-label={title}>
          <thead>
            <tr>
              {text.map(head => <th key={head} scope="col">{head}</th>)}
              {numbers.map(head => <th key={head} scope="col" className="num">{head}</th>)}
            </tr>
          </thead>
          <tbody>
            {rows.map(row => (
              <tr key={row.key}>
                {row.text.map((cell, i) => <td key={text[i]}>{cell}</td>)}
                {row.numbers.map((cell, i) => <td key={numbers[i]} className="num">{cell}</td>)}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

export function CostsPanel({ report }: { report: CostReport }) {
  const { total, models, steps } = report;
  if (Object.keys(total).length === 0 && steps.length === 0) {
    return <EmptyState icon={<MoneyRegular />}>No spend reported for this run.</EmptyState>;
  }
  const figures: [string, string][] = [
    ['Cost', usd(total.costUsd)],
    ['Input tokens', tokens(total.inputTokens)],
    ['Cache read tokens', tokens(total.cacheReadTokens)],
    ['Cache write tokens', tokens(total.cacheWriteTokens)],
    ['Output tokens', tokens(total.outputTokens)],
    ['All tokens', tokens(totalTokens(total))],
    ...(total.premiumRequests === undefined
      ? []
      : [['Premium requests', String(total.premiumRequests)] as [string, string]]),
  ];
  return (
    // Fills the tab and scrolls inside it, as the Logs feed does.
    <div style={{ flex: 1, minWidth: 0, minHeight: 0, overflowY: 'auto', display: 'flex', flexDirection: 'column', gap: 16 }}>
      {/* A flex column would otherwise squeeze its children to fit rather than scroll. */}
      <section style={{ display: 'flex', flexDirection: 'column', gap: 4, flexShrink: 0 }}>
        <Text weight="semibold">Run total</Text>
        <dl className="wh-costs-total" data-testid="costs-total">
          {figures.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
        <Text size={200} style={{ color: 'var(--colorNeutralForeground3)' }}>
          Cache reads re-count the conversation context on every turn, and cost far less per token than input.
        </Text>
      </section>
      {models.length > 0 && (
        <div style={{ flexShrink: 0 }}>
          <CostTable
            title="By model"
            text={['Model']}
            numbers={['Cost', ...TOKEN_HEADS]}
            rows={models.map(m => ({
              key: m.model,
              text: [m.model],
              numbers: [
                usd(m.costUsd), tokens(m.inputTokens), tokens(m.cacheReadTokens),
                tokens(m.cacheWriteTokens), tokens(m.outputTokens),
              ],
            }))}
          />
        </div>
      )}
      <div style={{ flexShrink: 0 }}>
        <CostTable
          title="By step"
          text={['Step', 'Runner / model']}
          numbers={['Cost', 'Turns', ...TOKEN_HEADS, 'Premium requests']}
          rows={steps.map(s => ({
            key: s.key,
            text: [s.label, `${s.runner ?? '—'} / ${s.model ?? '—'}`],
            numbers: [
              usd(s.costUsd), figure(s.turns), tokens(s.inputTokens), tokens(s.cacheReadTokens),
              tokens(s.cacheWriteTokens), tokens(s.outputTokens), figure(s.premiumRequests),
            ],
          }))}
        />
      </div>
    </div>
  );
}
