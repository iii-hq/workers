/**
 * The words a person is writing over a memory's. They are the memory's and not the page's: another row, another view or
 * a page on top leave them where they are, and the memory opens on them again. "Leave it", Save and Forget drop them;
 * an editor left as it was just closes. They last while the app runs, and are nowhere but here: the worker is told
 * nothing of them.
 */

import { type Accessor, createEffect, createMemo, createRoot, createSignal, onCleanup } from '@iii-dev/native-ui'
import { keyOf, type Memory } from './model/api'
import { memory, whatIs, whereabouts } from './store'

export interface Writing {
  /** The key its memory had when it was begun: which editor this is. */
  readonly id: string
  /** The memory as it was then, or as the person last read it. */
  readonly from: Memory
  readonly text: string
}

const [all, setAll] = createSignal<readonly Writing[]>([])
const change = (id: string, more: Partial<Writing>): void =>
  void setAll((all) => all.map((w) => (w.id === id ? { ...w, ...more } : w)))
const isChanged = ({ from, text }: Writing): boolean => text.trim() !== '' && text.trim() !== from.text.trim()

/** The memory it was begun on, wherever it went, and what somebody else's words made of that one since. */
function keysOf(w: Writing): readonly string[] {
  const keys = [whereabouts(w.id)]
  for (let m = whatIs(keys[0]); m?.into; ) {
    const next = keyOf(m.bank, m.into)
    m = keys.includes(next) ? null : whatIs(next)
    // Other words of the same memory keep the day it was learnt.
    if (m?.first !== w.from.first) break
    keys.push(next)
  }
  return keys
}

const writingOf = (m: Memory | null): Writing | null => (m && all().find((w) => keysOf(w).includes(m.key))) ?? null
/** Which editor is open on it; '': none is. */
export const writingId = (m: Memory | null): string => writingOf(m)?.id ?? ''
export const isWriting = (m: Memory | null): boolean => writingId(m) !== ''

const same = (a: ReadonlySet<string>, b: ReadonlySet<string>) => a.size === b.size && [...a].every((key) => b.has(key))
/** The keys of the memories with words that are not saved. */
export const unsaved = createRoot(() =>
  createMemo<ReadonlySet<string>>(() => new Set(all().filter(isChanged).flatMap(keysOf)), new Set(), { equals: same }),
)
/** What its row says then, in the place of when it was said. */
export const NOT_SAVED = 'not saved'

/** The one the person asked to change last, a new one each time they do: only its field takes the keyboard. */
const [asked, setAsked] = createSignal<{ readonly id: string } | null>(null)
export const askedOf = (w: Writing | null): object | null => (w && asked()?.id === w.id ? asked() : null)

/** Begins to change its words, or goes on. */
export function begin(m: Memory): void {
  const id = writingId(m)
  setAsked({ id: id || m.key })
  if (!id) setAll((all) => [...all.filter((w) => w.id !== m.key), { id: m.key, from: m, text: m.text }])
}
export const write = (id: string, text: string): void => change(id, { text })
/** The person read what it says now, and goes on with the words they had. */
export const go = (id: string, from: Memory): void => change(id, { from })
/** The same, and goes on from its words. */
export const take = (id: string, from: Memory): void => change(id, { from, text: from.text })
export const drop = (id: string): void => void setAll((all) => all.filter((w) => w.id !== id))
/** `text` was saved; what was typed since goes on from there. */
export const saved = (id: string, text: string): void =>
  void setAll((all) =>
    all.flatMap((w) => {
      if (w.id !== id) return [w]
      return w.text.trim() === text ? [] : [{ ...w, from: memory(id) ?? w.from }]
    }),
  )
export const dropOf = (m: Memory): void => {
  const w = writingOf(m)
  if (w) drop(w.id)
}

/** What is being written over a memory, for what shows it: when that goes, words that are as they were go too. */
export function useWriting(of: Accessor<Memory | null>): Accessor<Writing | null> {
  const writing = createMemo(() => writingOf(of()))
  const id = createMemo(() => writing()?.id ?? '')
  createEffect(() => {
    const was = id()
    onCleanup(() => {
      setAsked((asked) => (asked?.id === was ? null : asked))
      setAll((all) => (all.some((w) => w.id === was && !isChanged(w)) ? all.filter((w) => w.id !== was) : all))
    })
  })
  return writing
}
