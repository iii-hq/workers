/**
 * The notes a person is writing on a canvas: one for all the pages that show
 * it, so the words are the same on the surface and under a screen that plays.
 * Each place that was pointed at has its own words. They wait there while
 * another one is written, and are kept on the device: only Cancel, or a field
 * left empty, drops them.
 */

import { type Accessor, batch, createEffect, createSignal, onCleanup, type Setter, untrack } from '@iii-dev/native-ui'
import { addNote, batchOf, editNote, type Spot, send } from './actions'
import { type Drawing, each, type Json, type Note, num, obj, str } from './model/api'
import { agentName } from './model/words'
import { keep, kept, toast } from './store'

export interface Writing {
  spot: Spot
  /** The note being changed; none for a new one. */
  note: string | null
  /** Its words before that; none for a new one. */
  before: string
  /** The note whose question it answers. */
  replyTo: string | null
  /** The words of that question, for whoever writes the answer. */
  asked: string | null
}

/** Words that wait where they were begun. */
export interface Unfinished {
  /** Its place, as an id. */
  key: string
  writing: Writing
  words: string
}

interface Pen {
  writing: Accessor<Writing | null>
  setWriting: Setter<Writing | null>
  words: Accessor<string>
  setWords: Setter<string>
  /** Put aside for another one, the oldest first. */
  aside: Accessor<readonly Unfinished[]>
  setAside: Setter<readonly Unfinished[]>
  /** What the device has of it, as text. */
  kept: string
}

/** The words being written are kept on the device this long after a letter. */
const KEEP = 400
const keyOf = (id: string) => `note ${id}`

/** One place, one draft: a note, a question, or a spot. */
const placeOf = ({ note, replyTo, spot }: Writing): string =>
  note ? `note ${note}` : replyTo ? `reply ${replyTo}` : ['at', spot.board, spot.x, spot.y].join(' ')

const at = (spot: Spot): Writing => ({ spot, note: null, before: '', replyTo: null, asked: null })

const pens = new Map<string, Pen>()
/** Read from the device once: from then on what is here is what counts. */
function penOf(id: string): Pen {
  const known = pens.get(id)
  if (known) return known
  const [writing, setWriting] = createSignal<Writing | null>(null)
  const [words, setWords] = createSignal('')
  const [aside, setAside] = createSignal<readonly Unfinished[]>([])
  const pen: Pen = { writing, setWriting, words, setWords, aside, setAside, kept: 'null' }
  pens.set(id, pen)
  void kept(keyOf(id)).then((stored) => {
    if (stored === null) return
    // What is there now is what is to be taken away once the note is kept.
    pen.kept = JSON.stringify(stored)
    const o = obj(stored)
    const [now, others] = [readUnfinished(obj(o?.now)), each(o?.aside, readUnfinished)]
    const isFree = !untrack(writing) && !untrack(words)
    batch(() => {
      // One begun before the device answered goes on; the one from before waits.
      setAside((all) => [...others, ...(now && !isFree ? [now] : []), ...all])
      if (!now || !isFree) return
      setWords(now.words)
      setWriting(now.writing)
    })
  })
  return pen
}

function readUnfinished(o: Json | null): Unfinished | null {
  const words = str(o?.words)
  if (!o || !words) return null
  const writing = {
    spot: { board: str(o.board), x: num(o.x), y: num(o.y) },
    note: str(o.note),
    before: str(o.before) ?? '',
    replyTo: str(o.replyTo),
    asked: str(o.asked),
  }
  return { key: placeOf(writing), writing, words }
}

const written = ({ writing: { spot, ...rest }, words }: Unfinished) => ({ ...spot, ...rest, words })

/** The one being written, when something is said in it that isn't kept yet. */
function current(pen: Pen): Unfinished | null {
  const [writing, words] = [untrack(pen.writing), untrack(pen.words)]
  return writing && words.trim() && words !== writing.before ? { key: placeOf(writing), writing, words } : null
}

/** Closes the field; what is said in it waits at its place. */
function putAside(pen: Pen): void {
  const now = current(pen)
  batch(() => {
    if (now) pen.setAside((all) => [...all.filter((one) => one.key !== now.key), now])
    pen.setWriting(null)
    pen.setWords('')
  })
}

