/**
 * One read for everybody who asks in the same moment. A worker that comes for
 * a single call (`iii call`) is three events, and each reaches every hook that
 * follows the engine: without this, each of them would read the same list.
 *
 * The answer is always of a read that began after the question, and two reads
 * never overlap, so an older one can't answer last.
 */
export function oneRead<T>(
  read: () => Promise<T>,
): (settleMs?: number) => Promise<T> {
  let running: Promise<unknown> = Promise.resolve()
  let next: Promise<T> | undefined
  return (settleMs = 0) => {
    next ??= (async () => {
      if (settleMs > 0) await new Promise((done) => setTimeout(done, settleMs))
      await running.catch(() => undefined)
      next = undefined
      const answer = read()
      running = answer
      return answer
    })()
    return next
  }
}

/** Long enough for a worker that comes, says its name and goes again. */
export const WORKERS_SETTLE_MS = 250
