import type { ReactNode } from 'react';

/**
 * Text set in mono where it sits in prose: times, dates and durations, next
 * to their words (`@plainbytes/ui` DataTable). Only the face changes; the
 * size and colour stay the caller's, so it fits a 10px caption as well as a
 * table cell. Never wraps.
 */
export function Mono({ children, title }: { children: ReactNode; title?: string }) {
  return <span style={MONO} title={title}>{children}</span>;
}

const MONO = { fontFamily: 'var(--font-mono)', whiteSpace: 'nowrap' } as const;
