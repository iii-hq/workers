/**
 * The words a person is writing over a memory's. They are the memory's and not the page's: another row, another view or
 * a page on top leave them where they are, and the memory opens on them again. "Leave it", Save and Forget drop them;
 * an editor left as it was just closes. They last while the app runs, and are nowhere but here: the worker is told
 * nothing of them.
 */

import { type Accessor, createEffect, createMemo, createRoot, createSignal, onCleanup } from '@iii-dev/native-ui'
import type { Memory } from './model/api'
import { followsWords, holds } from './store'

export interface Writing {
  /** Its editor: the same one wherever the memory goes. */
  readonly id: string
  /** The memory they are for. It goes as that goes (store.ts › holds), and is never told by the words again. */
  readonly key: string
  /** The memory as it was when they were begun, or as the person last read it. */
  readonly from: Memory
  readonly text: string
  /** The words that are on their way to the worker; null: none are. */
  readonly sent: string | null
}

const [all, setAll] = createSignal<readonly Writing[]>([])
const change = (id: string, more: Partial<Writing>): void =>
  void setAll((all) => all.map((w) => (w.id === id ? { ...w, ...more } : w)))
const isChanged = ({ from, text }: Writing): boolean => text.trim() !== '' && text.trim() !== from.text.trim()

holds((from, to) => void setAll((all) => all.map((w) => (w.key === from ? { ...w, key: to } : w))))
followsWords(() => all().map((w) => ({ key: w.key, first: w.from.first })))

const writingOf = (m: Memory | null): Writing | null => (m && all().find((w) => w.key === m.key)) ?? null
/** Which editor is open on it; '': none is. */
export const writingId = (m: Memory | null): string => writingOf(m)?.id ?? ''
export const isWriting = (m: Memory | null): boolean => writingId(m) !== ''

const same = (a: ReadonlySet<string>, b: ReadonlySet<string>) => a.size === b.size && [...a].every((key) => b.has(key))
/** The keys of the memories with words that are not saved. */
export const unsaved = createRoot(() =>
  createMemo<ReadonlySet<string>>(
    () =>
      new Set(
        all()
          .filter(isChanged)
          .map((w) => w.key),
      ),
    new Set(),
    { equals: same },
  ),
)
/** What its row says then, in the place of when it was said. */
export const NOT_SAVED = 'not saved'

/** The one the person asked to change just now, another each time they do: the keyboard is for the field that shows it. */
const [asked, setAsked] = createSignal<{ readonly id: string } | null>(null)
export const askedOf = (w: Writing | null): object | null => (w && asked()?.id === w.id ? asked() : null)

let made = 0
/** Begins to change its words, or goes on. */
export function begin(m: Memory): void {
  const id = writingId(m) || String(++made)
  const now = { id }
  setAsked(now)
  if (!isWriting(m)) setAll((all) => [...all, { id, key: m.key, from: m, text: m.text, sent: null }])
  // A field that comes later is not what was asked for.
  setTimeout(() => setAsked((last) => (last === now ? null : last)), 0)
}
export const write = (id: string, text: string): void => change(id, { text })
/** The person read what it says now, and goes on with the words they had. */
export const go = (id: string, from: Memory): void => change(id, { from })
/** The same, and goes on from its words. */
export const take = (id: string, from: Memory): void => change(id, { from, text: from.text })
export const send = (id: string, sent: string | null): void => change(id, { sent })
export const drop = (id: string): void => void setAll((all) => all.filter((w) => w.id !== id))
export const dropOf = (m: Memory): void => void setAll((all) => all.filter((w) => w.key !== m.key))
/** `text`, of this editor, is what the memory says now. What was typed since goes on from there. */
export const landed = (id: string, text: string, after: Memory): void =>
  void setAll((all) =>
    all.flatMap((w) => {
      if (w.key !== after.key) return [w]
      if (w.id === id) return w.text.trim() === text ? [] : [{ ...w, from: after }]
      // Left, and begun again before that: as it was opened, it has the words it opened on.
      return [isChanged(w) ? w : { ...w, from: after, text: after.text }]
    }),
  )

/** What is being written over a memory, for what shows it: when that goes, words that are as they were go too. */
export function useWriting(of: Accessor<Memory | null>): Accessor<Writing | null> {
  const writing = createMemo(() => writingOf(of()))
  const id = createMemo(() => writing()?.id ?? '')
  createEffect(() => {
    const was = id()
    onCleanup(() =>
      setAll((all) => (all.some((w) => w.id === was && !isChanged(w)) ? all.filter((w) => w.id !== was) : all)),
    )
  })
  return writing
}
