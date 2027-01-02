/** Which version is where: what served at a moment, the way back, and what one environment has that another lacks. */

import type { Bars, Commit, Deployment, Env, Project } from './api'
import { and, lasting } from './words'

export const GOING: ReadonlySet<string> = new Set(['queued', 'in_progress'])
export const isGoing = (d: Deployment | null): boolean => !!d && GOING.has(d.status)

/** Every version that ever served, newest first. */
export const wentLive = (all: readonly Deployment[]): Deployment[] =>
  all
    .filter((d) => d.finishedAt !== null && (d.status === 'ready' || d.current))
    .sort((a, b) => (b.finishedAt as number) - (a.finishedAt as number))

/** What served at a moment. null: nothing did, or it is older than what was read. */
export const servedAt = (all: readonly Deployment[], at: number): Deployment | null =>
  wentLive(all).find((d) => (d.finishedAt as number) <= at) ?? null

/** The change before a moment, when it is near enough to be worth a word. */
export function changeBefore(all: readonly Deployment[], at: number, within: number): Deployment | null {
  const d = servedAt(all, at)
  return d && at - (d.finishedAt as number) <= within ? d : null
}
/** The versions that went live in the time in which it began, oldest first: which came first nobody can say. */
export const wentIn = (all: readonly Deployment[], at: number, loose: number): Deployment[] =>
  wentLive(all)
    .filter((d) => (d.finishedAt as number) >= at && (d.finishedAt as number) < at + loose)
    .reverse()
/** `It began in the same 15 minutes in which #57 went live.` Both are facts, and neither is said to come of the other. */
export const sameText = (them: readonly Deployment[], loose: number): string =>
  `It began in the same ${lasting(loose).replace(/^1 /, '')} in which ${and(them.map((d) => `#${d.number}`))} went live.`
/** `It began 16 minutes after #57 went live.` `loose`: or so much later. */
export function beganText(all: readonly Deployment[], at: number, within: number, loose = 0): string | null {
  const them = wentIn(all, at, loose)
  if (them.length) return sameText(them, loose)
  const d = changeBefore(all, at, within)
  return d && `It began ${lasting(at - (d.finishedAt as number))} after #${d.number} went live.`
}

/** What serves, and the version a person goes back to. */
export interface Back {
  serving: Deployment
  target: Deployment
  /** How long the target served before the next one came. */
  served: number | null
}

/** What stands in the way of going back: a version on its way, or one that waits, as iii cloud's own page has it. */
export const inTheWay = (all: readonly Deployment[]): Deployment | null =>
  all.find((d) => isGoing(d) || d.status === 'needs_action') ?? null

/** Every version a person can go back to: the ones that went live before the one serving, newest first. */
export const backTo = (all: readonly Deployment[]): Deployment[] => {
  const serving = all.find((d) => d.current)
  return serving ? all.filter((d) => d.status === 'ready' && !d.current && d.number < serving.number) : []
}

/** Whether it brought an older one back: a way back that failed and was tried again is a `retry`; a `redeploy` moves what serves. */
export const isBackAgain = (d: Deployment | null | undefined): boolean => !!d?.rollbackOf && d.type !== 'redeploy'

/** What a version runs, by its id: one that is back runs what an older one did. */
function runs(all: readonly Deployment[], d: Deployment): string {
  const of = all.find((x) => x.id === d.rollbackOf && x.number < d.number)
  return of ? runs(all, of) : (d.rollbackOf ?? d.id)
}
/**
 * Why nobody is led back to a version, whatever the counts say: what serves runs the same, or somebody went back from
 * it when it served last.
 */
export function leftOf(all: readonly Deployment[], d: Deployment): string | null {
  const [live, same] = [wentLive(all), (x: Deployment) => runs(all, x) === runs(all, d)]
  const serving = all.find((x) => x.current)
  if (serving && same(serving)) return `#${serving.number} is #${d.number} again.`
  const i = live.findIndex(same)
  return isBackAgain(live[i - 1]) ? `Somebody went back from #${live[i].number}.` : null
}

/** The way back to a version; when none is named to the newest one that nobody left, or the newest where there is none. */
export function wayBack(all: readonly Deployment[], id?: string): Back | null {
  const serving = all.find((d) => d.current)
  const them = backTo(all)
  const target = id ? them.find((d) => d.id === id) : (them.find((d) => !leftOf(all, d)) ?? them[0])
  if (!serving || !target || inTheWay(all)) return null
  const next = wentLive(all)
    .filter((d) => (d.finishedAt as number) > (target.finishedAt ?? Number.POSITIVE_INFINITY))
    .pop()
  const served = next ? (next.finishedAt as number) - (target.finishedAt as number) : 0
  return { serving, target, served: served > 0 ? served : null }
}

/** What served when a version was made: the one it is compared with. */
export const beforeIt = (all: readonly Deployment[], d: Deployment): Deployment | null =>
  wentLive(all).find((x) => x.id !== d.id && (x.finishedAt as number) <= (d.startedAt ?? d.createdAt)) ?? null

