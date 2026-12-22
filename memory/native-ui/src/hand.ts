/**
 * A tap is about what was shown when the finger came down, once. What came
 * since, a new button, other words or the next memory in the same place, is
 * deaf for a moment; and what somebody else did to the memory in front of the
 * person is said, and answered only when they have read it.
 */

import { type Accessor, createEffect, createMemo, createSignal, untrack } from '@iii-dev/native-ui'
import { keyOf, type Memory } from './model/api'
import { dayTime } from './model/words'
import { isOurs, memories, memory, moment, place, whatIs, whereabouts } from './store'

/** How long something is on screen before a finger can have meant it. */
export const MOMENT = 500

/** Whether that was a moment ago; a clock that went back does not hold a hand for hours. */
const past = (at: number): boolean => {
  const ago = Date.now() - at
  return ago < 0 || ago >= MOMENT
}

/** When the person last did something here: what is under the finger may have given its place. */
let last = Number.NEGATIVE_INFINITY
export const acted = (): void => {
  last = Date.now()
}

/**
 * Whether what is here was here when the finger came down. `about`: what a
 * tap would be about; `chosen`: changes when the person put it here, which
 * counts at once.
 */
export function useHand(about: () => unknown = () => null, chosen: () => unknown = () => null): () => boolean {
  let [was, by, since] = [untrack(about), untrack(chosen), Date.now()]
  createEffect(() => {
    const [now, did] = [about(), chosen()]
    if (did !== by) since = Number.NEGATIVE_INFINITY
    else if (now !== was) since = Date.now()
    ;[was, by] = [now, did]
  })
  return () => past(since) && past(last)
}

/** The memories of these keys, as they are: told or not, and as they were last while nobody knows how they left. */
export const useKeptAll = (keys: () => readonly string[]): Accessor<readonly Memory[]> =>
  createMemo<readonly Memory[]>(
    (was) =>
      keys().flatMap((key) => {
        const at = whereabouts(key)
        const m = whatIs(key, was.find((x) => x.key === at) ?? null)
        return m ? [m] : []
      }),
    [],
  )

/** The memory of a row, by its key. */
export const useKept = (key: () => string): Accessor<Memory | null> =>
  createMemo<Memory | null>((was) => (key() ? whatIs(key(), was?.key === whereabouts(key()) ? was : null) : null), null)

/** What somebody else did to a memory since it was read here; null: it says the same, or it was done here. */
function news(then: Memory, now: Memory): string | null {
  if (isOurs(now)) return null
  if (now.gone === null || then.gone !== null) {
    return now.text === then.text ? null : `Reworded ${dayTime(moment(), now.last)}`
  }
  const when = dayTime(moment(), now.gone)
  if (now.into) {
    // Other words of the same memory keep the day it was learnt.
    const same = memory(keyOf(now.bank, now.into))?.first === then.first
    return `${same ? 'Reworded' : 'Replaced'} ${when}`
  }
  const there = memories().find((m) => m.id === then.id && m.first === then.first)
  if (there) return `Told in ${place(there.bank).where} now`
  // It is not among the ones read any more, and nothing says how it left.
  return now.revision === then.revision ? 'Not told any more' : `Forgotten ${when}`
}

export interface Shown {
  /** What somebody else did meanwhile: what is asked of the memory waits until it is read. */
  news: Accessor<string | null>
  /** The person read it. */
  got: () => void
}

/** The memories in front of the person, as they read them. */
export function useShown(of: () => readonly Memory[]): Shown {
  const [read, setRead] = createSignal(0)
  const state = createMemo<{ seen: readonly Memory[]; news: string | null; read: number }>(
    (was) => {
      const [now, n] = [of(), read()]
      const same = was.seen.length === now.length && was.seen.every((m, i) => whereabouts(m.key) === now[i].key)
      const said = same && n === was.read ? was.seen.map((m, i) => news(m, now[i])).find((x) => x !== null) : null
      return said ? { ...was, news: said } : { seen: now, news: null, read: n }
    },
    { seen: [], news: null, read: 0 },
  )
  return { news: () => state().news, got: () => setRead((n) => n + 1) }
}
