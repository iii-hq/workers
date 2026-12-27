/** Who reacts when a key changes, as far as the worker can tell. */

import { createEffect, createSignal } from '@iii-dev/native-ui'
import { state } from './api'
import { count, plural } from './format'
import { returns } from './nav'

export interface Watcher {
  /** The function it calls, or what to call it when that says nothing: an agent. */
  name: string
  /** The worker that listens, when the name does not say it. */
  worker: string | null
  /** Every change reaches it; false: that depends on the change. */
  exact: boolean
}

export interface Watchers {
  /** The ones every change reaches first; not all of them when they are many. */
  list: Watcher[]
  total: number
}

/**
 * Who listens to a key, read each time changes begin to be heard, and each time
 * the person comes back from another page. null while it is not known, and when
 * the worker cannot tell: that is never nobody.
 */
export function useWatchers(epoch: () => number, at: () => { scope: string; key: string }) {
  const [known, setKnown] = createSignal<Watchers | null>(null)
  let reads = 0
  const read = async (): Promise<Watchers | null> => {
    const mine = ++reads
    const { scope, key } = at()
    // An older worker has no such function, and the engine may not answer it.
    const now = await state.watchers(scope, key).catch(() => null)
    if (mine === reads) setKnown(now)
    return now
  }
  createEffect(() => {
    at()
    returns()
    if (epoch()) void read()
  })
  return { known, read }
}

/**
 * `3 functions react to this`, `1 function may react to this`; null when nobody
 * is known to. Of a list cut short it says what is in it, and that there are more.
 */
export function reaction(who: Watchers | null): string | null {
  if (!who?.total) return null
  const sure = who.list.filter((one) => one.exact).length
  const may = who.list.length - sure
  const [what, verb, more] = sure
    ? [sure, sure === 1 ? 'reacts' : 'react', may ? `, ${count(may)} more may` : '']
    : [may, 'may react', '']
  const said = `${plural(what, 'function')} ${verb} to this${more}`
  return who.total > who.list.length ? `At least ${said}` : said
}
