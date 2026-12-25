import { useEffect, useRef } from 'react'

/** Reads again every `ms` while the tab is visible, for a status no event tells
 *  of. A read that takes longer than that is waited for, not started over. */
export function useTimedRefresh({ loading, refresh }: { loading: boolean; refresh(): void }, ms: number) {
  const reading = useRef(loading)
  reading.current = loading
  useEffect(() => {
    const timer = window.setInterval(() => { if (!document.hidden && !reading.current) refresh() }, ms)
    return () => window.clearInterval(timer)
  }, [refresh, ms])
}
