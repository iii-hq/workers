/** What an environment keeps (`/resources`): databases, files, queues and what is held in memory. */

import { among, type Bars, each, num, obj, rows, str, strs, time } from './api'
import { sum } from './day'
import { and, bytes, DAY, grouped, HOUR, lasting, MINUTE, many, OWNER_ASKED } from './words'

/** How far a new password is: on its way to who uses it, they start again with it, or somebody didn't. */
export type Turn = 'given' | 'starting' | 'stuck'
/** One password: a database has one for each name it goes by here. */
export interface Login {
  alias: string
  /** Of a database's own; null: the store has only this one. */
  id: string | null
  usedBy: readonly string[]
  /** The other environments that come in with it. */
  shared: readonly string[]
  /** null: it is the first one still. */
  changed: number | null
  turn: Turn | null
  /** Until when at least the one before works. */
  until: number | null
}

export interface Store {
  id: string
  kind: 'database' | 'storage' | 'queue' | 'state'
  alias: string
  /** Somebody else's machine: nothing is known of it but its name. */
  external: boolean
  /** The values that say where such a one is, and that nobody set. */
  missing: readonly string[]
  status: string
  usedBy: readonly string[]
  /** What it holds, when it was last read; null: it never was. */
  read: {
    at: number
    bytes: number | null
    sessions: number | null
    /** The login nearest to its own limit. */
    login: { open: number; limit: number } | null
    waiting: number | null
    taken: number | null
    files: number | null
  } | null
  /** The memory of what is kept in memory, in bytes. */
  memory: number | null
  /** Since when it takes nothing more. */
  readOnly: number | null
  made: number | null
  /** For how many days each copy is kept. */
  days: number | null
  logins: readonly Login[]
}

const TURN: Record<string, Turn> = { delivering: 'given', delivered: 'starting', stalled: 'stuck' }

function readOne(r: Record<string, unknown>, env: string): Store | null {
  const [id, kind] = [str(r.id), among(r.kind, ['database', 'storage', 'queue', 'state'] as const)]
  if (!id || !kind || r.status === 'deleted') return null
  const reading = obj(r.reading)
  const [at, login, mib] = [time(reading?.read_at), obj(reading?.busiest_login), num(r.memory_mib)]
  const [keys, turn, alias] = [obj(r.credentials), obj(r.rotation), str(r.alias) ?? 'default']
  const external = r.mode === 'external'
  const bound = each(r.bindings, (b) => b)
  const own = str(bound.find((b) => b.environment_id === env && b.alias === alias)?.credential_id)
  const usedBy = strs(r.used_by)
  return {
    id,
    kind,
    alias,
    external,
    missing: external
      ? each(r.connection, (c) => (c.status === 'missing' && c.required !== false ? str(c.name) : null))
      : [],
    status: str(r.status) ?? '',
    usedBy,
    read:
      reading && at !== null
        ? {
            at,
            bytes: num(reading.bytes),
            sessions: num(reading.connections),
            login:
              login && num(login.limit) && num(login.connections) !== null
                ? { open: num(login.connections) as number, limit: num(login.limit) as number }
                : null,
            waiting: num(reading.messages_ready),
            taken: num(reading.messages_unacknowledged),
            files: num(reading.objects),
          }
        : null,
    memory: mib === null ? null : mib * 1024 * 1024,
    readOnly: time(r.read_only_since),
    made: time(r.created_at),
    days: num(r.backup_retention_days),
    // A database's own is named by what binds it: one that nothing here binds has none to change.
    logins:
      external || !keys || (kind === 'database' && !own)
        ? []
        : [
            {
              alias,
              id: kind === 'database' ? own : null,
              usedBy,
              shared: [
                ...new Set(
                  each(bound, (b) =>
                    kind === 'database' && b.credential_id === own && b.environment_id !== env
                      ? str(b.environment_id)
                      : null,
                  ),
                ),
              ],
              changed: time(keys.rotated_at),
              turn: TURN[str(turn?.state) ?? ''] ?? (keys.rotating === true ? 'given' : null),
              until: time(turn?.overlap_until),
            },
          ],
  }
}

/** A database comes once for each name it goes by here: it is one, with all of them. */
export function readStores(raw: unknown, env: string): Store[] | null {
  if (!Array.isArray(obj(raw)?.resources)) return null
  const all = new Map<string, Store>()
  for (const s of each(obj(raw)?.resources, (r) => readOne(r, env))) {
    const same = all.get(s.id)
    all.set(
      s.id,
      same
        ? {
            ...same,
            alias: s.alias === 'primary' ? s.alias : same.alias,
            usedBy: [...new Set([...same.usedBy, ...s.usedBy])],
            logins: [...same.logins, ...s.logins],
          }
        : s,
    )
  }
  return [...all.values()]
}

