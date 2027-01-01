import { useEffect, useState } from 'react'
import {
  type EngineConnectionInfo,
  getIiiClient,
  type IIIConnectionState,
} from '@/lib/iii-client'

export type EngineConnectionState = IIIConnectionState | 'failed' | 'unknown'

/** The page's own connection: to which engine, and how it is doing. */
export function useEngineConnection(enabled: boolean): {
  info: EngineConnectionInfo | null
  state: EngineConnectionState
} {
  const [info, setInfo] = useState<EngineConnectionInfo | null>(null)
  const [state, setState] = useState<EngineConnectionState>('unknown')

  useEffect(() => {
    if (!enabled) return
    let cancelled = false
    let off: (() => void) | undefined
    let retry: number | undefined
    // A failed bootstrap is not cached (`getIiiClient` starts afresh, or
    // joins whichever attempt the rest of the app has in flight), so this
    // keeps asking, backing off, until a client comes up.
    const connect = (attempt: number) => {
      void getIiiClient()
        .then((client) => {
          if (cancelled) return
          setInfo(client.connection)
          off = client.addConnectionStateListener(setState)
        })
        .catch(() => {
          if (cancelled) return
          setState('failed')
          retry = window.setTimeout(
            () => connect(attempt + 1),
            Math.min(1000 * 2 ** attempt, 30_000),
          )
        })
    }
    connect(0)
    return () => {
      cancelled = true
      window.clearTimeout(retry)
      off?.()
    }
  }, [enabled])

  return { info, state }
}
