/**
 * Time in which the page could have heard a key, in ms. While it is stuck (a
 * long redraw, a machine that is busy) keys wait as well, so nobody paused:
 * however long that lasts, it counts as one tick.
 */
export interface PageClock {
  now: () => number
  /** Goes on for this long from now, and stands still after that. */
  run: (forMs: number) => void
  stop: () => void
}

const TICK_MS = 100

export function createPageClock(): PageClock {
  let counted = 0
  let at = Date.now()
  let until = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const now = () => counted + Math.max(0, Math.min(Date.now() - at, TICK_MS))
  const count = () => {
    counted = now()
    at = Date.now()
  }
  const tick = () => {
    count()
    timer = counted < until ? setTimeout(tick, TICK_MS) : undefined
  }
  return {
    now,
    run: (forMs) => {
      count()
      until = counted + forMs
      clearTimeout(timer)
      timer = setTimeout(tick, TICK_MS)
    },
    stop: () => clearTimeout(timer),
  }
}
