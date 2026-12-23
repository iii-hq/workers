/** What the worker answers, read with care: a field it does not have is null, never a guess. */

import type { JsonObject, JsonValue } from '@iii-dev/native-ui'
import { type Clock, UTC } from './time'

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
/** What `queue::redrive-messages` and `queue::discard-messages` did with the ids they got. */
export interface Moved {
  moved: string[]
  /** Not there any more. */
  gone: string[]
  notYet: NotYet | null
}

/** A search by id whose time was over before it had looked at all of them: these may still be there. */
export interface NotYet {
  ids: string[]
  lookedAt: number
  /** About how many there are. */
  of: number
}

const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const str = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])

/** A named queue's rules, as `queue::define` takes them. */
export interface Rules {
  /** Deliveries in all: the worker counts the ones after the first. */
  tries: number
  /** Before the second try; it doubles at each one after. */
  waitMs: number
  atATime: number
  /** The field whose messages keep their order, or null: any order. */
  inOrderBy: string | null
  /** How long one try may take. */
  timeoutMs: number
  /** The whole config: `queue::define` puts what is left out back to its default. */
  all: JsonObject
}

/** What came in, was done and gave up in each stretch, oldest first. */
export interface Recent {
  /** Where the last stretch ends, epoch ms. */
  until: number
  every: number
  arrived: number[]
  done: number[]
  gaveUp: number[]
  /** How many were there when the first one began, waiting or running; null: nothing tells. */
  thereBefore: number | null
}

/** What a topic holds for listeners that are gone. */
export interface Left {
  waiting: number
  dead: number
}

export interface Queue {
  name: string
  /** What waits for someone who listens: `left` is not in it, as nothing takes that. */
  waiting: number | null
  /** The functions some of these wait for: no worker runs them now. */
  nobodyRuns: readonly string[]
  /** Since when the first of them is missing; null: none is, or an older worker, which doesn’t say. */
  nobodyRunsSince: number | null
  running: number | null
  /** When the oldest of these began; null: none runs, or nothing tells. */
  runningSince: number | null
  /** All that gave up, also what is left. */
  dead: number | null
  /** When that was counted, where it can't be told now; null: just now. */
  deadAt: number | null
  /** Totals that only grow. */
  delivered: number | null
  failed: number | null
  rules: Rules | null
  recent: Recent | null
  /** Nobody listens to it now (or the named queue is not set up): it is here for what it still holds. */
  unheard: boolean
  /** With someone who listens, what others left; null when there is none. */
  left: Left | null
  /** The worker that keeps the steps of its own work in it (`harness`), or `the engine`; null: somebody made it. */
  keeper: string | null
  /** It has a keeper, and nothing in it asks for a person: the worker says so. */
  apart: boolean
}

/** What the transport can tell and do. */
export interface Can {
  dead: boolean
  totals: boolean
  waiting: boolean
  replace: boolean
}

export interface Overview {
  adapter: string
  can: Can
  clock: Clock
  queues: Queue[]
}

function readClock(raw: unknown): Clock {
  if (!isObject(raw)) return UTC
  const offsets = list(raw.offsets).flatMap((o) => {
    const [from, seconds] = isObject(o) ? [num(o.from), num(o.seconds)] : [null, null]
    return from !== null && seconds !== null ? [{ from, seconds }] : []
  })
  return offsets.length ? { timezone: str(raw.timezone) ?? 'UTC', now: num(raw.now) ?? 0, offsets } : UTC
}

export function readRules(raw: unknown): Rules | null {
  if (!isObject(raw)) return null
  return {
    tries: (num(raw.max_retries) ?? 3) + 1,
    waitMs: num(raw.backoff_ms) ?? 1000,
    atATime: num(raw.concurrency) ?? 10,
    inOrderBy: raw.type === 'fifo' ? str(raw.message_group_field) : null,
    timeoutMs: num(raw.timeout_ms) ?? 1_800_000,
    all: raw as JsonObject,
  }
}

function readRecent(raw: unknown): Recent | null {
  if (!isObject(raw)) return null
  const counts = (v: unknown) => list(v).map((n) => num(n) ?? 0)
  const [until, every, done] = [num(raw.until), num(raw.every_ms), counts(raw.done)]
  if (until === null || !every || !done.length) return null
  const thereBefore = num(raw.there_before)
  return { until, every, done, arrived: counts(raw.arrived), gaveUp: counts(raw.gave_up), thereBefore }
}