/** iii cloud gives so many at once. */
const PAGE = 20
/** Whether these are all there ever were: only then is one that isn't among them one that never was. */
export const isWhole = (all: readonly Deployment[]): boolean => all.length < PAGE || all[all.length - 1].number === 1

/** The one before a version that is known by its id. */
export const versionBefore = (all: readonly Deployment[], id: string | undefined): Deployment | null => {
  const it = all.find((d) => d.id === id)
  return it ? beforeIt(all, it) : null
}

/**
 * Whether what a person saw still holds: what serves and what they go back to
 * are the same, and nothing else is on its way. The words when it isn't.
 * `older`: the one they go back to, read by itself where `now` begins after it.
 */
export function movedOn(seen: Back, now: readonly Deployment[], older: Deployment | null = null): string | null {
  const serving = now.find((d) => d.current)
  if (serving?.id !== seen.serving.id) {
    return serving ? `#${serving.number} serves now, not #${seen.serving.number}` : 'Nothing serves now'
  }
  const next = now.find((d) => isGoing(d) || d.status === 'needs_action')
  if (next) return isGoing(next) ? `#${next.number} is on its way` : `#${next.number} waits for an answer`
  const target = now.find((d) => d.id === seen.target.id) ?? older
  return target?.status === 'ready' ? null : `#${seen.target.number} can’t come back any more`
}

// ── From one environment to another ─────────────────────────────────────────

/** Production first, then the ones a version reaches before it, by name. */
export const inOrder = (envs: readonly Env[]): Env[] => {
  const rank = (e: Env) => (e.production ? 0 : /^(stag|preprod|pre-prod|uat|qa)/i.test(e.name) ? 1 : 2)
  return [...envs].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
}

/** A version that runs in one environment and not yet in production. */
export interface Ready {
  project: Project
  from: Env
  to: Env
}

/** The commit an environment runs. A way back runs an older one on purpose. */
const shaOf = (e: Env): string | null => e.current?.sha ?? null

/** What production lacks: the first environment before it with something newer. */
export function aheadOf(project: Project): Ready | null {
  const [to, ...rest] = inOrder(project.envs)
  if (!to?.production || !to.current || !shaOf(to) || to.current.finishedAt === null) return null
  for (const from of rest) {
    const at = from.current?.finishedAt ?? null
    if (from.production || from.status !== 'active' || !shaOf(from) || at === null) continue
    if (shaOf(from) !== shaOf(to) && at > to.current.finishedAt && from.current?.type !== 'rollback') {
      return { project, from, to }
    }
  }
  return null
}

/** The same, when there is nothing else to wait for: a version on its way there, or held, is the news and not what comes after it. */
export function readyOf(project: Project): Ready | null {
  const ready = aheadOf(project)
  const latest = ready?.to.latest
  return latest && (isGoing(latest) || latest.status === 'needs_action') ? null : ready
}

/** The environments before production that lack what production runs: it went up without passing there. */
export function skipped(commits: readonly Commit[], project: Project): Env[] {
  const [to, ...rest] = inOrder(project.envs)
  const i = to?.production ? commits.findIndex((c) => c.sha === shaOf(to)) : -1
  if (i < 0) return []
  return rest.filter((e) => shaOf(e) !== null && placeOf(commits, i, e) === 'missing')
}

/** What a commit is in an environment. */
export type Place = 'serves' | 'has' | 'coming' | 'missing' | 'failed' | 'unknown'

/** One commit across a project's environments. `commits` is the longest branch, newest first. */
export function placeOf(commits: readonly Commit[], i: number, env: Env): Place {
  const at = (d: Deployment | null) => (d?.sha ? commits.findIndex((c) => c.sha === d.sha) : -1)
  const serving = at(env.current)
  if (serving === i) return 'serves'
  if (serving >= 0 && i > serving) return 'has'
  const next = at(env.latest)
  if (next >= 0 && i >= next) {
    if (isGoing(env.latest) || env.latest?.status === 'needs_action') return 'coming'
    if (env.latest?.status === 'failed' && i === next) return 'failed'
  }
  // What serves is older than the list goes: then this one isn't there.
  if (serving < 0) return env.current?.sha ? 'missing' : env.current ? 'unknown' : 'missing'
  return 'missing'
}

/** How far through its day a mark stands, 0 to 1; null outside. */
export function fraction(at: number, from: number, to: number): number | null {
  const f = (at - from) / (to - from)
  return f >= 0 && f <= 1 ? f : null
}

/** The versions that went live, or tried to, inside a day: the marks of its axis. */
export const marksIn = (all: readonly Deployment[], bars: Pick<Bars, 'from'>, to: number): Deployment[] =>
  all.filter((d) => {
    const at = d.finishedAt ?? (isGoing(d) ? to : null)
    return at !== null && at >= bars.from && at <= to && ['ready', 'failed', 'in_progress', 'queued'].includes(d.status)
  })
