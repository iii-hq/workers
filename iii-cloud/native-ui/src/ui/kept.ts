/**
 * What a person began on a page, above the layout its size picks: a page
 * that is turned or folded builds that part of it again, and nobody types a
 * value twice or finds a sheet closed for that.
 */

import { createContext, createSignal, onCleanup, type Signal, useContext } from '@iii-dev/native-ui'

type Kept = Map<string, Signal<unknown>>
export const Keeps = createContext<Kept>()

/** One page's own, let go of with it: a value typed on a page is nowhere once the page is left. */
export function useKeeps(): Kept {
  const kept: Kept = new Map()
  onCleanup(() => {
    for (const [, set] of kept.values()) set(() => undefined)
    kept.clear()
  })
  return kept
}

/** A signal of the page the caller is in, by its name there. */
export function useKept<T>(name: string, first: T): Signal<T> {
  const kept = useContext(Keeps)
  const had = kept?.get(name) as Signal<T> | undefined
  if (had) return had
  const made = createSignal<T>(first)
  kept?.set(name, made as Signal<unknown>)
  return made
}
