/**
 * A tap is about what the person had in front of them. The lists here change
 * by themselves every few seconds, and a finger is already on its way: a
 * button says and does the same, and it is about the messages that have been
 * there for a moment. One that came since is counted, said and left alone;
 * one that left is not counted any more. And where the button itself is new,
 * as the view went to another queue or another card came above it, nobody
 * has aimed at it yet: it waits for that moment too. Only what a page shows
 * first, when it is opened, does not: nothing was there before it.
 */

import {
  type Accessor,
  createContext,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import type { Letter } from './model/api'
import { MOMENT, overview, useOnScreen } from './store'

export interface Aim {
  /** What the button is about, in its words and when it is tapped: seen for a moment, and still there. */
  letters: readonly Letter[]
  /** The ids of the same and of the ones that left since: what was in each row a moment ago. */
  seen: readonly string[]
  /** So many more are there since: they were not in front of anyone yet. */
  came: number
  /** False for the moment in which nobody can have aimed at the button. */
  ready: boolean
}

export interface View {
  letters: Accessor<readonly Letter[]>
  /** What else a tap depends on: whose they are, which buttons there are, what is above them. */
  what?: Accessor<string>
  /** What the person set in the view themselves, a search or a pick: that counts at once. */
  by?: Accessor<readonly unknown[]>
  opening?: Opened
}

/** A page or a widget that has just been opened: what it shows first counts at once, until something of it changes. */
export interface Opened {
  /** Whether what is shown now is still the first. */
  first: () => boolean
  /** Whether a view that begins now is of the first ones: none has shown anything yet. */
  begins: () => boolean
  /** A view has something to show. */
  shows: () => void
  /** What a view showed has changed. */
  changes: () => void
}

const NOTHING: readonly unknown[] = []
const NONE: readonly string[] = []
const alike = (a: readonly unknown[], b: readonly unknown[]) => a.length === b.length && a.every((v, i) => v === b[i])

/** In a page or a widget: it is opened when it has something to show, also when the page above it is closed. */
export function createOpening(): Opened {
  const onScreen = useOnScreen()
  let until = 0
  let [shown, changed] = [false, false]
  createEffect(() => {
    if (!onScreen()) {
      until = 0
      shown = false
      changed = false
    } else if (overview() && !until) until = Date.now() + MOMENT
  })
  const first = () => !changed && (!until || Date.now() < until)
  return {
    first,
    begins: () => !shown && first(),
    // Not before the others that come with it have begun.
    shows: () => {
      if (!shown) void Promise.resolve().then(() => (shown = true))
    },
    changes: () => {
      changed = true
    },
  }
}
const no = () => false
const nothing = () => undefined
export const Opening = createContext<Opened>({ first: no, begins: no, shows: nothing, changes: nothing })

/** What a tap on a view is about. One for each place a button can be, above whatever changes in it. */
export function useAim(view: View): Accessor<Aim> {
  const opening = view.opening ?? useContext(Opening)
  const onScreen = useOnScreen()
  /** By id: what a message holds is only kept while it is in the list. Null: nothing was there for a moment. */
  const [seen, setSeen] = createSignal<readonly string[] | null>(null)
  const waits = new Set<ReturnType<typeof setTimeout>>()
  const stop = () => {
    for (const wait of waits) clearTimeout(wait)
    waits.clear()
  }
  let before: { by: readonly unknown[]; what: string; ids: readonly string[] } | null = null
  /** It began with what the page shows first. */
  let first = false
  createEffect(() => {
    // Under another page nobody aims.
    if (!onScreen()) {
      stop()
      before = null
      return void setSeen(null)
    }
    const ids = view.letters().map((l) => l.id)
    const now = { by: view.by?.() ?? NOTHING, what: view.what?.() ?? '', ids }
    const last = before
    before = now
    const byHand = !!last && !alike(last.by, now.by)
    if (!last) first = opening.begins()
    else if (!byHand && last.ids.length && (last.what !== now.what || !alike(last.ids, ids))) opening.changes()
    if (ids.length) opening.shows()
    if (byHand || (first && opening.first() && !untrack(seen)?.length)) {
      stop()
      return void setSeen(ids)
    }
    if (!last || last.what !== now.what || (!last.ids.length && ids.length)) {
      stop()
      setSeen(null)
    } else if (alike(last.ids, ids)) return
    const wait = setTimeout(() => {
      waits.delete(wait)
      setSeen(ids)
    }, MOMENT)
    waits.add(wait)
  })
  onCleanup(stop)
  return createMemo((): Aim => {
    const [all, had] = [view.letters(), seen()]
    const known = new Set(had)
    const letters = all.filter((l) => known.has(l.id))
    // None of these was there a moment ago: they are said, and wait.
    if (!had || (all.length && !letters.length)) return { letters: all, seen: had ?? NONE, came: 0, ready: false }
    return {
      letters: letters.length === all.length ? all : letters,
      seen: had,
      came: all.length - letters.length,
      ready: true,
    }
  })
}
