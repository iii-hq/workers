import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useId, useRef } from 'react'
import { dictationList, doctor, modelsList } from '../lib/client'
import type { DictationStatus } from '../lib/dictation'
import { useModelProgress } from '../lib/progress'

export function useVoiceData(host: Host, status: DictationStatus) {
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')
  // Diagnostics and open dictations belong to this visit only.
  const overview = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::voice-ui::overview::${instance}`,
    sources: [],
    fetch: async () => {
      const [report, { sessions }] = await Promise.all([doctor(host.iii), dictationList(host.iii)])
      return { report, sessions }
    },
  })
  const catalog = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::voice-ui::models::${instance}`,
    sources: [],
    remember: ['voice::models::list', {}],
    fetch: () => modelsList(host.iii),
  })
  const { refresh: readOverview } = overview
  const { refresh: readCatalog } = catalog
  const refresh = useCallback(() => {
    readOverview()
    readCatalog()
  }, [readOverview, readCatalog])

  // The progress observer handles every chunk. Only completion needs the lists.
  const progress = useModelProgress(host, refresh, catalog.data?.models)
  const previous = useRef(status)
  useEffect(() => {
    if (previous.current === status) return
    previous.current = status
    if (status === 'idle' || status === 'listening') refresh()
  }, [status, refresh])

  return {
    report: overview.data?.report,
    sessions: overview.data?.sessions ?? [],
    models: catalog.data,
    reportError: overview.error ?? catalog.error,
    refreshing: overview.loading || catalog.loading,
    reportFresh: overview.fresh && !overview.error,
    modelsFresh: catalog.fresh,
    progress,
    refresh,
  }
}
