import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { failOnWarn } from './vite-fail-on-warn.ts';

// Any warning fails `vite build` — see vite-fail-on-warn.ts.
const warnings = failOnWarn();

// https://vite.dev/config/
export default defineConfig({
  plugins: [react(), warnings.plugin],
  customLogger: warnings.customLogger,
  clearScreen: false,
  build: {
    /**
     * A budget, not a silencer: 1600 kB is sized so the largest third-party lazy
     * chunk we cannot split — mermaid's elk layout engine, ~1.5 MB — fits, and
     * everything of ours stays well under it (pages are lazy-loaded in
     * components/PageContent.tsx to keep the entry chunk small). The build must
     * stay warning-free, and CI enforces that, so a chunk crossing this line is
     * a failure to fix by splitting, not by raising the number. The same budget
     * is set in vite.web.config.ts.
     *
     * The pdf.js worker is emitted as a separate .mjs asset, which this check
     * does not measure at all.
     */
    chunkSizeWarningLimit: 1600,
    rolldownOptions: {
      /**
       * The `await import()` calls in src/lib/updater.ts are an isolation
       * device, not a code-splitting one: createTauriUpdater() returns
       * noopUpdater when `__TAURI_INTERNALS__` is absent, so vitest/jsdom never
       * loads `@tauri-apps/*` at all, and vite.web.config.ts's forbidTauri
       * rewrites the same specifiers to a throwing stub for the browser bundle.
       *
       * Rolldown is right that it cannot move those modules into their own
       * chunk — the desktop shell also imports them statically (api/core from
       * files/tauri-fs.ts and agent/inprocess-transport.ts, plugin-shell from
       * main.tsx). That costs nothing, since a desktop build needs them eagerly
       * regardless. But it is a warning no one can ever act on, and a build that
       * always prints un-actionable warnings trains people to skim past the
       * ones that matter.
       *
       * Scoped to the `@tauri-apps` namespace, and to this warning code. Not
       * scoped to updater.ts as the importer: rolldown reports one warning per
       * imported MODULE, listing dynamic importers first in `ids` and static
       * ones after, with no marker between them — so "updater.ts is the dynamic
       * importer" cannot actually be asserted, only guessed at from position.
       * A narrower-looking check on `ids[0]` was tried and kept matching once a
       * second dynamic importer was added, which is worse than no check: it
       * reads as a guard while guarding nothing.
       *
       * Exempting the whole namespace is the honest scope anyway. A desktop
       * build links `@tauri-apps/*` eagerly by construction — that is what the
       * shell is — so an ineffective-dynamic-import report about it can never
       * carry information we have not already accepted.
       *
       * Every other module still warns. Verified by adding a reachable
       * `import('@fluentui/react-components')` to main.tsx, which reports as it
       * should. Note the probe has to be REACHABLE: an unused exported function
       * is tree-shaken out of the entry, never enters the graph, and produces no
       * warning — which looks exactly like a filter that is too broad.
       */
      onwarn(warning, defaultHandler) {
        const { code, id } = warning as { code?: string; id?: string };
        if (code === 'INEFFECTIVE_DYNAMIC_IMPORT' && id?.includes('/@tauri-apps/')) return;
        warnings.onwarn(warning, defaultHandler);
      },
    },
  },
  server: {
    port: 61337,
    strictPort: true,
  },
});
