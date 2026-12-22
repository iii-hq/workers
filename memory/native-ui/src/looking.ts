/** Looking for a few words in all it knows, which can be thousands of texts. */

import { type Accessor, createEffect, createSignal, onCleanup, untrack } from '@iii-dev/native-ui'
import type { Memory } from './model/api'
import { reading } from './model/find'

export interface Looked {
  /** The words looked for. */
  q: string
  among: readonly Memory[]
}

/**
 * What is typed, and what it is looked for in, together once the letters of
 * all of it were read, a part at a time. Until then nothing is looked for: a
 * page shows all there is, and does not say that it was found.
 */
export function useLooked(query: Accessor<string>, among: Accessor<readonly Memory[]>): Accessor<Looked> {
  const [looked, setLooked] = createSignal<Looked>({ q: '', among: untrack(among) })
  const look = (q: string, all: readonly Memory[]): void => {
    const now = untrack(looked)
    if (now.q !== q || now.among !== all) setLooked({ q, among: all })
  }
  createEffect(() => {
    const [q, all] = [query().trim(), among()]
    if (!q) {
      look('', all)
      return
    }
    const read = reading(all)
    let next: ReturnType<typeof setTimeout> | undefined
    const step = (): void => {
      const { done } = read.next()
      look(done ? q : '', all)
      if (!done) next = setTimeout(step, 0)
    }
    step()
    onCleanup(() => clearTimeout(next))
  })
  return looked
}