export const KIND: Record<Store['kind'], string> = {
  database: 'Postgres',
  storage: 'Files',
  queue: 'Queue',
  state: 'Redis',
}
/** `Postgres`; with its own name where there are two of a kind. */
export const storeName = (s: Store, all: readonly Store[]): string =>
  all.filter((x) => x.kind === s.kind).length > 1 ? `${KIND[s.kind]} ${s.alias}` : KIND[s.kind]

// ── How full ────────────────────────────────────────────────────────────────

/** From here on a login is near the end of its sessions. */
const NEAR = 0.8
/** A reading comes every five minutes, a bucket's once a day: older than this, it is said how old. */
export const readLate = (s: Store, now: number): boolean =>
  !!s.read && now - s.read.at > (s.kind === 'storage' ? 36 * HOUR : 30 * MINUTE)

export interface Peak {
  open: number
  limit: number
  at: number
}
/**
 * The sessions of the fullest login at the most of the next twelve hours, if they come and go with the requests and
 * these come as they did the day before. null: it stays far from its limit, or there is too little to say it from, or a
 * day so different that it says nothing.
 */
export function peakOf(s: Store, day: Bars | null, now: number): Peak | null {
  const login = s.read?.login
  if (!login || !day || login.open < 5 || readLate(s, now)) return null
  const n = Math.max(1, Math.round(HOUR / day.every))
  const hour = (i: number) => sum(day.requests.slice(i, i + n))
  // The stretch being counted isn't whole.
  const last = hour(day.requests.length - 1 - n)
  if (last < 60) return null
  const first = Math.max(0, Math.round((now - DAY - day.from) / day.every))
  let best = { i: 0, of: 0 }
  for (let i = first; i + n < day.requests.length - n && (i - first) * day.every < DAY / 2; i++) {
    const of = hour(i)
    if (of > best.of) best = { i, of }
  }
  const by = best.of / last
  const open = Math.min(login.limit, Math.round(login.open * by))
  if (by <= 1 || by > 3 || open / login.limit < NEAR) return null
  return {
    open,
    limit: login.limit,
    at: day.from + best.i * day.every + HOUR / 2 + DAY,
  }
}

/** One square a session, `each` of them where there are many. */
export function squaresOf(login: { open: number; limit: number }, peak: Peak | null, most = 100) {
  const by = Math.ceil(login.limit / most)
  const [all, open] = [Math.ceil(login.limit / by), Math.min(Math.ceil(login.open / by), Math.ceil(login.limit / by))]
  const soon = peak ? Math.max(0, Math.min(all, Math.ceil(peak.open / by)) - open) : 0
  return { each: by, open, soon, free: all - open - soon }
}

export interface Finding {
  store: Store
  title: string
  detail: string
  tone: 'danger' | 'warning' | 'default'
  /** It is about its copies: what is wrong today, before anything that only may be. */
  copies?: boolean
}
/** What there is to say of one, the worst only; null: nothing. */
export function findingOf(
  s: Store,
  all: readonly Store[],
  peak: Peak | null,
  now: number,
  copies: Copies | null = null,
): Finding | null {
  const [name, login, r] = [storeName(s, all), s.read?.login, s.read]
  const say = (tone: Finding['tone'], title: string, detail: string): Finding => ({ store: s, tone, title, detail })
  if (s.status === 'failed')
    return say('danger', `${name} couldn’t be made`, 'The deploy that asked for it says why. Nobody can use it yet.')
  if (s.readOnly !== null)
    return say('danger', `${name} takes nothing more`, `What is in it stays, and is still read. ${OWNER_ASKED}.`)
  if (s.missing.length)
    return say(
      'danger',
      `${name} has no address`,
      `${and(s.missing)} ${s.missing.length > 1 ? 'aren’t' : 'isn’t'} set, so nobody finds it.`,
    )
  if (login && login.open >= login.limit)
    return say('danger', `${name} has no session left`, `${opened(s)} are open. The next one is refused.`)
  const missed = missedCopies(s, copies, now)
  if (missed) {
    // Named where it could be another's.
    const of = all.filter(hasCopies).length > 1 ? ` of ${name}` : ''
    return {
      ...say(
        'warning',
        missed.last === null
          ? `${name} has no copy`
          : `The last copy${of} is ${lasting(Math.floor((now - missed.last) / HOUR) * HOUR)} old`,
        'There should be one from every night. What came in since then is nowhere else.',
      ),
      copies: true,
    }
  }
  if (s.logins.some((l) => l.turn === 'stuck'))
    return say(
      'warning',
      'The new password didn’t reach everybody',
      `The one before still opens ${name}, so nothing stopped.`,
    )
  if (login && login.open / login.limit >= NEAR)
    return say(
      'warning',
      `${name} is nearly out of sessions`,
      `${opened(s)} are open. After that, the next one is refused.`,
    )
  if (r?.waiting && r.taken === 0)
    return say(
      'danger',
      `${many(r.waiting, 'message')} ${r.waiting === 1 ? 'waits' : 'wait'}, and nobody takes them`,
      s.usedBy.length ? `${and(s.usedBy)} ${s.usedBy.length > 1 ? 'use' : 'uses'} it.` : 'No worker uses it.',
    )
  if (peak)
    return say(
      'warning',
      `Close to full in ${lasting(Math.max(HOUR, Math.round((peak.at - now) / HOUR) * HOUR))}`,
      `${name}: ${opened(s)} are open, about ${peak.open} then, if they grow as the requests did the day before.`,
    )
  if (r?.waiting && r.waiting >= 100)
    return say(
      'warning',
      `${grouped(r.waiting)} messages wait`,
      r.taken === null ? 'Whether anybody takes them wasn’t read.' : `${grouped(r.taken)} are being worked on.`,
    )
  if (s.logins.some((l) => l.turn))
    return say('default', `${name} gets a new password`, 'The one before works until everybody has it.')
  return null
}
const RANK = { danger: 0, warning: 2, default: 3 } as const
const rank = (f: Finding) => (f.copies ? 1 : RANK[f.tone])
export const worstOf = (all: readonly (Finding | null)[]): Finding | null =>
  all.reduce((a, b) => (b && (!a || rank(b) < rank(a)) ? b : a), null)

