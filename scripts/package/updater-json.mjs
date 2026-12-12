#!/usr/bin/env node
/**
 * Checks the release's final latest.json, the file every installed desktop app
 * reads to find its update, before release.yml publishes the release:
 *
 *   node scripts/package/updater-json.mjs <latest.json> --tag v1.2.3 \
 *     --repo owner/name --assets <assets.json>
 *
 * `<assets.json>` is the draft release's asset list, a JSON array of
 * `{ id, name }` (the GitHub API's release assets, trimmed).
 *
 * tauri-action merges latest.json one desktop build at a time, so a leg that
 * lost its half, or a stale file from another version, would otherwise ship
 * silently and leave that platform without updates. The check fails closed:
 * `version` must be the tag without its `v`, and Linux x86_64, Windows x86_64
 * and macOS Apple silicon must each have an entry, under `{os}-{arch}` or
 * tauri-action's `{os}-{arch}-{installer}` key (the updater plugin tries the
 * second, then the first). Every entry present must have a non-empty
 * signature and a url to an asset of this release, of the kind that installer
 * takes.
 *
 * tauri-action writes API asset urls
 * (`https://api.github.com/repos/<repo>/releases/assets/<id>`, which the
 * updater plugin downloads with `Accept: application/octet-stream`); the
 * browser form (`https://github.com/<repo>/releases/download/<tag>/<name>`) is
 * accepted too. Either way the asset must be in the asset list.
 *
 * `validateUpdaterJson` is pure and exported for scripts/updater-json.test.mjs.
 */
import fs from 'node:fs';

/** The platforms every release must carry, with the updater file each one installs. */
export const REQUIRED_PLATFORMS = {
  'linux-x86_64': '.AppImage',
  'windows-x86_64': '.exe',
  'darwin-aarch64': '.app.tar.gz',
};

/** The file an `{os}-{arch}-{installer}` entry must point at, by installer. */
const INSTALLER_FILES = {
  appimage: '.AppImage',
  deb: '.deb',
  rpm: '.rpm',
  nsis: '.exe',
  msi: '.msi',
  app: '.app.tar.gz',
};

/** The file `key` must point at, or null when the key is not one this check knows. */
function expectedFile(key) {
  if (key in REQUIRED_PLATFORMS) return REQUIRED_PLATFORMS[key];
  for (const platform of Object.keys(REQUIRED_PLATFORMS)) {
    if (key.startsWith(`${platform}-`)) return INSTALLER_FILES[key.slice(platform.length + 1)] ?? null;
  }
  return null;
}

/** The base platform (`linux-x86_64`) that `key` belongs to, or null. */
function platformOf(key) {
  for (const platform of Object.keys(REQUIRED_PLATFORMS)) {
    if (key === platform) return platform;
    if (key.startsWith(`${platform}-`) && key.slice(platform.length + 1) in INSTALLER_FILES) return platform;
  }
  return null;
}

/**
 * The asset name `url` points at, or an error message. Only the two GitHub
 * url forms of this repo and this tag are accepted.
 */
function resolveUrl(url, { tag, repo, assets }) {
  const escapedRepo = repo.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const api = new RegExp(`^https://api\\.github\\.com/repos/${escapedRepo}/releases/assets/(\\d+)$`, 'i').exec(url);
  if (api) {
    if (!assets) return { error: `${url} names an asset by id, and no asset list was given to look it up` };
    const asset = assets.find(a => String(a.id) === api[1]);
    if (!asset) return { error: `${url} is not an asset of the ${tag} release` };
    return { name: asset.name };
  }
  const download = new RegExp(`^https://github\\.com/${escapedRepo}/releases/download/([^/]+)/([^/]+)$`, 'i').exec(url);
  if (download) {
    const [, urlTag, name] = download;
    if (urlTag !== tag) return { error: `${url} points at ${urlTag}, not ${tag}` };
    const decoded = decodeURIComponent(name);
    if (assets && !assets.some(a => a.name === decoded)) {
      return { error: `${url} names ${decoded}, which is not an asset of the ${tag} release` };
    }
    return { name: decoded };
  }
  return { error: `${url} is not a release asset url of ${repo}` };
}

