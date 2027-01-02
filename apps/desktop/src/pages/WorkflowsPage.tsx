import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Radio,
  RadioGroup,
  Text,
} from '@fluentui/react-components';
import { Add20Regular, ArrowReset20Regular, Sparkle20Regular } from '@fluentui/react-icons';
import { useAgentClient } from '../agent/agent-context.tsx';
import { useAppStore } from '../state/store.ts';
import { Page } from '../components/Page.tsx';
import { WorkflowLane, isWorkflowFile } from '../components/workflow-lane/WorkflowLane.tsx';
import { DeleteWorkflowDialog } from '../components/DeleteWorkflowDialog.tsx';
import { CloneWorkflowDialog } from '../components/CloneWorkflowDialog.tsx';
import { NewWorkflowDialog } from '../components/NewWorkflowDialog.tsx';
import { RestoreWorkflowsDialog } from '../components/RestoreWorkflowsDialog.tsx';
import type { WorkflowEntry } from '../components/workflow-lane/WorkflowLane.tsx';
import type { Scope } from '../shared/types.ts';
import type { InitStorage, InitWorkflowsMode } from '../shared/protocol.gen.ts';
import { SCOPE_ORDER } from '../components/workflow-name-problem.ts';
import { WorkflowEditor } from '../workflow-editor/WorkflowEditor.tsx';
import { errorMessage } from '../lib/error-message.ts';
import { AUTHOR_WORKFLOW, findAuthorWorkflow } from '../lib/author-workflow.ts';
import { refFor } from '../lib/new-run-draft.ts';
import { PbSpinner } from '../components/PbSpinner.tsx';
import { PbMessageBar } from '../components/PbMessageBar.tsx';
import { ActorConfigContext, useActorConfig } from '../lib/use-actor-config.ts';

/**
 * Where the restore dialog points first: the scope set-up copied the starter
 * workflows into. Local storage puts them in the project, user storage in
 * the workspace folder; the list already tells the two apart, so no extra
 * request is needed. With neither present (global-only, or nothing yet),
 * the workspace folder is the safe default — it never touches the repo.
 */
function restoreDefaultScope(workflows: WorkflowEntry[]): Scope {
  if (workflows.some(w => w.source === 'project')) return 'project';
  return 'workspace';
}

export interface WorkflowsPageProps {
  /**
   * Start a run of this workflow. PageContent opens a new draft tab with this
   * workflow selected, the way "Run again" does. `source` distinguishes a global
   * card from a project one sharing the same name — see `findEntry`.
   */
  onRunWorkflow: (name: string, source: Scope) => void;
  /**
   * Show this draft's tab on the Runs page. "Design with AI" and "Edit with
   * AI" create an `author-workflow` draft here and hand it over.
   */
  onOpenDraft: (draftId: string) => void;
  /**
   * A workflow to open in the editor as soon as the page's own list has
   * loaded ("Open in editor" on a run that saved one). Opens nothing when
   * that workflow is not in the fresh list.
   */
  editRequest?: { name: string; source: Scope } | null;
  /** The edit request was looked at, whether or not it opened anything. */
  onEditRequestHandled?: () => void;
}

/**
 * What the Workflows page is about to start once `author-workflow` is
 * there: a fresh design, or a change to a saved workflow.
 */
type AuthorIntent =
  | { kind: 'design' }
  | { kind: 'edit'; name: string; source: Scope; path: string };

/**
 * The workflow list, and the editor for one workflow at a time. The editor
 * itself (`WorkflowEditor`) owns the draft, the save, and its own session-only
 * UI state; this page keeps only the editing identity — the list entry's
 * `name` + `source`, never the workflow's own possibly-mismatched `name:`
 * field — and reloads the list once a save or a delete lands.
 */
