/**
 * An open canvas as the person has it: what is picked, the note being
 * written, the round looked at, where the surface goes. The phone and the
 * wide window draw the same desk, so a fold that opens keeps everything.
 */

import {
  type Board,
  type CanvasCursor,
  type CanvasLabel,
  type CanvasPin,
  type CanvasPlaying,
  type CanvasView,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonObject,
  on,
  onCleanup,
  untrack,
} from '@iii-dev/native-ui'
import { addNote, copy, editNote, open, type Spot, seen, send } from './actions'
import { useDrawing, usePast, useRound } from './drawing'
import { useFind } from './find'
import { type BoardView, type Changed, type Drawing, type Note, num, obj, type Round, str } from './model/api'
import { firstLook } from './model/look'
import { agentName, noteWhere, pinState } from './model/words'
import { keep, kept, toast } from './store'

/** draft: notes to write and send. sent: they are being read or drawn. done: what came of them. past: an earlier round. */
export type Stage = 'draft' | 'sent' | 'done' | 'past'

export interface Writing {
  spot: Spot
  /** The note being changed; none for a new one. */
  note: string | null
  /** The note whose question it answers. */
  replyTo: string | null
}

export type Desk = ReturnType<typeof useDesk>

/** A note about a whole screen has its pin at the screen's top end. */
const CORNER = { x: 0.92, y: 0.04 }
/** The words being written are kept on the device this long after a letter. */
const KEEP = 400
const WRITING = 'writing'

