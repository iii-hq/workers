/**
 * The notes a person is writing on a canvas: one for all the pages that show
 * it, so the words are the same on the surface and under a screen that plays.
 * Each place that was pointed at has its own words. They wait there while
 * another one is written, and are kept on the device: only Cancel, or a field
 * left empty, drops them.
 *
 * What is asked of the worker goes in turns, and an answer may take half a
 * minute. By then the person may have written on, or be somewhere else: an
 * answer settles only what was asked with it.
 */

import { type Accessor, batch, createEffect, createSignal, onCleanup, type Setter, untrack } from '@iii-dev/native-ui'
import { addNote, editNote, putBack, type Spot, send, takeOff } from './actions'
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
  /** The words of that question as it was begun: they are there while the note itself isn't. */
  asked: string | null
  /** Tells it from any other, at the same place too. It stays the same once this is a note. */
  begun: number
}

/** Words that wait where they were begun. */
export interface Unfinished {
  /** Its place, as an id. */
  key: string
  writing: Writing
  words: string
}

/** Something asked of the worker that isn't answered yet. */
interface Turn {
  what: 'save' | 'send' | 'off' | 'back'
  /** What is saved, and the words it had when that was asked. */
  writing?: Writing
  said?: string
  /** The note that is taken off, or put back. */
  note?: string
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
  /** Read from the device, and not compared yet with the notes there are. */
  old: Accessor<readonly number[]>
  setOld: Setter<readonly number[]>
  /** The first one is with the worker, the others wait for it. */
  turns: Accessor<readonly Turn[]>
  setTurns: Setter<readonly Turn[]>
  /** The end of the last one. */
  over: Promise<unknown>
  /** Notes made here that no reading of the canvas may have brought yet. */
  made: Set<string>
}

/** The words being written are kept on the device this long after a letter. */
const KEEP = 400
const keyOf = (id: string) => `note ${id}`

/** One place, one draft: a note, a question, or a spot. */
const placeOf = ({ note, replyTo, spot }: Writing): string =>
  note ? `note ${note}` : replyTo ? `reply ${replyTo}` : ['at', spot.board, spot.x, spot.y].join(' ')

let last = 0
const at = (spot: Spot): Writing => ({ spot, note: null, before: '', replyTo: null, asked: null, begun: ++last })

const pens = new Map<string, Pen>()
/** Read from the device once: from then on what is here is what counts. */
function penOf(id: string): Pen {
  const known = pens.get(id)
  if (known) return known
  const [writing, setWriting] = createSignal<Writing | null>(null)
  const [words, setWords] = createSignal('')
  const [aside, setAside] = createSignal<readonly Unfinished[]>([])
  const [old, setOld] = createSignal<readonly number[]>([])
  const [turns, setTurns] = createSignal<readonly Turn[]>([])
  const pen: Pen = {
    writing,
    setWriting,
    words,
    setWords,
    aside,
    setAside,
    kept: 'null',
    old,
    setOld,
    turns,
    setTurns,
    over: Promise.resolve(),
    made: new Set(),
  }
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
      setOld([...others, ...(now ? [now] : [])].map((one) => one.writing.begun))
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
    begun: ++last,
  }
  return { key: placeOf(writing), writing, words }
}

const written = ({ writing: { spot, begun: _, ...rest }, words }: Unfinished) => ({ ...spot, ...rest, words })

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
    close(pen)
  })
}

function close(pen: Pen): void {
  batch(() => {
    pen.setWriting(null)
    pen.setWords('')
  })
}

/**
 * What was said is a note now. Only that is taken away: what was written after it is a change of that note, in the
 * field or wherever it waits by now.
 */
function settle(pen: Pen, begun: number, note: string, said: string): void {
  const next = (writing: Writing): Writing => ({ ...writing, note, before: said })
  batch(() => {
    pen.setAside((all) =>
      all.flatMap((one) => {
        if (one.writing.begun !== begun) return [one]
        const writing = next(one.writing)
        return one.words.trim() === said ? [] : [{ key: placeOf(writing), writing, words: one.words }]
      }),
    )
    pen.setTurns((all) =>
      all.map((turn) => (turn.writing?.begun === begun ? { ...turn, writing: next(turn.writing) } : turn)),
    )
    const open = untrack(pen.writing)
    const words = untrack(pen.words).trim()
    if (open?.begun !== begun) return
    if (words === said) close(pen)
    // Emptied meanwhile: what comes there is another note, not other words for this one.
    else pen.setWriting(words ? next(open) : at(open.spot))
  })
}

/**
 * Does it once all that was asked before is over. By then it isn't in `turns` any more when the person took it back, or
 * asked for it twice: the first one does it for both, and the button shows that it waits.
 */
