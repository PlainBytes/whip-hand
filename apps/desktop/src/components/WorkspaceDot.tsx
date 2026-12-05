import { workspaceColorVar } from '../lib/workspace-identity.ts';

/**
 * The workspace's identity square (`@plainbytes/ui` `pb-swatch`): 8px with
 * `radius-xs` corners in its categorical colour, always beside the
 * workspace's name. aria-hidden because that name already says which
 * workspace it is, and a colour is not something a reader can convey.
 *
 * `size` is only for the collapsed sidebar, where the square stands in for
 * the name on an icon-only button that carries it as its label.
 */
export function WorkspaceDot({ path, identityKey, size }: { path: string; identityKey?: string | undefined; size?: number }) {
  return (
    <span
      aria-hidden
      className="pb-swatch"
      style={{
        ['--cat' as string]: `var(${workspaceColorVar(path, identityKey)})`,
        ...(size ? { width: size, height: size } : {}),
      }}
    />
  );
}
