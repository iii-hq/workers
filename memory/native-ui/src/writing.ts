/**
 * The words a person is writing over a memory's. They are the memory's and not the page's: another row, another view or
 * a page on top leave them where they are, and the memory opens on them again. "Leave it", Save and Forget drop them;
 * an editor left as it was just closes. They last while the app runs, and are nowhere but here: the worker is told
 * nothing of them.
 */

import {
  type Accessor,
  batch,
  createEffect,
  createMemo,
  createRoot,
  createSignal,
  onCleanup,
  untrack,
} from '@iii-dev/native-ui'
import type { Memory } from './model/api'
import { became } from './store'
import { type Begun, followsWords, goes, isIt, type Who, whatIs, whoOf } from './who'

export interface Writing {
  /** Its editor: the same one wherever the memory goes. */
  readonly id: string
  /** The memory they are for, and no other: wherever it goes, and with another one told by its key. */
  readonly who: Who
  /** The memory as it was when they were begun, or as the person last read it. */
  readonly from: Memory
  readonly text: string
  /** The words that are on their way to the worker; null: none are. */
  readonly sent: string | null
}

const [all, setAll] = createSignal<readonly Writing[]>([])
const change = (id: string, more: Partial<Writing>): void =>
  void setAll((all) => all.map((w) => (w.id === id ? { ...w, ...more } : w)))
/** Whether it says `text` now, whoever gave it that. */
const says = (who: Who, text: string): boolean => {
  const now = whatIs(who)
  return now?.gone === null && now.text === text
}
/** Whether there is something to lose: words, and not the ones it has. */
const isChanged = ({ who, from, text }: Writing): boolean => {
  const words = text.trim()
  return words !== '' && words !== from.text.trim() && !says(who, words)
}

const begun = createRoot(() =>
  createMemo<readonly Begun[]>(() => all().map(({ who, from }) => ({ who, from })), [], {
    // Not another with each letter.
    equals: (a, b) => a.length === b.length && a.every((w, i) => w.who === b[i].who && w.from === b[i].from),
  }),
)
/** What somebody else did to their memories was read: they go with them, in the step that shows it. */
function along(): void {
  for (const { id, who, text, sent } of all()) {
    const now = whatIs(who)
    const to = now && became(now)
    // One that has words of its own keeps them, and these stay where they are, and are found there.
    if (to && to !== now && !isWriting(to)) goes(who, to)
    // The very words: there is nothing to say of them, and what is typed on goes on from there.
    const after = whatIs(who)
    if (after && sent === null && says(who, text.trim())) change(id, { from: after })
  }
}
followsWords(begun, along)

const writingOf = (m: Memory | null): Writing | null => all().find((w) => isIt(w.who, m)) ?? null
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
          .map((w) => whatIs(w.who)?.key ?? ''),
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
  if (!isWriting(m)) setAll((all) => [...all, { id, who: whoOf(m), from: m, text: m.text, sent: null }])
  // A field that comes later is not what was asked for.
  setTimeout(() => setAsked((last) => (last === now ? null : last)), 0)
}
export const write = (id: string, text: string): void => change(id, { text })
/** The person read what it says now, or what took its place, and goes on with the words they had. */
export function go(id: string, to: Memory, more: Partial<Writing> = {}): void {
  batch(() => {
    const w = all().find((w) => w.id === id)
    if (w && !isIt(w.who, to)) goes(w.who, to)
    change(id, { from: to, ...more })
  })
}
/** The same, and goes on from its words. */
export const take = (id: string, to: Memory): void => go(id, to, { text: to.text })
export const drop = (id: string): void => void setAll((all) => all.filter((w) => w.id !== id))
/** How many show each editor. */
const showing = new Map<string, number>()
/** Whether one is on screen. */
export const [isOpen, setOpen] = createSignal(false)
/** Shown no more, words that are as they were go; with a Save on its way, what it says next is not known yet. */
const tidy = (id: string): void => {
  if (!showing.get(id) && all().some((w) => w.id === id && !isChanged(w) && w.sent === null)) drop(id)
}
/** `words` are on their way; null: they came to something, and `landed` said to what. */
export const send = (id: string, words: string | null): void => {
  change(id, { sent: words })
  tidy(id)
}
export const dropOf = (m: Memory): void => void setAll((all) => all.filter((w) => !isIt(w.who, m)))
/** `text`, of this editor, is what the memory says now. What was typed since goes on from there. */
export const landed = (id: string, text: string, after: Memory): void =>
  void setAll((all) =>
    all.flatMap((w) => {
      if (w.id === id) return w.text.trim() === text ? [] : [{ ...w, from: after }]
      if (!isIt(w.who, after)) return [w]
      // Left, and begun again before that: as it was opened, it has the words it opened on.
      return [isChanged(w) ? w : { ...w, from: after, text: after.text }]
    }),
  )

/** What is being written over a memory, for what shows it: when that goes, words that are as they were go too. */
export function useWriting(of: Accessor<Memory | null>): Accessor<Writing | null> {
  const writing = createMemo(() => writingOf(of()))
  const id = createMemo(() => writing()?.id ?? '')
  const show = (id: string, by: number) => {
    const n = (showing.get(id) ?? 0) + by
    if (n) showing.set(id, n)
    else showing.delete(id)
    setOpen(showing.size > 0)
  }
  createEffect(() => {
    const was = id()
    if (!was) return
    untrack(() => show(was, 1))
    onCleanup(() =>
      untrack(() => {
        show(was, -1)
        tidy(was)
      }),
    )
  })
  return writing
}
