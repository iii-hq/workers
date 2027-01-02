/**
 * The machines of an environment (`/machines`): each group is a room as big
 * as its memory. What would have happened with another size is counted from
 * what was read, and says that it is a count.
 */

import {
  among,
  type Deployment,
  type Group,
  memoryOfSize,
  obj,
  readGroups,
  str,
  strs,
  time,
  type Usage,
  type Vitals,
} from './api'
import type { LogLine } from './logs-lines'
import { memoryOf, restartsIn } from './moment'
import { shortName } from './text'
import { servedAt, wentLive } from './versions'
import { and, bytes, grouped, HOUR, lasting, MINUTE, many, percent } from './words'

export interface Machine extends Group {
  /** How it is called on the screen: iii cloud's own pods have names of their own. */
  title: string
  /** iii cloud's own: there is nothing to set, and it can't be restarted alone. */
  own: boolean
  /** The size asked for; `limit` is what it has now. */
  size: string
  /** The workers it has from the next deploy on. */
  saved: readonly string[]
  /** A change of size on its way, or one that didn't come to be. */
  change: { state: 'queued' | 'applying' | 'failed'; to: string } | null
  /** No machine has room for it yet. */
  waits: boolean
  /** It has the schedules: it stops before it starts again. */
  cron: boolean
  /** It is there from the next deploy on. */
  later: boolean
}
export interface Machines {
  /** What a change is made from; null: this iii cloud doesn't say. */
  version: string | null
  running: boolean
  serves: string | null
  engine: { status: string; version: string | null; restartedAt: number | null }
  groups: readonly Machine[]
  /** The sizes a group may have, the smallest first. */
  sizes: readonly string[]
}

const OWN: Record<string, string> = { iii: 'iii’s own', 'iii-cron': 'the schedules' }

export function readMachines(raw: unknown): Machines | null {
  const o = obj(raw)
  const groups = readGroups(raw)
  if (!o || !groups || !Array.isArray(o.groups)) return null
  const more = new Map(o.groups.map((g) => [str(obj(g)?.name), obj(g) ?? {}]))
  const engine = obj(o.engine)
  return {
    version: str(o.groups_version),
    running: o.status !== 'stopped',
    serves: str(o.current_deployment_id),
    engine: {
      status: str(engine?.status) ?? '',
      version: str(engine?.version),
      restartedAt: time(engine?.restarted_at),
    },
    groups: groups.map((g) => {
      const m = more.get(g.name) ?? {}
      const change = obj(m.operation)
      const state = among(change?.state, ['queued', 'applying', 'failed'] as const)
      return {
        ...g,
        title: (m.platform === true && OWN[g.name]) || g.name,
        own: m.platform === true,
        size: str(m.size) ?? '',
        saved: strs(m.workers),
        change: state ? { state, to: str(change?.requested_size) ?? '' } : null,
        waits: m.waiting_for_machine === true,
        cron: m.fixed_reason === 'cron',
        later: m.pending === true && !Array.isArray(m.current_workers),
      }
    }),
    sizes: strs(obj(o.limits)?.sizes)
      .filter((s) => memoryOfSize(s))
      .sort((a, b) => Number.parseFloat(a) - Number.parseFloat(b)),
  }
}
/** What a change of size or of place would be made from: the same as on the screen, or somebody changed it. */
export const sameMachines = (a: Machines, b: Machines): boolean =>
  a.version && b.version
    ? a.version === b.version
    : JSON.stringify(a.groups.map((g) => [g.name, g.size, g.saved])) ===
      JSON.stringify(b.groups.map((g) => [g.name, g.size, g.saved]))

/** `1 GiB`; a size this version doesn't know keeps iii cloud's name for it. */
export const sizeText = (size: string): string => {
  const memory = memoryOfSize(size)
  return memory ? bytes(memory) : size
}
/** `0.5 vCPU`: a size gives as much of them as its name says. */
export const cpuText = (size: string): string => `${Number.parseFloat(size) || 0} vCPU`

