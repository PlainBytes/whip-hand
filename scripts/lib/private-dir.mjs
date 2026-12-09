/**
 * Claims a fixed path as a private, exclusive directory. The directory is
 * created atomically with mode 0700 (so creation is the lock), holds the
 * owner's pid, and an existing path is only taken over when it is a real
 * directory we own and that nobody else can reach, and its owner is gone.
 */
import fs from 'node:fs';
import path from 'node:path';

/**
 * Why an existing path (an `fs.lstatSync` result) must not be taken over, or
 * `null` when it may be. Ownership and mode are only checked off Windows,
 * where they carry no meaning.
 */
export function claimableProblem(stat, { platform = process.platform, uid = process.getuid?.() } = {}) {
  if (stat.isSymbolicLink()) return 'it is a symbolic link';
  if (!stat.isDirectory()) return 'it is not a directory';
  if (platform !== 'win32') {
    if (stat.uid !== uid) return 'it is owned by another user';
    if ((stat.mode & 0o077) !== 0) return 'it is accessible to other users';
  }
  return null;
}

function processAlive(pid) {
  try {
    return process.kill(pid, 0);
  } catch (error) {
    return error.code === 'EPERM';
  }
}

function ownerPid(dir) {
  try {
    const pid = Number(fs.readFileSync(path.join(dir, 'pid'), 'utf8'));
    return Number.isInteger(pid) && pid > 0 ? pid : null;
  } catch {
    return null;
  }
}

/** Claims `dir`; returns `release()`, which removes it. Throws when it can't. */
export function claimPrivateDir(dir, deps = {}) {
  const platform = deps.platform ?? process.platform;
  const uid = deps.uid ?? process.getuid?.();
  const isAlive = deps.isAlive ?? processAlive;
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      fs.mkdirSync(dir, { mode: 0o700 });
    } catch (error) {
      if (error.code !== 'EEXIST') throw error;
      const problem = claimableProblem(fs.lstatSync(dir), { platform, uid });
      if (problem) throw new Error(`refusing to use ${dir}: ${problem}`);
      const pid = ownerPid(dir);
      if (pid !== null && isAlive(pid)) throw new Error(`another process (pid ${pid}) is using ${dir}; wait for it to finish`);
      fs.rmSync(dir, { recursive: true, force: true });
      continue;
    }
    fs.writeFileSync(path.join(dir, 'pid'), String(process.pid), { flag: 'wx', mode: 0o600 });
    return () => fs.rmSync(dir, { recursive: true, force: true });
  }
  throw new Error(`could not claim ${dir}`);
}
