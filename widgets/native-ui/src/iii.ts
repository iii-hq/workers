/**
 * `iii` for a widget that an agent wrote: calls and observers of any function
 * the agent listed, both through the `widgets` worker. The script says the
 * function and what it is given. Which widget asks, and whether a finger asked
 * for it, is the host's word (../../README.md, the wire contract).
 */
import {
  type CallOptions,
  type Env,
  IiiError,
  type JsonObject,
  type JsonValue,
  type ObserveSource,
  iii as sdk,
  type Unsubscribe,
} from '@iii-dev/native-ui'
import { createEffect, createResource, onCleanup } from 'solid-js'

/** All that a widget reaches. */
export const CALL = 'widget::call'
export const FEED = 'widget::feed'

export interface Iii {
  /**
   * Calls a function that is in the widget's `calls`. By itself, a widget only
   * reads: a function that changes something runs within 5 s of a touch, and
   * the app may ask the person first. Fails with an `IiiError`, whose `code`
   * says why: `not_listed`, `needs_a_tap`, `said_no`, `not_allowed`,
   * `too_often`, or the function's own.
   */
  call<T = JsonValue>(fn: string, payload?: JsonValue, opts?: CallOptions): Promise<T>
  /**
   * Observes a function that is in the widget's `observes`; `handler` gets what
   * each of its calls gave back. Observe before reading: `ready` resolves when
   * the observer is active.
   */
  on<P = JsonValue>(
    fn: string,
    source: ObserveSource,
    handler: (event: P) => void,
  ): Unsubscribe & { ready: Promise<void> }
  /** The app around the widget: theme, time zone, width. Reactive in JSX. */
  readonly env: Readonly<Env>
  readonly ui: {
    /** A short notice at the bottom of the app. */
    toast(text: string, kind?: 'info' | 'success' | 'error'): void
  }
}

interface Answer {
  outcome?: unknown
  value?: unknown
  code?: unknown
  message?: unknown
}

/** What the broker answered, as the function's own answer or its error. */
function opened<T>(given: JsonValue): T {
  const answer = (given ?? {}) as Answer
  if (answer.outcome === 'done') return (answer.value ?? null) as T
  const message = typeof answer.message === 'string' ? answer.message : 'The call did not run.'
  throw new IiiError(typeof answer.code === 'string' ? answer.code : 'failed', message)
}

export const iii: Iii = {
  call<T = JsonValue>(fn: string, payload?: JsonValue, opts?: CallOptions): Promise<T> {
    return sdk.call<JsonValue>(CALL, { fn, payload: payload ?? {} }, opts).then((answer) => opened<T>(answer))
  },
  on<P = JsonValue>(fn: string, source: ObserveSource, handler: (event: P) => void) {
    const args: JsonObject = { fn }
    if (source?.args) args.args = source.args
    if (source?.filters) args.filters = source.filters
    return sdk.on<{ event?: JsonValue }>(FEED, { args }, (fed) => handler((fed?.event ?? null) as P))
  },
  env: sdk.env,
  ui: {
    toast(text, kind) {
      sdk.ui.toast(String(text), kind)
    },
  },
}

/** What a call gave back so far. Read it as a function: `orders()`. */
export interface Reading<T> {
  /** `undefined` until it is here, and when it failed. */
  (): T | undefined
  readonly loading: boolean
  /** Why it failed. Reading a failed one doesn't throw. */
  readonly error: IiiError | undefined
}

/**
 * Calls `fn` as a Solid resource, again whenever `payload` changes; `payload`
 * returning undefined (or `enabled` false) means "do not call now". For what
 * only reads: it runs without a touch.
 */
export function useCall<T>(
  fn: string,
  payload?: () => JsonValue | undefined,
  opts?: CallOptions & { enabled?: () => boolean },
): [Reading<T>, { refetch(): void; mutate(value: T): void }] {
  const source = () => {
    if (opts?.enabled && !opts.enabled()) return undefined
    const given = payload ? payload() : {}
    return given === undefined ? undefined : { given }
  }
  const [resource, { refetch, mutate }] = createResource(source, ({ given }) => iii.call<T>(fn, given, opts))
  // A resource throws what it failed with when it is read, which would end the
  // whole widget over one call.
  const reading = () => (resource.error ? undefined : (resource() as T | undefined))
  Object.defineProperties(reading, {
    loading: { get: () => resource.loading },
    error: { get: () => resource.error },
  })
  return [
    reading as Reading<T>,
    {
      refetch: () => {
        refetch()
      },
      mutate: (value: T) => {
        mutate(() => value)
      },
    },
  ]
}

/** Observes `fn` while the component lives; `source` returning null stops it. */
export function useObserve<P = JsonValue>(
  fn: string,
  source: () => ObserveSource | null,
  handler: (event: P) => void,
  opts?: { enabled?: () => boolean },
): void {
  createEffect(() => {
    if (opts?.enabled && !opts.enabled()) return
    const given = source()
    if (given === null) return
    onCleanup(iii.on<P>(fn, given, (event) => handler(event)))
  })
}

/** The app around the widget, reactive in JSX. */
export function useEnv(): Readonly<Env> {
  return iii.env
}
