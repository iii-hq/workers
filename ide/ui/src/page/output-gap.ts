/** Nothing came for this long: the missing output is not on its way any more.
 *  On a slow line something else may be ahead of it for a few seconds. */
const QUIET_MS = 5_000
/** The longest one piece may be missing while other output keeps coming. */
const LONGEST_MS = 10_000

export interface OutputGap {
  /** Output arrived. `missing`: the piece that what came is waiting for. */
  arrived(missing: number | null): void
  clear(): void
}

/**
 * Decides when a missing piece of output is lost. The engine may deliver a
 * piece after its successor, and on a slow line that takes seconds. Asking for
 * the output again meanwhile sends all of it a second time over the same line,
 * with the next gap in it.
 */
export function createOutputGap(lost: () => void): OutputGap {
  let waitsFor: { piece: number; since: number } | null = null
  let timer: ReturnType<typeof setTimeout> | null = null
  const stop = () => {
    if (timer !== null) clearTimeout(timer)
    timer = null
  }
  const clear = () => {
    stop()
    waitsFor = null
  }
  return {
    arrived(missing) {
      if (missing === null) return clear()
      stop()
      const now = Date.now()
      if (waitsFor?.piece !== missing) waitsFor = { piece: missing, since: now }
      const wait = Math.min(QUIET_MS, waitsFor.since + LONGEST_MS - now)
      timer = setTimeout(
        () => {
          clear()
          lost()
        },
        Math.max(wait, 0),
      )
    },
    clear,
  }
}
