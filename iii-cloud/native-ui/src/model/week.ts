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
export function weekOf(all: readonly { env: Env; sent: readonly Sent[] }[]): WeekTold {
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
  const fixed = failed.map((f) => {
    const next = live.find((b) => b.env.id === f.env.id && b.sent.n > f.sent.n)
    return next ? next.sent.at - f.sent.at : null
  })
  const open = fixed.filter((ms) => ms === null).length
  const when = fixed.every((ms) => ms !== null && ms < DAY) ? 'within a day' : 'since'
  const how = !open
    ? `${failed.length > 1 ? 'each ' : ''}fixed ${when}`
    : `${open < failed.length ? `${open} not` : open > 1 ? 'none' : 'not'} fixed yet`
  const parts = [
    failed.length ? `${failed.length} failed, ${how}.` : live.length ? 'None failed.' : null,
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
    title: live.length ? `${live.length} went live` : 'Nothing went live',
    detail: parts.filter((x) => x).join(' '),
  }
}

/** How far from the left each bar stands: at its time, or beside the one before it where that place is taken. */
export function laid(
  ats: readonly number[],
  span: { from: number; to: number },
  width: number,
  each: number,
): number[] {
  const end = width - each
  const xs = ats.map((at) => Math.round(((at - span.from) / (span.to - span.from)) * end))
  for (let i = 0; i < xs.length; i++) xs[i] = Math.max(xs[i], i ? xs[i - 1] + each : 0)
  for (let i = xs.length - 1; i >= 0; i--) xs[i] = Math.min(xs[i], i === xs.length - 1 ? end : xs[i + 1] - each)
  return xs
}