/** `9 of 20`: of the login nearest to its limit, whose name isn't known. */
export const opened = (s: Store): string => (s.read?.login ? `${s.read.login.open} of ${s.read.login.limit}` : '')

const SAID: Record<Store['kind'], string> = { database: 'Postgres', storage: 'files', queue: 'a queue', state: 'Redis' }
/** How near it is to its end was read: of a database by its sessions, of a queue by what waits. */
const hasLevel = (s: Store): boolean =>
  !!s.read && (s.kind === 'queue' ? s.read.waiting !== null : !!s.read.login || s.read.sessions === 0)
/** The biggest line where nothing is wrong. */
export function restTitle(all: readonly Store[], now: number): string {
  // What only holds, and says no limit, is not said to have room.
  const said = all.filter(hasLevel)
  if (!said.length) return `It keeps ${and([...new Set(all.map((s) => SAID[s.kind]))])}`
  const last = Math.min(...said.map((s) => (readLate(s, now) ? (s.read?.at ?? now) : now)))
  const not = all.filter((s) => (s.kind === 'database' || s.kind === 'queue') && isReady(s) && !hasLevel(s))
  if (not.length) {
    const who = and(
      not.map((s) => storeName(s, all)),
      3,
    )
    const rest =
      last < now ? `nothing else was close to full ${lasting(now - last)} ago` : 'nothing else is close to full'
    return `${who} ${not.length > 1 ? 'weren’t' : 'wasn’t'} read yet, ${rest}`
  }
  return last < now ? `Nothing was close to full ${lasting(now - last)} ago` : 'Nothing is close to full'
}

const NOT_READ = 'not read yet'
/** What it holds, as one figure. */
export const holds = (s: Store): string =>
  s.external
    ? 'elsewhere'
    : s.kind === 'queue'
      ? s.read?.waiting
        ? grouped(s.read.waiting)
        : s.read?.waiting === 0
          ? 'Empty'
          : NOT_READ
      : s.read && s.read.bytes !== null
        ? bytes(s.read.bytes)
        : s.memory
          ? bytes(s.memory)
          : NOT_READ
/** What that figure is of. */
export const underIt = (s: Store): string => {
  if (s.external) return 'on a machine of its own'
  if (s.readOnly) return 'takes nothing more'
  if (s.kind === 'queue') return s.read?.waiting ? 'wait in it' : s.read?.waiting === 0 ? 'nothing waits' : ''
  if (s.kind === 'state') return 'of memory'
  if (s.kind === 'storage') return s.read?.files === null || !s.read ? '' : many(s.read.files, 'file')
  return s.read?.sessions === null || !s.read ? '' : `${grouped(s.read.sessions)} open`
}
/** Both in one line: "17 MiB in 38 files". */
export const heldText = (s: Store): string => {
  const [much, under] = [holds(s), underIt(s)]
  if (much === NOT_READ) return 'It wasn’t read yet'
  if (!under) return much
  if (s.readOnly) return `${much}, and it ${under}`
  if (s.kind === 'queue') return s.read?.waiting ? `${much} ${under}` : 'Nothing waits in it'
  if (s.kind === 'storage') return `${much} in ${under}`
  return s.kind === 'state' ? `${much} ${under}` : `${much}, ${under}`
}

