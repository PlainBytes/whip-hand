import { useCallback, useEffect, useRef, useState } from 'react';
import { FluentProvider, OverlayDrawer } from '@fluentui/react-components';
import { jobInWorkspace, useAppStore, type JobState } from './state/store.ts';
import { useAgentClient } from './agent/agent-context.tsx';
import { useDarkTheme, useDocumentTheme } from './lib/use-dark-theme.ts';
import { pbDarkTheme, pbLightTheme } from './lib/pb-theme.ts';
import { useNarrowLayout } from './lib/use-narrow-layout.ts';
import { useStartupRestore } from './lib/use-startup-restore.ts';
import { useJobAttach } from './lib/use-job-attach.ts';
import { isModalOpen } from './lib/tab-shortcuts.ts';
import { pageActionId, type ActionId } from './lib/keymap/actions.ts';
import { nthPinnedWorkspace, previousWorkspace } from './lib/workspace-identity.ts';
import { openWorkspace, settlePendingWorkspaceSwitch } from './lib/workspace-switch.ts';
import { useShortcut } from './lib/use-global-shortcut.ts';
import { useWindowTitle } from './lib/use-window-title.ts';
import { noopNotificationClicks, noopNotifier, type NotificationClicks, type Notifier } from './lib/notifier.ts';
import { SPINNER_STYLE_HOOKS } from './lib/spinner-clip.ts';
import { useCapabilities } from './capabilities.tsx';
import { NotificationBridge } from './components/NotificationBridge.tsx';
import { UpdateBanner } from './components/UpdateBanner.tsx';
import { AgentDownBanner } from './components/AgentDownBanner.tsx';
import { Sidebar, SIDEBAR_WIDTH_EXPANDED } from './components/Sidebar.tsx';
import { MobileTopBar } from './components/MobileTopBar.tsx';
import { PageContent } from './components/PageContent.tsx';
import { UnsavedChangesDialog } from './components/UnsavedChangesDialog.tsx';
import { WorkspaceQuickSwitch } from './components/WorkspaceQuickSwitch.tsx';
import type { AgentClient } from './agent/client.ts';
import type { RunTabTarget } from './lib/run-tabs.ts';
import { PAGES, isPageAvailable, type PageId } from './nav.ts';

const PINNED_SLOTS = [1, 2, 3, 4, 5, 6, 7, 8, 9] as const;

/** Switches through `openWorkspace`, so the unsaved-edits guard applies; a refused path is dropped like the other entry points. */
function switchTo(client: AgentClient, path: string | undefined): void {
  if (path === undefined || isModalOpen()) return;
  void openWorkspace(client, path).catch(() => {});
}

/** Binds `workspace.pinned<n>`, live only while an Nth pinned workspace other than the open one exists; renders nothing. */
function PinnedShortcut({ n, client }: { n: number; client: AgentClient }) {
  const path = useAppStore(state => {
    const open = state.workspacePath === null
      ? null : { path: state.workspacePath, identityKey: state.workspaceIdentityKey ?? undefined };
    return nthPinnedWorkspace(state.appState?.recentWorkspaces ?? [], n, open)?.path;
  });
  useShortcut(`workspace.pinned${n}` as ActionId, () => switchTo(client, path), path !== undefined);
  return null;
}

/** Binds one page's action; `enabled` keeps an unavailable or gated page from swallowing its chord. */
function PageShortcut({ page, enabled, onGo }: { page: PageId; enabled: boolean; onGo: (page: PageId) => void }) {
  useShortcut(pageActionId(page), () => { if (!isModalOpen()) onGo(page); }, enabled);
  return null;
}

