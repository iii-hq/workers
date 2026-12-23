/** One canvas, read when a page shows it and again each time the worker says it changed. */

import {
  type Accessor,
  batch,
  createEffect,
  createSignal,
  iii,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { type Drawing, type RoundView, readDrawing, readRoundView } from './model/api'
import { why } from './model/words'
import { FN, followed, keepClock, OnScreen, onCanvas, read, readTimed, TOGETHER } from './store'

export interface OpenCanvas {
  /** The last answer; null until there is one. */
  drawing: Accessor<Drawing | null>
  /** Why the last read failed. What was there stays. */
  error: Accessor<string>
  /** Somebody deleted it. */
  gone: Accessor<boolean>
  reload: () => Promise<void>
}

export function useDrawing(id: string): OpenCanvas {
  const shown = useContext(OnScreen)
  const [drawing, setDrawing] = createSignal<Drawing | null>(null)
  const [error, setError] = createSignal('')
  const [gone, setGone] = createSignal(false)
  let generation = 0
  /** What `followed` was when it was read: a change since then makes it 0. */
  let readAt = 0
  let soon: ReturnType<typeof setTimeout> | undefined

  async function reload(): Promise<void> {
    const mine = ++generation
    readAt = untrack(followed)
    try {
      const answer = readDrawing(await readTimed(FN.get, { canvas_id: id }))
      if (mine !== generation) return
      batch(() => {
        keepClock(answer.clock)
        setDrawing(answer)
        setError('')
      })
    } catch (e) {
      if (mine !== generation) return
      if ((e as { code?: unknown }).code === 'not_found') setGone(true)
      else setError(why(e))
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

/** What `ask` answers, read when the page is shown and again when it comes back. What was there stays when it fails. */
export function useAnswer<T>(ask: () => Promise<T>): Read<T> {
  const shown = useContext(OnScreen)
  const [value, setValue] = createSignal<T | null>(null)
  const [error, setError] = createSignal('')
  const [again, setAgain] = createSignal(0)
  let generation = 0
  createEffect(() => {
    again()
    followed()
    if (!shown() || !iii.env.visible) return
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