function inTurn(pen: Pen, turn: Turn, work: (now: Turn) => Promise<boolean>): Promise<boolean> {
  const { what, said, note, writing } = turn
  const isSame = (one: Turn) =>
    one.what === what && one.said === said && one.note === note && one.writing?.begun === writing?.begun
  pen.setTurns((all) => [...all, turn])
  const mine = pen.over.then(async () => {
    const now = untrack(pen.turns).find(isSame)
    if (!now) return false
    try {
      return await work(now)
    } finally {
      pen.setTurns((all) => all.filter((one) => !isSame(one)))
    }
  })
  pen.over = mine.catch(() => false)
  return mine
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
  // What was here from before may be a note already: the app was closed before the worker said so.
  createEffect(() => {
    const now = drawing()
    const old = pen.old()
    if (!now || !old.length) return
    const isNote = ({ writing: { note, spot }, words }: Unfinished) =>
      now.drafts.some(
        (one) =>
          one.words === words.trim() &&
          (note ? one.id === note : one.board === spot.board && one.x === spot.x && one.y === spot.y),
      )
    const isOver = (one: Unfinished | null) => !!one && old.includes(one.writing.begun) && isNote(one)
    batch(() => {
      pen.setOld([])
      pen.setAside((all) => all.filter((one) => !isOver(one)))
      if (isOver(current(pen))) close(pen)
    })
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
  /** What this answers is asked no more, and the worker takes no answer to it: it is a note at that place. */
  const unask = () => {
    const now = writing()
    if (!now?.replyTo) return
    const note = { ...now, replyTo: null, asked: null }
    // One that waits there goes on with it: nothing that was said is lost.
    const waits = aside().find((one) => one.key === placeOf(note))
    batch(() => {
      pen.setAside((all) => all.filter((one) => one !== waits))
      pen.setWriting(note)
      if (waits) setWords([waits.words, words()].filter(Boolean).join('\n'))
    })
  }
  /** Drops the words being written, also when they wait to be saved: only when the person says so. */
  const cancel = () => {
    const now = writing()
    // The first one is with the worker already.
    pen.setTurns((all) => all.filter((turn, i) => i === 0 || !now || turn.writing?.begun !== now.begun))
    close(pen)
  }
  /** Keeps the note; when that fails the words stay where they were written. True when it is kept. */
  const save = async (): Promise<boolean> => {
    const [now, said] = [writing(), words().trim()]
    if (!now || !said) return false
    return inTurn(pen, { what: 'save', writing: now, said }, async ({ writing: at }) => {
      const kept = await keepNote(at as Writing, said)
      if (!kept) return false
      settle(pen, now.begun, kept, said)
      // Nobody may look at this canvas any more, and then nothing else does it.
      void keepWords()
      await reload()
      return true
    })
  }
  /** The note's id, once the worker has it. */
  async function keepNote({ note, before, spot, replyTo }: Writing, said: string): Promise<string | null> {
    if (note && said === before.trim()) return note
    const known = drafts()
    const isThere = known.some((one) => one.id === note)
    if (note && (isThere || pen.made.has(note))) {
      if (isThere) pen.made.delete(note)
      const went = await editNote(id, note, said)
      if (went !== 'gone') return went && note
    }
    // Also of one that was sent or taken off meanwhile, which can't be changed: the words are a note of their own.
    const made = (await addNote(id, spot, said, replyTo ?? undefined, known))?.id ?? null
    if (made) pen.made.add(made)
    return made
  }
  /** Sends all of them as one round. True when they went. */
  const sendAll = async (): Promise<boolean> => {
    if (!drafts().length) return false
    return inTurn(pen, { what: 'send' }, async () => {
      if (!drafts().length) return false
      const sent = await send(id, agentName(drawing()?.head.agent ?? null), { notes: drafts() })
      await reload()
      return !!sent
    })
  }
  /** Takes a note off, with a way back for as long as the toast stays. What is written to change it stays. */
  const remove = async (note: Note): Promise<void> => {
    const off = await inTurn(pen, { what: 'off', note: note.id }, async () => {
      if (!(await takeOff(id, note))) return false
      const now = writing()
      if (now?.note === note.id && words().trim() === now.before.trim()) close(pen)
      await reload()
      return true
    })
    if (!off || !(await putBack())) return
    await inTurn(pen, { what: 'back', note: note.id }, async () => {
      const made = await addNote(id, note, note.words, note.replyTo ?? undefined, drafts())
      await reload()
      return !!made
    })
  }
  return {
    id,
    writing,
    words,
    setWords,
    aside,
    goOn: (one: Unfinished) => begin(pen, one.writing),
    putAside: () => putAside(pen),
    /** The field is empty: another note begins, and one that waits to be saved is. */
    close: () => close(pen),
    /** What is written now is on its way to be a note, or waits for its turn. */
    saving: () => pen.turns().some((turn) => !!turn.writing && turn.writing.begun === writing()?.begun),
    sending: () => pen.turns().some((turn) => turn.what === 'send'),
    leaving: (note: string) => pen.turns().some((turn) => turn.what === 'off' && turn.note === note),
    drafts,
    write,
    change,
    unask,
    cancel,
    save,
    sendAll,
    remove,
  }
}
