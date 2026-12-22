/**
 * Whether the trace source's live feed is connected, from its `watch`
 * connection callback. Starts connected: the source says when it drops.
 * Shares the feed the page already subscribes to, so it costs no extra
 * observer (see `startTraceActivityFeed`).
 */

import { useEffect, useState } from 'react'
import { useTraceSource } from '../host'

export function useEngineConnected(): boolean {
  const source = useTraceSource()
  const [connected, setConnected] = useState(true)
  useEffect(() => {
    setConnected(true)
    return source.watch?.(
      () => {},
      undefined,
      (next) => setConnected(next),
    )
  }, [source])
  return connected
}
