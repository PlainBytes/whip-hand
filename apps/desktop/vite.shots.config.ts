import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { defineConfig, type Plugin } from 'vite';
import react from '@vitejs/plugin-react';
import { failOnWarn } from './vite-fail-on-warn.ts';

const appDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(appDir, '../..');

/**
 * These modules reach for `@tauri-apps/*` behind a dynamic import that a runtime
 * `__TAURI_INTERNALS__` check never lets execute outside the desktop shell. The
 * bundler still resolves the specifier, so they resolve to a throwing stub.
 *
 * Keyed on the importer rather than a blanket alias, which would silently absorb
 * a genuine mistake in some new file.
 */
const TAURI_GUARDED_IMPORTERS = [
  'src/lib/notifier.ts',
  'src/lib/window-state.ts',
  'src/lib/updater.ts',
].map(rel => path.resolve(appDir, rel));

const TAURI_STUB = path.resolve(appDir, 'src/shots/tauri-unavailable.ts');

/** Fails the build if anything else in the screenshot graph reaches for a Tauri module. */
function forbidTauri(): Plugin {
  return {
    name: 'whiphand:forbid-tauri',
    enforce: 'pre',
    resolveId(id, importer) {
      if (!id.startsWith('@tauri-apps/')) return null;
      if (importer && TAURI_GUARDED_IMPORTERS.includes(path.resolve(importer))) return TAURI_STUB;
      throw new Error(
        `the screenshot bundle must not import '${id}'` +
        `${importer ? ` (from ${path.relative(repoRoot, importer)})` : ''}. ` +
        'Reach the desktop-only capability through capabilities.tsx instead.',
      );
    },
  };
}

// Any warning fails `vite build` — see vite-fail-on-warn.ts.
const warnings = failOnWarn();

/**
 * The screenshot-only build of the desktop UI, used by `npm run screenshots`
 * and shipped nowhere. It has its own entry and output, so it is a separate
 * config rather than a mode of vite.config.ts.
 */
export default defineConfig({
  plugins: [forbidTauri(), react(), warnings.plugin],
  customLogger: warnings.customLogger,
  clearScreen: false,
  base: './',
  build: {
    // NOT 'dist': that is tauri.conf.json's frontendDist.
    outDir: 'dist-shots',
    emptyOutDir: true,
    // Same budget as vite.config.ts.
    chunkSizeWarningLimit: 1600,
    rolldownOptions: {
      input: path.resolve(appDir, 'index.shots.html'),
      // No INEFFECTIVE_DYNAMIC_IMPORT exemption: no Tauri module is in this graph.
      onwarn: warnings.onwarn,
    },
  },
});
