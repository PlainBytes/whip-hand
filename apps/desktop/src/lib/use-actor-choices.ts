import { useEffect } from 'react';
import { useAgentClient } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';

/**
 * Fills the store with what an actor's Runner and Model fields offer, unless it
 * is there already. Both are per machine, so no workspace is needed. A failure
 * leaves plain fields, with no suggestions and no warnings.
 */
export function useActorChoices(): void {
  const client = useAgentClient();
  const doctorResult = useAppStore(state => state.doctorResult);
  const setDoctorResult = useAppStore(state => state.setDoctorResult);
  const modelCatalog = useAppStore(state => state.modelCatalog);
  const setModelCatalog = useAppStore(state => state.setModelCatalog);

  useEffect(() => {
    if (doctorResult !== null) return;
    client.request('doctor', {}).then(setDoctorResult).catch(() => {});
  }, [client, doctorResult, setDoctorResult]);

  useEffect(() => {
    if (modelCatalog !== null) return;
    client.request('listModels', {}).then(setModelCatalog).catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once per mount; "Refresh list" covers the rest
  }, [client]);
}
