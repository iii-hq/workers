/** An answer that takes longer is lost: a git of the page has 15 s, and a
    connection that broke never says so. */
const LOST_MS = 60_000

export interface Ask {
  /** Start at once, beside a read that is under way: for somebody who pressed
      Refresh, maybe because that one's answer is lost. */
  now?: boolean
}

/** `read`, one at a time. Asked while one is under way, that one ends and
    counts, and one more follows it for everybody who asked meanwhile. So what
    changes faster than it can be read is still shown, one read behind, and
    slow reads don't pile up. An answer that comes after a newer one is that
    newer one. */
export function inTurn<T>(read: () => Promise<T>): (ask?: Ask) => Promise<T> {
  let running: Promise<T> | null = null
  let next: Promise<T> | null = null
  let started = 0
  let newest: { at: number; value: T } | null = null
  const start = (): Promise<T> => {
    started += 1
    const at = started
    let timer: ReturnType<typeof setTimeout> | undefined
    const lost = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error('no answer came back')), LOST_MS)
    })
    const now = Promise.race([read(), lost])
      .then((value) => {
        if (newest === null || newest.at < at) newest = { at, value }
        return newest.value
      })
      .finally(() => {
        clearTimeout(timer)
        if (running === now) running = null
      })
    running = now
    next = null
    return now
  }
  return ({ now = false } = {}) => {
    if (running === null || now) return start()
    if (next === null) {
      // One that was started at once meanwhile is as new as this needs.
      const follow = () => running ?? start()
      next = running.then(follow, follow)
    }
    return next
  }
}
