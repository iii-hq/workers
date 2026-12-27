/**
 * What a person began on a page, above the layout its size picks: a page
 * that is turned or folded builds that part of it again, and nobody types a
 * value twice or finds a sheet closed for that.
 */

import { createContext, createSignal, onCleanup, type Signal, useContext } from '@iii-dev/native-ui'

/** Each with what it was at first. */
type Kept = Map<string, { signal: Signal<unknown>; first: unknown }>
export const Keeps = createContext<Kept>()

/**
 * One page's own, let go of with it: a value typed on a page is nowhere once
 * the page is left. Each goes back to what it was at first: what still reads
 * it as the page goes never meets another kind of thing.
 */
export function useKeeps(): Kept {
  const kept: Kept = new Map()
  onCleanup(() => {
    for (const { signal, first } of kept.values()) signal[1](() => first)
    kept.clear()
  })
  return kept
}

/** A signal of the page the caller is in, by its name there. */
export function useKept<T>(name: string, first: T): Signal<T> {
  const kept = useContext(Keeps)
  const had = kept?.get(name)
  if (had) return had.signal as Signal<T>
  const made = createSignal<T>(first)
  kept?.set(name, { signal: made as Signal<unknown>, first })
  return made
}
