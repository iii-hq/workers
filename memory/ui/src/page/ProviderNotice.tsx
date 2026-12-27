/**
 * Says on the page when memory is not capturing or recalls by words only: a
 * new install starts in local-only mode, and nothing else here would show it.
 * An older worker without `memory::providers` shows nothing.
 */

import { type Host, StatusPanel } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { type MemoryNotice, readNotice } from './memory-data'

/** Health changes are no event of their own: recall runs inside a turn, and
 * extraction in a queued job after it, observed whether it succeeds or fails. */
const SOURCES = [
  'harness::on-turn-completed',
  { function_id: 'memory::extract-job', capture: ['output', 'error'] },
  // Ends once a saved configuration is in use.
  'memory::on-config-change',
  'router::provider::on-changed',
  'router::models::on-changed',
] as const

export function ProviderNotice({ host }: { host: Host }) {
  const { data, error } = useWorkerLive<MemoryNotice | null>({
    iii: host.iii,
    sources: SOURCES,
    handlerId: 'iii::memory-ui::providers',
    fetch: () => readNotice(host),
  })
  if (!data || error) return null
  return (
    <StatusPanel variant="warn" role="status" className="mem-ui-banner" headline={data.headline} detail={data.detail} />
  )
}