/** Opens the field for `next`, with the words that wait there. */
function begin(pen: Pen, next: Writing): void {
  const key = placeOf(next)
  const now = untrack(pen.writing)
  if (now && placeOf(now) === key) return
  batch(() => {
    putAside(pen)
    const waits = untrack(pen.aside).find((one) => one.key === key)
    if (waits) pen.setAside((all) => all.filter((one) => one !== waits))
    pen.setWriting(waits?.writing ?? next)
    pen.setWords(waits?.words ?? next.before)
  })
}

/** Begins the answer to what the agent asked, at the place of the note it asked about. */
export const answer = (id: string, { id: replyTo, board, x, y, question }: Note): void =>
  begin(penOf(id), { ...at({ board, x, y }), replyTo, asked: question })

/** All that was written on a canvas and not added, for one that is gone. */
export function unsaid(id: string): readonly Unfinished[] {
  const pen = penOf(id)
  const [writing, words] = [pen.writing(), pen.words()]
  return [...pen.aside(), ...(writing && words.trim() ? [{ key: placeOf(writing), writing, words }] : [])]
}

export type Notebook = ReturnType<typeof useNotebook>

/** Writes, changes and sends the notes of a canvas that `drawing` has. */
export function useNotebook(id: string, drawing: Accessor<Drawing | null>, reload: () => Promise<boolean>) {
  const pen = penOf(id)
  const { writing, words, setWords, aside } = pen
  const [busy, setBusy] = createSignal(false)
  const drafts = (): readonly Note[] => drawing()?.drafts ?? []

  async function keepWords(): Promise<void> {
    const [now, others] = [current(pen), untrack(aside)]
    const value = now || others.length ? { now: now && written(now), aside: others.map(written) } : null
    const text = JSON.stringify(value)
    if (text === pen.kept) return
    pen.kept = text
    if (await keep(keyOf(id), value)) return
    toast('This device has no room for more unfinished notes. Add the ones that wait', 'error')
  }
  createEffect(() => {
    writing()
    words()
    aside()
    const timer = setTimeout(() => void keepWords(), KEEP)
    onCleanup(() => clearTimeout(timer))
  })
  // Left in the middle of a word: what was written is there when the canvas is opened again.
  onCleanup(() => void keepWords())

  /** Points at a place. The field goes there while nothing is said in it; what is said stays at its own place. */
  const write = (spot: Spot) => {
    const now = writing()
    if (now?.replyTo && !words().trim()) pen.setWriting({ ...now, spot })
    else begin(pen, at(spot))
  }
  /** Takes up a note that isn't sent, to change its words. */
  const change = (note: Note) => {
    if (note.state !== 'draft') return
    const spot = { board: note.board, x: note.x, y: note.y }
    begin(pen, { ...at(spot), note: note.id, before: note.words, replyTo: note.replyTo })
  }
  /** Drops the words being written: only when the person says so. */
  const cancel = () => {
    pen.setWriting(null)
    setWords('')
  }
  /** Keeps the note; when that fails the words stay where they were written. True when it is kept. */
  const save = async (): Promise<boolean> => {
    const now = writing()
    const said = words().trim()
    if (!now || !said || busy()) return false
    setBusy(true)
    const known = drafts()
    // One that was sent or taken off meanwhile can't be changed: the words are a note of their own.
    const isThere = now.note !== null && known.some((n) => n.id === now.note)
    const made = isThere
      ? (await editNote(id, now.note as string, said)) && now.note
      : (await addNote(id, now.spot, said, now.replyTo ?? undefined, known))?.id
    setBusy(false)
    if (!made) return false
    // Another one may be open by now, or more was said in this one.
    if (writing() !== now) pen.setAside((all) => all.filter((one) => one.key !== placeOf(now)))
    else if (words().trim() === said) cancel()
    else pen.setWriting({ ...now, note: made, before: said })
    await reload()
    return true
  }
  /** Sends all of them as one round. True when they went. */
  const sendAll = async (): Promise<boolean> => {
    if (busy() || !drafts().length) return false
    setBusy(true)
    const sent = await send(id, agentName(drawing()?.head.agent ?? null), batchOf(drafts()))
    await reload()
    setBusy(false)
    return !!sent
  }
  return {
    id,
    writing,
    words,
    setWords,
    aside,
    goOn: (one: Unfinished) => begin(pen, one.writing),
    putAside: () => putAside(pen),
    busy,
    drafts,
    write,
    change,
    cancel,
    save,
    sendAll,
  }
}