export function useDesk(id: string, params: JsonObject) {
  const { drawing, error, gone, reload } = useDrawing(id)
  const [selected, select] = createSignal<string | null>(null)
  const [aiming, aim] = createSignal(false)
  const [writing, setWriting] = createSignal<Writing | null>(null)
  const [words, setWords] = createSignal('')
  const [busy, setBusy] = createSignal(false)
  const [past, setPast] = createSignal<number | null>(null)
  const [held, hold] = createSignal(false)
  const [view, setView] = createSignal<CanvasView | null>(null, { equals: false })
  const [region, setRegion] = createSignal<{ w: number; h: number; zoom: number }>({ w: 0, h: 0, zoom: 1 })
  const [playing, setPlaying] = createSignal<string | null>(null)
  const [at, setAt] = createSignal(0)
  const [text, setText] = createSignal('')
  /** A round's news put aside here, before the worker says so too. */
  const [seenHere, setSeenHere] = createSignal(0)
  const finding = useFind(text, id)
  const before = usePast(id, past)

  const boards = (): readonly BoardView[] => drawing()?.boards ?? []
  const board = (of: string | null): BoardView | undefined => boards().find((b) => b.id === of)
  const picked = () => board(selected())
  const news = () => {
    const said = drawing()?.news
    return said && said.round > seenHere() ? said : null
  }
  const underWay = () => drawing()?.drawing ?? drawing()?.waiting ?? null
  const stage = createMemo<Stage>(() => {
    if (past() !== null) return 'past'
    if (underWay()) return 'sent'
    return news() ? 'done' : 'draft'
  })
  const round = useRound(
    id,
    () => (stage() === 'done' ? (news()?.round ?? null) : null),
    () => drawing()?.head.updatedAt,
  )
  const drafts = (): readonly Note[] => drawing()?.drafts ?? []
  /** The notes the stage is about. */
  const notes = createMemo((): readonly Note[] => {
    const now = stage()
    if (now === 'past') return []
    if (now === 'sent') return underWay()?.notes ?? []
    if (now === 'done') return round.value()?.notes ?? []
    return drafts()
  })
  const last = (): number => drawing()?.rounds[0]?.round ?? 0
  /** The number the notes being written now will have as a round. */
  const next = (): number => last() + 1
  const roundOf = (n: number | null): Round | undefined => drawing()?.rounds.find((r) => r.round === n)

  // ── What the surface shows ────────────────────────────────────────────────

  const changed = createMemo(() => new Map((round.value()?.boards ?? []).map((c) => [c.board, c] as const)))
  const lit = createMemo(() => {
    const found = finding.found()
    return found ? new Set(found.canvases.flatMap((c) => c.boards.map((b) => b.board))) : null
  })
  const surface = createMemo((): Board[] => {
    const old = past() === null ? null : before.value()
    if (old) {
      const then = new Set(old.boards.map((b) => b.id))
      return [
        ...old.boards.map((b) => onSurface(b)),
        // Not there yet: only where it is now.
        ...boards()
          .filter((b) => !then.has(b.id))
          .map((b) => ({ ...onSurface(b), state: 'planned' as const, playable: false })),
      ]
    }
    const words = lit()
    return boards().map((b) => {
      const shown = onSurface(b)
      if (words && !words.has(b.id)) return { ...shown, state: 'planned' as const }
      const was = held() ? changed().get(b.id) : undefined
      return was ? asBefore(shown, was) : shown
    })
  })
  const labels = createMemo(
    (): CanvasLabel[] =>
      ((past() === null ? null : before.value()) ?? drawing())?.sections.map((s) => ({
        id: `section ${s.id}`,
        x: s.x,
        y: s.y,
        text: s.title,
        role: 'heading' as const,
        minZoom: 0.08,
      })) ?? [],
  )
  const current = (): Note | undefined => (stage() === 'done' ? notes()[at()] : undefined)
  const pins = createMemo((): CanvasPin[] => {
    if (stage() === 'past' || held() || lit()) return []
    const now = writing()
    const all = stage() === 'draft' ? drafts() : [...notes(), ...drafts()]
    const on = all.flatMap((note): CanvasPin[] =>
      note.board === null || (now && now.note === note.id)
        ? []
        : [
            {
              id: note.id,
              board: note.board,
              x: note.x ?? CORNER.x,
              y: note.y ?? CORNER.y,
              ...(note.n ? { n: note.n } : {}),
              state: pinState(note),
              ...(note.state === 'asked' ? { hue: 'amber' as const } : {}),
              ...(current()?.id === note.id ? { active: true } : {}),
              a11y: `Note ${note.n}, ${noteWhere(note)}: ${note.words}`,
            },
          ],
    )
    if (now && now.spot.board !== null) {
      const mine = drafts().find((note) => note.id === now.note)
      on.push({
        id: WRITING,
        board: now.spot.board,
        x: now.spot.x ?? CORNER.x,
        y: now.spot.y ?? CORNER.y,
        n: mine?.n ?? drafts().length + 1,
        active: true,
        a11y: 'The note you are writing',
      })
    }
    return on
  })
  /** The agent at work, on the screen it draws. */
  const cursor = createMemo((): CanvasCursor | null => {
    if (stage() !== 'sent' || !drawing()?.drawing) return null
    const on = boards().find((b) => b.state === 'drawing')
    return on ? { board: on.id, label: agentName(drawing()?.head.agent ?? null).slice(0, 40) } : null
  })
  const live = createMemo((): CanvasPlaying | null => {
    const page = board(playing())?.page
    return page && past() === null ? { board: playing() as string, src: page } : null
  })

  // ── Where it goes ─────────────────────────────────────────────────────────

  const all = () => setView({ all: true })
  const goTo = (of: readonly string[], pad = 24) => {
    if (of.length) setView({ boards: [...of], pad })
  }
  /** A screen as wide as the surface, with the place that is written about in its middle. */
  const closeTo = (of: BoardView, y: number) => {
    const { w, h } = region()
    const wide = of.w + 32
    const tall = w && h ? Math.min(of.h + 48, (wide * h) / w) : of.h + 48
    const top = Math.max(of.y - 24, Math.min(of.y + y * of.h - tall / 2, of.y + of.h + 24 - tall))
    setView({ x: of.x - 16, y: top, w: wide, h: tall, pad: 0 })
  }
  /** The surface's size before the host says it: the window less the bar and what stands around the surface. */
  const room = () => {
    const { w, h } = region()
    const { width, height, windowClass } = iii.env
    if (w && h) return { w: w * region().zoom, h: h * region().zoom }
    if (windowClass !== 'wide') return { w: width || 390, h: (height || 800) - 260 }
    return { w: (width || 1200) - ((width || 1200) >= 1000 ? 341 : 265), h: (height || 844) - 141 }
  }
  const boardsOf = (some: readonly Note[]): string[] => [...new Set(some.flatMap((n) => (n.board ? [n.board] : [])))]
  /** At first, on a phone: the screens that something is said about, else the first ones. All of it would be too small to read. */
  const begin = (now: Drawing) => {
    const wanted = str(params.board)
    const plays = str(params.play)
    if (plays && now.boards.some((b) => b.id === plays)) return play(plays)
    if (wanted && now.boards.some((b) => b.id === wanted)) {
      select(wanted)
      goTo([wanted])
      if (params.note === true) startNote()
      return
    }
    // What is new is gone to as soon as it is known.
    if (now.news || !now.boards.length) return
    const said = boardsOf([...now.drafts, ...(now.drawing?.notes ?? []), ...(now.waiting?.notes ?? [])])
    setView(
      firstLook(
        now.boards,
        now.boards.filter((b) => said.includes(b.id)),
        room(),
        iii.env.windowClass !== 'wide',
      ),
    )
  }
  createEffect(
    on(drawing, (now, was) => {
      if (now && !was) begin(now)
    }),
  )
  // A round is done: to the screens it changed, unless the person is in the middle of something.
  createEffect(
    on(
      () => round.value()?.round.round,
      (done) => {
        if (done === undefined || writing() || aiming() || playing() || str(params.board)) return
        setAt(0)
        const there = [...changed().values()].filter((c) => c.what !== 'gone' && board(c.board)).map((c) => c.board)
        goTo(there.slice(0, 4), 40)
      },
    ),
  )

  // ── Notes ─────────────────────────────────────────────────────────────────

  const draftKey = `note ${id}`
  /** What the device has under it, as text. */
  let keptWords = 'null'
  void kept(draftKey).then((stored) => {
    const was = readKept(stored)
    // What is there now is what is to be taken away once the note is kept.
    if (stored !== null) keptWords = JSON.stringify(stored)
    if (!was || untrack(writing) || untrack(words)) return
    setWords(was.words)
    setWriting(was.writing)
  })
  createEffect(() => {
    const [now, said] = [writing(), words()]
    const timer = setTimeout(() => keepWords(now, said), KEEP)
    onCleanup(() => clearTimeout(timer))
  })
  // Left in the middle of a word: what was written is there when the canvas is opened again.
  onCleanup(() => untrack(() => keepWords(writing(), words())))
  function keepWords(now: Writing | null, said: string): void {
    const value = now && said.trim() ? { words: said, ...now.spot, note: now.note, replyTo: now.replyTo } : null
    const written = JSON.stringify(value)
    if (written === keptWords) return
    keptWords = written
    keep(draftKey, value)
  }

  /** The next tap on a screen says where. */
  const startNote = () => {
    looksGood()
    setPast(null)
    setPlaying(null)
    setText('')
    aim(true)
    const on = picked()
    if (on && iii.env.windowClass !== 'wide') closeTo(on, 0.5)
  }
  const write = (spot: Spot) => {
    const now = writing()
    setWriting(now ? { ...now, spot } : { spot, note: null, replyTo: null })
    if (spot.board) select(spot.board)
    const on = board(spot.board)
    if (on && iii.env.windowClass !== 'wide') closeTo(on, spot.y ?? 0.5)
  }
  const change = (note: Note) => {
    if (note.state !== 'draft') return
    setWords(note.words)
    setWriting({ spot: { board: note.board, x: note.x, y: note.y }, note: note.id, replyTo: note.replyTo })
    if (note.board) select(note.board)
  }
  /** Answers what the agent asked, at the place of the note it asked about. */
  const reply = (note: Note) => {
    setWords('')
    setWriting({ spot: { board: note.board, x: note.x, y: note.y }, note: null, replyTo: note.id })
    if (note.board) select(note.board)
  }
  const cancel = () => {
    setWriting(null)
    setWords('')
  }
  /** Keeps the note; when that fails the words stay where they were written. */
  const save = async () => {
    const now = writing()
    const said = words().trim()
    if (!now || !said || busy()) return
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
    if (!done) return
    cancel()
    // Still pointing: the next one is a tap away.
    await reload()
  }
  const stopNoting = () => {
    aim(false)
    cancel()
  }
  const sendAll = async () => {
    if (busy() || !drafts().length) return
    setBusy(true)
    const sent = await send(id, agentName(drawing()?.head.agent ?? null))
    if (sent) {
      stopNoting()
      looksGood()
      await reload()
    }
    setBusy(false)
  }

  // ── The rest ──────────────────────────────────────────────────────────────

  function looksGood(): void {
    const said = news()
    if (!said) return
    setSeenHere(said.round)
    hold(false)
    seen(id, said.round)
  }
  /** The one after it, with the surface at its screen. */
  const showNote = (i: number) => {
    setAt(i)
    const of = notes()[i]?.board
    if (of && board(of)) goTo([of], 40)
  }
  const seePast = (n: number | null) => {
    stopNoting()
    setPlaying(null)
    setText('')
    setPast(n)
  }
  function play(of: string): void {
    if (!board(of)?.page) return
    aim(false)
    select(of)
    setPlaying(of)
  }
  const press = (of: string | null, x: number, y: number) => {
    if (playing() && playing() !== of) setPlaying(null)
    if (aiming() && stage() !== 'past') {
      if (of) write({ board: of, x: round3(x), y: round3(y) })
      return
    }
    if (writing() && of) return write({ board: of, x: round3(x), y: round3(y) })
    select(of)
  }
  const openPin = (pin: string) => {
    const i = notes().findIndex((n) => n.id === pin)
    if (stage() === 'done' && i >= 0) return void setAt(i)
    const draft = drafts().find((n) => n.id === pin)
    if (draft) change(draft)
  }
  const [copying, setCopying] = createSignal<'png' | 'html' | null>(null)
  const copyAs = async (as: 'png' | 'html') => {
    const of = picked()
    if (!of || copying()) return
    if (of.state !== 'ready') return toast(`${of.title} isn’t drawn yet`, 'info')
    setCopying(as)
    await copy(id, of, as)
    setCopying(null)
  }
  const link = (href: string) => {
    const to = board(playing())?.links.find((l) => l.href === href)?.board
    if (!to) return
    goTo([to])
    if (board(to)?.page) play(to)
    else select(to)
  }
  /** Without the words, all the screens are there again. */
  const findNext = () => {
    const found = [...(lit() ?? [])]
    if (!found.length) return
    const to = found[(found.indexOf(selected() ?? '') + 1) % found.length]
    select(to)
    goTo([to])
  }
  const openRound = (n: number, of?: string) => {
    void iii.nav.push('round', { id, round: n, ...(of ? { board: of } : {}) })
  }

  return {
    id,
    drawing,
    error,
    gone,
    reload,
    stage,
    boards,
    board,
    picked,
    selected,
    select,
    news,
    underWay,
    round,
    drafts,
    notes,
    current,
    at,
    showNote,
    last,
    next,
    roundOf,
    past,
    seePast,
    pastError: before.error,
    pastReady: () => before.value() !== null,
    retryPast: before.retry,
    held,
    hold,
    surface,
    labels,
    pins,
    cursor,
    live,
    view,
    setView,
    region,
    setRegion,
    all,
    goTo,
    aiming,
    aim,
    startNote,
    stopNoting,
    writing,
    write,
    words,
    setWords,
    change,
    reply,
    cancel,
    save,
    sendAll,
    busy,
    looksGood,
    playing,
    play,
    stopPlaying: () => setPlaying(null),
    press,
    openPin,
    link,
    copying,
    copyAs,
    text,
    setText,
    finding,
    findNext,
    openRound,
    openRounds: () => void iii.nav.push('rounds', { id }),
    openCanvas: () => open(id),
  }
}

const round3 = (n: number): number => Math.round(n * 1000) / 1000

/** A screen as the surface takes it. */
function onSurface(b: BoardView): Board {
  return {
    id: b.id,
    x: b.x,
    y: b.y,
    w: b.w,
    h: b.h,
    title: b.trouble ? `${b.title}, can’t be shown` : b.title,
    playable: b.live && b.page !== null && b.state === 'ready',
    state: b.state,
    files: b.files,
  }
}

/** The same screen before the round: its old picture, or only its outline when it wasn't there. */
const asBefore = (b: Board, was: Changed): Board =>
  was.before ? { ...b, files: was.before.files, playable: false } : { ...b, state: 'planned', playable: false }

function readKept(stored: unknown): { words: string; writing: Writing } | null {
  const o = obj(stored)
  const words = str(o?.words)
  if (!words) return null
  const spot = { board: str(o?.board), x: num(o?.x), y: num(o?.y) }
  return { words, writing: { spot, note: str(o?.note), replyTo: str(o?.replyTo) } }
}
