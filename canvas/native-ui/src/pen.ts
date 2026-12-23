/**
 * The note a person is writing on a canvas: one for all the pages that show
 * it, so the words are the same on the surface and under a screen that plays.
 * They are kept on the device while they are written.
 */

import { type Accessor, createEffect, createSignal, onCleanup, type Setter, untrack } from '@iii-dev/native-ui'
import { addNote, editNote, type Spot, send } from './actions'
import { type Drawing, type Note, num, obj, str } from './model/api'
import { agentName } from './model/words'
import { keep, kept } from './store'

export interface Writing {
  spot: Spot
  /** The note being changed; none for a new one. */
  note: string | null
  /** The note whose question it answers. */
  replyTo: string | null
  /** The words of that question, for whoever writes the answer. */
  asked: string | null
}

interface Pen {
  writing: Accessor<Writing | null>
  setWriting: Setter<Writing | null>
  words: Accessor<string>
  setWords: Setter<string>
  /** What the device has of it, as text. */
  kept: string
}

/** The words being written are kept on the device this long after a letter. */
const KEEP = 400
const keyOf = (id: string) => `note ${id}`

const pens = new Map<string, Pen>()
/** Read from the device once: from then on what is here is what counts. */
function penOf(id: string): Pen {
  const known = pens.get(id)
  if (known) return known
  const [writing, setWriting] = createSignal<Writing | null>(null)
  const [words, setWords] = createSignal('')
  const pen: Pen = { writing, setWriting, words, setWords, kept: 'null' }
  pens.set(id, pen)
  void kept(keyOf(id)).then((stored) => {
    const was = readKept(stored)
    // What is there now is what is to be taken away once the note is kept.
    if (stored !== null) pen.kept = JSON.stringify(stored)
    if (!was || untrack(writing) || untrack(words)) return
    setWords(was.words)
    setWriting(was.writing)
  })
  return pen
}

function readKept(v: unknown): { words: string; writing: Writing } | null {
  const o = obj(v)
  const words = str(o?.words)
  if (!o || !words) return null
  return {
    words,
    writing: {
      spot: { board: str(o.board), x: num(o.x), y: num(o.y) },
      note: str(o.note),
      replyTo: str(o.replyTo),
      asked: str(o.asked),
    },
  }
}

/** Begins the answer to what the agent asked, at the place of the note it asked about. */
export function answer(id: string, note: Note): void {
  const pen = penOf(id)
  if (untrack(pen.writing)?.replyTo !== note.id) pen.setWords('')
  pen.setWriting({
    spot: { board: note.board, x: note.x, y: note.y },
    note: null,
    replyTo: note.id,
    asked: note.question,
  })
}

export type Notebook = ReturnType<typeof useNotebook>

/** Writes, changes and sends the notes of a canvas that `drawing` has. */
export function useNotebook(id: string, drawing: Accessor<Drawing | null>, reload: () => Promise<void>) {
  const pen = penOf(id)
  const { writing, setWriting, words, setWords } = pen
  const [busy, setBusy] = createSignal(false)
  const drafts = (): readonly Note[] => drawing()?.drafts ?? []

  function keepWords(): void {
    const [now, said] = [untrack(writing), untrack(words)]
    const value =
      now && said.trim() ? { words: said, ...now.spot, note: now.note, replyTo: now.replyTo, asked: now.asked } : null
    const written = JSON.stringify(value)
    if (written === pen.kept) return
    pen.kept = written
    keep(keyOf(id), value)
  }
  createEffect(() => {
    writing()
    words()
    const timer = setTimeout(keepWords, KEEP)
    onCleanup(() => clearTimeout(timer))
  })
  // Left in the middle of a word: what was written is there when the canvas is opened again.
  onCleanup(keepWords)

  /** Takes up a note that isn't sent, to change its words. */
  const change = (note: Note) => {
    if (note.state !== 'draft') return
    setWords(note.words)
    setWriting({ spot: { board: note.board, x: note.x, y: note.y }, note: note.id, replyTo: note.replyTo, asked: null })
  }
  const cancel = () => {
    setWriting(null)
    setWords('')
  }
  /** Keeps the note; when that fails the words stay where they were written. True when it is kept. */
  const save = async (): Promise<boolean> => {
    const now = writing()
    const said = words().trim()
    if (!now || !said || busy()) return false
    setBusy(true)
    const before = new Set(drafts().map((n) => n.id))
    let done = now.note
      ? await editNote(id, now.note, said)
      : !!(await addNote(id, now.spot, said, now.replyTo ?? undefined))
    if (!done) {
      // Its answer can be lost on the way with the note kept: then it is there, and a second try would make two.
      await reload()
      done = drafts().some((n) => n.words === said && (now.note ? n.id === now.note : !before.has(n.id)))
    }
    setBusy(false)
    if (!done) return false
    cancel()
    await reload()
    return true
  }
  /** Sends all of them as one round. True when they went. */
  const sendAll = async (): Promise<boolean> => {
    if (busy() || !drafts().length) return false
    setBusy(true)
    const sent = await send(id, agentName(drawing()?.head.agent ?? null))
    if (sent) await reload()
    setBusy(false)
    return !!sent
  }
  return { id, writing, setWriting, words, setWords, busy, drafts, change, cancel, save, sendAll }
}
