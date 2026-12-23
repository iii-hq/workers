/** What was true in an environment at one moment, from what was read of it. Nothing is guessed: what is missing is null. */

import type { Bars, Deployment, Group, Line, Usage, Vitals } from './api'
import { indexAt, startOf } from './day'
import { GRAVE, type Sentence } from './logs'
import { servedAt, wentLive } from './versions'
import { percent } from './words'

/** A group's memory across the span, a reading each `every`: null where there was none. */
export function memoryOf(usage: Usage, group: string, from: number, to: number): (number | null)[] {
  const n = Math.max(1, Math.round((to - from) / usage.every))
  const out: (number | null)[] = Array.from({ length: n }, () => null)
  for (const p of usage.groups.find((g) => g.name === group)?.points ?? []) {
    const i = Math.floor((p.at - from) / usage.every)
    if (i >= 0 && i < n && p.memory !== null) out[i] = Math.max(out[i] ?? 0, p.memory)
  }
  return out
}

/** The end of its newest reading, by iii cloud's clock; null: nothing was read. */
export function endOf(usage: Usage): number | null {
  let last: number | null = null
  for (const g of usage.groups) for (const p of g.points) if (p.memory !== null) last = Math.max(last ?? 0, p.at)
  return last === null ? null : last + usage.every
}
/** How full each group got in the span, the fullest first; one whose size isn't known is last. */
export function fullest(
  groups: readonly Group[],
  usage: Usage,
  from: number,
  to: number,
): { group: Group; peak: number | null }[] {
  return groups
    .map((group) => {
      const read = memoryOf(usage, group.name, from, to).filter((m): m is number => m !== null)
      return { group, peak: read.length && group.limit ? Math.max(...read) / group.limit : null }
    })
    .sort((a, b) => (b.peak ?? -1) - (a.peak ?? -1))
}

export interface Moment {
  /** The stretch it is in. */
  from: number
  to: number
  requests: number | null
  errors: number | null
  /** Of the timed ones, how many came back within 0.3 s, as a share; null when none was timed. */
  quick: string | null
  /** The fullest group then, and how full. */
  memory: { group: string; share: string; limit: number; full: boolean } | null
  /** What served. null: nothing, or it is older than what was read. */
  serving: Deployment | null
  /** How long it had served. */
  served: number | null
}

export function momentAt(
  at: number,
  bars: Bars,
  deployments: readonly Deployment[] | null,
  usage: Usage | null,
  groups: readonly Group[] | null,
): Moment {
  const i = indexAt(bars, at)
  const from = i === null ? Math.floor(at / bars.every) * bars.every : startOf(bars, i)
  const to = from + bars.every
  const timed = i === null ? 0 : (bars.timed?.[i] ?? 0)
  let memory: Moment['memory'] = null
  if (usage && groups) {
    const [top] = fullest(groups, usage, from, to)
    if (top?.group.limit && top.peak !== null) {
      memory = {
        group: top.group.workers.length === 1 ? top.group.workers[0] : top.group.name,
        share: percent(top.peak, 1),
        limit: top.group.limit,
        full: top.peak >= 0.9,
      }
    }
  }
  const serving = deployments ? servedAt(deployments, to - 1) : null
  // What came after iii cloud last counted isn't 0: nobody counted it.
  const counted = i !== null && bars.asOf !== null && from < bars.asOf ? i : null
  return {
    from,
    to,
    requests: counted === null ? null : bars.requests[counted],
    errors: counted === null ? null : bars.errors[counted],
    quick: timed ? percent(bars.quick?.[i as number] ?? 0, timed) : null,
    memory,
    serving,
    served: serving ? Math.max(0, Math.min(at, to) - (serving.finishedAt as number)) : null,
  }
}

/** The restarts inside the span, oldest first. */
export const restartsIn = (vitals: Vitals | null, from: number, to: number): number[] =>
  (vitals?.events ?? [])
    .filter((e) => e.type !== 'scale' && e.at >= from && e.at <= to)
    .map((e) => e.at)
    .sort((a, b) => a - b)
    .slice(-40)

/** The readings a restart ended: a reading that has both the end and the start again says little, the fuller one near it says it. */
export function killedAt(
  points: readonly (number | null)[],
  restarts: readonly number[],
  from: number,
  every: number,
): ReadonlySet<number> {
  const out = new Set<number>()
  for (const at of restarts) {
    const i = Math.min(points.length - 1, Math.floor((at - from) / every))
    const near = [i - 1, i].filter((k) => k >= 0 && points[k] !== null)
    if (near.length) out.add(near.reduce((a, b) => ((points[b] as number) >= (points[a] as number) ? b : a)))
  }
  return out
}

/** What is new and what went wrong first, then what was said most; what is gone isn't said. */
export const tellingFirst = (all: readonly Sentence[], most: number): Sentence[] =>
  all
    .filter((s) => s.state !== 'gone' && s.count > 0)
    .sort(
      (a, b) =>
        GRAVE[a.level] - GRAVE[b.level] ||
        Number(b.state === 'new') - Number(a.state === 'new') ||
        b.count - a.count ||
        a.id.localeCompare(b.id),
    )
    .slice(0, most)

/** Lines that say the very same thing, once, with how often; problems first, then the newest. */
export function foldLines(lines: readonly Line[], most: number): (Line & { count: number })[] {
  const by = new Map<string, Line & { count: number }>()
  for (const l of lines) {
    const key = `${l.level} ${l.worker} ${l.text}`
    const known = by.get(key)
    if (known) {
      known.count++
      known.at = Math.max(known.at, l.at)
    } else by.set(key, { ...l, count: 1 })
  }
  return [...by.values()].sort((a, b) => GRAVE[a.level] - GRAVE[b.level] || b.at - a.at).slice(0, most)
}

/** Something that happened at one time: a version that went live, a worker that restarted. */
export interface Happened {
  at: number
  text: string
}
/** What happened, oldest first: the steps a person walks through. */
export function happenedIn(deployments: readonly Deployment[], vitals: Vitals | null, from: number, to: number) {
  const versions = wentLive(deployments).map((d) => ({ at: d.finishedAt as number, text: `#${d.number} went live` }))
  const restarts = (vitals?.events ?? [])
    .filter((e) => e.type !== 'scale')
    .map((e) => ({ at: e.at, text: `${e.worker ?? e.group ?? 'It'} restarted` }))
  return [...versions, ...restarts].filter((h) => h.at >= from && h.at <= to).sort((a, b) => a.at - b.at)
}
/** The one before a moment and the one after it. */
export function around(all: readonly Happened[], at: number): { before: Happened | null; after: Happened | null } {
  const before = all.filter((h) => h.at < at)
  return { before: before[before.length - 1] ?? null, after: all.find((h) => h.at > at) ?? null }
}
