import { Button, Text } from '@fluentui/react-components';
import { NavigationRegular } from '@fluentui/react-icons';
import { PAGES, type PageId } from '../nav.ts';
import { NavCount } from './NavCount.tsx';
import { useAppStore, waitingJobs } from '../state/store.ts';

/** The phone layout's replacement for the sidebar's header: menu, current page, live-run count. */
export function MobileTopBar({ page, onOpenNavigation }: { page: PageId; onOpenNavigation: () => void }) {
  // Same numbers as the sidebar's Activity badge.
  const running = useAppStore(state => Object.values(state.jobs).filter(j => !j.finished).length);
  const urgent = useAppStore(state => waitingJobs(state.jobs).length > 0);
  const label = PAGES.find(def => def.id === page)?.label ?? '';
  return (
    <header
      data-testid="mobile-top-bar"
      style={{
        display: 'flex', alignItems: 'center', gap: 8, flexShrink: 0, boxSizing: 'border-box',
        padding: '4px 8px', paddingTop: 'calc(4px + env(safe-area-inset-top))',
        borderBottom: '1px solid var(--line)',
      }}
    >
      <Button appearance="subtle" icon={<NavigationRegular />} aria-label="Open navigation" onClick={onOpenNavigation} />
      <Text weight="semibold" truncate wrap={false} style={{ flex: 1, minWidth: 0 }}>{label}</Text>
      {running > 0 && (
        <span role="img" aria-label={`${running} running`} style={{ display: 'inline-flex', paddingInline: 8 }}>
          <NavCount count={running} urgent={urgent} data-testid="mobile-activity-count" />
        </span>
      )}
    </header>
  );
}
