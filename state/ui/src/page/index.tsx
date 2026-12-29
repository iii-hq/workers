/**
 * The state-manager page (page `state-manager`): the standard page chrome
 * (PageShell/PageHeader from @iii-dev/console-ui) over the scopes × keys
 * browser (./browser) and its Monaco JSON value editor (./ValueEditor).
 */

import {
  type Host,
  PageHeader,
  type PageRenderProps,
  PageShell,
  LiveBadge,
} from '@iii-dev/console-ui'
import { Database } from '@iii-workers/icons'
import { StateBrowser } from './browser'

export function StateManagerPage({
  host,
  panelSide = 'left',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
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
        panelSide={panelSide}
        panelContext={panelContext}
        commands={commands}
      />
    </PageShell>
  )
}
