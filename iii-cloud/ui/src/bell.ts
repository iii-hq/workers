import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId } from 'react'
import type { Alerts } from './types'

export function useBell(host: Host) {
  const pane = useId().replace(/[^a-zA-Z0-9]/g, '')
  return useWorkerLive({
    iii: host.iii,
    handlerId: `iii::iii-cloud-ui::alerts::bell::${pane}`,
    sources: [{ function_id: 'iii-cloud::on-change', filters: { 'input.kind': { $eq: 'alerts' } } }],
    fetch: () => host.iii.call<Alerts>('iii-cloud::alerts', {}),
  })
}
