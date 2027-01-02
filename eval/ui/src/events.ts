import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId } from 'react'
import type { EvalApi } from './api'

export function useAnalysisHistory(host: Host, api: EvalApi, readOverview: () => void) {
  const id = useId()
  return useWorkerLive({
    iii: host.iii,
    handlerId: `iii::eval-ui::completed::${id}`,
    sources: ['eval::on-completed'],
    fetch: () => {
      readOverview()
      return api.list()
    },
  })
}
