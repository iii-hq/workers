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
 * `unread`: an event from before the first read is still to be read.
 */
export function readsOf({ start, number, hidden, onReading, onStale, unread = false }) {
  /** Reads under way: number -> when it began. Two at most. */
  const running = new Map()
  /** The last read that began. */
  let begun = 0
  /** The last read that began before the latest event nobody has read yet:
   *  only an answer to a later one can tell of it. Null when all is read. */
  let unreadSince = unread ? 0 : null
  /** Reads in a row that reached nobody, and until when the next one waits. */
  let failed = 0
  let notBefore = 0
  let timer
  let closed = false

  const read = () => {
    const n = number()
    begun = n
    running.set(n, Date.now())
    onReading(true)
    start(n).then((answered) => {
      running.delete(n)
      if (closed) return
      if (running.size === 0) onReading(false)
      if (answered === false) {
        notBefore = Date.now() + RETRY_MS * 2 ** Math.min(failed, MOST_RETRIES)
        failed += 1
      } else {
        failed = 0
        notBefore = 0
        if (unreadSince !== null && n > unreadSince) unreadSince = null
      }
      if (failed <= MOST_RETRIES) next()
    })
  }

  /** Reads what an event told of, now or when its time comes. */
  const next = () => {
    clearTimeout(timer)
    if (closed || unreadSince === null || hidden() || running.size === 2) return
    // One that began after the event is on its way.
    if (begun > unreadSince && running.has(begun)) return
    const [began = -SLOW_READ_MS] = running.values()
    const left = Math.max(notBefore, began + SLOW_READ_MS) - Date.now()
    if (left > 0) timer = setTimeout(next, left)
    else read()
  }

  read()
  return {
    /** Something changed. */
    event() {
      unreadSince = begun
      if (hidden()) onStale()
      next()
    },
    /** The person came back to the tab. */
    seen: next,
    /** The number of the oldest read under way, if there is one. */
    oldest: () => running.keys().next().value,
    /** Ends it. Returns whether an event is still to be read. */
    close() {
      closed = true
      clearTimeout(timer)
      return unreadSince !== null
    },
  }
}