export function readOverview(raw: unknown): Overview {
  const answer = isObject(raw) ? raw : {}
  const can = isObject(answer.can) ? answer.can : {}
  return {
    adapter: str(answer.adapter) ?? 'builtin',
    can: {
      dead: can.dead === true,
      totals: can.totals === true,
      waiting: can.waiting === true,
      replace: can.replace === true,
    },
    clock: readClock(answer.clock),
    queues: list(answer.queues).flatMap((q): Queue[] => {
      const name = isObject(q) && str(q.name)
      // The engine's own topics are there only when they hold something.
      if (!name || (q.internal === true && !num(q.depth) && !num(q.dlq_depth))) return []
      const unheard = q.no_listener === true
      const behind = isObject(q.left_behind) && !unheard ? q.left_behind : null
      const left = { waiting: num(behind?.depth) ?? 0, dead: num(behind?.dlq_depth) ?? 0 }
      const depth = num(q.depth)
      return [
        {
          name,
          waiting: depth === null ? null : Math.max(0, depth - left.waiting),
          nobodyRuns: list(q.nobody_runs).flatMap((id) => str(id) ?? []),
          nobodyRunsSince: num(q.nobody_runs_since),
          running: num(q.running),
          runningSince: num(q.running_since),
          dead: num(q.dlq_depth),
          deadAt: num(q.dlq_counted_at),
          delivered: num(q.delivered),
          failed: num(q.failed),
          rules: readRules(q.config),
          recent: readRecent(q.recent),
          unheard,
          left: left.waiting || left.dead ? left : null,
          keeper: q.internal === true ? 'the engine' : str(q.internal_to),
          apart: q.apart === true,
        },
      ]
    }),
  }
}

/** A delivery that failed. */
export interface Try {
  at: number
  tookMs: number
  error: string
}

/** Something of a message that is here only from its start: the worker keeps what is long to itself. */
export interface Cut {
  /** Where, from the data. */
  path: readonly (string | number)[]
  /** So many are here, the first ones, of so many: items, fields or characters. */
  kept: number
  of: number
}

/** A message that gave up. */
export interface Letter {
  id: string
  /** What the function gets. */
  data: JsonValue
  /** What of it is only the start; empty when all of it is here. */
  cut: readonly Cut[]
  /** The function a named queue's message calls. */
  calls: string | null
  traceId: string | null
  /** The wait before its second try, which doubles at each one after; null when the message does not say. */
  waitMs: number | null
  attempts: number
  sentAt: number | null
  /** Null when the worker did not keep it. */
  failedAt: number | null
  /** Empty when the worker did not keep them. */
  tries: Try[]
  /** Why the last one failed; null when it was not kept. */
  error: string | null
  /** How long it is, as the worker counts it: all of it, also what was cut. */
  bytes: number
}

/** What the worker writes in place of an error it did not keep. */
const NO_ERROR = /^(function call failed|Function .* exhausted retries)$/

/** Epoch ms of a moment that some transports give in seconds, and 0 when they have none. */
const moment = (v: unknown): number | null => {
  const at = num(v)
  if (!at || at < 0) return null
  return at < 1e11 ? at * 1000 : at
}

/** The trace of a W3C traceparent (`00-<trace>-<span>-01`). */
const traceOf = (parent: unknown): string | null => {
  const trace = str(parent)?.split('-')[1]
  return trace && trace.length === 32 ? trace : null
}

/** Which queue messages are from: a named one's are in an envelope, a topic's are what was sent, whatever it looks like. */
export type From = Pick<Queue, 'rules' | 'unheard'> | undefined

const ALWAYS = ['function_id', 'data', 'message_id', 'max_retries', 'backoff_ms']
const MAYBE = ['traceparent', 'baggage', 'namespace', 'priority']

/** The envelope of a named queue's message: the function, the trace and the data. */
function envelopeOf(payload: unknown, from: From): Record<string, unknown> | null {
  if (!isObject(payload) || !ALWAYS.every((name) => name in payload) || !str(payload.function_id)) return null
  if (from?.rules) return payload
  // Nobody says what this one was: only what can't be anything else.
  const only = Object.keys(payload).every((name) => ALWAYS.includes(name) || MAYBE.includes(name))
  return from?.unheard && only ? payload : null
}

