import { useEffect } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

/** Read on mount, after subscribing, and whenever the engine may have changed. */
export function usePickerEntry(
  id: string,
  refresh: (closed: () => boolean) => Promise<void>,
  edits?: string,
) {
  useEffect(() => {
    let over = false
    let dispose: (() => void) | undefined
    let offConnection: (() => void) | undefined
    // An older engine has no such entry: the choice stays this browser's.
    // Group events that arrive during a read or save into one more read.
    let busy = false
    let again = false
    const quietly = async () => {
      again = true
      if (busy) return
      busy = true
      while (again && !over) {
        again = false
        await refresh(() => over).catch(() => undefined)
      }
      busy = false
    }
    if (edits) window.addEventListener(edits, quietly)
    quietly()
    // Nothing else says that an engine is back.
    window.addEventListener('focus', quietly)
    void getIiiClient()
      .then((client) => {
        if (over) return
        offConnection = client.addConnectionStateListener((state) => {
          if (state === 'connected') quietly()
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
      quietly,
    )
      .then((off) => {
        if (over) return off()
        dispose = off
        // What changed before it listened.
        quietly()
      })
      .catch(() => undefined)
    return () => {
      over = true
      if (edits) window.removeEventListener(edits, quietly)
      window.removeEventListener('focus', quietly)
      offConnection?.()
      dispose?.()
    }
  }, [id, refresh, edits])
}