// ── What it used ────────────────────────────────────────────────────────────

/** When a group's workers started again, oldest first. */
export const fallsOf = (vitals: Vitals | null, group: string, from: number, to: number): number[] =>
  vitals ? restartsIn({ ...vitals, events: vitals.events.filter((e) => e.group === group) }, from, to) : []
const FULL = /oom|out of memory|exit(ed)?( code)? 13[47]/i
/** Whether each of them, as far as iii cloud says why, was out of memory. */
export const allOfMemory = (vitals: Vitals | null, group: string, from: number): boolean => {
  const all = (vitals?.events ?? []).filter((e) => e.group === group && e.type !== 'scale' && e.at >= from)
  return all.length > 0 && all.every((e) => FULL.test(e.detail))
}

const middle = (of: readonly number[]): number => [...of].sort((a, b) => a - b)[Math.floor(of.length / 2)] ?? 0
export interface Used {
  readings: readonly (number | null)[]
  from: number
  every: number
  falls: readonly number[]
  /** What the machine has. */
  limit: number
  /** When what serves now went live: what fell before it was another version. */
  live?: number | null
}
export const usedOf = (
  usage: Usage,
  vitals: Vitals | null,
  m: Group,
  from: number,
  to: number,
  live: number | null = null,
): Used | null =>
  m.limit
    ? {
        readings: memoryOf(usage, m.name, from, to),
        from,
        every: usage.every,
        falls: fallsOf(vitals, m.name, from, to),
        limit: m.limit,
        live,
      }
    : null
const lastRead = (u: Used): number => u.readings.reduce<number>((last, r, i) => (r === null ? last : i), -1)
const seen = (u: Used): number[] => u.readings.filter((r): r is number => r !== null)
/** Where it begins again after a fall: the lowest it was read at since the first one. */
const floorOf = (u: Used): number => {
  const first = Math.floor(((u.falls[0] ?? u.from) - u.from) / u.every)
  const since = u.readings.slice(Math.max(0, first)).filter((r): r is number => r !== null)
  return Math.min(...(since.length ? since : seen(u)))
}
/** Between each time it fell and the one before. */
const gapsOf = (u: Used): number[] => u.falls.slice(1).map((at, i) => at - u.falls[i])
const lastFall = (u: Used): number | null => u.falls[u.falls.length - 1] ?? null
/**
 * It fell, and that is over: another version serves since, or it didn't fall for longer than it ever took. A little
 * longer than that it is only late.
 */
export function isPast(u: Used): boolean {
  const fell = lastFall(u)
  if (fell === null) return false
  const gaps = gapsOf(u)
  return (
    (u.live ?? 0) > fell || (gaps.length > 0 && u.from + (lastRead(u) + 1) * u.every - fell > 1.5 * Math.max(...gaps))
  )
}
/** It falls again and again: how often says how it grows. */
/** It fell, and may again. */
export const isFalling = (u: Used | null | undefined): boolean => !!u?.falls.length && !isPast(u)
const isSaw = (u: Used): boolean => u.falls.length > 1 && !isPast(u)
/**
 * How much more it holds every minute now; null: it doesn't grow, or too little was read to say. What falls again and
 * again says it by how often; anything else by a line through its last hour, since it last fell or another version went
 * live, that all of it is close to.
 */
