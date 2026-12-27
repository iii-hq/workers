/** Looking for a few words in all it knows, which can be thousands of texts. */

import { type Accessor, createEffect, createSignal, onCleanup, untrack } from '@iii-dev/native-ui'
import type { Memory } from './model/api'
import { searching } from './model/find'
import { bySlices } from './slices'

export interface Looked {
  /** The words that `found` was looked for with; '': none, and it is all there is. */
  q: string
  found: readonly Memory[]
  /** Whether all of it was gone through, for the words there are now. */
  done: boolean
}

/**
 * What has the words typed, looked for a part at a time: the first ones that
 * come up are given at once, and the rest together. Until then it is what was
 * found before, and it is not `done`. Other words, or other memories, and what
 * was not gone through yet is not any more.
 */
export function useLooked(query: Accessor<string>, among: Accessor<readonly Memory[]>): Accessor<Looked> {
  const [looked, setLooked] = createSignal<Looked>({ q: '', found: untrack(among), done: true })
  createEffect(() => {
    const [q, all] = [query().trim(), among()]
    const before = untrack(looked)
    if (!q) {
      if (before.q || before.found !== all || !before.done) setLooked({ q, found: all, done: true })
      return
    }
    // The same words, and one more memory: what was found stays until there is what takes its place.
    if (before.done && before.q !== q) setLooked({ ...before, done: false })
    onCleanup(
      bySlices(
        searching(q, all),
        (found, done) => {
          if (done || (found.length && untrack(looked).q !== q)) setLooked({ q, found: [...found], done })
        },
        true,
      ),
    )
  })
  return looked
}
