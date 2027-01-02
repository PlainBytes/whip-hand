/**
 * Deletes a checkout's Rust target folders once they grow too large. Cargo never
 * clears old build output from them, so dependency bumps, compiler upgrades and
 * debug or test builds pile up until someone deletes them by hand.
 */
import fs from 'node:fs';
import path from 'node:path';

/** 10 GB. A fresh build needs about 3 GB at most in one folder. */
export const MAX_TARGET_BYTES = 10 * 1000 ** 3;

/** The two Rust target folders of the checkout at `root`. */
export function targetDirs(root) {
  return [path.resolve(root, 'target'), path.resolve(root, 'apps/desktop/src-tauri/target')];
}

/** `lstat` that answers `null` for an entry that is not there. */
function lstatIfPresent(file) {
  try {
    return fs.lstatSync(file);
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    throw error;
  }
}

/**
 * The summed size of the regular files in `dir`, at any depth. Symbolic links
 * are never followed. Cargo hard-links some outputs, so those files may be
 * counted more than once; this overestimate is accepted.
 */
function folderBytes(dir) {
  let names;
  try {
    names = fs.readdirSync(dir);
  } catch (error) {
    // Removed while measuring.
    if (error.code === 'ENOENT') return 0;
    throw error;
  }

  let bytes = 0;
  for (const name of names) {
    const file = path.join(dir, name);
    const stats = lstatIfPresent(file);
    if (stats?.isDirectory()) bytes += folderBytes(file);
    else if (stats?.isFile()) bytes += stats.size;
  }
  return bytes;
}

/**
 * Deletes each folder in `dirs` that holds more than `maxBytes`, judging each on
 * its own size, and returns `{ dir, bytes }` for the ones it deleted. A folder
 * that is missing, or is itself a symbolic link, is left alone.
 */
export function clearOversizedTargets({ dirs, maxBytes }) {
  const cleared = [];
  for (const dir of dirs) {
    // false for a symbolic link, since lstat describes the link itself
    if (!lstatIfPresent(dir)?.isDirectory()) continue;

    const bytes = folderBytes(dir);
    if (bytes <= maxBytes) continue;

    fs.rmSync(dir, { recursive: true, force: true });
    cleared.push({ dir, bytes });
  }
  return cleared;
}
