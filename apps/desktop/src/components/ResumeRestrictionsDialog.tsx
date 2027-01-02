import { useEffect, useState } from 'react';
import {
  Button, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, Text,
} from '@fluentui/react-components';
import { useAgentClient } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import { useNarrowDialogStyles } from '../lib/use-narrow-dialog-styles.ts';
import { errorMessage } from '../lib/error-message.ts';
import { resolvedRunners } from '../lib/step-actor.ts';
import type { Workflow } from '../shared/types.ts';
import type { RunRestrictionOverrides } from '../shared/protocol.gen.ts';
import { catalogNames } from '../workflow-editor/RestrictionPicker.tsx';
import { useHarnessCatalog } from '../workflow-editor/use-harness-catalog.ts';
import { RestrictionOverridesEditor } from './RestrictionOverridesEditor.tsx';
import { PbSpinner } from './PbSpinner.tsx';
import { PbMessageBar } from './PbMessageBar.tsx';

export interface ResumeRestrictionsDialogProps {
  workdir: string;
  runId: string;
  onResume: (restrictions: RunRestrictionOverrides) => void;
  onDismiss: () => void;
}

/**
 * Picks MCP and plugin overrides for resuming one run, against the run's own
 * workflow snapshot. Mount it only while open, so each opening starts with no
 * overrides and reads the snapshot again.
 */
export function ResumeRestrictionsDialog({ workdir, runId, onResume, onDismiss }: ResumeRestrictionsDialogProps) {
  const narrowDialog = useNarrowDialogStyles();
  const client = useAgentClient();
  useHarnessCatalog(workdir);
  const mcpCatalog = useAppStore(state => state.mcpCatalog);
  const pluginCatalog = useAppStore(state => state.pluginCatalog);
  const [workflow, setWorkflow] = useState<Workflow | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [restrictions, setRestrictions] = useState<RunRestrictionOverrides | undefined>(undefined);

  useEffect(() => {
    let cancelled = false;
    client.request('getRunWorkflow', { workdir, runId })
      .then(result => { if (!cancelled) setWorkflow(result); })
      .catch((err: unknown) => { if (!cancelled) setError(errorMessage(err)); });
    return () => { cancelled = true; };
  }, [client, workdir, runId]);

  // The snapshot is already resolved, so no config is needed to read its runners.
  const { runners } = resolvedRunners(workflow?.steps ?? [], null);

  return (
    <Dialog open onOpenChange={(_event, data) => { if (!data.open) onDismiss(); }}>
      <DialogSurface style={narrowDialog.surface} data-testid="resume-restrictions-dialog">
        <DialogBody>
          <DialogTitle>Resume with different MCP servers and plugins</DialogTitle>
          <DialogContent>
            {error !== null ? (
              <PbMessageBar intent="error">{error}</PbMessageBar>
            ) : workflow === null ? (
              <PbSpinner />
            ) : runners.length === 0 ? (
              <Text>This run's workflow has no agent steps, so there is nothing to change.</Text>
            ) : (
              <RestrictionOverridesEditor
                workflow={workflow}
                value={restrictions}
                onChange={setRestrictions}
                mcp={catalogNames(mcpCatalog?.runners, runners, 'servers')}
                plugins={catalogNames(pluginCatalog?.runners, runners, 'plugins')}
              />
            )}
          </DialogContent>
          <DialogActions style={narrowDialog.actions}>
            <Button onClick={onDismiss}>Cancel</Button>
            <Button
              appearance="primary"
              disabled={restrictions === undefined}
              onClick={() => { if (restrictions) onResume(restrictions); }}
            >
              Resume
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
}
