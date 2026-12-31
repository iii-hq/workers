import type { Host } from '@iii-dev/console-ui'
import { useEffect, useRef } from 'react'

/** How long a status read may take. The client's own limit is five minutes, and
 *  the timer below waits for the read that runs. */
export const STATUS_READ = { timeoutMs: 30_000 }

/** The worker has applied or refused a configuration: its statuses may answer differently. */
export const CONFIG_APPLIED = [{ function_id: 'whatsapp::on-config-applied' }]

/** Reads again every `ms` while the tab is visible, for a status no event tells
 *  of. A read that takes longer than that is waited for, not started over.
 *  `on: false` stops it: a status with an event only needs it after a read that
 *  failed, because a worker that doesn't answer sends no event. */
export function useTimedRefresh({ loading, refresh }: { loading: boolean; refresh(): void }, ms: number, on = true) {
  const reading = useRef(loading)
  reading.current = loading
  useEffect(() => {
    if (!on) return
    const timer = window.setInterval(() => { if (!document.hidden && !reading.current) refresh() }, ms)
    return () => window.clearInterval(timer)
  }, [refresh, ms, on])
}

/** Reads again when the person comes back to the tab and when the connection
 *  comes back: an event sent while the machine slept or the connection was gone
 *  is not sent again. */
export function useRefreshOnReturn(iii: Host['iii'], refresh: () => void) {
  useEffect(() => {
    const back = () => { if (!document.hidden) refresh() }
    window.addEventListener('focus', back)
    document.addEventListener('visibilitychange', back)
    return () => { window.removeEventListener('focus', back); document.removeEventListener('visibilitychange', back) }
  }, [refresh])
  useEffect(() => {
    let was: 'never' | 'connected' | 'lost' = 'never'
    return iii.addConnectionStateListener?.((state) => {
      if (state === 'connected') { if (was === 'lost') refresh(); was = 'connected' } else if (was === 'connected') was = 'lost'
    })
  }, [iii, refresh])
}
