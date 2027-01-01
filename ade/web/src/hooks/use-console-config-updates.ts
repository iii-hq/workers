import { useQueryClient } from '@tanstack/react-query'
import { useEffect } from 'react'
import { CONSOLE_CONFIG_QUERY_KEY } from '@/hooks/lib/console-config-writer'
import { isConsoleConfig } from '@/lib/console-config'
import { subscribeObserved } from '@/lib/observe-events'

/**
 * Reads the console's entry again when it is changed somewhere else: in another
 * browser, by an agent, in the configuration form. Once for the whole page, for
 * every hook that reads the entry.
 */
export function ConsoleConfigUpdates() {
  const qc = useQueryClient()
  useEffect(() => {
    let cancelled = false
    let dispose: (() => void) | undefined
    const refresh = () => {
      void qc.invalidateQueries({
        queryKey: CONSOLE_CONFIG_QUERY_KEY,
        exact: true,
      })
    }
    const changed = async (id: unknown) => {
      if ((await isConsoleConfig(id)) && !cancelled) refresh()
    }
    // No configuration id in the filters: a per-id observer would hold the
    // entry's TTL slot, and every closed tab would let go of it.
    subscribeObserved<{ id?: unknown }>(
      'configuration::on-updated',
      {
        filters: {
          'input.event_type': {
            $in: ['configuration:registered', 'configuration:updated'],
          },
        },
      },
      (event) => void changed(event?.id).catch(() => undefined),
      { handler: 'iii::console::console-config-watch' },
    )
      .then((off) => {
        if (cancelled) off()
        else {
          dispose = off
          // What changed until now was not heard.
          refresh()
        }
      })
      // Without an observer the entry is still read when a hook mounts.
      .catch(() => undefined)
    return () => {
      cancelled = true
      dispose?.()
    }
  }, [qc])
  return null
}
