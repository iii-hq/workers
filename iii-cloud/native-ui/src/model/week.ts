/**
 * Seven days of every project's deployments, for the one widget that tells them: what of each is kept on this device,
 * when iii cloud has to be asked again, and what the week says.
 */

import type { JsonObject } from '@iii-dev/native-ui'
import { type Deployment, type DeployStatus, type Env, list, num, obj, str } from './api'
import { GOING } from './versions'
import { DAY } from './words'

export const WEEK = 7 * DAY

/** A deployment as a bar tells it, small enough to keep. */
export interface Sent {
  n: number
  at: number
  /** How long it took, until it went live or stopped; null: it isn't over. */
  took: number | null
  status: DeployStatus
}
export const sentOf = (d: Deployment): Sent => ({
  n: d.number,
  at: d.createdAt,
  took: d.finishedAt === null ? null : d.finishedAt - (d.startedAt ?? d.createdAt),
  status: d.status,
})
const isOpen = (s: Sent): boolean => s.took === null || s.status === 'needs_action' || GOING.has(s.status)

/** What this device kept, by environment; whatever isn't that is nothing. */
export function readKept(raw: unknown): Record<string, Sent[]> {
  const out: Record<string, Sent[]> = {}
  for (const [env, all] of Object.entries(obj(raw) ?? {}))
    out[env] = list(all).flatMap((v) => {
      const [n, at, took, status] = list(v)
      return num(n) === null || num(at) === null || !str(status)
        ? []
        : [{ n: n as number, at: at as number, took: num(took), status: status as DeployStatus }]
    })
  return out
}
/** As it is kept: small, for a value there holds 64 KiB, and a busy team sends up a thousand in a week. */
export const keptOf = (all: Record<string, readonly Sent[]>): JsonObject =>
  Object.fromEntries(Object.entries(all).map(([env, sent]) => [env, sent.map((s) => [s.n, s.at, s.took, s.status])]))

/** What is known of it, newest first: the newer word wins, and what is older than `from` is let go. */
export function joined(kept: readonly Sent[], fresh: readonly Sent[], from: number): Sent[] {
  const by = new Map([...kept, ...fresh].map((s) => [s.n, s]))
  return [...by.values()].filter((s) => s.at >= from).sort((a, b) => b.n - a.n)
}

/** The newest deployment of an environment, which the projects say every minute. */
export const newestOf = (e: Env): Deployment | null =>
  [e.latest, e.current].flatMap((d) => d ?? []).sort((a, b) => b.number - a.number)[0] ?? null

/** Since when iii cloud has to be asked; null: what is kept is all there is, for nothing newer went up and all of it is over. */
export function askSince(kept: readonly Sent[], newest: Deployment | null, from: number): number | null {
  if (!newest || newest.createdAt < from) return null
  const open = kept.filter(isOpen).map((s) => s.at)
  if (kept[0]?.n === newest.number && !open.length) return null
  return Math.min(...open, kept[0]?.at ?? from)
}

export type Went = 'live' | 'failed' | 'waits' | 'going'
export interface Bar {
  env: Env
  sent: Sent
  went: Went
}
const WENT: Partial<Record<DeployStatus, Went>> = {
  ready: 'live',
  failed: 'failed',
  needs_action: 'waits',
  queued: 'going',
  in_progress: 'going',
}

