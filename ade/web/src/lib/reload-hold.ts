/**
 * What the reload after an outage (`EngineDisconnectOverlay`) must not cut
 * off: a message that has left the harness's queue is only in this page until
 * its draft is saved.
 */
const holds = new Set<Promise<void>>()

/** How long a reload waits at most: what never ends must not keep a page
 *  that has lost its engine. */
export const RELOAD_HELD_AT_MOST_MS = 15_000

/** That reload waits until `work` has ended, one way or the other, or for
 *  `RELOAD_HELD_AT_MOST_MS`. */
export function holdReload(work: Promise<unknown>): void {
  const end = () => {
    holds.delete(hold)
  }
  const hold = work.then(end, end)
  holds.add(hold)
}

/** Resolves when nothing holds a reload any more, or for too long. */
export async function reloadReady(): Promise<void> {
  let isOver = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const limit = new Promise<void>((resolve) => {
    timer = setTimeout(() => {
      isOver = true
      resolve()
    }, RELOAD_HELD_AT_MOST_MS)
  })
  // Again for what has begun meanwhile.
  while (holds.size > 0 && !isOver) {
    await Promise.race([Promise.all(holds), limit])
  }
  clearTimeout(timer)
}
