import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';
import { failOnWarn } from './vite-fail-on-warn.ts';

const appDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(appDir, '../..');

/**
 * These three modules reach for `@tauri-apps/*` behind a dynamic import that a
 * runtime `__TAURI_INTERNALS__` check never lets execute in a browser. The
 * runtime guard does not satisfy the BUNDLER, which still resolves the
 * specifier to build the chunk — so they resolve to a throwing stub instead.
 *
 * An allow-list keyed on the importer, rather than a blanket alias: a blanket
 * alias would silently absorb a genuine mistake in some new file, which is
 * exactly what forbidTauri exists to prevent.
 */
const TAURI_GUARDED_IMPORTERS = [
  'src/lib/notifier.ts',
  'src/lib/window-state.ts',
  'src/lib/updater.ts',
].map(rel => path.resolve(appDir, rel));

const TAURI_STUB = path.resolve(appDir, 'src/web/tauri-unavailable.ts');

/**
 * NOT 'dist' — that is tauri.conf.json's frontendDist, and clobbering it would
 * make the desktop app boot the browser build.
 */
const WEB_OUT_DIR = 'dist-web';

/**
 * Fails the build if anything in the web graph reaches for a Tauri module.
 *
 * A lint rule or a test asserting "no @tauri-apps in the bundle" can be
 * disabled, skipped, or simply not run. This cannot: the bundle does not
 * exist unless the graph is clean, and the message names the offending
 * import instead of leaving a blank page and a console error about
 * __TAURI_INTERNALS__ at runtime.
 */
function forbidTauri(): Plugin {
  return {
    name: 'whiphand:forbid-tauri',
    enforce: 'pre',
    resolveId(id, importer) {
      if (!id.startsWith('@tauri-apps/')) return null;
      if (importer && TAURI_GUARDED_IMPORTERS.includes(path.resolve(importer))) return TAURI_STUB;
      throw new Error(
        `the web bundle must not import '${id}'` +
        `${importer ? ` (from ${path.relative(repoRoot, importer)})` : ''}. ` +
        'Reach the desktop-only capability through capabilities.tsx instead.',
      );
    },
  };
}

/**
 * The entry HTML has to be called index.web.html in the source tree (index.html
 * is already the desktop's), but has to SHIP as index.html so the agent's
 * static server can serve it from the root without special-casing a name.
 *
 * Renamed on disk in closeBundle rather than rewritten in generateBundle:
 * rolldown emits the HTML asset after generateBundle runs, so a bundle-map
 * edit there silently loses the file — which is exactly what happened.
 */
function emitAsIndexHtml(): Plugin {
  // Read from the RESOLVED config, not from a constant: the packaging script
  // overrides the output with `--outDir`, and a hardcoded path silently left
  // the resource tree with an unrenamed index.web.html that the agent then
  // reported as "never built".
  let outDir = '';
  return {
    name: 'whiphand:index-html',
    configResolved(config) {
      outDir = path.resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      const from = path.join(outDir, 'index.web.html');
      const to = path.join(outDir, 'index.html');
      if (!fs.existsSync(from)) {
        throw new Error(`expected ${from} after the build; the web bundle has no entry HTML`);
      }
      fs.renameSync(from, to);
    },
  };
}

/**
 * The browser build of the same React app the desktop runs. Separate config
 * rather than a mode flag on vite.config.ts, for the same reason
 * vitest.config.ts is separate: the two have genuinely different entry points,
 * outputs and constraints, and a shared file with three conditionals in it is
 * harder to be sure about than two short ones.
 */
// Any warning fails `vite build` — see vite-fail-on-warn.ts.
const warnings = failOnWarn();

export default defineConfig({
  plugins: [forbidTauri(), react(), emitAsIndexHtml(), warnings.plugin],
  customLogger: warnings.customLogger,
  clearScreen: false,
  // Served from the root of the agent's HTTP server.
  base: '/',
  build: {
    outDir: WEB_OUT_DIR,
    emptyOutDir: true,
    rollupOptions: {
      input: path.resolve(appDir, 'index.web.html'),
      onwarn: warnings.onwarn,
    },
    /**
     * A budget, not a silencer: 1600 kB is sized so the largest third-party lazy
     * chunk we cannot split — mermaid's elk layout engine, ~1.5 MB, fetched only
     * when a diagram needs it — fits. Pages are lazy-loaded in
     * components/PageContent.tsx so the entry chunk a browser (possibly a phone)
     * pays for up front stays well under it. The build must stay warning-free,
     * and CI enforces that, so a chunk crossing this line is a failure to fix by
     * splitting, not by raising the number. Same budget as vite.config.ts.
     *
     * pdf.js's worker (~1.2 MB) is emitted as a separate .mjs asset, which this
     * check does not measure at all.
     */
    chunkSizeWarningLimit: 1600,
  },
});
