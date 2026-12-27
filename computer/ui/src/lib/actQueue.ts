import type { ActPayload } from './computer'

/**
 * The page's input to one desktop goes out one act at a time, in order: the
 * worker runs each call on its own task, so two acts sent together can
 * reach the desktop in either order (a backspace after the letter typed to
 * replace it, an Enter before its line).
 *
 * - While an act is in flight, the next scroll or typed text waits merged
 *   into one, so a slow link does not leave a backlog playing out after
 *   the fingers lift.
 * - An act that fails (a timeout included) drops whatever was queued behind
 *   it: that input was aimed at a screen the person no longer sees. Input
 *   sent after the failure goes out as usual.
 */
export function createActQueue(
  send: (payload: ActPayload) => Promise<unknown>,
  onError: (err: unknown) => void,
): (payload: ActPayload) => void {
  let tail: Promise<void> = Promise.resolve()
  let generation = 0
  /** The newest act still waiting its turn: the next one may merge into it. */
  let waiting: { payload: ActPayload } | null = null
  return (payload) => {
    const merged = waiting && mergeActs(waiting.payload, payload)
    if (waiting && merged) {
      waiting.payload = merged
      return
    }
    const entry = { payload }
    const queuedIn = generation
    waiting = entry
    tail = tail.then(async () => {
      if (waiting === entry) waiting = null
      if (queuedIn !== generation) return
      try {
        await send(entry.payload)
      } catch (err) {
        generation++
        waiting = null
        onError(err)
      }
    })
  }
}

/** The one act that does what `first` then `second` do, if there is one. */
export function mergeActs(
  first: ActPayload,
  second: ActPayload,
): ActPayload | null {
  if (
    first.action === 'scroll' &&
    second.action === 'scroll' &&
    typeof first.scroll_y === 'number' &&
    typeof second.scroll_y === 'number' &&
    first.scroll_x === undefined &&
    second.scroll_x === undefined
  ) {
    return { ...second, scroll_y: first.scroll_y + second.scroll_y }
  }
  if (
    first.action === 'type' &&
    second.action === 'type' &&
    typeof first.text === 'string' &&
    typeof second.text === 'string'
  ) {
    return { ...first, text: first.text + second.text }
  }
  return null
}
