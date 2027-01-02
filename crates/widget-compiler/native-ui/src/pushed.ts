/**
 * What the agent, or a script that it started, pushes to this widget
 * (`cockpit::widgets::push`). The `cockpit` worker answers for it by itself, in
 * the conversations of every harness: it is in no list of the widget's, and
 * asks for no touch.
 */
import type { JsonValue } from '@iii-dev/native-ui'
import { batch, createRoot, createSignal } from 'solid-js'
import { type CallError, iii, whenBack } from './iii'

/** A read and an observer, by the two functions that a widget has. */
const DATA = 'widget::data'
/** A widget that read too much by now reads this one a little later, in ms. */
const LATER = 2_000

/** What was pushed last. Read it as a function: `run()`. */
export interface Pushed<T> {
  /** The `data`. `undefined` until some was pushed: draw then what there is to say before. */
  (): T | undefined
  /** What became of the work, if it was said. */
  readonly state: 'running' | 'done' | 'failed' | undefined
  /** How far it is, if it was said. */
  readonly progress: { done: number; all: number } | undefined
  /** When the last push was, in ms. */
  readonly at: number | undefined
}

/** As the broker says it. */
interface Said {
  at_ms: number
  data?: JsonValue
  state?: 'running' | 'done' | 'failed'
  progress?: { done: number; all: number }
}

/** `after`, with the parts of `before` in it that are still the same: a list draws only the rows that changed. */
function same<T>(before: unknown, after: T): T {
  if (before === after) return after
  if (typeof before !== 'object' || typeof after !== 'object' || !before || !after) return after
  if (Array.isArray(before) !== Array.isArray(after)) return after
  const [had, has] = [before as Record<string, unknown>, after as Record<string, unknown>]
  const names = Object.keys(has)
  let all = names.length === Object.keys(had).length
  for (const name of names) {
    has[name] = same(had[name], has[name])
    all &&= name in had && has[name] === had[name]
  }
  return all ? (before as T) : after
}

function begin(): Pushed<JsonValue> {
  const [data, setData] = createSignal<JsonValue | undefined>()
  const [progress, setProgress] = createSignal<Said['progress']>()
  const [state, setState] = createSignal<Said['state']>()
  const [at, setAt] = createSignal<number>()
  const take = (said: Said) =>
    batch(() => {
      setData((before) => same(before, said.data))
      setProgress((before) => same(before, said.progress))
      setState(said.state)
      setAt(said.at_ms)
    })
  // By the order here: the clock of the engine's machine may be set back. What was asked before
  // the last that was taken is older than that.
  let asked = 0
  let taken = 0
  const read = (): Promise<void> => {
    const mine = ++asked
    return iii.call<Said | null>(DATA).then(
      (said) => {
        if (!said || mine < taken) return
        taken = mine
        take(said)
      },
      (error: CallError) => {
        if (error.code === 'too_often') setTimeout(read, LATER)
      },
    )
  }
  read()
  // What was pushed before it was observed came as no event, and it may have been the last.
  const observing = iii.on<Said>(DATA, {}, (said) => {
    taken = ++asked
    take(said)
  })
  observing.ready.then(read, () => {})
  whenBack(read)
  return Object.defineProperties(data, {
    state: { get: state },
    progress: { get: progress },
    at: { get: at },
  }) as Pushed<JsonValue>
}

/** One for the whole script, for as long as it runs. */
let pushed: Pushed<JsonValue> | undefined

/**
 * What `cockpit::widgets::push` gave this widget: `data` by calling it, and
 * `state`, `progress` and `at` beside it. Reactive, and the last of all that
 * was pushed. It starts with what was pushed before the widget was opened.
 */
export function useData<T = JsonValue>(): Pushed<T> {
  pushed ??= createRoot(begin)
  return pushed as Pushed<T>
}