export function App({
  notifier = noopNotifier,
  notificationClicks = noopNotificationClicks,
}: { notifier?: Notifier; notificationClicks?: NotificationClicks } = {}) {
  const capabilities = useCapabilities();
  const dark = useDarkTheme();
  useDocumentTheme(dark);
  const page = useAppStore(state => state.page) as PageId;
  const setPage = useAppStore(state => state.setPage);
  const filesDirty = useAppStore(state => state.filesDirty);
  const setFilesDirty = useAppStore(state => state.setFilesDirty);
  /**
   * Navigation the unsaved-edits guard is holding until the user decides.
   * Carries a run tab target too, so a sidebar "Ongoing runs" click that
   * gets deferred still lands on the right run once the human answers.
   */
  const [pendingPage, setPendingPage] = useState<{ id: PageId; runTarget?: RunTabTarget } | null>(null);
  const [quickSwitchOpen, setQuickSwitchOpen] = useState(false);
  const workspacePath = useAppStore(state => state.workspacePath);
  const workspaceIdentityKey = useAppStore(state => state.workspaceIdentityKey);
  const pendingWorkspaceSwitch = useAppStore(state => state.pendingWorkspaceSwitch);
  const client = useAgentClient();
  const sidebarCollapsed = useAppStore(state => state.appState?.sidebarCollapsed ?? false);
  const patchAppState = useAppStore(state => state.patchAppState);
  useStartupRestore(client, capabilities);
  // Replays runs that started before this client connected — see use-job-attach.ts.
  useJobAttach(client);

  const toggleSidebar = useCallback(() => {
    // Read live, not from the render closure, so back-to-back toggles don't repeat a stale value.
    const next = !(useAppStore.getState().appState?.sidebarCollapsed ?? false);
    patchAppState({ sidebarCollapsed: next });
    void client.request('setUiState', { sidebarCollapsed: next }).catch(() => {});
  }, [client, patchAppState]);
  // Narrow layout: the sidebar is an overlay drawer. Its open state is local and
  // never touches `sidebarCollapsed`, so a phone visit leaves the desktop's choice alone.
  const narrow = useNarrowLayout();
  const [drawerOpen, setDrawerOpen] = useState(false);
  // What to do once the drawer has really unmounted. The drawer is a Modalizer,
  // and an unsaved-changes dialog or quick-switch opening in the same commit
  // would be the tabster race described below.
  const afterDrawerRef = useRef<(() => void) | null>(null);
  const closeDrawerThen = useCallback((action?: () => void) => {
    // Only replace a queued action when given one: a bare dismissal mid-exit must not drop it.
    if (action) afterDrawerRef.current = action;
    setDrawerOpen(false);
  }, []);
  // Runs once the drawer's exit has finished and its Modalizer is torn down.
  const onDrawerClosed = useCallback(() => {
    const action = afterDrawerRef.current;
    afterDrawerRef.current = null;
    action?.();
  }, []);
  // Widening the window with the drawer open must not leave it armed for the next narrow visit.
  // Any queued choice is flushed, since the drawer unmounting never fires its exit callback.
  useEffect(() => { if (!narrow) { setDrawerOpen(false); onDrawerClosed(); } }, [narrow, onDrawerClosed]);
  // The quick-switch is a Modalizer too: with the drawer open, close it first.
  useShortcut('workspace.quickSwitch', useCallback(() => {
    if (narrow && drawerOpen) closeDrawerThen(() => setQuickSwitchOpen(true));
    else setQuickSwitchOpen(true);
  }, [narrow, drawerOpen, closeDrawerThen]));
  const toggleDrawer = useCallback(() => setDrawerOpen(open => !open), []);
  useShortcut('view.toggleSidebar', narrow ? toggleDrawer : toggleSidebar);
  useWindowTitle();

  const recentWorkspaces = useAppStore(state => state.appState?.recentWorkspaces);
  const openRef = workspacePath === null ? null : { path: workspacePath, identityKey: workspaceIdentityKey ?? undefined };
  const previous = previousWorkspace(recentWorkspaces ?? [], openRef);
  // Unbound-in-effect with nothing to switch to, so the chord is not swallowed.
  useShortcut('workspace.previous', () => switchTo(client, previous?.path), previous !== undefined);

  function goToPage(next: PageId, runTarget?: RunTabTarget): void {
    // A preview tab, like any other single-click open.
    if (runTarget !== undefined) useAppStore.getState().openRunTab(runTarget, { pin: false });
    setPage(next);
    void client.request('setUiState', { lastPage: next }).catch(() => {});
  }

  function requestPage(next: PageId): void {
    // Leaving Files unmounts FilesPage, taking any unsaved draft with it —
    // its own in-page guard can't see this exit, so it has to be caught here
    // (spec: "selecting another file, switching tabs, or closing with
    // unsaved edits").
    if (page === 'files' && next !== 'files' && filesDirty) {
      setPendingPage({ id: next });
      return;
    }
    goToPage(next);
  }

  /**
   * Opens a run from the sidebar's "Ongoing runs" section. Two guards, but
   * only one ever applies to a given click:
   *  1. A job from another workspace switches first, via the same
   *     `openWorkspace` every other switch path uses — including its own
   *     unsaved-edits dialog. A `false` return means the human chose to keep
   *     editing, so this must not navigate. That dialog already resolved
   *     `filesDirty` for this click, so guard 2 must not re-check the
   *     (now-stale) closure value on this path.
   *  2. A same-workspace click still leaves Files, which can silently drop an
   *     unsaved draft — the same guard `requestPage` applies. This only runs
   *     when guard 1 didn't, since nothing switched.
   */
  async function openRun(job: JobState): Promise<void> {
    const target: RunTabTarget = {
      workdir: job.workdir ?? workspacePath ?? '',
      identityKey: job.identityKey ?? (job.workdir === undefined ? workspaceIdentityKey ?? undefined : undefined),
      jobId: job.jobId,
      runId: job.runId,
    };
    const here = workspacePath === null ? null : { path: workspacePath, identityKey: workspaceIdentityKey ?? undefined };
    if (job.workdir !== undefined && (here === null || !jobInWorkspace(job, here))) {
      const opened = await openWorkspace(client, job.workdir).catch(() => false);
      if (!opened) return;
      // The agent may have canonicalised the path; the tab must match the
      // workspace that is now open, or it would read as another workspace.
      const now = useAppStore.getState();
      goToPage('runs', {
        ...target,
        workdir: now.workspacePath ?? target.workdir,
        identityKey: now.workspaceIdentityKey ?? target.identityKey,
      });
      return;
    }
    if (page === 'files' && filesDirty) {
      setPendingPage({ id: 'runs', runTarget: target });
      return;
    }
    goToPage('runs', target);
  }

  // openRun reads page, filesDirty and workspacePath, so the subscription
  // below calls through a ref to always get the current render's closure.
  const openRunRef = useRef(openRun);
  openRunRef.current = openRun;
  useEffect(
    () =>
      notificationClicks(jobId => {
        const job = useAppStore.getState().jobs[jobId];
        if (job !== undefined) void openRunRef.current(job);
      }),
    [notificationClicks],
  );

  return (
    <FluentProvider
      theme={dark ? pbDarkTheme : pbLightTheme}
      customStyleHooks_unstable={SPINNER_STYLE_HOOKS}
      style={{ height: '100%' }}
    >
      <NotificationBridge notifier={notifier} />
      {PINNED_SLOTS.map(n => <PinnedShortcut key={n} n={n} client={client} />)}
      {PAGES.map(def => (
        <PageShortcut
          key={def.id}
          page={def.id}
          enabled={isPageAvailable(def, capabilities) && (!def.requiresWorkspace || workspacePath !== null)}
          onGo={requestPage}
        />
      ))}
      <div style={{ display: 'flex', flexDirection: 'column', height: '100%' }}>
        <UpdateBanner />
        <AgentDownBanner />
        {narrow && <MobileTopBar page={page} onOpenNavigation={() => setDrawerOpen(true)} />}
        <div style={{ display: 'flex', flex: 1, minHeight: 0 }}>
          {!narrow && (
            <Sidebar
              page={page}
              onSelectPage={requestPage}
              onOpenRun={job => void openRun(job)}
              collapsed={sidebarCollapsed}
              onToggleCollapsed={toggleSidebar}
            />
          )}
          <main
            style={{
              flex: 1, minWidth: 0, minHeight: 0, overflow: 'hidden', display: 'flex', flexDirection: 'column',
              ...(narrow ? { paddingBottom: 'env(safe-area-inset-bottom)' } : null),
            }}
          >
            <PageContent page={page} onNavigate={next => goToPage(next)} />
          </main>
        </div>
      </div>

      {narrow && (
        <OverlayDrawer
          open={drawerOpen}
          position="start"
          onOpenChange={(_, data) => { if (!data.open) closeDrawerThen(); }}
          surfaceMotion={{ onMotionFinish: (_, data) => { if (data.direction === 'exit') onDrawerClosed(); } }}
          style={{ width: SIDEBAR_WIDTH_EXPANDED, maxWidth: '85vw' }}
        >
          <Sidebar
            page={page}
            onSelectPage={requestPage}
            onOpenRun={job => void openRun(job)}
            // Resolves once the drawer is unmounted; the choice proceeds after that.
            onNavigate={() => new Promise<void>(resolve => closeDrawerThen(resolve))}
          />
        </OverlayDrawer>
      )}

      {/*
        * Yields to the guard: choosing a workspace here with unsaved edits
        * raises the dialog, and two live Modalizers is the tabster race. It
        * comes back if the answer was "keep editing", which is also the right
        * place to land.
        */}
      {quickSwitchOpen && pendingWorkspaceSwitch === null && (
        <WorkspaceQuickSwitch onClose={() => setQuickSwitchOpen(false)} />
      )}

      {/*
        * At most one guard dialog is ever mounted. A page switch and a
        * workspace switch can't both be initiated in the same tick, but
        * stacking two Modalizers is the tabster race described above, so the
        * exclusion is enforced rather than assumed.
        */}
      {pendingWorkspaceSwitch !== null ? (
        <UnsavedChangesDialog
          onDiscard={() => settlePendingWorkspaceSwitch(true)}
          onKeepEditing={() => settlePendingWorkspaceSwitch(false)}
        />
      ) : pendingPage !== null && (
        <UnsavedChangesDialog
          onDiscard={() => {
            const next = pendingPage;
            setPendingPage(null);
            setFilesDirty(false);
            goToPage(next.id, next.runTarget);
          }}
          onKeepEditing={() => setPendingPage(null)}
        />
      )}
    </FluentProvider>
  );
}
