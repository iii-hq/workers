/** An answer that takes longer is lost: a git of the page has 15 s, and a
    connection that broke never says so. */
const LOST_MS = 60_000

/** `read`, one at a time. Asked while one is under way, that one ends and
    counts, and one more follows it for everybody who asked meanwhile. So what
    changes faster than it can be read is still shown, one read behind, and
    slow reads don't pile up. */
export function inTurn<T>(read: () => Promise<T>): () => Promise<T> {
  let running: Promise<T> | null = null
  let next: Promise<T> | null = null
  const start = (): Promise<T> => {
    next = null
    let timer: ReturnType<typeof setTimeout> | undefined
    const lost = new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(new Error('no answer came back')), LOST_MS)
    })
    const now = Promise.race([read(), lost]).finally(() => {
      clearTimeout(timer)
      running = null
    })
    running = now
    return now
  }
  return () => {
    if (next !== null) return next
    if (running === null) return start()
    next = running.then(start, start)
    return next
  }
}
