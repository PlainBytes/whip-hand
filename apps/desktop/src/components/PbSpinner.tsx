import type { CSSProperties } from 'react';

/**
 * The PlainBytes spinner, drawn from the logo (`@plainbytes/ui` Spinner):
 * a dash running round the hexagon for one thing that is running, or three
 * rhombi lighting in turn for background work with no single subject
 * (connecting, syncing). Indigo, or whatever `color` it is given; both shapes
 * stand still under `prefers-reduced-motion`.
 *
 * Always paired with a word: pass `label` to show it beside the spinner, or
 * `aria-label` when the word is elsewhere and only a reader needs it. With
 * neither, the spinner is hidden from readers, for a busy button whose own
 * label already says what is happening ("Saving").
 *
 * Sizes: `s` 16px inline and in buttons, `m` 20px for status marks and
 * toolbars, `l` 32px for a pane that is loading. Never Fluent's `Spinner`.
 */
export interface PbSpinnerProps {
  size?: 's' | 'm' | 'l';
  shape?: 'hex' | 'rhombi';
  /** A word shown beside the spinner, e.g. "Loading…". */
  label?: string;
  /** The accessible name when no word is shown, e.g. "Running". */
  'aria-label'?: string;
  style?: CSSProperties;
}

const HEX = '12,2 20.66,7 20.66,17 12,22 3.34,17 3.34,7';

export function PbSpinner({ size = 's', shape = 'hex', label, 'aria-label': ariaLabel, style }: PbSpinnerProps) {
  const named = !label && ariaLabel;
  const svg = (
    <svg
      className={`pb-spin pb-spin-${shape}${size === 's' ? '' : ` pb-spin--${size}`}`}
      viewBox="0 0 24 24"
      {...(named ? { role: 'img', 'aria-label': ariaLabel } : { 'aria-hidden': true })}
      style={label ? undefined : style}
    >
      {shape === 'hex' ? (
        <>
          <polygon className="t" pathLength={100} points={HEX} />
          <polygon className="r" pathLength={100} points={HEX} />
        </>
      ) : (
        <>
          <path d="M12 1.5 18 5 12 8.5 6 5Z" />
          <path d="M12 8.5 18 12 12 15.5 6 12Z" />
          <path d="M12 15.5 18 19 12 22.5 6 19Z" />
        </>
      )}
    </svg>
  );
  if (!label) return svg;
  return (
    <span role="status" style={{ display: 'inline-flex', alignItems: 'center', gap: 8, ...style }}>
      {svg}
      <span>{label}</span>
    </span>
  );
}
