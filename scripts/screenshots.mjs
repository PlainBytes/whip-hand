#!/usr/bin/env node
/**
 * Regenerates the README screenshots in docs/img/, each in a light and a dark
 * theme: the terminal UI's (the snapshot tests' screens) and the desktop
 * app's (the screenshot build on a real agent over a demo workspace).
 *
 *   npm run screenshots                      # everything
 *   npm run screenshots -- --only tui        # one part: tui or desktop
 *   npm run screenshots -- --out-dir <dir>   # elsewhere than docs/img
 *
 * Needs cargo and Chromium (`npx playwright install chromium`); the desktop
 * part also needs `npm run build:parity` first. See CONTRIBUTING.md,
 * "Screenshots".
 */
import fs from 'node:fs';
import path from 'node:path';
import { parseArgs } from 'node:util';
import { repoRoot } from './package/common.mjs';
import { captureDesktop } from './screenshots/desktop.mjs';
import { captureTui } from './screenshots/tui.mjs';

const PARTS = ['tui', 'desktop'];
const THEMES = ['light', 'dark'];

const { values } = parseArgs({
  options: {
    only: { type: 'string' },
    'out-dir': { type: 'string', default: 'docs/img' },
  },
});
const only = values.only?.split(',') ?? PARTS;
for (const part of only) {
  if (!PARTS.includes(part)) throw new Error(`--only takes ${PARTS.join(', ')}; got '${part}'`);
}

const outDir = path.resolve(repoRoot, values['out-dir']);

const log = message => console.error(message);

let chromium;
try {
  ({ chromium } = await import('playwright-core'));
} catch {
  log('playwright-core is not installed — `npm ci` at the repo root');
  process.exit(1);
}
let browser;
try {
  browser = await chromium.launch({ headless: true });
} catch (error) {
  log(`Chromium did not launch (${error.message.split('\n')[0]}) — run \`npx playwright install chromium\``);
  process.exit(1);
}

fs.mkdirSync(outDir, { recursive: true });
try {
  if (only.includes('tui')) await captureTui({ browser, outDir, themes: THEMES, log });
  if (only.includes('desktop')) await captureDesktop({ browser, outDir, themes: THEMES, log });
} finally {
  await browser.close();
}
