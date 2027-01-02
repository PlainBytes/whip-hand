import type { KeyboardEventHandler } from 'react';
import { Combobox, Field, Link, Option, Text, type FieldProps } from '@fluentui/react-components';
import { useAgentClient } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import { refreshModelCatalog } from '../workflow-editor/use-harness-catalog.ts';

const SUBTLE = { color: 'var(--colorNeutralForeground3)' };

export interface ModelFieldProps {
  label: FieldProps['label'];
  /** Whose model list is offered; undefined when the runner cannot be told. */
  runnerId: string | undefined;
  value: string;
  /** What an empty field stands for, e.g. "Default". */
  unsetLabel: string;
  /** Free text, on every keystroke. */
  onType: (value: string) => void;
  /** A pick from the list; '' for the unset option. */
  onSelect: (value: string) => void;
  onBlur?: () => void;
  onKeyDown?: KeyboardEventHandler<HTMLInputElement>;
  /** Accessible names, where several of these share a page. */
  refreshLabel?: string;
  expandLabel?: string;
}

/**
 * A freeform model picker: the runner's model list as suggestions, a warning
 * for a name a complete list lacks, and a way to refresh the list.
 */
export function ModelField({
  label, runnerId, value, unsetLabel, onType, onSelect, onBlur, onKeyDown, refreshLabel, expandLabel,
}: ModelFieldProps) {
  const client = useAgentClient();
  const modelCatalog = useAppStore(state => state.modelCatalog);
  const setModelCatalog = useAppStore(state => state.setModelCatalog);

  const modelList = runnerId === undefined ? undefined : modelCatalog?.[runnerId];
  const modelOptions = modelList?.models ?? [];
  // A missing list (loading, no modelCatalog yet, or a runner with no
  // listModels at all) must never look like a typo — only 'live' and
  // 'fallback' lists are complete enough to call an unmatched value wrong.
  const typed = value.trim();
  const warning = typed !== ''
    && modelList !== undefined && modelList.source !== 'unavailable'
    && !modelOptions.some(m => m.id === typed || m.resolves === typed)
    ? `'${typed}' isn't in ${runnerId}'s model list`
    : undefined;

  return (
    <Field
      label={label}
      validationState={warning ? 'warning' : 'none'}
      validationMessage={warning}
      hint={
        <span style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          {modelList?.source === 'fallback' && modelList.note && <Text size={200} style={SUBTLE}>{modelList.note}</Text>}
          <Link
            as="button"
            type="button"
            aria-label={refreshLabel}
            onClick={() => refreshModelCatalog(client, setModelCatalog)}
          >
            Refresh list
          </Link>
        </span>
      }
    >
      <Combobox
        freeform
        value={value}
        placeholder={unsetLabel}
        selectedOptions={value ? [value] : []}
        onChange={e => onType(e.target.value)}
        // Typing away from a selected option reports a selection of nothing,
        // which is not a pick; the unset option reports ''.
        onOptionSelect={(_e, data) => {
          if (data.optionValue !== undefined) onSelect(data.optionValue);
        }}
        onBlur={onBlur}
        onKeyDown={onKeyDown}
        {...(expandLabel === undefined ? {} : { expandIcon: { 'aria-label': expandLabel } })}
      >
        <Option value="">{unsetLabel}</Option>
        {modelOptions.map(m => (
          <Option key={m.id} value={m.id} text={m.label ?? m.id}>
            <div style={{ display: 'flex', flexDirection: 'column' }}>
              <Text>{m.label ?? m.id}</Text>
              {m.description && <Text size={200} style={SUBTLE}>{m.description}</Text>}
            </div>
          </Option>
        ))}
      </Combobox>
    </Field>
  );
}
