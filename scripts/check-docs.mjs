#!/usr/bin/env node
/**
 * Checks the docs that the PlainBytes site publishes (plainbytes.github.io
 * reads them from this repo at the release tag):
 *
 * - every page under `docs:` in plainbytes.yml exists and starts with exactly
 *   one `# Title` (the site's sidebar label);
 * - every relative link and image in the README, CONTRIBUTING.md and the
 *   markdown under docs/ points at a file that exists, and an `#anchor` on it
 *   (or on the page itself) names a heading that exists;
 * - no published page links to the site or to this repo's `blob/` URLs,
 *   which break across releases (relative links are rewritten by the site).
 *
 * Usage: node scripts/check-docs.mjs [repo root]. Exit 0 clean, 1 problems.
 */
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parse } from 'yaml';

/** The `docs:` list from plainbytes.yml, as `{ path, title? }` entries. */
export function manifestDocs(root) {
  const file = path.join(root, 'plainbytes.yml');
  if (!existsSync(file)) return [];
  const manifest = parse(readFileSync(file, 'utf8')) ?? {};
  return (manifest.docs ?? []).map(entry => (typeof entry === 'string' ? { path: entry } : entry));
}

/** The lines of a markdown text outside fenced code blocks, with their 1-based numbers. */
function proseLines(text, stripCode = true) {
  const out = [];
  let fence = null;
  text.split(/\r?\n/).forEach((line, i) => {
    const m = /^\s*(`{3,}|~{3,})(.*)$/.exec(line);
    if (m) {
      // A fence closes only on the same character, at least as long, with nothing after it.
      if (fence === null) fence = m[1];
      else if (m[1][0] === fence[0] && m[1].length >= fence.length && m[2].trim() === '') fence = null;
      return;
    }
    if (fence === null) out.push({ line: stripCode ? line.replace(/`[^`]*`/g, '') : line, n: i + 1 });
  });
  return out;
}

/** GitHub's heading anchor for a heading's text. */
export function slug(heading) {
  return heading
    .trim()
    .toLowerCase()
    .replace(/`/g, '')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/\s/g, '-');
}

/** Every anchor a markdown text's headings produce, duplicates numbered as GitHub does. */
export function anchors(text) {
  const seen = new Map();
  const result = new Set();
  for (const { line } of proseLines(text, false)) {
    const m = /^#{1,6}\s+(.*?)\s*#*\s*$/.exec(line);
    if (!m) continue;
    const base = slug(m[1]);
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    result.add(count === 0 ? base : `${base}-${count}`);
  }
  return result;
}

/** Every link and image target in a markdown text, with its line number. */
export function links(text) {
  const found = [];
  for (const { line, n } of proseLines(text)) {
    for (const m of line.matchAll(/!?\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g)) found.push({ target: m[1], n });
    for (const m of line.matchAll(/\b(?:src|href)="([^"]+)"/g)) found.push({ target: m[1], n });
    for (const m of line.matchAll(/\bsrcset="([^"]+)"/g)) {
      for (const part of m[1].split(',')) found.push({ target: part.trim().split(/\s+/)[0], n });
    }
  }
  return found;
}

const EXTERNAL = /^[a-z][a-z0-9+.-]*:/i;
const FORBIDDEN = [
  /^https?:\/\/plainbytes\.github\.io(?:[/?#]|$)/i,
  /^https?:\/\/github\.com\/PlainBytes\/whip-hand\/(?:blob|tree)\//i,
];

/** A markdown file's text, or null when the path is missing or not a readable file. */
function readMarkdown(file) {
  try {
    return readFileSync(file, 'utf8');
  } catch {
    return null;
  }
}

/** Problems with one markdown file's links, as `file:line: message` strings. */
function checkLinks(root, rel, published) {
  const problems = [];
  const file = path.join(root, rel);
  const text = readFileSync(file, 'utf8');
  for (const { target, n } of links(text)) {
    const where = `${rel}:${n}`;
    if (EXTERNAL.test(target)) {
      if (published && FORBIDDEN.some(re => re.test(target))) {
        problems.push(`${where}: use a relative link instead of ${target}`);
      }
      continue;
    }
    const [pathPart, anchor] = target.split('#', 2);
    const resolved = pathPart === '' ? file : path.resolve(path.dirname(file), decodeURI(pathPart));
    if (anchor && resolved.endsWith('.md')) {
      // Read once, rather than check and then read, so the file can't change in between.
      const linked = readMarkdown(resolved);
      if (linked === null) problems.push(`${where}: ${target} does not exist`);
      else if (!anchors(linked).has(anchor)) {
        problems.push(`${where}: ${target} names no heading in ${path.relative(root, resolved).split(path.sep).join('/')}`);
      }
    } else if (!existsSync(resolved)) {
      problems.push(`${where}: ${target} does not exist`);
    }
  }
  return problems;
}

/** Tracked-looking markdown files under docs/, skipping dot folders. */
function docsMarkdown(root) {
  const out = [];
  const walk = dir => {
    if (!existsSync(dir)) return;
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.name.startsWith('.')) continue;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name.endsWith('.md')) out.push(path.relative(root, full).split(path.sep).join('/'));
    }
  };
  walk(path.join(root, 'docs'));
  return out;
}

/** Every problem with the repo's docs, as human-readable lines; empty when clean. */
export function checkDocs(root) {
  const problems = [];
  const listed = manifestDocs(root);
  const published = new Set();
  for (const entry of listed) {
    const rel = entry.path;
    if (typeof rel !== 'string' || rel === '') {
      problems.push(`plainbytes.yml: a docs entry has no path`);
      continue;
    }
    published.add(rel);
    if (!existsSync(path.join(root, rel))) {
      problems.push(`plainbytes.yml: docs page ${rel} does not exist`);
      continue;
    }
    const text = readFileSync(path.join(root, rel), 'utf8');
    if (!text.startsWith('# ')) problems.push(`${rel}:1: a docs page must start with a "# " title`);
    const titles = proseLines(text).filter(({ line }) => /^#\s/.test(line));
    if (titles.length > 1) problems.push(`${rel}:${titles[1].n}: a docs page has exactly one "# " title`);
  }
  const files = new Set(['README.md', 'CONTRIBUTING.md', ...docsMarkdown(root), ...published]);
  for (const rel of files) {
    if (!existsSync(path.join(root, rel))) continue;
    problems.push(...checkLinks(root, rel, rel === 'README.md' || published.has(rel)));
  }
  return problems;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = path.resolve(process.argv[2] ?? path.join(path.dirname(fileURLToPath(import.meta.url)), '..'));
  const problems = checkDocs(root);
  for (const p of problems) console.error(p);
  if (problems.length > 0) {
    console.error(`check-docs: ${problems.length} problem(s)`);
    process.exit(1);
  }
  console.log('check-docs: ok');
}
