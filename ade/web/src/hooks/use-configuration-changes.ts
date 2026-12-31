import { useEffect } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

/**
 * Calls `refresh` now, when the entry changes on the engine, and whenever the
 * engine may have changed unheard: after a reconnect, and when the page is
 * looked at again. `refresh` stays the same function.
 */
export function useConfigurationChanges(id: string, refresh: () => void) {
  useEffect(() => {
    let over = false
    let dispose: (() => void) | undefined
    let offConnection: (() => void) | undefined
    refresh()
    // Nothing else says that an engine is back.
    window.addEventListener('focus', refresh)
    void getIiiClient()
      .then((client) => {
        if (over) return
        offConnection = client.addConnectionStateListener((state) => {
          if (state === 'connected') refresh()
        })
      })
      .catch(() => undefined)
    void subscribeObserved(
      'configuration::on-updated',
      {
        filters: {
          'input.id': { $in: [id] },
          'input.event_type': {
            $in: ['configuration:registered', 'configuration:updated'],
          },
        },
      },
      refresh,
    )
      .then((off) => {
        if (over) return off()
        dispose = off
        // What changed before it listened.
        refresh()
      })
      .catch(() => undefined)
    return () => {
      over = true
      window.removeEventListener('focus', refresh)
      offConnection?.()
      dispose?.()
    }
  }, [id, refresh])
}
