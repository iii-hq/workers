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
    // Group events that arrive during a read or save into one more read.
    let busy = false
    let again = false
    let observed = false
    const quietly = async () => {
      again = true
      if (busy) return
      busy = true
      while ((again || observed) && !over) {
        again = observed = false
        try {
          await refresh(() => over)
        } catch {
          // Keep the browser copy. A failed save's own events must not
          // start another round of retries, but a new click still counts.
          observed = false
        }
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
      () => {
        if (busy) observed = true
        else void quietly()
      },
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