/**
 * Every problem with `manifest` (latest.json, parsed) as the updater for
 * `tag` of `repo`; an empty array when there is none. `assets` is the
 * release's asset list (`{ id, name }`), or null when it is not known.
 */
export function validateUpdaterJson(manifest, { tag, repo, assets = null }) {
  const problems = [];
  if (manifest === null || typeof manifest !== 'object' || Array.isArray(manifest)) {
    return ['latest.json is not a JSON object'];
  }
  const version = tag.replace(/^v/, '');
  if (manifest.version !== version) {
    problems.push(`version is ${JSON.stringify(manifest.version)}, expected "${version}" (the tag ${tag})`);
  }
  const platforms = manifest.platforms;
  if (platforms === null || typeof platforms !== 'object' || Array.isArray(platforms)) {
    problems.push('platforms is missing or not an object');
    return problems;
  }

  for (const [key, entry] of Object.entries(platforms)) {
    const where = `platforms["${key}"]`;
    if (entry === null || typeof entry !== 'object') {
      problems.push(`${where} is not an object`);
      continue;
    }
    if (typeof entry.signature !== 'string' || entry.signature.trim() === '') {
      problems.push(`${where}.signature is empty`);
    }
    if (typeof entry.url !== 'string' || entry.url === '') {
      problems.push(`${where}.url is empty`);
      continue;
    }
    const resolved = resolveUrl(entry.url, { tag, repo, assets });
    if (resolved.error) {
      problems.push(`${where}.url: ${resolved.error}`);
      continue;
    }
    const file = expectedFile(key);
    if (file && !resolved.name.endsWith(file)) {
      problems.push(`${where}.url names ${resolved.name}, expected a ${file} file`);
    }
  }

  for (const platform of Object.keys(REQUIRED_PLATFORMS)) {
    if (!Object.keys(platforms).some(key => platformOf(key) === platform)) {
      problems.push(`platforms has no ${platform} entry (nor a ${platform}-<installer> one)`);
    }
  }
  return problems;
}

function parseArgs(argv) {
  const options = { file: null, tag: null, repo: null, assets: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--tag' || arg === '--repo' || arg === '--assets') {
      const value = argv[++i];
      if (value === undefined) throw new Error(`${arg} needs a value`);
      options[arg.slice(2)] = value;
    } else if (arg.startsWith('--')) {
      throw new Error(`unknown option ${arg}`);
    } else if (options.file === null) {
      options.file = arg;
    } else {
      throw new Error(`unexpected argument ${arg}`);
    }
  }
  for (const name of ['file', 'tag', 'repo', 'assets']) {
    if (!options[name]) {
      throw new Error('usage: updater-json.mjs <latest.json> --tag vX.Y.Z --repo owner/name --assets <assets.json>');
    }
  }
  return options;
}

function readJson(file, what) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch (error) {
    throw new Error(`cannot read ${what} ${file}: ${error.message}`);
  }
}

if (import.meta.filename === process.argv[1]) {
  try {
    const { file, tag, repo, assets: assetsFile } = parseArgs(process.argv.slice(2));
    const assets = readJson(assetsFile, 'the asset list');
    if (!Array.isArray(assets)) throw new Error(`the asset list ${assetsFile} is not a JSON array`);
    const problems = validateUpdaterJson(readJson(file, 'latest.json'), { tag, repo, assets });
    if (problems.length > 0) {
      for (const problem of problems) process.stderr.write(`  FAIL  ${problem}\n`);
      process.stderr.write(`\n  latest.json is not fit to publish with ${tag}\n`);
      process.exitCode = 1;
    } else {
      process.stdout.write(`  ok    latest.json is version ${tag.replace(/^v/, '')} with ${Object.keys(REQUIRED_PLATFORMS).join(', ')}\n`);
    }
  } catch (error) {
    process.stderr.write(`  FAIL  ${error.message}\n`);
    process.exitCode = 1;
  }
}
