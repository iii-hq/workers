/** The questions about a log, and what a person keeps of it: the sentences they don't want to hear. */

import { type Accessor, createEffect, createMemo, createSignal, iii, type JsonObject } from '@iii-dev/native-ui'
import { ALONE, type Ask, again, noteShut, shut } from '../store'
import { type Env, iso, list, obj } from './api'
import { readSaidLines, readSaidLog, readSome, type SaidLines, type SaidLog, type Sentence } from './logs'
import { breath } from './turn'
import { HOUR, MINUTE, Refusal } from './words'

export const LOG = {
  said: 'iii-cloud::logs::said',
  lines: 'iii-cloud::logs::lines',
  follow: 'iii-cloud::logs::follow',
  unfollow: 'iii-cloud::logs::unfollow',
  onLog: 'iii-cloud::on-log',
} as const

/** The time a page tells: up to now, or between two moments. */
export type Window = { hours: number } | { from: number; to: number }
export const isLive = (w: Window): w is { hours: number } => 'hours' in w
export const between = (w: Window, now: number): { from: number; to: number } =>
  isLive(w) ? { from: now - w.hours * HOUR, to: now } : w
const keyOf = (w: Window): string => (isLive(w) ? `${w.hours}h` : `${w.from}-${w.to}`)

/** What narrows a reading where not all of it fits. */
export interface Narrow {
  search?: string
  worker?: string | null
  problems?: boolean
  /** What is new is told against this one, and not the one that serves. */
  version?: string | null
  /** The questions a person asked in this log: each is theirs the first time, and its page's from then on. Without it no person asked. */
  asked?: Set<string>
}

const sure = <T>(value: T | null): T => {
  if (value === null) throw new Refusal('UNREADABLE', 'the iii-cloud worker answered something this version can’t read')
  return value
}

/** The worker reads two logs at a time: one that is told to wait asks once more by itself. */
const BUSY = 2500
async function asking(fn: string, payload: JsonObject): Promise<unknown> {
  const ask = () => iii.call(fn, payload, { timeoutMs: 25_000 })
  try {
    return await ask()
  } catch (e) {
    if (!/LOGS_BUSY/.test(`${(e as { code?: unknown } | null)?.code} ${e}`)) throw e
    await new Promise((go) => setTimeout(go, BUSY))
    return ask()
  }
}

/** Four hundred sentences in one go would hold the screen: so many, then the host has its turn. */
const AT_ONCE = 80

/** When the answer was asked for: its window ends there. */
export interface Told extends SaidLog {
  from: number
  to: number
}
export const saidAsk = (e: Pick<Env, 'id'>, w: Window, by: Narrow = {}): Ask<Told> => {
  // What a page read by itself is no answer to a person's press: that one opens what this left shut.
  const key = `said ${e.id} ${by.asked ? '' : 'alone '}${keyOf(w)} ${by.problems ? 'warn' : ''} ${by.worker ?? ''} ${by.version ?? ''} ${by.search ?? ''}`
  return {
    key,
    // It reads up to 40,000 lines: twice in five minutes is enough, and pulling the page down asks at once.
    every: isLive(w) ? 2.5 * MINUTE : 10 * MINUTE,
    run: async () => {
      const { from, to } = between(w, Date.now())
      const payload: JsonObject = { environment_id: e.id, from: iso(from), to: iso(to) }
      if (by.search) payload.search = by.search
      if (by.worker) payload.worker = by.worker
      if (by.problems) payload.level = 'warn'
      if (by.version) payload.deployment_id = by.version
      const left = shut.has(e.id)
      const own = !!by.asked && (left || !by.asked.has(key))
      by.asked?.add(key)
      // Whatever becomes of it: what fails is asked for again by the page.
      if (own) shut.delete(e.id)
      else Object.assign(payload, ALONE)
      const raw = await asking(LOG.said, payload)
      const groups = list(obj(raw)?.groups)
      const seen = new Set<string>()
      const sentences: Sentence[] = []
      for (let i = 0; i < groups.length; i += AT_ONCE) {
        if (i) await breath()
        sentences.push(...readSome(groups.slice(i, i + AT_ONCE), seen))
      }
      const log = sure(readSaidLog(raw, sentences))
      if (!own) noteShut(e.id, log.unhidden)
      // It is open now: what the pages read by themselves is read again, and has it hidden.
      else if (left) again((k) => k.startsWith(`said ${e.id} alone `) || k.startsWith(`log ${e.id} `))
      return { ...log, from, to }
    },
  }
}

/** The lines of a sentence, a hundred at a time, newest first. */
export async function linesOf(
  e: Pick<Env, 'id'>,
  sentence: { id: string; worker: string | null; level: string },
  span: { from: number; to: number },
  search: string,
  cursor: string | null,
): Promise<SaidLines> {
  const payload: JsonObject = {
    environment_id: e.id,
    group: sentence.id,
    from: iso(span.from),
    to: iso(span.to),
    level: sentence.level,
  }
  if (sentence.worker) payload.worker = sentence.worker
  if (search) payload.search = search
  if (cursor) payload.cursor = cursor
  return sure(readSaidLines(await asking(LOG.lines, payload)))
}

// ── What a person doesn't want to hear ──────────────────────────────────────

/** So many are kept per environment: the newest. */
const QUIET = 200
export interface Quiet {
  ids: Accessor<ReadonlySet<string>>
  hush: (id: string) => void
  /** Hears one again, or all of them. */
  hear: (id?: string) => void
}

/** The sentences this device leaves out of an environment's log. They are counted, never lost. */
export function useQuiet(env: Accessor<string>): Quiet {
  const [ids, setIds] = createSignal<ReadonlySet<string>>(new Set())
  const key = (id: string) => `quiet ${id}`
  const of = createMemo(env)
  createEffect(() => {
    const id = of()
    setIds(new Set<string>())
    void iii.storage
      .get(key(id))
      .then((kept) => {
        if (env() === id) setIds(new Set(list(kept).filter((v): v is string => typeof v === 'string')))
      })
      .catch(() => undefined)
  })
  const keep = (next: string[]) => {
    setIds(new Set(next))
    void iii.storage.set(key(env()), next).catch(() => undefined)
  }
  return {
    ids,
    hush: (id) => keep([...[...ids()].filter((x) => x !== id), id].slice(-QUIET)),
    hear: (id) => keep(id === undefined ? [] : [...ids()].filter((x) => x !== id)),
  }
}
