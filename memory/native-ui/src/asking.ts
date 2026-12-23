/**
 * A question tried on this device, and what the worker says a chat would be
 * told. While it is typed it is looked for by its words alone, on the engine:
 * the model that compares by meaning, which can be somebody else's, gets it
 * only when the person asks.
 */

import {
  batch,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
} from '@iii-dev/native-ui'
import { type Preview, readPreview } from './model/api'
import { embedder, FN, memories, memoriesOf, place, places, ready, settings, why } from './store'

const LAST = 'questions'
const MOST = 6
/** A question rests this long before it counts as one that was asked. */
const REST = 4000

const [questions, setQuestions] = createSignal<readonly string[]>([])
let read: Promise<void> | null = null
const restore = (): Promise<void> =>
  (read ??= iii.storage.get(LAST).then(
    (stored) =>
      Array.isArray(stored) &&
      void setQuestions((now) =>
        [...new Set([...now, ...stored.filter((q): q is string => typeof q === 'string')])].slice(0, MOST),
      ),
    () => undefined,
  ) as Promise<void>)

/** The last ones asked here, the newest first. */
export { questions }

export function asked(question: string): void {
  const q = question.trim()
  // One being typed is not a question yet.
  if (q.length < 3 || questions()[0] === q) return
  setQuestions((all) => [q, ...all.filter((x) => x !== q)].slice(0, MOST))
  void restore()
    .then(() => iii.storage.set(LAST, [...untrack(questions)]))
    .catch(() => undefined)
}

/** Where a new chat can start: with the person's bank alone, or in a repository. */
export const starts = () => places().filter((p) => p.kind !== 'agent')

/** The banks a new chat there reads, the largest last. */
export const readBy = (bank: string): string[] => (place(bank).kind === 'repository' ? [settings().main, bank] : [bank])

/** Most chats start in a repository: the one given, or the one it heard of last. */
function usual(from: string): string {
  const repositories = places().filter((p) => p.kind === 'repository')
  if (repositories.some((p) => p.bank === from)) return from
  let best = { bank: settings().main, last: 0 }
  for (const { bank } of repositories) {
    for (const { last } of memoriesOf(bank)) if (last > best.last) best = { bank, last }
  }
  return best.bank
}

export interface Asking {
  text: () => string
  setText: (text: string) => void
  /** What is asked: what is typed, or nothing yet where only the person sends it. */
  query: () => string
  /** Asks it by its meaning too. */
  mean: () => void
  /** Whether it was. */
  meant: () => boolean
  /** Asks the same once more. */
  again: () => void
  bank: () => string
  setBank: (bank: string) => void
  /** What a chat would be told; null: not known yet. */
  told: () => Preview | null
  error: () => string
  /** The answer on screen is of a question before this one. */
  waiting: () => boolean
}

/** `first`: what is asked until the person types. */
export function useAsking(from: string, first: () => string = () => ''): Asking {
  void restore()
  const [typed, setTyped] = createSignal<string | null>(null)
  const text = createMemo(() => typed() ?? first())
  const [meant, setMeant] = createSignal(false)
  // An older worker sends every question to the model.
  const words = () => settings().words
  const query = createMemo(() => (words() || meant() ? text().trim() : ''))
  const setText = (text: string) => {
    batch(() => {
      setMeant(false)
      setTyped(text)
    })
  }
  const [tries, setTries] = createSignal(0)
  const mean = () => {
    if (text().trim() && (embedder() || !words())) setMeant(true)
  }
  const [picked, setPicked] = createSignal('')
  const start = createMemo(() => usual(from))
  const bank = () => picked() || start()
  const [told, setTold] = createSignal<Preview | null>(null)
  const [error, setError] = createSignal('')
  const [waiting, setWaiting] = createSignal(false)
  let mine = 0
  createEffect(() => {
    if (!ready()) return
    const question = query()
    const at = bank()
    const how: JsonObject = words() ? { by_words: !meant() } : {}
    tries()
    // What it knows changed: so may what is told.
    memories()
    const turn = ++mine
    setWaiting(true)
    const ask = async () => {
      try {
        const answer = readPreview(await iii.call(FN.preview, { query: question, bank: at, explain: true, ...how }))
        if (turn !== mine) return
        setTold(answer)
        setError('')
      } catch (e) {
        if (turn !== mine) return
        // What was on screen answers another question.
        setTold(null)
        setError(why(e))
      } finally {
        if (turn === mine) setWaiting(false)
      }
    }
    // The first one at once, and the one the person asks; then as the typing stops.
    const timer = setTimeout(() => void ask(), untrack(told) && !meant() ? 300 : 0)
    const rest = setTimeout(() => asked(question), REST)
    onCleanup(() => {
      clearTimeout(timer)
      clearTimeout(rest)
    })
  })
  onCleanup(() => {
    mine++
  })
  const again = () => void setTries((n) => n + 1)
  return { text, setText, query, mean, meant, again, bank, setBank: setPicked, told, error, waiting }
}
