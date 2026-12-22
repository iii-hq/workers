/** The questions worth a look now, and the ones this device answered with "both" or "keep". */

import { createMemo, createRoot, createSignal, iii, untrack } from '@iii-dev/native-ui'
import { questions } from './model/tidy'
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
export function keep(id: string, on = true): void {
  setKept((all) => {
    const next = new Set(all)
    next.delete(id)
    if (on) next.add(id)
    return next
  })
  store()
}

const shared = createRoot(() => createMemo(() => (ready() ? questions(memories(), place, moment(), kept()) : [])))

/** The questions there are now. */
export function useQuestions() {
  void restore()
  return { all: shared, count: () => shared().length }
}
