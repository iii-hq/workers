import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId } from 'react'
import { type EvalApi, LIST_LIMIT } from './api'
import { failureCode } from './page/monitor/detail/notices'
import { parseSizes } from './page/monitor/detail/present'
import type { AnalysisRecord } from './types'

// The history shows a failure code and sometimes the capture limit. Leave
// diagnostic text, signal targets and the investigation directory out of memory.
function historyRow(record: AnalysisRecord): AnalysisRecord {
  const { failure, signals: _signals, code_root, pending_reason, ...row } = record
  const sizes = failure?.code === 'coverage_insufficient' ? parseSizes(failure.message) : undefined
  return {
    ...row,
    code_root: code_root ? 'configured' : undefined,
    pending_reason: pending_reason ? (pending_reason.includes('descendant') ? 'descendant' : 'waiting') : undefined,
    failure: failure
      ? {
          stage: failure.stage,
          code: failure.code,
          message: sizes
            ? `${sizes.size} bytes / ${sizes.limit}-byte limit`
            : failureCode(failure) !== failure.code
              ? 'HTTP 402'
              : '',
        }
      : undefined,
  }
}

export function useAnalysisHistory(host: Host, api: EvalApi, readOverview: () => void) {
  // Two panes share the answer, but each needs its own observer target.
  const id = useId()
  return useWorkerLive({
    iii: host.iii,
    handlerId: `iii::eval-ui::completed::${id}`,
    sources: ['eval::on-completed'],
    remember: ['eval::list', { limit: LIST_LIMIT }],
    fetch: async () => {
      readOverview()
      return (await api.list()).map(historyRow)
    },
  })
}
