/** What the worker answers, read with care: a field it does not have is null, never a guess. */

import type { JsonObject, JsonValue } from '@iii-dev/native-ui'
import { type Clock, UTC } from './time'

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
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
}

export interface Queue {
  name: string
  waiting: number | null
  running: number | null
  dead: number | null
  /** Totals that only grow. */
  delivered: number | null
  failed: number | null
  rules: Rules | null
  recent: Recent | null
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
  return { until, every, done, arrived: counts(raw.arrived), gaveUp: counts(raw.gave_up) }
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
      // The engine's own topics: seen only when something in them needs a person.
      if (!name || (q.internal === true && !num(q.depth) && !num(q.dlq_depth))) return []
      return [
        {
          name,
          waiting: num(q.depth),
          running: num(q.running),
          dead: num(q.dlq_depth),
          delivered: num(q.delivered),
          failed: num(q.failed),
          rules: readRules(q.config),
          recent: readRecent(q.recent),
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

/** A message that gave up. */
export interface Letter {
  id: string
  /** What the function gets. */
  data: JsonValue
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

export function readLetters(raw: unknown): Letter[] {
  return list(raw).flatMap((m): Letter[] => {
    const id = isObject(m) && str(m.id)
    if (!id) return []
    // A named queue's message is in its envelope: the function, the trace and the data.
    const inside = isObject(m.payload) ? m.payload : null
    const wrapped = !!inside && 'data' in inside && !!str(inside.function_id) && !!str(inside.message_id)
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
        data: (wrapped ? inside.data : (m.payload ?? null)) as JsonValue,
        calls: wrapped ? str(inside.function_id) : null,
        traceId: wrapped ? traceOf(inside.traceparent) : null,
        waitMs: wrapped ? num(inside.backoff_ms) : null,
        attempts: num(m.retries) ?? tries.length,
        sentAt,
        // Without its tries the worker says when it was sent instead.
        failedAt: tries.length || failedAt !== sentAt ? failedAt : null,
        tries,
        error: tries.length ? tries[tries.length - 1].error : error && !NO_ERROR.test(error) ? error : null,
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
}

export interface Line {
  /** The ids of the ones that run now. */
  running: string[]
  waiting: number
  retrying: number
  messages: Waiter[]
}

export function readLine(raw: unknown): Line {
  const answer = isObject(raw) ? raw : {}
  return {
    running: list(answer.running).filter((id): id is string => typeof id === 'string'),
    waiting: num(answer.waiting) ?? 0,
    retrying: num(answer.retrying) ?? 0,
    messages: list(answer.messages).flatMap((m): Waiter[] => {
      const id = isObject(m) && str(m.id)
      if (!id) return []
      const payload = m.payload as JsonValue | undefined
      const data = isObject(payload) && 'data' in payload && str(payload.function_id) ? payload.data : payload
      return [
        {
          id,
          sentAt: num(m.sent_at) ?? 0,
          tries: num(m.tries) ?? 0,
          nextAt: num(m.next_at) ?? 0,
          data: data as JsonValue | undefined,
        },
      ]
    }),
  }
}