/** What there is of it, where it can't be read. */
export function stateText(s: Store): string | null {
  if (s.external) return 'It is on somebody else’s machine: iii cloud doesn’t read it, copy it or change its password.'
  if (s.status === 'planned') return 'The next deploy makes it.'
  if (s.status === 'provisioning') return 'It is being made.'
  if (s.status === 'deleting') return 'It is being removed.'
  if (s.status === 'unused' || (s.status === 'ready' && !s.usedBy.length)) return 'No worker uses it.'
  return null
}
export const isReady = (s: Store): boolean => !s.external && (s.status === 'ready' || s.status === 'unused')

// ── Its password ────────────────────────────────────────────────────────────

export const changedText = (l: Login, now: number): string => {
  if (l.changed === null) return 'never changed'
  const days = Math.floor((now - l.changed) / DAY)
  return days < 1 ? 'changed today' : `changed ${many(days, 'day')} ago`
}
/** What a new one does to what runs. */
export function changeText(l: Login, running: boolean, shared: readonly string[]): string {
  const who = l.usedBy.length ? and(l.usedBy) : null
  const first = !who
    ? 'Nobody uses it here.'
    : running
      ? `${who} ${l.usedBy.length > 1 ? 'start' : 'starts'} again with the new one, on the version that serves now.`
      : `It is stopped: ${who} ${l.usedBy.length > 1 ? 'get' : 'gets'} the new one when it starts.`
  const also = shared.length ? ` ${and(shared)} ${shared.length > 1 ? 'use' : 'uses'} it too, and starts again.` : ''
  return `${first}${also} The old one works for 10 more minutes at least, and until everybody has the new one.`
}
export const TURNS: Record<Turn, string> = {
  given: 'A new one is on its way to who uses it. Both work for now.',
  starting: 'Who uses it starts again with the new one. The old one works until all have it.',
  stuck: 'Somebody didn’t start again with the new one. The old one still works: look at the deploys.',
}

// ── Copies and exports ──────────────────────────────────────────────────────

export interface Copies {
  /** Whether iii cloud makes any. */
  on: boolean
  all: readonly { id: string; at: number; bytes: number }[]
}
export function readCopies(raw: unknown): Copies | null {
  const o = obj(raw)
  const all = rows(o?.backups, (b) => {
    const [id, at, bytes] = [str(b.id), time(b.created_at), num(b.bytes)]
    return id && at !== null && bytes !== null ? { id, at, bytes } : null
  })
  // Made, and the list isn't there: that there is none is not what it says.
  if (typeof o?.enabled !== 'boolean' || (o.enabled && !all)) return null
  return { on: o.enabled, all: (all ?? []).sort((a, b) => b.at - a.at) }
}

/** Only of a database: what is kept in memory has none, and nobody makes any of the rest. */
export const hasCopies = (s: Store): boolean => s.kind === 'database' && isReady(s)
/** One is made each night: past this, a night went by without. */
const NIGHT = 36 * HOUR
/** When the newest was made, where a night went by without one; `last` null: there is none at all. null: all is as it should. */
export function missedCopies(s: Store, copies: Copies | null, now: number): { last: number | null } | null {
  if (!copies?.on || !hasCopies(s)) return null
  const last = copies.all[0]?.at ?? null
  const since = last ?? s.made
  return since !== null && now - since > NIGHT ? { last } : null
}

export interface Exported {
  id: string
  state: 'queued' | 'ready' | 'failed' | 'expired' | 'cancelled'
  until: number
  by: string | null
  bytes: number | null
  /** Why it failed, in this screen's own words. */
  reason: string | null
}
const FAILED: Record<string, string> = {
  too_large: 'It is over 2 GiB, even packed',
  too_slow: 'It took over 30 minutes, three times',
}
export function readExport(raw: unknown, now: number): Exported | null {
  const o = obj(raw)
  const [id, until] = [str(o?.id), time(o?.expires_at)]
  const state = among(o?.state, ['queued', 'ready', 'failed', 'expired', 'cancelled'] as const)
  if (!id || until === null || !state) return null
  const by = str(o?.requested_by)
  return {
    id,
    state: (state === 'ready' || state === 'queued') && until <= now ? 'expired' : state,
    until,
    // Who has no name is said by an address, which nobody here asked for.
    by: by && !by.includes('@') ? by : null,
    bytes: num(o?.bytes),
    reason: state === 'failed' ? (FAILED[str(obj(o?.reason)?.code) ?? ''] ?? 'iii cloud couldn’t write it') : null,
  }
}
/** A link that opens a file, and nothing else. */
export const linkOf = (raw: unknown): string | null => {
  const url = str(obj(raw)?.url)
  return url && /^https:\/\/[^\s]+$/.test(url) ? url : null
}