export interface WeekTold {
  /** The oldest first. One that was canceled, or whose place another took, is none. */
  bars: Bar[]
  title: string
  detail: string
}
export function weekOf(
  all: readonly { env: Env; sent: readonly Sent[] }[],
  /** Some of it couldn't be read. */
  part = false,
): WeekTold {
  const bars = all
    .flatMap(({ env, sent }) =>
      sent.flatMap((s): Bar[] => {
        const went = WENT[s.status]
        return went ? [{ env, sent: s, went }] : []
      }),
    )
    .sort((a, b) => a.sent.at - b.sent.at)
  const of = (went: Went) => bars.filter((b) => b.went === went)
  const [live, failed, waits, going] = [of('live'), of('failed'), of('waits'), of('going')]
  /** How long until one of the same environment went live after it; null: none did yet. */
  const after = failed.map((f) => {
    const next = live.find((b) => b.env.id === f.env.id && b.sent.n > f.sent.n)
    return next ? next.sent.at - f.sent.at : null
  })
  const open = after.filter((ms) => ms === null).length
  const when = after.every((ms) => ms !== null && ms < DAY) ? ' within a day' : ''
  // Whether that one mended it nobody says: it may be the version from before, put back.
  const how = !open
    ? `another went live${failed.length > 1 ? ' after each' : ''}${when || (failed.length > 1 ? '' : ' since')}`
    : `nothing went live after ${open < failed.length ? `${open} of them` : open > 1 ? 'them' : 'it'} yet`
  const parts = [
    failed.length ? `${failed.length} failed, ${how}.` : live.length && !part ? 'None failed.' : null,
    waits.length || going.length
      ? `${[
          waits.length ? `${waits.length} ${waits.length > 1 ? 'wait' : 'waits'}` : null,
          going.length ? `${going.length} ${going.length > 1 ? 'are on their way' : 'is on its way'}` : null,
        ]
          .filter((x) => x)
          .join(', ')}.`
      : null,
  ]
  return {
    bars,
    title: live.length
      ? `${part ? 'At least ' : ''}${live.length} went live`
      : part
        ? 'Nothing that was read went live'
        : 'Nothing went live',
    detail: parts.filter((x) => x).join(' '),
  }
}

/**
 * How tall each stands, of one: by how long it took. One that waited for hours stands as tall as three usual ones, or
 * nobody would see the others; one that isn't over, as a usual one.
 */
export function tallOf(bars: readonly Bar[]): number[] {
  const known = bars.flatMap((b) => (b.sent.took === null ? [] : [Math.max(0, b.sent.took)])).sort((a, b) => a - b)
  const usual = known[known.length >> 1] || 1
  const most = Math.max(1, Math.min(known[known.length - 1] ?? 1, 3 * usual))
  return bars.map((b) => Math.min(1, Math.max(0, b.sent.took ?? usual) / most))
}

/** As many of a day as have room, side by side. */
export interface Laid {
  /** Of each bar that is drawn: which one it is, and how far from the left it stands. */
  at: { i: number; x: number }[]
  /** The room of each, with the gap after it. */
  each: number
  /** A day had more than so many, and shows its newest; null: all of them are drawn. */
  cut: number | null
}
/** The narrowest and the widest a bar is, with its gap. */
const [NARROW, WIDE] = [4, 10]
/**
 * Each bar with its middle at its time, or beside the one before it where that place is taken, and never out of its own twenty-four hours: a busy
 * day gives way before it says that something happened on another. `ats`: the oldest first.
 */
export function laid(ats: readonly number[], span: { from: number; to: number }, width: number): Laid {
  const days = Math.max(1, Math.round((span.to - span.from) / DAY))
  const wide = width / days
  const of: number[][] = Array.from({ length: days }, () => [])
  ats.forEach((at, i) => {
    of[Math.max(0, Math.min(days - 1, Math.floor(((at - span.from) / (span.to - span.from)) * days)))].push(i)
  })
  const most = Math.max(1, ...of.map((d) => d.length))
  const each = Math.max(NARROW, Math.min(WIDE, Math.floor(wide / most)))
  const room = Math.max(1, Math.floor(wide / each))
  return {
    each,
    cut: most > room ? room : null,
    at: of.flatMap((all, day) => {
      const shown = all.slice(-room)
      const [first, end] = [day * wide, (day + 1) * wide - each]
      // Its middle is at its time.
      const xs = shown.map((i) => ((ats[i] - span.from) / (span.to - span.from)) * width - each / 2)
      for (let i = 0; i < xs.length; i++) xs[i] = Math.max(xs[i], i ? xs[i - 1] + each : first)
      for (let i = xs.length - 1; i >= 0; i--) xs[i] = Math.min(xs[i], i === xs.length - 1 ? end : xs[i + 1] - each)
      return shown.map((i, n) => ({ i, x: Math.round(xs[n]) }))
    }),
  }
}
