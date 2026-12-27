/**
 * One place reads a chat's new answers, however many panes and tabs show it.
 * Whoever is asked by hand takes it from the other; whoever would begin by
 * itself leaves it where it is.
 */

/** Without the browser's locks, on a page that is not secure: at least this page reads once. */
const here = new Map<string, () => void>()

/** Who on this page would go on with a chat when the place that reads it goes. */
const waiting = new Map<string, Set<() => void>>()
const passOn = (sessionId: string) => { for (const listener of [...(waiting.get(sessionId) ?? [])]) listener() }

/** `listener` comes when a place on this page passed the chat on. The answer ends that. */
export function onPassedOn(sessionId: string, listener: () => void): () => void {
  const all = waiting.get(sessionId) ?? new Set()
  waiting.set(sessionId, all.add(listener))
  return () => {
    all.delete(listener)
    if (!all.size && waiting.get(sessionId) === all) waiting.delete(sessionId)
  }
}

/**
 * The answer gives it back; `true` passes it on to another place of this page,
 * for one that goes away and not for one that falls silent. `onTurn` comes when
 * it is this place's, `onLost` when another one took it.
 */
export function takeTurn(sessionId: string, byHand: boolean, onTurn: () => void, onLost: () => void): (pass?: boolean) => void {
  const name = `iii-voice-reads:${sessionId}`
  let over = false
  if (!globalThis.navigator?.locks) {
    const other = here.get(name)
    if (other && !byHand) return () => {}
    const lose = () => { over = true; onLost() }
    here.set(name, lose)
    other?.()
    onTurn()
    return (pass) => {
      if (over) return
      over = true
      here.delete(name)
      if (pass) passOn(sessionId)
    }
  }
  let release = () => {}
  let had = false
  let passes = false
  const held = new Promise<void>((resolve) => { release = resolve })
  navigator.locks.request(name, byHand ? { steal: true } : { ifAvailable: true }, (lock) => {
    if (!lock || over) return undefined
    had = true
    onTurn()
    return held
    // Only now it is free.
  }).then(() => { if (had && passes) passOn(sessionId) }, () => { if (!over) onLost() })
  return (pass = false) => {
    over = true
    passes = pass
    release()
  }
}
