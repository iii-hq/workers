/** One canvas, read when a page shows it and again each time the worker says it changed. */

import {
  type Accessor,
  batch,
  createEffect,
  createMemo,
  createSignal,
  iii,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { type Drawing, type Note, type RoundView, readDrawing, readRoundView } from './model/api'
import { askedNow, askingRound, questionsOf, versionOf } from './model/asked'
import { why } from './model/words'
import { FN, followed, keepClock, OnScreen, onCanvas, read, readTimed, TOGETHER } from './store'

export interface OpenCanvas {
  /** The last answer; null until there is one. */
  drawing: Accessor<Drawing | null>
  /** Why the last read failed. What was there stays. */
  error: Accessor<string>
  /** Somebody deleted it. */
  gone: Accessor<boolean>
  /** False when it couldn't be read, or isn't there any more. */
  reload: () => Promise<boolean>
}

export function useDrawing(id: string): OpenCanvas {
  const shown = useContext(OnScreen)
  const [drawing, setDrawing] = createSignal<Drawing | null>(null)
  const [error, setError] = createSignal('')
  const [gone, setGone] = createSignal(false)
  let generation = 0
  let over = false
  /** What `followed` was when it was read: a change since then makes it 0. */
  let readAt = 0
  let soon: ReturnType<typeof setTimeout> | undefined
  let newest: Promise<boolean> = Promise.resolve(false)

  /** Who asks while a newer reading is on its way hears how that one went. */
  function reload(): Promise<boolean> {
    newest = readIt(++generation)
    return newest
  }
  async function readIt(mine: number): Promise<boolean> {
    readAt = untrack(followed)
    try {
      const answer = readDrawing(await readTimed(FN.get, { canvas_id: id }))
      if (mine !== generation) return over ? false : newest
      batch(() => {
        keepClock(answer.clock)
        setDrawing(answer)
        setError('')
      })
      return true
    } catch (e) {
      if (mine !== generation) return over ? false : newest
      if ((e as { code?: unknown }).code === 'not_found') setGone(true)
      else setError(why(e))
      return false
    }
  }

  createEffect(() => {
    if (shown() && iii.env.visible && followed() !== readAt) void untrack(reload)
  })
  onCanvas(id, () => {
    readAt = 0
    soon ??= setTimeout(() => {
      soon = undefined
      if (untrack(shown) && readAt === 0) void reload()
    }, TOGETHER)
  })
  onCleanup(() => {
    over = true
    generation++
    clearTimeout(soon)
  })
  return { drawing, error, gone, reload }
}

export interface Read<T> {
  value: Accessor<T | null>
  error: Accessor<string>
  retry: () => void
}

/** What `ask` answers for the round that `of` says; what it says of another round is gone at once. */
function useOfRound<T>(of: Accessor<number | null>, ask: (round: number) => Promise<T>): Read<T> {
  const [held, setHeld] = createSignal<{ round: number; value: T } | null>(null)
  const [error, setError] = createSignal('')
  const [again, setAgain] = createSignal(0)
  let generation = 0
  createEffect(() => {
    const round = of()
    again()
    const mine = ++generation
    setError('')
    if (round === null) return void setHeld(null)
    ask(round).then(
      (value) => {
        if (mine === generation) setHeld({ round, value })
      },
      (e) => {
        if (mine === generation) setError(why(e))
      },
    )
  })
  onCleanup(() => generation++)
  return {
    value: () => {
      const now = held()
      return now && now.round === of() ? now.value : null
    },
    error,
    retry: () => setAgain((n) => n + 1),
  }
}

/** The canvas as it was after a round. */
export const usePast = (id: string, round: Accessor<number | null>): Read<Drawing> =>
  useOfRound(round, (n) => read(FN.get, { canvas_id: id, round: n }).then(readDrawing))

/** A round's notes with their answers, and its screens before and after. `version` changes when it must be read again. */
export function useRound(id: string, round: Accessor<number | null>, version: Accessor<unknown> = () => 0) {
  return useOfRound<RoundView>(
    () => {
      version()
      return round()
    },
    (n) => read(FN.round, { canvas_id: id, round: n }).then(readRoundView),
  )
}

/** What is asked where one writes the answer. Once nobody asks it any more, what is written there is a note. */
export function useAsked(
  book: { writing: () => Parameters<typeof askedNow>[0]; unask: () => void },
  drawing: Accessor<Drawing | null>,
  read: () => readonly Note[] | undefined,
): Accessor<string | null> {
  const asked = createMemo(() => askedNow(book.writing(), drawing(), read()))
  createEffect(() => {
    if (asked() === undefined) untrack(book.unask)
  })
  return () => asked() ?? null
}

/** What the agent asked in the last round: what nobody answered, and what is asked where one writes in `book`. */
export function useQuestions(
  id: string,
  drawing: Accessor<Drawing | null>,
  book: Parameters<typeof useAsked>[0],
): [questions: Accessor<readonly Note[]>, asked: Accessor<string | null>] {
  const drafts = () => drawing()?.drafts ?? []
  const of = createMemo(() => askingRound(drawing()))
  const version = createMemo(() => versionOf(drawing()))
  const round = useRound(id, of, version)
  const notes = () => round.value()?.notes ?? []
  return [() => questionsOf(notes(), drafts()), useAsked(book, drawing, notes)]
}

/** What `ask` answers, read when the page is shown and again when it comes back. What was there stays when it fails. */
export function useAnswer<T>(ask: () => Promise<T>): Read<T> {
  const shown = useContext(OnScreen)
  const [value, setValue] = createSignal<T | null>(null)
  const [error, setError] = createSignal('')
  const [again, setAgain] = createSignal(0)
  let generation = 0
  createEffect(() => {
    again()
    if (!followed() || !shown() || !iii.env.visible) return
    const mine = ++generation
    ask().then(
      (answer) => {
        if (mine !== generation) return
        setValue(() => answer)
        setError('')
      },
      (e) => {
        if (mine === generation) setError(why(e))
      },
    )
  })
  onCleanup(() => generation++)
  return { value, error, retry: () => setAgain((n) => n + 1) }
}
