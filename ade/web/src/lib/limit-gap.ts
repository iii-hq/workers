/**
 * Chats that just stopped at their usage limit, while the harness has not said
 * yet whether they carry on by themselves (`harness::usage-limits::list`): for that
 * moment they count as waiting, so none jumps to "Limited" and back, or out of
 * Snoozed. The record comes right after the failure; without one in time the
 * failure stands.
 */

const GAP_MS = 5_000

export function createLimitGap() {
  /** Since when each stands there without a record; `null`: it had one. */
  const seen = new Map<string, number | null>()
  const listeners = new Set<() => void>()
  let timer: ReturnType<typeof setTimeout> | undefined
  let open: ReadonlySet<string> = new Set()

  const publish = () => {
    clearTimeout(timer)
    const now = Date.now()
    const waiting = [...seen].flatMap(([id, since]) =>
      since !== null && now < since + GAP_MS ? [{ id, since }] : [],
    )
    if (waiting.length > 0)
      timer = setTimeout(
        publish,
        Math.min(...waiting.map(({ since }) => since)) + GAP_MS - now,
      )
    if (waiting.length === open.size && waiting.every(({ id }) => open.has(id)))
      return
    open = new Set(waiting.map(({ id }) => id))
    for (const listener of listeners) listener()
  }

  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    getSnapshot: () => open,
    /** Every chat whose last turn ended at a limit, and those with a record. */
    observe(limited: readonly string[], known: ReadonlyMap<string, unknown>) {
      const here = new Set(limited)
      for (const id of seen.keys()) if (!here.has(id)) seen.delete(id)
      for (const id of here)
        if (known.has(id)) seen.set(id, null)
        else if (!seen.has(id)) seen.set(id, Date.now())
      publish()
    },
  }
}

export const limitGap = createLimitGap()
