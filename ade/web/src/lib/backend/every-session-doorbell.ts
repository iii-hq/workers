import { getIiiClient, type IiiClient } from '@/lib/iii-client'

/** A page whose engine wasn't there yet asks again after this, then twice as
 *  late each time. */
const RETRY_MS = 2_000
const RETRY_AT_MOST_MS = 60_000

/**
 * A doorbell for every session. It rings once more at each reconnect, for
 * what was missed, and starts late where the engine couldn't be reached at
 * first.
 */
export function everySessionDoorbell(
  start: (client: IiiClient, onEvent: () => void) => () => void,
): (onEvent: () => void) => () => void {
  return (onEvent) => {
    let disposed = false
    let off: (() => void) | undefined
    let offConn: (() => void) | undefined
    let retry: ReturnType<typeof setTimeout> | undefined
    const attach = (delay: number) => {
      getIiiClient().then(
        (client) => {
          if (disposed) return
          off = start(client, onEvent)
          offConn = client.addConnectionStateListener((state) => {
            if (state === 'connected') onEvent()
          })
        },
        () => {
          if (disposed) return
          const next = Math.min(delay * 2, RETRY_AT_MOST_MS)
          retry = setTimeout(() => attach(next), delay)
        },
      )
    }
    attach(RETRY_MS)
    return () => {
      disposed = true
      clearTimeout(retry)
      off?.()
      offConn?.()
    }
  }
}
