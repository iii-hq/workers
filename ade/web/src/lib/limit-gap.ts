/**
 * Chats that just stopped at their usage limit, while the harness has not said
 * yet whether they carry on by themselves (`harness::usage-limits::list`): for that
 * moment they count as waiting, so none jumps to "Limited" and back, or out of
 * Snoozed. The record comes right after the failure; without one in time the
 * failure stands. One that stood there already when this tab first saw it is in
 * the list or has no record, so for it the moment ends with the list's answer.
 */

/** What the harness has said so far. */
export interface LimitsSaid {
  /** The chats whose record tells what they do now. */
  chats: ReadonlySet<string>
  /** Its list has been read. */
  listed: boolean
}

const GAP_MS = 5_000

export function createLimitGap() {
  /** Since when each stands there without a word; `null`: there was one. */
  const seen = new Map<string, number | null>()
  /** The chats that stood somewhere else before. */
  const elsewhere = new Set<string>()
  /** Those in `seen` that came from there. */
  const stoppedHere = new Set<string>()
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
    /** Every chat, and whether its last turn ended at a limit. */
    observe(
      chats: readonly { id: string; limited: boolean }[],
      said: LimitsSaid,
    ) {
      const here = new Set<string>()
      for (const { id, limited } of chats) {
        if (!limited) {
          elsewhere.add(id)
          continue
        }
        here.add(id)
        if (elsewhere.delete(id)) stoppedHere.add(id)
        if (said.chats.has(id) || (said.listed && !stoppedHere.has(id)))
          seen.set(id, null)
        else if (!seen.has(id)) seen.set(id, Date.now())
      }
      for (const id of seen.keys())
        if (!here.has(id)) {
          seen.delete(id)
          stoppedHere.delete(id)
        }
      publish()
    },
  }
}

export const limitGap = createLimitGap()
