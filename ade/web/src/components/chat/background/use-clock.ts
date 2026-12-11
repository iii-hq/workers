import { useEffect, useState } from 'react'

/**
 * The time, again every second while `active`: a running clock's. `skewMs`
 * is the worker's clock minus this tab's (the store's `skewMs`, from the
 * worker's `now_ms`), so elapsed times and the tray's minute count from the
 * worker's own `started_at_ms` and `ended_at_ms`, whatever this tab's clock
 * says.
 */
export function useClock(active: boolean, skewMs = 0): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!active) return
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [active])
  return now + skewMs
}