export function growthOf(u: Used): number | null {
  if (isSaw(u)) {
    const between = middle(gapsOf(u)) / MINUTE
    const room = u.limit - floorOf(u)
    return between > 0 && room > 0 ? room / between : null
  }
  const begins = Math.ceil((Math.max(u.from, lastFall(u) ?? 0, u.live ?? 0) - u.from) / u.every)
  const last = u.readings
    .map((y, x) => ({ x, y }))
    .slice(Math.max(0, begins, u.readings.length - Math.round(HOUR / u.every)))
    .filter((p): p is { x: number; y: number } => p.y !== null)
  if (last.length < 6) return null
  const mean = (of: number[]) => of.reduce((a, n) => a + n, 0) / of.length
  const [mx, my] = [mean(last.map((p) => p.x)), mean(last.map((p) => p.y))]
  const [xy, xx, yy] = [
    mean(last.map((p) => (p.x - mx) * (p.y - my))),
    mean(last.map((p) => (p.x - mx) ** 2)),
    mean(last.map((p) => (p.y - my) ** 2)),
  ]
  const slope = xy / xx
  // Up and down around the same level is not growth.
  if (!(slope > 0) || (xy * xy) / (xx * yy) < 0.8 || slope * last.length < u.limit * 0.03) return null
  return slope / (u.every / MINUTE)
}
/**
 * In how long it is full if it goes on like this; null: it doesn't grow, or not within a day. Counted from its last
 * reading, by iii cloud's clock: this device's may be hours ahead.
 */
export function fullIn(u: Used): number | null {
  const growth = growthOf(u)
  const latest = seen(u).pop()
  if (!growth || latest === undefined) return null
  const since = Math.max(0, u.from + (lastRead(u) + 1) * u.every - (lastFall(u) ?? 0))
  const left = isSaw(u) ? u.limit - floorOf(u) - (growth * since) / MINUTE : u.limit - latest
  const ms = Math.max(0, (left / growth) * MINUTE)
  return ms < 24 * HOUR ? ms : null
}

/** What those hours would have been with another size. */
export type Would =
  /** It would still have fallen, about so many times. */
  | { kind: 'falls'; times: number }
  /** It would have held; the most it used is this much of it. */
  | { kind: 'holds'; share: string; grows: boolean }
  /** It used more than that, so many times apart. */
  | { kind: 'over'; times: number }
export function wouldHave(u: Used, limit: number): Would | null {
  const all = seen(u)
  if (!all.length) return null
  const most = Math.max(...all)
  if (u.falls.length) {
    const floor = floorOf(u)
    if (limit <= floor) return { kind: 'over', times: 1 }
    // The same growth, in a room of another height.
    const times = Math.floor(u.falls.length * ((u.limit - floor) / (limit - floor)) + 1e-9)
    return times ? { kind: 'falls', times } : { kind: 'holds', share: '', grows: growthOf(u) !== null }
  }
  if (most <= limit) return { kind: 'holds', share: percent(most, limit), grows: growthOf(u) !== null }
  const over = u.readings.map((r) => r !== null && r > limit)
  return { kind: 'over', times: over.filter((o, i) => o && !over[i - 1]).length }
}
export function wouldText(u: Used, size: string): string | null {
  const limit = memoryOfSize(size)
  const w = limit && wouldHave(u, limit)
  if (!w) return null
  const been = u.falls.length
  if (w.kind === 'over')
    return been
      ? `It begins with more than ${sizeText(size)}: it wouldn’t start.`
      : `It used more than ${sizeText(size)} ${w.times === 1 ? 'once' : `${grouped(w.times)} times`} in these hours: it would have been stopped.`
  if (w.kind === 'holds')
    return w.share
      ? `The most it used would be ${w.share} of ${sizeText(size)}.${w.grows ? ' It still grows.' : ''}`
      : `With ${sizeText(size)} it would have held these hours.${w.grows ? ' It still grows.' : ''}`
  if (w.times === been) return `With ${sizeText(size)} it would have been the same: ${many(been, 'time')}.`
  const about = `With ${sizeText(size)} it would have been about ${many(w.times, 'time')} instead of ${grouped(been)}.`
  return w.times < been && growthOf(u) ? `${about} It helps, and doesn’t mend what grows.` : about
}

// ── How it is said ──────────────────────────────────────────────────────────

/** How full a room is; a reading is never more than there is. */
export const fullness = (u: Used | null, at: number | null): number | null => {
  if (!u) return null
  const i = at === null ? u.readings.length - 1 : Math.floor((at - u.from) / u.every)
  // The one being read now is often still empty.
  const r = u.readings[i] ?? u.readings[i - 1] ?? null
  return r === null ? null : r / u.limit
}

