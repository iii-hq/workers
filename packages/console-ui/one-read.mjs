/**
 * When `useWorkerLive` reads again. Internal to `@iii-dev/console-ui/hooks`.
 *
 * An event says that what was read is out of date, not that it has to be read
 * now: events during a read are remembered, and one read follows. Starting one
 * per event, and dropping the read on its way each time, reads without end and
 * shows nothing while events keep coming.
 */

/** A read this old no longer holds back the next one: its answer may be lost. */
const SLOW_READ_MS = 2_000
/** The pause after a read that reached nobody; twice as long each time. */
const RETRY_MS = 1_000
/** After this many in a row the next event has to ask, and still waits its pause. */
const MOST_RETRIES = 5

/**
 * The reads of one question, from its first read until `close()`. `start(n)`
 * makes read number `n` and resolves to whether an answer came: true, false
 * (it reached nobody) or null (it was refused, and asking again is no use).
 */
export function readsOf({ start, number, hidden, onReading, onStale }) {
  /** Reads under way: number -> when it began. Two at most. */
  const running = new Map()
  let owed = false
  let failed = 0
  let notBefore = 0
  let timer
  let closed = false

  const read = () => {
    const n = number()
    owed = false
    running.set(n, Date.now())
    onReading(true)
    start(n).then((answered) => {
      running.delete(n)
      if (closed) return
      if (running.size === 0) onReading(false)
      if (answered) {
        failed = 0
        notBefore = 0
      } else if (answered === false && running.size === 0) {
        notBefore = Date.now() + RETRY_MS * 2 ** Math.min(failed, MOST_RETRIES)
        failed += 1
        // What an event told of is still unread. A first read isn't repeated
        // by itself: the page says that it failed.
        if (n !== first && failed <= MOST_RETRIES) owed = true
      }
      next()
    })
    return n
  }

  /** Makes the read that is owed, now or when its time comes. */
  const next = () => {
    clearTimeout(timer)
    if (closed || !owed || hidden() || running.size === 2) return
    const [began] = running.values()
    const from = began === undefined ? notBefore : began + SLOW_READ_MS
    const left = from - Date.now()
    if (left > 0) timer = setTimeout(next, left)
    else read()
  }

  const first = read()
  return {
    /** Something changed. */
    event() {
      owed = true
      if (hidden()) onStale()
      next()
    },
    /** The person came back to the tab. */
    seen: next,
    busy: () => running.size > 0,
    close() {
      closed = true
      clearTimeout(timer)
    },
  }
}
