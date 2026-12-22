/** The questions worth a look now, and the ones this device answered with "both" or "keep". */

import { createEffect, createMemo, createRoot, createSignal, iii, onCleanup, untrack } from '@iii-dev/native-ui'
import { type Pair, questions, seek } from './model/tidy'
import { memories, moment, place, ready } from './store'

const KEPT = 'kept'
/** How many answers are remembered: the oldest go first. */
const MOST = 500

const [kept, setKept] = createSignal<ReadonlySet<string>>(new Set())
let restored: Promise<void> | null = null
const restore = (): Promise<void> =>
  (restored ??= iii.storage.get(KEPT).then(
    (stored) => {
      if (!Array.isArray(stored)) return
      setKept((now) => new Set([...stored.filter((id): id is string => typeof id === 'string'), ...now]))
    },
    () => undefined,
  ))

const store = (): void => {
  void restore()
    .then(() => iii.storage.set(KEPT, [...untrack(kept)].slice(-MOST)))
    .catch(() => undefined)
}

/** Not asked again; or asked again, when it is taken back. */
export function keep(ids: readonly string[], on = true): void {
  setKept((all) => new Set([...[...all].filter((id) => !ids.includes(id)), ...(on ? ids : [])]))
  store()
}

const [pairs, setPairs] = createSignal<readonly Pair[]>([])
/** Whether it is still looking for the ones that repeat or contradict another. */
const [looking, setLooking] = createSignal(true)

const shared = createRoot(() => {
  createEffect(() => {
    if (!ready()) return
    const search = seek(memories(), kept())
    let next: ReturnType<typeof setTimeout> | undefined
    const step = (): void => {
      const { done, value } = search.next()
      if (!done) {
        next = setTimeout(step, 0)
        return
      }
      setPairs(value)
      setLooking(false)
    }
    step()
    onCleanup(() => clearTimeout(next))
  })
  return createMemo(() => (ready() ? questions(memories(), pairs(), place, moment(), kept()) : []))
})

/** The questions there are now. */
export function useQuestions() {
  void restore()
  return { all: shared, count: () => shared().length, looking }
}