const WHOLE: readonly Cut[] = []

/** What was cut in a payload, from the data on: an envelope's are the ones in its `data`. */
function readCuts(raw: unknown, enveloped: boolean): readonly Cut[] {
  const cuts = list(raw).flatMap((c): Cut[] => {
    const [path, kept, of] = isObject(c) ? [list(c.path) as Cut['path'], num(c.kept), num(c.of)] : [[], null, null]
    if (kept === null || of === null || (enveloped && path[0] !== 'data')) return []
    return [{ path: enveloped ? path.slice(1) : path, kept, of }]
  })
  return cuts.length ? cuts : WHOLE
}

export function readLetters(raw: unknown, from: From): Letter[] {
  return list(raw).flatMap((m): Letter[] => {
    const id = isObject(m) && str(m.id)
    if (!id) return []
    const inside = envelopeOf(m.payload, from)
    // Read without what it holds: the worker says which function it calls.
    const called = m.payload === undefined && (from?.rules || from?.unheard) ? str(m.function_id) : null
    const tries = list(m.tries).flatMap((t) => {
      const at = isObject(t) ? num(t.at) : null
      return isObject(t) && at !== null ? [{ at, tookMs: num(t.took_ms) ?? 0, error: str(t.error) ?? '' }] : []
    })
    const sentAt = moment(m.sent_at)
    const failedAt = moment(m.failed_at)
    const error = str(m.error)
    return [
      {
        id,
        data: (inside ? inside.data : (m.payload ?? null)) as JsonValue,
        cut: readCuts(m.cut, !!inside),
        calls: inside ? str(inside.function_id) : called,
        traceId: inside ? traceOf(inside.traceparent) : null,
        waitMs: inside ? num(inside.backoff_ms) : null,
        attempts: num(m.retries) ?? tries.length,
        sentAt,
        // Without its tries the worker says when it was sent instead.
        failedAt: tries.length || failedAt !== sentAt ? failedAt : null,
        tries,
        error: tries.length ? tries[tries.length - 1].error : error && !NO_ERROR.test(error) ? error : null,
        bytes: num(m.size_bytes) ?? 0,
      },
    ]
  })
}

/** One that waits. */
export interface Waiter {
  id: string
  sentAt: number
  /** The deliveries that failed so far. */
  tries: number
  nextAt: number
  data: JsonValue | undefined
  cut: readonly Cut[]
}

export interface Line {
  /** The ids of the ones that run now. */
  running: string[]
  waiting: number
  retrying: number
  messages: Waiter[]
}

export function readLine(raw: unknown, from: From): Line {
  const answer = isObject(raw) ? raw : {}
  return {
    running: list(answer.running).filter((id): id is string => typeof id === 'string'),
    waiting: num(answer.waiting) ?? 0,
    retrying: num(answer.retrying) ?? 0,
    messages: list(answer.messages).flatMap((m): Waiter[] => {
      const id = isObject(m) && str(m.id)
      if (!id) return []
      const inside = envelopeOf(m.payload, from)
      return [
        {
          id,
          sentAt: num(m.sent_at) ?? 0,
          tries: num(m.tries) ?? 0,
          nextAt: num(m.next_at) ?? 0,
          data: (inside ? inside.data : m.payload) as JsonValue | undefined,
          cut: readCuts(m.cut, !!inside),
        },
      ]
    }),
  }
}

const ids = (v: unknown): string[] => list(v).filter((id): id is string => typeof id === 'string')

function readNotYet(raw: unknown): NotYet | null {
  if (!isObject(raw)) return null
  return { ids: ids(raw.message_ids), lookedAt: num(raw.looked_at) ?? 0, of: num(raw.of) ?? 0 }
}

export function readMoved(raw: unknown): Moved {
  const answer = isObject(raw) ? raw : {}
  return {
    moved: ids(answer.redriven ?? answer.discarded),
    gone: ids(answer.gone),
    notYet: readNotYet(answer.not_found_yet),
  }
}

/** The ones `queue::find` found. */
export function readFound(raw: unknown, from: From): { letters: Letter[]; notYet: NotYet | null } {
  const answer = isObject(raw) ? raw : {}
  return { letters: readLetters(answer.messages, from), notYet: readNotYet(answer.not_found_yet) }
}
