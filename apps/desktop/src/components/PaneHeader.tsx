/**
 * The PlainBytes pane header (`pb-panehead`): the one 40px header for every
 * pane and detail view, with a hairline under it and the same order
 * everywhere: what it shows, facts, then actions pushed right.
 *
 * What it shows is either a title ("Files") or a file: a muted folder path
 * cut from the left when space runs out (an RTL box around an LTR <bdi>), then
 * the name, which is never cut. The path is relative; the absolute one lives
 * in a Copy path action and the tooltip, never in the header.
 *
 * Inside a narrow SplitView the main pane's header starts with a "← Files"
 * ghost button, taken from the split's context, so a preview need not know
 * which layout it sits in.
 */
import { createContext, useContext, type ReactNode } from 'react';
import { Button } from '@fluentui/react-components';
import { ArrowLeft16Regular, Document16Regular } from '@fluentui/react-icons';

export interface PaneBack {
  label: string;
  /** The accessible name, when "Back to <label>" doesn't read well. Keep the label's words in it. */
  name?: string;
  onBack: () => void;
}

/** Set by a narrow SplitView around its main pane. */
export const PaneBackContext = createContext<PaneBack | null>(null);

export type PaneHeaderProps = {
  /** Facts: a count, a size, `+7 −2`. Muted mono; gives way before the name. */
  meta?: ReactNode;
  /** Pushed right: a segmented switch, icon buttons, at most one labelled action. */
  actions?: ReactNode;
  /** Live states before the actions, such as a StatusBadge. */
  status?: ReactNode;
  'data-testid'?: string;
} & (
  | { title: ReactNode; path?: undefined; tooltip?: undefined }
  | {
      title?: undefined;
      /** Path relative to the workspace or run, `/`-separated. */
      path: string;
      /** Shown on hover: the absolute path. */
      tooltip?: string;
    }
);

/** Splits `a/b/c.md` into `a/b/` and `c.md`. */
export function splitPath(path: string): { dir: string; name: string } {
  const cut = path.lastIndexOf('/');
  return cut < 0 ? { dir: '', name: path } : { dir: path.slice(0, cut + 1), name: path.slice(cut + 1) };
}

export function PaneHeader(props: PaneHeaderProps) {
  const back = useContext(PaneBackContext);
  const { meta, actions, status } = props;
  return (
    <div
      className="pb-panehead"
      data-testid={props['data-testid']}
      // On a phone ("← Files" leads) the actions wrap under the name rather
      // than squeezing it out: the name is the one thing never cut.
      style={back ? { flexWrap: 'wrap', rowGap: 4, paddingBlock: 4 } : undefined}
    >
      {back && (
        <Button
          appearance="subtle"
          size="small"
          icon={<ArrowLeft16Regular />}
          onClick={back.onBack}
          // The arrow says "back"; the name keeps the visible word in it.
          aria-label={back.name ?? `Back to ${back.label.toLowerCase()}`}
          style={{ flexShrink: 0, minWidth: 0 }}
        >
          {back.label}
        </Button>
      )}
      {props.path !== undefined ? (
        <FileLabel path={props.path} tooltip={props.tooltip} />
      ) : (
        <span className="pb-panehead__title">{props.title}</span>
      )}
      {meta !== undefined && meta !== null && meta !== false && <span className="pb-panehead__meta">{meta}</span>}
      {(status || actions) && (
        <span className="pb-panehead__actions">
          {status}
          {actions}
        </span>
      )}
    </div>
  );
}

function FileLabel({ path, tooltip }: { path: string; tooltip?: string }) {
  const { dir, name } = splitPath(path);
  return (
    <span className="pb-panehead__file" title={tooltip ?? path} data-testid="pane-file">
      <Document16Regular aria-hidden className="pb-icon" style={{ flexShrink: 0 }} />
      {/* One run of text: the file box's gap would split `src/` from `cart.ts`. */}
      <span style={{ display: 'flex', minWidth: 0, flex: '0 1 auto' }}>
        {dir && (
          <span className="pb-panehead__dir">
            <bdi dir="ltr">{dir}</bdi>
          </span>
        )}
        <span className="pb-panehead__name">{name}</span>
      </span>
    </span>
  );
}
