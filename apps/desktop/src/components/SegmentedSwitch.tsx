/**
 * The PlainBytes segmented switch (`pb-seg`): two or three views of the same
 * thing (Rendered/Source, Unified/Side by side), in a pane header. Toggle
 * buttons in a labelled group, the chosen one `aria-pressed`. Never more than
 * three options; anything longer is a select.
 */
export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

export interface SegmentedSwitchProps<T extends string> {
  /** The group's accessible name, such as "View". */
  label: string;
  options: readonly [SegmentedOption<T>, SegmentedOption<T>] | readonly [SegmentedOption<T>, SegmentedOption<T>, SegmentedOption<T>];
  value: T;
  onChange: (value: T) => void;
  'data-testid'?: string;
}

export function SegmentedSwitch<T extends string>({ label, options, value, onChange, 'data-testid': testId }: SegmentedSwitchProps<T>) {
  return (
    <span role="group" aria-label={label} className="pb-seg" data-testid={testId}>
      {options.map(option => (
        <button
          key={option.value}
          type="button"
          className="pb-seg__opt"
          aria-pressed={option.value === value}
          onClick={() => { if (option.value !== value) onChange(option.value); }}
        >
          {option.label}
        </button>
      ))}
    </span>
  );
}
