/**
 * Which file of the screenshot build answers a URL. The page is served by
 * Playwright's request routing under an origin that exists nowhere.
 */
import fs from 'node:fs';
import path from 'node:path';
import { isInside } from './shots-fs.mjs';

export const SHOTS_ORIGIN = 'https://whiphand.shots';

const CONTENT_TYPES = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.css': 'text/css',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.woff2': 'font/woff2',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
};

/** `{ file, contentType }` for `url`, or `null` when `distDir` has nothing to serve for it. */
export function resolveShotsAsset(distDir, url) {
  try {
    const { origin, pathname } = new URL(url);
    if (origin !== SHOTS_ORIGIN) return null;
    const relative = pathname === '/' ? 'index.shots.html' : decodeURIComponent(pathname.slice(1));
    const root = fs.realpathSync(distDir);
    // realpath, so neither `..` nor a symlink can lead out of the build.
    const file = fs.realpathSync(path.resolve(root, relative));
    if (!isInside(root, file) || !fs.statSync(file).isFile()) return null;
    const contentType = CONTENT_TYPES[path.extname(file).toLowerCase()] ?? 'application/octet-stream';
    return { file, contentType };
  } catch {
    // A malformed URL or escape, or a missing file.
    return null;
  }
}
