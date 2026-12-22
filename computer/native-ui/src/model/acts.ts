/** What was done, newest first, put together the way a person tells it. */
import type { Act, Machine } from './api'
import { isPointed, MINUTE, spotOf, wentNowhere } from './words'

/** The same act comes twice, as it lands and once the screen settled: the later one stands. */
export function withAct(acts: readonly Act[], act: Act): Act[] {
  const known = acts.findIndex((a) => a.id === act.id)
  if (known >= 0) {
    // An answer from before the event is older than it.
    if (acts[known].settled && !act.settled) return acts as Act[]
    return acts.map((a, i) => (i === known ? act : a))
  }
  const after = acts.findIndex((a) => a.at <= act.at)
  return after < 0 ? [...acts, act] : [...acts.slice(0, after), act, ...acts.slice(after)]
}

/** Two lists of the same journal as one: where both have an act, the settled one. */
export const merged = (acts: readonly Act[], more: readonly Act[]): Act[] =>
  more.reduce<Act[]>((all, act) => withAct(all, act), [...acts])

/** How far apart two clicks still are the same place: a finger's width on a screen. */
const NEAR = 0.03

function samePlace(a: Act, b: Act, machine?: Machine): boolean {
  if (a.action !== b.action || a.computer !== b.computer) return false
  if (a.target || b.target) return a.target?.name === b.target?.name && a.target?.role === b.target?.role
  const [p, q] = [spotOf(a, machine), spotOf(b, machine)]
  if (!p || !q) return !p && !q && a.keys.join() === b.keys.join()
  return Math.hypot(p.x - q.x, p.y - q.y) <= NEAR
}

/** Acts told as one: the same thing at the same place, and nothing changed. */
export interface Group {
  /** The newest of them. */
  act: Act
  count: number
}

export function groups(acts: readonly Act[], machineOf: (computer: string) => Machine | undefined): Group[] {
  const all: Group[] = []
  for (const act of acts) {
    const last = all[all.length - 1]
    if (last && wentNowhere(act) && wentNowhere(last.act) && samePlace(last.act, act, machineOf(act.computer))) {
      all[all.length - 1] = { act: last.act, count: last.count + 1 }
    } else all.push({ act, count: 1 })
  }
  return all
}

/** The how-manieth time an act went nowhere at the same place, counted from the first. */
export function timesNowhere(acts: readonly Act[], act: Act, machine?: Machine): number {
  if (!wentNowhere(act)) return 1
  let times = 1
  for (const older of acts.slice(acts.indexOf(act) + 1)) {
    if (older.computer !== act.computer) continue
    if (!wentNowhere(older) || !samePlace(act, older, machine)) break
    times++
  }
  return times
}

export interface Stuck {
  /** The newest of them. */
  act: Act
  count: number
  /** All of them clicks. */
  clicks: boolean
}

/** From how many acts without an effect on somebody is stuck. */
export const STUCK = 3
/** After this long nobody is trying any more. */
const STILL_TRYING = 15 * MINUTE

/** The last acts of one computer changed nothing, and it wasn't long ago. */
export function stuckOn(acts: readonly Act[], computer: string, now: number): Stuck | null {
  const last: Act[] = []
  for (const act of acts) {
    if (act.computer !== computer || (!act.settled && !last.length)) continue
    if (act.action === 'move') continue
    if (!wentNowhere(act)) break
    last.push(act)
  }
  if (last.length < STUCK || now - last[0].at > STILL_TRYING) return null
  return { act: last[0], count: last.length, clicks: last.every(isPointed) }
}

/** `3 clicks`, `The last 3 clicks`: what a stuck one tried. */
export const triedText = (s: Stuck): string => `${s.count} ${s.clicks ? 'clicks' : 'actions'}`

/** One after another on one computer, with no long pause, for one conversation: a piece of work. */
export interface Stretch {
  id: string
  computer: string
  from: number
  to: number
  /** Newest first, as every list here. */
  acts: Act[]
  conversation: Act['conversation']
  run: string | null
  /** It ended without getting anywhere. */
  stuck: boolean
}

const PAUSE = 10 * MINUTE

export function stretches(acts: readonly Act[]): Stretch[] {
  const open = new Map<string, Stretch>()
  const all: Stretch[] = []
  for (const act of acts) {
    const last = open.get(act.computer)
    const same =
      last && last.from - act.at <= PAUSE && last.conversation?.id === act.conversation?.id && last.run === act.run
    if (last && same) {
      last.from = act.at
      last.acts.push(act)
      continue
    }
    const next: Stretch = {
      id: act.id,
      computer: act.computer,
      from: act.at,
      to: act.at,
      acts: [act],
      conversation: act.conversation,
      run: act.run,
      stuck: false,
    }
    open.set(act.computer, next)
    all.push(next)
  }
  for (const s of all) s.stuck = s.acts.length >= STUCK && s.acts.slice(0, STUCK).every(wentNowhere)
  return all
}

/** The part of the screen to show for an act: around its place, near enough to read. */
export const NEAR_IT = 0.5

/** What the bars of a strip are, oldest first: at least this many places, so few acts are not a wall. */
export const strip = (acts: readonly Act[], places: number): (Act | null)[] => {
  const shown = acts.slice(0, places).reverse()
  return [...Array.from({ length: Math.max(0, places - shown.length) }, () => null), ...shown]
}
