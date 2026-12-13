/**
 * The Node side of the screenshot build's read-only filesystem
 * (apps/desktop/src/shots/shots-fs.ts), confined to one root.
 */
import fs from 'node:fs';
import path from 'node:path';

/** Whether `file` is `root` or lies under it. Both must already be resolved. */
export function isInside(root, file) {
  const relative = path.relative(root, file);
  return relative !== '..' && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative);
}

/** `file` with every symlink followed, as far as it exists. */
function realPath(file) {
  try {
    return fs.realpathSync(file);
  } catch (error) {
    const parent = path.dirname(file);
    if ((error.code !== 'ENOENT' && error.code !== 'ENOTDIR') || parent === file) throw error;
    return path.join(realPath(parent), path.basename(file));
  }
}

const OPS = {
  readDir: file => fs.readdirSync(file, { withFileTypes: true })
    .map(entry => ({ name: entry.name, isDirectory: entry.isDirectory() })),
  readFile: file => fs.readFileSync(file).toString('base64'),
  stat(file) {
    const stat = fs.statSync(file);
    return { size: stat.size, mtimeMs: stat.mtime.getTime(), isDirectory: stat.isDirectory() };
  },
  exists: file => fs.existsSync(file),
};

/** Runs one `__whiphandShotsFs` operation; throws for a path outside `root`. */
export function handleFsOp(root, op, target) {
  if (!Object.hasOwn(OPS, op)) throw new Error(`unknown filesystem operation '${op}'`);
  const file = realPath(path.resolve(target));
  if (!isInside(realPath(path.resolve(root)), file)) throw new Error(`refusing a path outside the workspace: ${target}`);
  return OPS[op](file);
}
