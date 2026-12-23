/**
 * Finding keys of a scope by part of a key or of anything it holds. What is
 * not loaded is looked for too, by how its key begins, which is all the worker
 * can tell; and what was not looked at is always said.
 */

import { createEffect, createMemo, createSignal, on, onCleanup } from '@iii-dev/native-ui'
import { state } from './api'
import { clip, count, plural } from './format'
import { pages } from './live'
import { kept, type ScopeData } from './scope'
import { type Entry, finder } from './shape'

/** Keys asked of the worker past the ones loaded. */
const FURTHER = 100
/** Typing goes on: not a call for each letter. */
const WAIT = 300

export interface Search {
  /** Something was typed. */
  asked: () => boolean
  /** The keys that match: the ones loaded, then the ones further on that begin with the text. */
  found: () => readonly Entry[]
  /** How many of those are not loaded. */
  further: () => number
  /** Every key and value was looked at: what was not found is not there. */
  sure: () => boolean
  /** What was not looked at, in words; '' when nothing. */
  missed: () => string
}

export function useSearch(data: ScopeData, text: () => string): Search {
  const [further, setFurther] = createSignal<{ entries: readonly Entry[]; all: boolean } | null>(null)
  const wanted = createMemo(() => text().trim())
  createEffect(() => {
    if (wanted()) data.all()
  })
  createEffect(() => {
    const prefix = wanted()
    setFurther(null)
    if (!prefix || !data.full()) return
    let run = 0
    const ask = async () => {
      timer = undefined
      const mine = ++run
      try {
        const { entries, next } = await state.entries(data.scope, { prefix, limit: FURTHER })
        if (mine === run) setFurther({ entries: entries.map(kept), all: next === null })
      } catch {
        // It says what was not searched.
      }
    }
    let timer: number | undefined = setTimeout(ask, WAIT)
    // Asked again, at most twice a second: one of them changed, came or went, or may have while nothing was heard.
    const again = () => {
      timer ??= setTimeout(ask, 500)
    }
    const off = pages.listen(({ scope, key }) => {
      if (scope === data.scope && key.startsWith(prefix)) again()
    })
    createEffect(on(pages.epoch, again, { defer: true }))
    onCleanup(() => {
      run++
      clearTimeout(timer)
      off()
    })
  })
  const here = createMemo(() => data.entries().filter(finder(wanted())))
  const found = createMemo(() => {
    const more = further()?.entries
    if (!more?.length) return here()
    const had = new Set(here().map((entry) => entry.key))
    return [...here(), ...more.filter((entry) => !had.has(entry.key))]
  })
  const large = createMemo(() => data.entries().reduce((n, entry) => n + (entry.omitted === undefined ? 0 : 1), 0))
  return {
    asked: () => wanted() !== '',
    found,
    further: () => found().length - here().length,
    sure: () => data.complete() && large() === 0,
    missed() {
      const said: string[] = []
      if (!data.complete()) {
        const read = `Only the first ${count(data.entries().length)} of ${plural(data.total(), 'key')} were searched`
        const begins = `that begin with \u201c${clip(wanted(), 60)}\u201d`
        const now = further()
        said.push(!now ? `${read}.` : `${read}, and the ${now.all ? 'ones' : `first ${count(FURTHER)}`} ${begins}.`)
      }
      if (large()) said.push(`${plural(large(), 'value')} too large to search.`)
      return said.join(' ')
    },
  }
}