export function WorkflowsPage({ onRunWorkflow, onOpenDraft, editRequest, onEditRequestHandled }: WorkflowsPageProps) {
  const client = useAgentClient();
  const workspacePath = useAppStore(state => state.workspacePath);
  const workflows = useAppStore(state => state.workflows);
  const setWorkflows = useAppStore(state => state.setWorkflows);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  const [settingUp, setSettingUp] = useState(false);
  const [setupError, setSetupError] = useState<string | null>(null);
  /** The set-up choices dialog is open. */
  const [setupOpen, setSetupOpen] = useState(false);
  const [setupStorage, setSetupStorage] = useState<InitStorage>('user');
  const [setupWorkflows, setSetupWorkflows] = useState<InitWorkflowsMode>('local');

  const [newWorkflowOpen, setNewWorkflowOpen] = useState(false);
  const [restoreOpen, setRestoreOpen] = useState(false);

  const [editing, setEditing] = useState<{ name: string; source: Scope } | null>(null);
  /** The card awaiting delete confirmation; null when no dialog is open. */
  const [deleting, setDeleting] = useState<{ name: string; source: Scope } | null>(null);
  /** The card being cloned; null when no dialog is open. */
  const [cloning, setCloning] = useState<{ name: string; source: Scope } | null>(null);

  /** Waiting on the offer to add `author-workflow` first; null when no offer is up. */
  const [authorOffer, setAuthorOffer] = useState<AuthorIntent | null>(null);
  const [addingAuthor, setAddingAuthor] = useState(false);
  const [authorError, setAuthorError] = useState<string | null>(null);

  // Read once, on the first list this page loads itself: the store's list may
  // be older than the run that just saved the workflow.
  const pendingEdit = useRef(editRequest ?? null);

  // For the lanes' actors; asked again on leaving the editor, which asks for itself.
  const actorConfig = useActorConfig(workspacePath, editing === null);

  useEffect(() => {
    if (!workspacePath) return;
    let cancelled = false;
    setLoading(true);
    setError(null);
    client
      .request('listWorkflows', { workdir: workspacePath })
      .then(result => {
        if (cancelled) return;
        setWorkflows(result);
        const request = pendingEdit.current;
        if (request) {
          pendingEdit.current = null;
          onEditRequestHandled?.();
          const found = result.find(w => w.name === request.name && w.source === request.source);
          if (found?.workflow) setEditing({ name: found.name, source: found.source });
        }
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        setError(errorMessage(err));
        // No list, nothing to open: the request is not kept for a later visit.
        if (pendingEdit.current) {
          pendingEdit.current = null;
          onEditRequestHandled?.();
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [client, workspacePath, setWorkflows, reloadKey]);

  async function setUp(): Promise<void> {
    if (!workspacePath) return;
    setSetupOpen(false);
    setSettingUp(true);
    setSetupError(null);
    try {
      await client.request('initWorkspace', {
        workdir: workspacePath,
        storage: setupStorage,
        workflows: setupWorkflows,
      });
      setReloadKey(k => k + 1);
    } catch (err) {
      setSetupError(errorMessage(err));
    } finally {
      setSettingUp(false);
    }
  }

  function startEdit(entry: WorkflowEntry): void {
    if (!entry.workflow) return;
    setEditing({ name: entry.name, source: entry.source });
  }

  /**
   * Starts `intent` as a New Run draft of `author-workflow`, opened on the Runs
   * page. "Design with AI" leaves every input to the person; "Edit with AI"
   * fills `name` and `scope` from the workflow and attaches its saved file,
   * leaving only `goal`.
   */
  function openAuthorDraft(intent: AuthorIntent, list: readonly WorkflowEntry[]): void {
    const { workspaceIdentityKey, createDraft, updateDraft } = useAppStore.getState();
    const entry = findAuthorWorkflow(list);
    if (!workspacePath || !entry) return;
    const ref = refFor(entry);
    if (intent.kind === 'design') {
      onRunWorkflow(entry.name, entry.source);
      return;
    }
    const draftId = createDraft({
      workdir: workspacePath,
      identityKey: workspaceIdentityKey ?? undefined,
      runAgain: { workflow: ref, inputs: { name: intent.name, scope: intent.source } },
    });
    // The file itself, by path, as "Add files…" would attach it: core copies
    // it into the run when the run starts, and names it by its file name.
    updateDraft(draftId, { attachments: [{ key: 0, path: intent.path }] });
    onOpenDraft(draftId);
  }

  /** Starts `intent`, or first offers to add `author-workflow` when no scope has a usable one. */
  function startAuthor(intent: AuthorIntent): void {
    setAuthorError(null);
    if (findAuthorWorkflow(workflows)) openAuthorDraft(intent, workflows);
    else setAuthorOffer(intent);
  }

  async function addAuthorAndStart(intent: AuthorIntent): Promise<void> {
    if (!workspacePath) return;
    setAddingAuthor(true);
    setAuthorError(null);
    try {
      await client.request('restoreWorkflows', {
        workdir: workspacePath, scope: restoreDefaultScope(workflows), names: [AUTHOR_WORKFLOW],
      });
      const fresh = await client.request('listWorkflows', { workdir: workspacePath });
      setWorkflows(fresh);
      setAuthorOffer(null);
      const entry = findAuthorWorkflow(fresh);
      if (entry) openAuthorDraft(intent, fresh);
      else {
        // A broken copy in that scope is kept, not replaced, by a plain restore.
        const broken = fresh.find(w => w.name === AUTHOR_WORKFLOW && w.error);
        setAuthorError(broken?.error
          ? `${AUTHOR_WORKFLOW} could not be loaded: ${broken.error}`
          : `${AUTHOR_WORKFLOW} is still not available after adding it.`);
      }
    } catch (err) {
      setAuthorError(errorMessage(err));
      setAuthorOffer(null);
    } finally {
      setAddingAuthor(false);
    }
  }

  /** The next lower scope holding a same-named workflow that deleting this one uncovers, if any. */
  function uncovers(name: string, source: Scope): Scope | null {
    return SCOPE_ORDER.slice(SCOPE_ORDER.indexOf(source) + 1)
      .find(s => workflows.some(w => w.source === s && w.name === name && isWorkflowFile(w))) ?? null;
  }

  if (!workspacePath) {
    return <Text>Choose a workspace to see its workflows.</Text>;
  }

  if (editing) {
    const entry = workflows.find(w => w.name === editing.name && w.source === editing.source);
    if (entry?.workflow) {
      return (
        <WorkflowEditor
          key={`${editing.source}:${editing.name}`}
          workflow={entry.workflow}
          name={editing.name}
          source={editing.source}
          workdir={workspacePath}
          onCancel={() => setEditing(null)}
          onEditWithAI={() => {
            // Leaves the editor the way Cancel does; the draft has no unsaved changes to lose.
            setEditing(null);
            startAuthor({ kind: 'edit', name: editing.name, source: editing.source, path: entry.path });
          }}
          uncovers={uncovers(editing.name, editing.source)}
          onSaved={() => {
            setEditing(null);
            setReloadKey(k => k + 1);
          }}
          onDeleted={() => {
            setEditing(null);
            setReloadKey(k => k + 1);
          }}
        />
      );
    }
    // The entry vanished from under the editor (e.g. deleted on disk between
    // opening it and this render) — there's nothing left to edit.
    setEditing(null);
  }

  const cardList = workflows.length > 0 && (
    // A single column of full-width pipeline lanes, one per workflow — see
    // the plan for why this replaced the narrow card grid.
    <ActorConfigContext.Provider value={actorConfig}>
      <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        {workflows.map(entry => (
          <WorkflowLane
            key={`${entry.source}:${entry.name}`}
            entry={entry}
            onRun={() => onRunWorkflow(entry.name, entry.source)}
            onEdit={startEdit}
            onDelete={target => setDeleting({ name: target.name, source: target.source })}
            onClone={target => setCloning({ name: target.name, source: target.source })}
          />
        ))}
      </div>
    </ActorConfigContext.Provider>
  );

  let body: ReactNode;
  if (loading && workflows.length === 0) {
    body = <Text>Loading workflows…</Text>;
  } else if (error) {
    body = <Text>Failed to load workflows: {error}</Text>;
  } else if (!workflows.some(w => w.source !== 'global')) {
    // Not `workflows.length === 0`: a workspace that owns zero project or
    // workspace workflows of its own still needs the setup CTA, but any global
    // workflows it can already see are rendered alongside it rather than
    // hidden behind it — they're runnable right now, setup or not.
    body = (
      <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 12, maxWidth: 480 }}>
          <Text>No workflows found in this workspace.</Text>
          <Button appearance="primary" disabled={settingUp} onClick={() => setSetupOpen(true)}>
            {settingUp ? 'Setting up…' : 'Set up this workspace'}
          </Button>
          {setupError && <PbMessageBar intent="error">{setupError}</PbMessageBar>}
        </div>
        {cardList}
      </div>
    );
  } else {
    body = cardList;
  }

  return (
    <Page
      header={
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
          <Text weight="semibold" size={500}>
            Workflows{workflows.length > 0 && ` — ${workflows.length} workflow${workflows.length === 1 ? '' : 's'}`}
          </Text>
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
            <Button icon={<ArrowReset20Regular />} onClick={() => setRestoreOpen(true)}>
              Restore built-in workflows…
            </Button>
            <Button icon={<Sparkle20Regular />} onClick={() => startAuthor({ kind: 'design' })}>
              Design with AI
            </Button>
            <Button appearance="primary" icon={<Add20Regular />} onClick={() => setNewWorkflowOpen(true)}>
              New workflow
            </Button>
          </div>
        </div>
      }
    >
      {authorError && (
        <PbMessageBar intent="error" style={{ marginBottom: 12 }}>{authorError}</PbMessageBar>
      )}
      {body}
      {authorOffer && (
        <Dialog open onOpenChange={(_e, data) => { if (!data.open && !addingAuthor) setAuthorOffer(null); }}>
          <DialogSurface>
            <DialogBody>
              <DialogTitle>Add the {AUTHOR_WORKFLOW} workflow?</DialogTitle>
              <DialogContent>
                <Text>
                  {authorOffer.kind === 'edit' ? 'Edit with AI' : 'Design with AI'} runs the built-in
                  {' '}<code>{AUTHOR_WORKFLOW}</code> workflow, which this workspace doesn't have. Add it
                  {restoreDefaultScope(workflows) === 'project' ? ' to this project' : ' to the workspace folder'}
                  {' '}and continue?
                </Text>
              </DialogContent>
              <DialogActions>
                <Button disabled={addingAuthor} onClick={() => setAuthorOffer(null)}>Cancel</Button>
                <Button
                  appearance="primary"
                  disabled={addingAuthor}
                  icon={addingAuthor ? <PbSpinner /> : undefined}
                  onClick={() => void addAuthorAndStart(authorOffer)}
                >
                  {addingAuthor ? 'Adding…' : 'Add and continue'}
                </Button>
              </DialogActions>
            </DialogBody>
          </DialogSurface>
        </Dialog>
      )}
      {setupOpen && (
        <Dialog open onOpenChange={(_e, data) => { if (!data.open) setSetupOpen(false); }}>
          <DialogSurface>
            <DialogBody>
              <DialogTitle>Set up this workspace</DialogTitle>
              <DialogContent>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
                  <Field label="Storage" hint="Where whiphand keeps this workspace's config, runs and worktrees.">
                    <RadioGroup value={setupStorage} onChange={(_e, data) => setSetupStorage(data.value as InitStorage)}>
                      <Radio value="user" label="My user folder (~/.whiphand) — recommended, keeps paths short" />
                      <Radio value="local" label="This repo (.whiphand)" />
                    </RadioGroup>
                  </Field>
                  <Field label="Workflows">
                    <RadioGroup
                      value={setupWorkflows}
                      onChange={(_e, data) => setSetupWorkflows(data.value as InitWorkflowsMode)}
                    >
                      <Radio value="local" label="Copy workflows into this workspace" />
                      <Radio value="global" label="Use global workflows" />
                    </RadioGroup>
                  </Field>
                </div>
              </DialogContent>
              <DialogActions>
                <Button onClick={() => setSetupOpen(false)}>Cancel</Button>
                <Button appearance="primary" onClick={() => void setUp()}>Set up</Button>
              </DialogActions>
            </DialogBody>
          </DialogSurface>
        </Dialog>
      )}
      {newWorkflowOpen && (
        <NewWorkflowDialog
          workdir={workspacePath}
          existing={workflows}
          onCreated={() => {
            setNewWorkflowOpen(false);
            setReloadKey(k => k + 1);
          }}
          onDismiss={() => setNewWorkflowOpen(false)}
        />
      )}
      {restoreOpen && (
        <RestoreWorkflowsDialog
          workdir={workspacePath}
          defaultScope={restoreDefaultScope(workflows)}
          onRestored={() => {
            setRestoreOpen(false);
            setReloadKey(k => k + 1);
          }}
          onDismiss={() => setRestoreOpen(false)}
        />
      )}
      {deleting && (
        <DeleteWorkflowDialog
          name={deleting.name}
          source={deleting.source}
          workdir={workspacePath}
          uncovers={uncovers(deleting.name, deleting.source)}
          onDeleted={() => {
            setDeleting(null);
            setReloadKey(k => k + 1);
          }}
          onDismiss={() => setDeleting(null)}
        />
      )}
      {cloning && (
        <CloneWorkflowDialog
          name={cloning.name}
          source={cloning.source}
          workdir={workspacePath}
          existing={workflows}
          onCloned={() => {
            setCloning(null);
            setReloadKey(k => k + 1);
          }}
          onDismiss={() => setCloning(null)}
        />
      )}
    </Page>
  );
}
