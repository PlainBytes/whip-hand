import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { Button, Dropdown, Field, Input, Option, Text } from '@fluentui/react-components';
import { useAppStore } from '../state/store.ts';
import { actorNameProblem } from '../lib/actors.ts';
import { EFFORT_OPTIONS } from '../lib/effort.ts';
import type { Actor, EffortLevel } from '../shared/types.ts';
import { ModelField } from './ModelField.tsx';

/** Read out, not shown: tells the same field of two actors apart. */
const VISUALLY_HIDDEN: CSSProperties = {
  position: 'absolute', width: 1, height: 1, overflow: 'hidden', clipPath: 'inset(50%)', whiteSpace: 'nowrap',
};

function FieldName({ field, actor }: { field: string; actor: string }) {
  return <>{field}<span style={VISUALLY_HIDDEN}> for {actor}</span></>;
}

interface ActorRowProps {
  name: string;
  actor: Actor;
  /**
   * `settled`: a typed model is reported on blur or Enter, for a page that saves
   * as it goes. `typing`: on every keystroke, for a page with its own Save.
   */
  modelCommit: 'settled' | 'typing';
  onChange: (actor: Actor) => void;
  action: ReactNode;
}

function ActorRow({ name, actor, modelCommit, onChange, action }: ActorRowProps) {
  const doctorResult = useAppStore(state => state.doctorResult);
  const runners = new Set((doctorResult ?? []).filter(r => r.runner).map(r => r.id));
  runners.add(actor.runner);

  const stored = actor.model ?? '';
  const [draft, setDraft] = useState(stored);
  // Refs, because Enter on a list option commits before React has re-rendered.
  const latest = useRef(stored);
  const reported = useRef(stored);
  useEffect(() => {
    setDraft(stored);
    latest.current = stored;
    reported.current = stored;
  }, [stored]);

  function withModel(model: string): Actor {
    const { model: _old, ...rest } = actor;
    return model === '' ? rest : { ...rest, model };
  }

  function commit(): void {
    const model = latest.current.trim();
    setDraft(model);
    latest.current = model;
    if (model === reported.current) return;
    reported.current = model;
    onChange(withModel(model));
  }

  function type(model: string): void {
    if (modelCommit === 'typing') {
      onChange(withModel(model));
      return;
    }
    setDraft(model);
    latest.current = model;
  }

  return (
    <div role="group" aria-label={name} style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
        <Text weight="semibold" className="wh-mono">{name}</Text>
        {action}
      </div>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(140px, 1fr))', gap: 8, alignItems: 'start' }}>
        <Field label={<FieldName field="Runner" actor={name} />}>
          <Dropdown
            style={{ minWidth: 0 }}
            value={actor.runner}
            selectedOptions={[actor.runner]}
            onOptionSelect={(_e, data) => {
              // Another harness's model and effort mean nothing to this one.
              if (data.optionValue && data.optionValue !== actor.runner) onChange({ runner: data.optionValue });
            }}
          >
            {[...runners].map(id => <Option key={id} value={id}>{id}</Option>)}
          </Dropdown>
        </Field>
        <ModelField
          label={<FieldName field="Model" actor={name} />}
          refreshLabel={`Refresh list of models for ${name}`}
          expandLabel={`Show models for ${name}`}
          runnerId={actor.runner}
          value={modelCommit === 'typing' ? stored : draft}
          unsetLabel="Default"
          onType={type}
          onSelect={model => {
            type(model);
            if (modelCommit === 'settled') commit();
          }}
          onBlur={modelCommit === 'settled' ? commit : undefined}
          onKeyDown={modelCommit === 'settled' ? e => {
            // After the Combobox's own handling, which may pick an option.
            if (e.key === 'Enter') queueMicrotask(commit);
          } : undefined}
        />
        <Field label={<FieldName field="Effort" actor={name} />}>
          <Dropdown
            style={{ minWidth: 0 }}
            value={actor.effort ?? 'Default'}
            selectedOptions={[actor.effort ?? '']}
            onOptionSelect={(_e, data) => {
              const effort = (data.optionValue || undefined) as EffortLevel | undefined;
              if (effort === actor.effort) return;
              const { effort: _old, ...rest } = actor;
              onChange(effort === undefined ? rest : { ...rest, effort });
            }}
          >
            <Option value="">Default</Option>
            {EFFORT_OPTIONS.map(v => <Option key={v} value={v}>{v}</Option>)}
          </Dropdown>
        </Field>
      </div>
    </div>
  );
}

export interface ActorsEditorProps {
  actors: Record<string, Actor>;
  /** What a new actor starts with. */
  defaultRunner: string;
  modelCommit: ActorRowProps['modelCommit'];
  /** A changed or a newly added actor, whole. */
  onChange: (name: string, actor: Actor) => void;
  /** What sits beside an actor's name: its reset, removal or inheritance. */
  action: (name: string) => ReactNode;
}

/**
 * One row per actor and a way to add one; where they are saved is the caller's
 * business, as is calling useActorChoices for the dropdowns' contents.
 */
export function ActorsEditor({ actors, defaultRunner, modelCommit, onChange, action }: ActorsEditorProps) {
  const [newName, setNewName] = useState('');
  const [nameProblem, setNameProblem] = useState<string | null>(null);

  function add(): void {
    const problem = actorNameProblem(newName, actors);
    setNameProblem(problem);
    if (problem !== null) return;
    onChange(newName, { runner: defaultRunner });
    setNewName('');
  }

  return (
    <section aria-label="Actors" style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      <Text weight="semibold">Actors</Text>
      <Text size={200} style={{ color: 'var(--colorNeutralForeground3)' }}>
        A named runner, model and effort that workflow steps can share.
      </Text>
      {Object.entries(actors).map(([name, actor]) => (
        <ActorRow
          key={name}
          name={name}
          actor={actor}
          modelCommit={modelCommit}
          onChange={next => onChange(name, next)}
          action={action(name)}
        />
      ))}
      <Field
        label="New actor name"
        validationState={nameProblem ? 'error' : 'none'}
        validationMessage={nameProblem ?? undefined}
      >
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <Input
            className="wh-mono"
            value={newName}
            onChange={(_e, data) => {
              setNewName(data.value);
              setNameProblem(null);
            }}
            onKeyDown={e => {
              if (e.key === 'Enter') add();
            }}
          />
          <Button onClick={add}>Add actor</Button>
        </div>
      </Field>
    </section>
  );
}
