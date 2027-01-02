import { createContext, useContext, useEffect, useState } from 'react';
import { useAgentClient } from '../agent/agent-context.tsx';
import type { WorkspaceConfig } from '../shared/types.ts';

/**
 * `workdir`'s resolved config, for its actors and default runner. Null until the
 * agent answers, and stays null if it cannot: views then show only what a step
 * says for itself. Asked again each time `active` turns true, since the config
 * files can be edited behind the app's back.
 */
export function useActorConfig(workdir: string | null | undefined, active = true): WorkspaceConfig | null {
  const client = useAgentClient();
  const [answer, setAnswer] = useState<{ workdir: string; config: WorkspaceConfig } | null>(null);

  useEffect(() => {
    if (!active || !workdir) return;
    let cancelled = false;
    client.request('configGet', { workdir })
      .then(result => { if (!cancelled) setAnswer({ workdir, config: result.config }); })
      .catch(() => {
        // Nothing to report: the views work without it.
      });
    return () => { cancelled = true; };
  }, [client, workdir, active]);

  return answer !== null && answer.workdir === workdir ? answer.config : null;
}

/** Hands the config to step cards and tiles, which nest too deeply to pass it as a prop. */
export const ActorConfigContext = createContext<WorkspaceConfig | null>(null);

export function useStepConfig(): WorkspaceConfig | null {
  return useContext(ActorConfigContext);
}
