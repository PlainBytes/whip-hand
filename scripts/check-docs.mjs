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
 *   which break across releases (relative links are rewritten by the site);
 * - docs/reference/cli.md has a section for every command in
 *   parity/fixtures/cli-surface.json (a subcommand may sit under its group's
 *   heading), each naming every `--long` option the command has, and no
 *   section for a command that no longer exists;
 * - every workflow key the schema accepts (scraped from
 *   crates/whiphand-core/src/schema) is named in code in the format reference
 *   and in at least one guide under docs/guides/.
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

/** The CLI's commands from the parity fixture, as `{ name, options }`; empty when the fixture is absent. */
export function cliCommands(root) {
  const file = path.join(root, 'parity', 'fixtures', 'cli-surface.json');
  if (!existsSync(file)) return [];
  return (JSON.parse(readFileSync(file, 'utf8')).commands ?? []).map(c => ({ name: c.name, options: c.options ?? [] }));
}

const CLI_PAGE = 'docs/reference/cli.md';

/** Problems with docs/reference/cli.md against the CLI's commands. */
export function checkCliDocs(root) {
  const commands = cliCommands(root);
  if (commands.length === 0) return [];
  const text = readMarkdown(path.join(root, CLI_PAGE));
  if (text === null) return [`${CLI_PAGE}: the page does not exist`];
  // Sections keyed by their `###` heading (backticks stripped); each runs to the next `##` or `###`.
  const sections = new Map();
  let current = null;
  for (const { line } of proseLines(text, false)) {
    const m = /^(#{2,3})\s+(.*?)\s*#*\s*$/.exec(line);
    if (m) {
      current = m[1] === '###' ? m[2].replace(/`/g, '').trim() : null;
      if (current !== null) sections.set(current, []);
    } else if (current !== null) sections.get(current).push(line);
  }
  const body = new Map([...sections].map(([k, v]) => [k, v.join('\n')]));
  const page = text;
  const names = new Set(commands.map(c => c.name));
  const groups = new Set(commands.map(c => c.name.split(' ')[0]));
  const problems = [];
  const has = (haystack, flag) => new RegExp(`(?<![\\w-])${flag.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\w-])`).test(haystack);
  for (const c of commands) {
    const key = body.has(c.name) ? c.name : body.has(c.name.split(' ')[0]) ? c.name.split(' ')[0] : null;
    if (key === null) {
      problems.push(`${CLI_PAGE}: the command '${c.name}' has no section`);
      continue;
    }
    for (const o of c.options) {
      if (o.long) {
        if (!has(body.get(key), o.long)) problems.push(`${CLI_PAGE}: the '${key}' section never names ${o.long}`);
      } else if (o.short && !has(page, o.short)) {
        problems.push(`${CLI_PAGE}: the page never names ${o.short}`);
      }
    }
  }
  for (const heading of sections.keys()) {
    if (!names.has(heading) && !groups.has(heading)) {
      problems.push(`${CLI_PAGE}: the heading '${heading}' names no command`);
    }
  }
  return problems;
}

const SCHEMA_DIR = 'crates/whiphand-core/src/schema';
const SHAPE_FILE = `${SCHEMA_DIR}/shape.rs`;

/**
 * Every workflow key the schema reads, scraped from shape.rs (`field!` calls,
 * `cx.key("k"`, `.get("k")`, `only_keys` lists) and `ROOT_KEYS` in mod.rs.
 * Returns [] when shape.rs is absent, and also when the `field!` scrape on its
 * own misses `steps`, `prompt` or `model`: the other patterns and ROOT_KEYS
 * still find a few keys, so without that a changed `field!` form would drop
 * most keys and pass.
 */
export function schemaKeys(root) {
  const shape = readMarkdown(path.join(root, SHAPE_FILE));
  if (shape === null) return [];
  const fields = new Set();
  for (const m of shape.matchAll(/field!\(\s*cx\s*,\s*\w+\s*,\s*"([^"]+)"/g)) fields.add(m[1]);
  if (!['steps', 'prompt', 'model'].every(k => fields.has(k))) return [];
  const keys = new Set(fields);
  for (const m of shape.matchAll(/\bcx\.key\(\s*"([^"]+)"/g)) keys.add(m[1]);
  for (const m of shape.matchAll(/\.get\(\s*"([^"]+)"\s*\)/g)) keys.add(m[1]);
  for (const m of shape.matchAll(/only_keys\([^;]*?&\[([^\]]*)\]/g)) {
    for (const k of m[1].matchAll(/"([^"]+)"/g)) keys.add(k[1]);
  }
  const mod = readMarkdown(path.join(root, SCHEMA_DIR, 'mod.rs'));
  const root_keys = mod === null ? null : /const ROOT_KEYS[^=]*=\s*\[([^\]]*)\]/.exec(mod);
  if (root_keys) for (const k of root_keys[1].matchAll(/"([^"]+)"/g)) keys.add(k[1]);
  return [...keys];
}

/** The code in a markdown text: inline code spans and the lines of fenced blocks, joined by newlines. */
export function codeSpans(text) {
  const out = [];
  let fence = null;
  for (const line of text.split(/\r?\n/)) {
    const m = /^\s*(`{3,}|~{3,})(.*)$/.exec(line);
    if (m) {
      if (fence === null) fence = m[1];
      else if (m[1][0] === fence[0] && m[1].length >= fence.length && m[2].trim() === '') fence = null;
      continue;
    }
    if (fence !== null) out.push(line);
    else for (const span of line.matchAll(/`([^`]+)`/g)) out.push(span[1]);
  }
  return out.join('\n');
}

const REFERENCE_PAGE = 'crates/whiphand-core/reference/workflow-authoring.md';

/** Problems with workflow keys the format reference or the guides never name in code. */
export function checkKeyDocs(root) {
  const keys = schemaKeys(root);
  if (!existsSync(path.join(root, SHAPE_FILE))) return [];
  if (keys.length === 0 || !keys.includes('kind')) {
    return [`${SHAPE_FILE}: found no workflow keys; update schemaKeys in scripts/check-docs.mjs`];
  }
  const named = (code, key) => new RegExp(`(?<![\\w-])${key}(?![\\w-])`).test(code);
  const reference = readMarkdown(path.join(root, REFERENCE_PAGE));
  const referenceCode = reference === null ? '' : codeSpans(reference);
  const guides = docsMarkdown(root).filter(p => p.startsWith('docs/guides/'));
  const guideCode = guides.map(p => codeSpans(readMarkdown(path.join(root, p)) ?? '')).join('\n');
  const problems = [];
  for (const key of keys) {
    if (!named(referenceCode, key)) problems.push(`${REFERENCE_PAGE}: the workflow key '${key}' is never named in code`);
    if (!named(guideCode, key)) problems.push(`docs/guides: the workflow key '${key}' is never named in code`);
  }
  return problems;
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
  problems.push(...checkCliDocs(root));
  problems.push(...checkKeyDocs(root));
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
