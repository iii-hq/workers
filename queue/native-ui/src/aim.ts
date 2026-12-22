/**
 * A tap is about what the person had in front of them. The lists here change
 * by themselves every few seconds, and a finger is already on its way: what a
 * button acts on is what was there a moment before, by its id. One that came
 * since is counted, said and left alone.
 */

import { type Accessor, createEffect, untrack } from '@iii-dev/native-ui'
import type { Letter } from './model/api'
import { MOMENT } from './store'

export interface Aim {
  letters: readonly Letter[]
  /** So many more are there since: they were not in front of anyone yet. */
  came: number
}

const NOTHING: readonly unknown[] = []
const alike = (a: readonly unknown[], b: readonly unknown[]) => a.length === b.length && a.every((v, i) => v === b[i])

/**
 * What a tap on a view of `letters` is about. `by` is what the person did to
 * the view themselves, a search or a pick: that counts at once.
 */
export function useAim(letters: Accessor<readonly Letter[]>, by: Accessor<readonly unknown[]> = () => NOTHING) {
  let seen: { letters: readonly Letter[]; ids: readonly string[]; at: number }[] = []
  let done = untrack(by)
  createEffect(() => {
    const [all, did] = [letters(), by()]
    const last = seen[seen.length - 1]
    const [ids, at] = [all.map((l) => l.id), Date.now()]
    const next = { letters: all, ids, at }
    // The first ones to show, and the same ones read again, are no change.
    if (!last?.ids.length || !alike(did, done)) seen = [next]
    else if (alike(last.ids, ids)) seen[seen.length - 1] = { ...next, at: last.at }
    else seen = [...seen.filter((_, i) => at - (seen[i + 1]?.at ?? at) < MOMENT), next]
    done = did
  })
  return (): Aim => {
    const before = seen.filter((s) => Date.now() - s.at >= MOMENT)
    const aimed = before[before.length - 1] ?? seen[0]
    if (!aimed) return { letters: [], came: 0 }
    const ids = new Set(aimed.ids)
    return { letters: aimed.letters, came: untrack(letters).filter((l) => !ids.has(l.id)).length }
  }
}
