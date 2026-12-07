import { Text } from '@fluentui/react-components';

/**
 * What a spend figure is made of (`usageBreakdown`): the token counts, then
 * each model's cost and tokens, one line each. For a tooltip or a popover,
 * never on the strip itself — the strip shows the totals only. Callers render
 * it only when there are lines, so no surface grows an empty breakdown.
 */
export function UsageBreakdown({ lines, 'data-testid': testId }: { lines: readonly string[]; 'data-testid'?: string }) {
  return (
    <div data-testid={testId} style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
      {lines.map(line => <Text key={line} size={200}>{line}</Text>)}
    </div>
  );
}
