/**
 * A tap is about what was shown when the finger came down, once. What came
 * since, a new button, other words or the next memory in the same place, is
 * deaf for a moment; and what somebody else did to the memory in front of the
 * person is said, and answered only when they have read it.
 */

import { type Accessor, createEffect, createMemo, createSignal, untrack } from '@iii-dev/native-ui'
import { keyOf, type Memory } from './model/api'
import { dayTime } from './model/words'
import { isOurs, memories, memory, moment, place } from './store'
import { type Who, whatIs, whoAt, whoOf } from './who'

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

/** A memory as it is: told or not, and as it was last while nobody knows how it left. */
export const useKept = (who: () => Who): Accessor<Memory | null> => createMemo(() => whatIs(who()))

/** The same of the ones that have these keys now: from here on it is about those, wherever they go. */
export function useKeptAll(keys: () => readonly string[]): Accessor<readonly Memory[]> {
  const whos = createMemo(() => {
    const now = keys()
    return untrack(() => now.map(whoAt))
  })
  return createMemo(() => whos().flatMap((who) => whatIs(who) ?? []))
}

/** How one that is not told any more left; null: it is told. */
export function leftAs(m: Memory): string | null {
  if (m.gone === null) return null
  const when = dayTime(moment(), m.gone)
  if (m.into) {
    // Other words of the same memory keep the day it was learnt.
    const same = memory(keyOf(m.bank, m.into))?.first === m.first
    return `${same ? 'Reworded' : 'Replaced'} ${when}`
  }
  const there = memories().find((x) => x.id === m.id && x.first === m.first)
  if (there) return `Told in ${place(there.bank).where} now`
  // It is not among the ones read any more, and nothing says how it left.
  return m.written === m.gone ? `Forgotten ${when}` : 'Not told any more'
}
/** What somebody else did to a memory since it was read here; null: it says the same, or it was done here. */
function news(then: Memory, now: Memory): string | null {
  if (isOurs(now)) return null
  if (now.gone !== null && then.gone === null) return leftAs(now)
  return now.text === then.text ? null : `Reworded ${dayTime(moment(), now.last)}`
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
  const state = createMemo<{ seen: readonly Memory[]; whos: readonly Who[]; news: string | null; read: number }>(
    (was) => {
      const [now, n] = [of(), read()]
      const whos = now.map(whoOf)
      const same = was.whos.length === whos.length && was.whos.every((who, i) => who === whos[i])
      const said = same && n === was.read ? was.seen.map((m, i) => news(m, now[i])).find((x) => x !== null) : null
      return said ? { ...was, news: said } : { seen: now, whos, news: null, read: n }
    },
    { seen: [], whos: [], news: null, read: 0 },
  )
  return { news: () => state().news, got: () => setRead((n) => n + 1) }
}
