/** Nothing came for this long: the missing output is not on its way any more. */
const QUIET_MS = 2_000
/** The longest a gap may last while other output keeps coming. */
const LONGEST_MS = 10_000

export interface OutputGap {
  /** Output arrived; `open` while a piece before it is still missing. */
  arrived(open: boolean): void
  clear(): void
}

/**
 * Decides when a missing piece of output is lost. The engine may deliver a
 * piece after its successor, and on a slow line that takes seconds. Asking for
 * the output again meanwhile sends all of it a second time over the same line,
 * with the next gap in it.
 */
export function createOutputGap(lost: () => void): OutputGap {
  let since: number | null = null
  let timer: ReturnType<typeof setTimeout> | null = null
  const clear = () => {
    if (timer !== null) clearTimeout(timer)
    timer = null
    since = null
  }
  return {
    arrived(open) {
      const now = Date.now()
      const began = since ?? now
      clear()
      if (!open) return
      since = began
      const wait = Math.min(QUIET_MS, began + LONGEST_MS - now)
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