/** The group a person should look at first: the one that falls, one that fills up, else the fullest. */
export function firstOf(
  groups: readonly Machine[],
  used: (m: Machine) => Used | null,
  looping: readonly string[],
): Machine | null {
  const rank = (m: Machine): number => {
    const u = used(m)
    return (
      (m.workers.some((w) => looping.includes(w)) ? 100 : 0) +
      (m.change?.state === 'failed' || m.waits ? 50 : 0) +
      (u?.falls.length ? (isPast(u) ? 1 : 10) : 0) +
      (u && growthOf(u) ? 5 : 0) +
      (fullness(u, null) ?? 0)
    )
  }
  return [...groups].sort((a, b) => rank(b) - rank(a))[0] ?? null
}

/** Who is in a group, in few words: its own name says nothing to who didn't make it. */
export const whoIn = (m: Machine): string =>
  m.own || !m.workers.length
    ? m.title
    : m.workers.length < 3
      ? and(m.workers.map((w) => shortName(w)))
      : `${shortName(m.workers[0])} and ${m.workers.length - 1} more`
const machineOf = (m: Machine): string =>
  m.workers.length === 1 && !m.own ? `${whoIn(m)}’s machine` : `The machine of ${whoIn(m)}`
/** What is wrong with the one to look at first; null: nothing that was read. */
export function roomTrouble(
  m: Machine,
  u: Used | null,
  looping: readonly string[],
  /** The readings are old: when it is full may be over by now. */
  old = false,
): string | null {
  if (u?.falls.length && !isPast(u) && growthOf(u)) return `${machineOf(m)} keeps filling up`
  const restarts = m.workers.filter((w) => looping.includes(w))
  if (restarts.length) return `${and(restarts)} ${restarts.length > 1 ? 'keep' : 'keeps'} restarting`
  if (m.waits) return `${whoIn(m)} ${m.workers.length > 1 ? 'wait' : 'waits'} for a machine`
  if (m.change?.state === 'failed') return `${machineOf(m)} didn’t take ${sizeText(m.change.to)}`
  const full = u && !old ? fullIn(u) : null
  if (full !== null && full < 6 * HOUR)
    return full < MINUTE ? `${machineOf(m)} is full any moment` : `${machineOf(m)} is full in ${lasting(full)}`
  if ((fullness(u, null) ?? 0) >= 0.9) return `${machineOf(m)} is nearly full`
  return null
}
/** The first that went live since it last fell. */
const endedBy = (u: Used, all: readonly Deployment[]): Deployment | undefined =>
  wentLive(all)
    .filter((d) => (d.finishedAt as number) > (lastFall(u) ?? 0))
    .pop()
/** What is over, where nothing is wrong now: `tracker’s machine filled up 4 times, until #58`. */
export function roomPast(m: Machine, u: Used | null, vitals: Vitals | null, all: readonly Deployment[]): string | null {
  if (!u || !isPast(u)) return null
  const did = allOfMemory(vitals, m.name, u.from) ? 'filled up' : 'restarted'
  const times = u.falls.length === 1 ? 'once' : `${grouped(u.falls.length)} times`
  const next = endedBy(u, all)
  const ago = `the last time ${lasting(u.from + (lastRead(u) + 1) * u.every - (lastFall(u) as number))} ago`
  return `${machineOf(m)} ${did} ${times}, ${next ? `until #${next.number}` : ago}`
}
/** Nothing is wrong with any that was read: whether every one was. */
export function spaceTitle(
  groups: readonly Machine[],
  used: (m: Machine) => Used | null,
  /** They were asked for, and no answer came yet. */
  reading: boolean,
): string {
  const run = groups.filter((m) => !m.later)
  if (!run.length) return groups.length ? 'They start with the next deploy' : 'No worker in here'
  const not = run.filter((m) => fullness(used(m), null) === null)
  if (!not.length) return 'Every room has space'
  if (reading) return 'Reading how full it is…'
  if (not.length === run.length) return 'How full it is can’t be read'
  return not.length === 1
    ? `How full ${machineOf(not[0]).replace(/^The/, 'the')} is can’t be read`
    : `How full ${not.length} of ${run.length} machines are can’t be read`
}

