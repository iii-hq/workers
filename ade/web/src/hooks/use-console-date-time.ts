import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import { publishDateTimeFormat } from '@iii-dev/console-ui/format'
import { useQueryClient } from '@tanstack/react-query'
import { useEffect, useLayoutEffect } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import { CONSOLE_CONFIG_QUERY_KEY } from './lib/console-config-writer'
import { useConsoleConfig } from './use-console-config'

/** One subscription for the whole page, including independently bundled workers. */
export function ConsoleDateTime() {
  const qc = useQueryClient()
  const { data } = useConsoleConfig()
  useLayoutEffect(() => {
    publishDateTimeFormat(data?.dateTime)
  }, [data?.dateTime])

  useEffect(() => {
    let cancelled = false
    let dispose: (() => void) | undefined
    const refresh = () => {
      void qc.invalidateQueries({ queryKey: CONSOLE_CONFIG_QUERY_KEY })
    }
    async function watch() {
      const id = await resolveConfigurationId(await getIiiClient(), 'ade')
      if (cancelled) return
      const off = await subscribeObserved(
        'configuration::on-updated',
        {
          filters: {
            'input.id': { $eq: id },
            'input.event_type': { $eq: 'configuration:updated' },
          },
        },
        refresh,
      )
      if (cancelled) off()
      else {
        dispose = off
        refresh()
      }
    }
    // Without an observer, the query still refreshes on focus.
    void watch().catch(() => undefined)
    return () => {
      cancelled = true
      dispose?.()
    }
  }, [qc])
  return null
}
