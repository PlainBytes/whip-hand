import { useCallback, useEffect, useRef, useState } from 'react';
import { useAgentClient } from '../agent/agent-context.tsx';
import type { AgentClient } from '../agent/client.ts';
import type { ConfigGetResult, ConfigSetParams } from '../shared/protocol.gen.ts';

/**
 * One queue per client, outliving the page: a configSet carries the whole
 * config, so two in flight at once could each undo the other.
 */
const queues = new WeakMap<AgentClient, Promise<unknown>>();

function enqueue(client: AgentClient, task: () => Promise<void>): Promise<void> {
  const next = (queues.get(client) ?? Promise.resolve()).then(task);
  queues.set(client, next.catch(() => {}));
  return next;
}

export interface GlobalChange {
  /** What the change makes of a fetched config; must not mutate it. */
  apply: (current: ConfigGetResult) => ConfigGetResult;
  /** The configSet for it, built from the config as saved when its turn comes. */
  params: (current: ConfigGetResult) => ConfigSetParams;
  /** Fetch again afterwards: only the agent knows what the change resolves to. */
  refetch?: boolean;
}

/**
 * The global config layer, saved change by change. `config` already shows the
 * changes still on their way; one that fails drops out again and `save` rejects.
 */
export function useGlobalConfig(onLoadError: (err: unknown) => void): {
  config: ConfigGetResult | null;
  save: (change: GlobalChange) => Promise<void>;
} {
  const client = useAgentClient();
  const saved = useRef<ConfigGetResult | null>(null);
  const [shown, setShown] = useState<{ saved: ConfigGetResult | null; pending: GlobalChange[] }>(
    { saved: null, pending: [] },
  );
  const onError = useRef(onLoadError);
  onError.current = onLoadError;

  const commit = useCallback((next: ConfigGetResult, done?: GlobalChange) => {
    saved.current = next;
    setShown(prev => ({ saved: next, pending: prev.pending.filter(c => c !== done) }));
  }, []);

  useEffect(() => {
    let cancelled = false;
    enqueue(client, async () => {
      const result = await client.request('configGet', {});
      if (!cancelled) commit(result);
    }).catch((err: unknown) => {
      if (!cancelled) onError.current(err);
    });
    return () => {
      cancelled = true;
    };
  }, [client, commit]);

  const save = useCallback((change: GlobalChange): Promise<void> => {
    setShown(prev => ({ ...prev, pending: [...prev.pending, change] }));
    return enqueue(client, async () => {
      try {
        const current = saved.current!;
        await client.request('configSet', change.params(current));
        let next = change.apply(current);
        // The change is written either way; a failed refetch leaves `apply`'s view.
        if (change.refetch) next = await client.request('configGet', {}).catch(() => next);
        commit(next, change);
      } catch (err) {
        setShown(prev => ({ ...prev, pending: prev.pending.filter(c => c !== change) }));
        throw err;
      }
    });
  }, [client, commit]);

  const config = shown.saved === null ? null : shown.pending.reduce((acc, c) => c.apply(acc), shown.saved);
  return { config, save };
}