/** What a group did in these hours, over its chart: `6 restarts in 1 h 2 min`, `At most 52% full`. */
export function groupTitle(m: Machine, u: Used | null): string {
  if (m.later) return 'It starts with the next deploy'
  if (!u || !seen(u).length) return 'Nothing was read of it'
  const [n, first, last] = [u.falls.length, u.falls[0], u.falls[u.falls.length - 1]]
  if (n > 1) return `${n} restarts in ${lasting(last - first)}`
  if (n) return '1 restart'
  return `At most ${percent(Math.max(...seen(u)), u.limit)} full`
}
/** What was live when it began to fall, and what ended it: `Since #57 went live, until #58, all out of memory`. */
export function fallsText(
  u: Used | null,
  vitals: Vitals | null,
  m: Machine,
  all: readonly Deployment[],
): string | null {
  if (!u?.falls.length) return null
  const memory = allOfMemory(vitals, m.name, u.from) ? 'all out of memory' : ''
  const [live, next] = [servedAt(all, u.falls[0]), isPast(u) && endedBy(u, all)]
  const parts = [live && `since #${live.number} went live`, next && `until #${next.number}`, memory]
  const text = parts.filter((x) => x).join(', ')
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** What a restart does to who uses it. */
export const restartText = (m: Machine): string =>
  m.own
    ? 'The workers join it again by themselves. For some seconds nothing answers.'
    : m.cron
      ? 'It stops before it starts again, so that no schedule runs twice.'
      : `${and(m.workers)} ${m.workers.length > 1 ? 'start' : 'starts'} again, with what ${m.workers.length > 1 ? 'they keep' : 'it keeps'} in memory lost.`
/** When a new size is there, and what serves meanwhile. */
export const resizeText = (serves: number | null): string =>
  `${serves ? `#${serves}` : 'What serves'} takes it at once, without a restart. Only where its machine has no room does it move to another, and starts again.`
/** What moving a worker does, and when. */
export function moveText(worker: string, from: Machine | null, to: Machine): string {
  const alone = from && from.saved.filter((w) => w !== worker).length === 0
  return `${worker} is in ${to.title} from the next deploy on.${alone ? ` ${from.title} has nobody left then, and goes away.` : ''} Until then nothing changes.`
}

// ── Who talks to whom ───────────────────────────────────────────────────────

export interface Talk {
  who: string
  /** How many requests both wrote a line for. */
  requests: number
  /** In how many of them one of the two wrote an error. */
  failed: number
}
/** With whom a worker shared a request, as far as the log shows: who writes nothing isn't here. */
export function talksOf(lines: readonly LogLine[], worker: string): Talk[] {
  const traces = new Map<string, Map<string, boolean>>()
  for (const l of lines) {
    if (!l.trace) continue
    let who = traces.get(l.trace)
    if (!who) traces.set(l.trace, (who = new Map()))
    who.set(l.who, (who.get(l.who) ?? false) || l.level === 'error')
  }
  const out = new Map<string, Talk>()
  for (const who of traces.values()) {
    if (!who.has(worker)) continue
    for (const [other, failed] of who) {
      if (other === worker) continue
      const t = out.get(other) ?? { who: other, requests: 0, failed: 0 }
      t.requests++
      if (failed || who.get(worker)) t.failed++
      out.set(other, t)
    }
  }
  return [...out.values()].sort((a, b) => b.requests - a.requests || a.who.localeCompare(b.who))
}
/** The last things a worker said, each once, the newest first. */
export function lastSaid(lines: readonly LogLine[], worker: string, most: number): LogLine[] {
  const texts = new Set<string>()
  return [...lines]
    .filter((l) => l.who === worker)
    .sort((a, b) => b.at - a.at)
    .filter((l) => !texts.has(l.text) && !!texts.add(l.text))
    .slice(0, most)
}
