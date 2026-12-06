import { useState } from 'react';
import {
  Button, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle,
  Text,
} from '@fluentui/react-components';
import { useNarrowDialogStyles } from '../lib/use-narrow-dialog-styles.ts';
import { useAgentClient } from '../agent/agent-context.tsx';
import type { Scope } from '../shared/types.ts';
import { errorMessage } from '../lib/error-message.ts';
import { DangerButton } from './DangerButton.tsx';
import { PbSpinner } from './PbSpinner.tsx';
import { PbMessageBar } from './PbMessageBar.tsx';

export interface DeleteWorkflowDialogProps {
  /** The list entry's `name` + `source` — the file to delete, never the workflow's own `name:` field. */
  name: string;
  source: Scope;
  workdir: string;
  /** The lower scope whose same-named workflow deleting this one uncovers, or null. */
  uncovers: Scope | null;
  /** The file is gone — deleted now, or already missing, which is the same outcome. */
  onDeleted: () => void;
  onDismiss: () => void;
}

/**
 * Confirms and performs a hard delete of one workflow file. Shared by the
 * Workflows page's cards and the workflow editor. Mount it only while open:
 * a closed-but-mounted Fluent Dialog is still a live Modalizer (see RunsPage).
 */
export function DeleteWorkflowDialog({
  name, source, workdir, uncovers, onDeleted, onDismiss,
}: DeleteWorkflowDialogProps) {
  const narrowDialog = useNarrowDialogStyles();
  const client = useAgentClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function confirm(): Promise<void> {
    setBusy(true);
    setError(null);
    try {
      // `deleted: false` means the file was already gone — still the goal.
      await client.request('deleteWorkflow', {
        workdir, name,
        ...(source !== 'project' ? { scope: source } : {}),
      });
      onDeleted();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog
      open
      onOpenChange={(_event, data) => {
        // A deleteWorkflow already issued can't be un-issued: dismissal (Esc,
        // backdrop) must not lie about having stopped it.
        if (!data.open && !busy) onDismiss();
      }}
    >
      <DialogSurface style={narrowDialog.surface}>
        <DialogBody>
          <DialogTitle>Delete workflow '{name}'?</DialogTitle>
          <DialogContent>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              {source === 'global' ? (
                <Text>
                  {`'${name}' is a global workflow — every workspace on this machine loses it. `}
                  This cannot be undone.
                </Text>
              ) : (
                <Text>This deletes its file. This cannot be undone. Past runs keep their own copy.</Text>
              )}
              {uncovers && (
                <Text>{`The ${uncovers} '${name}' workflow will be used in this workspace instead.`}</Text>
              )}
              {error && <PbMessageBar intent="error">{error}</PbMessageBar>}
            </div>
          </DialogContent>
          <DialogActions style={narrowDialog.actions}>
            <Button autoFocus disabled={busy} onClick={onDismiss}>Cancel</Button>
            <DangerButton disabled={busy} icon={busy ? <PbSpinner /> : undefined} onClick={() => void confirm()}>
              {busy ? 'Deleting' : 'Delete'}
            </DangerButton>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
}
