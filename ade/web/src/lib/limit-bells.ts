import type { LimitWait } from './limit-waits'
import type { StatusChangedEvent } from './sessions/types'

type Decision = 'pending' | 'failed'
type Failure = {
  at: number
  previous?: string
  waiting?: string
  timer?: ReturnType<typeof setTimeout>
  ring?: () => void
}

/** The status event and the harness record come separately, in either order.
 * Keep the original completion for the bell's cross-tab claim. */
export function createLimitBells() {
  const failures = new Map<string, Failure>()
  const before = new Map<string, string | undefined>()
  let decisions = new Map<string, Decision>()
  const listeners = new Set<() => void>()

  function show(id: string, decision?: Decision) {
    if (decisions.get(id) === decision) return
    decisions = new Map(decisions)
    if (decision) decisions.set(id, decision)
    else decisions.delete(id)
    for (const listener of listeners) listener()
  }

  function forget(id: string) {
    clearTimeout(failures.get(id)?.timer)
    failures.delete(id)
    before.delete(id)
    show(id)
  }

  function fail(id: string, failure: Failure) {
    clearTimeout(failure.timer)
    const ring = failure.ring
    failure.ring = undefined
    show(id, 'failed')
    ring?.()
  }

  function heard(id: string, wait?: LimitWait) {
    const failure = failures.get(id)
    if (!failure) return
    if (!wait) {
      if (failure.waiting) fail(id, failure)
      return
    }
    // A retry keeps the preceding turn's record until it finishes.
    if (
      wait.trying ||
      wait.reason !== 'limit' ||
      wait.turnId === failure.previous
    )
      return
    if (
      failure.waiting &&
      wait.turnId !== failure.waiting &&
      wait.state === 'waiting'
    )
      return
    if (wait.state !== 'waiting') {
      fail(id, failure)
      return
    }
    clearTimeout(failure.timer)
    failure.waiting = wait.turnId
    show(id, wait.dueAtMs === null ? 'pending' : undefined)
  }

  return {
    subscribe(listener: () => void) {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    getSnapshot: () => decisions,
    forget,
    clear() {
      for (const id of failures.keys()) forget(id)
      before.clear()
    },
    unreadable() {
      for (const [id, failure] of failures) {
        if (failure.ring) fail(id, failure)
      }
    },
    update(waits: ReadonlyMap<string, LimitWait>) {
      for (const id of failures.keys()) heard(id, waits.get(id))
    },
    status(
      event: StatusChangedEvent,
      wait: LimitWait | undefined,
      asleep: boolean,
    ) {
      const { session_id: id, timestamp, status } = event
      const failure = failures.get(id)
      if (failure && failure.at >= timestamp) return
      if (status === 'working') {
        if (event.previous_status !== 'working') {
          forget(id)
          if (asleep) before.set(id, wait?.turnId)
        }
      } else if (status !== 'error' || !asleep) forget(id)
    },
    hold(
      event: StatusChangedEvent,
      wait: LimitWait | undefined,
      readable: boolean,
      ring: () => void,
    ) {
      const { session_id: id, timestamp: at } = event
      const last = failures.get(id)
      if (last && last.at >= at) return
      const started = before.has(id)
      const previous = before.get(id) ?? last?.waiting
      if (last && !last.waiting) fail(id, last)
      forget(id)
      const failure: Failure = { at, previous, ring }
      failures.set(id, failure)
      if (!readable) {
        fail(id, failure)
        return
      }
      show(id, 'pending')
      failure.timer = setTimeout(() => fail(id, failure), 10_000)
      // An event can reach us after its record. Without a turn start, only
      // trust a record already here when it dates from this failure.
      if (wait && (started || (wait.lastTriedAtMs ?? -Infinity) >= at))
        heard(id, wait)
      else if (wait) failure.previous = wait.turnId
    },
  }
}
