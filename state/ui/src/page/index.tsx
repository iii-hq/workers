/**
 * The state-manager page (page `state-manager`): the standard page chrome
 * (PageShell/PageHeader from @iii-dev/console-ui) over the scopes × keys
 * browser (./browser) and its Monaco JSON value editor (./ValueEditor).
 *
 * One `state::on-changed` observer for the whole page (src/lib/events.ts),
 * fanned out to whichever views are mounted.
 */

import {
  type Host,
  PageHeader,
  type PageRenderProps,
  PageShell,
  LiveBadge,
} from '@iii-dev/console-ui'
import { Database } from '@iii-workers/icons'
import { useStateEventHub } from '../lib/events'
import { StateBrowser } from './browser'

export function StateManagerPage({
  host,
  panelSide = 'left',
  tabId = '',
  paneId = '',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const subscribe = useStateEventHub(host)

  return (
    <PageShell className="state-ui-shell">
      <PageHeader
        icon={<Database size={16} />}
        title="State"
        description="Scoped key–value store, live"
        actions={
          <LiveBadge
            live
            title="live — observing state::on-changed; created/updated/deleted events stream in"
          />
        }
        onClose={onRequestClose}
      />
      <StateBrowser
        host={host}
        subscribe={subscribe}
        panelSide={panelSide}
        paneKey={paneId || tabId}
        panelContext={panelContext}
        commands={commands}
      />
    </PageShell>
  )
}
