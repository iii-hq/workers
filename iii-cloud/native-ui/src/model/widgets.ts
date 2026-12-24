/** What a widget on Home is about when nobody chose, where it leads, and the few things it says. */

import type { JsonObject } from '@iii-dev/native-ui'
import { type Bars, type Deployment, type Env, list } from './api'
import { type Fresh, isCounted, sum } from './day'
import { failedText, missingOf, type Need } from './needs'
import type { Rect } from './png'
import { bandAt, type Speed } from './speed'
import { MINUTE, many } from './words'

/**
 * The environment a widget is about: the one chosen, and none when that one is gone; without a choice the one that
 * needs a look, then the busiest in production.
 */
export function aboutOf(
  chosen: string | null,
  envs: readonly Env[],
  needs: readonly Need[],
  fits: (e: Env) => boolean = () => true,
): Env | null {
  if (chosen) return envs.find((e) => e.id === chosen) ?? null
  const able = envs.filter(fits)
  const need = needs.find((n) => n.kind !== 'ready' && able.some((e) => e.id === n.env.id))
  return (
    able.find((e) => e.id === need?.env.id) ??
    [...able].sort(
      (a, b) => Number(b.production) - Number(a.production) || sum(b.bars.requests) - sum(a.bars.requests),
    )[0] ??
    null
  )
}

export interface Door {
  text: string
  page: string
  params: JsonObject
}
/** Where a need is answered. A widget changes nothing: the page it opens has the hold, or the field. */
export function doorOf(n: Need, back: Deployment | null): Door {
  const env = n.env.id
  const version = { env, id: n.deployment?.id ?? '' }
  switch (n.kind) {
    case 'changed':
    case 'off':
    case 'part':
      return { text: 'Look closer', page: 'env', params: { id: env } }
    case 'failing':
      return back
        ? { text: `Back to #${back.number}…`, page: 'back', params: { env } }
        : { text: 'Look closer', page: 'env', params: { id: env } }
    case 'held': {
      const secrets = n.deployment ? missingOf(n.deployment).length : 0
      const text = secrets === 1 ? 'Give the value…' : secrets ? 'Give the values…' : 'See what it asks'
      return { text, page: 'deploy', params: version }
    }
    case 'back':
      return { text: 'See what came back', page: 'agent', params: { id: n.agent?.handoff ?? '' } }
    case 'question':
      return { text: 'Answer…', page: 'agent', params: { id: n.agent?.handoff ?? '' } }
    case 'failed':
      return { text: 'See why', page: 'deploy', params: version }
    case 'ready':
      return { text: 'See them', page: 'versions', params: { project: n.env.projectId } }
  }
}

/** `57 of 1,088 failed, #57 serves`. `fresh`: they may all have been before that one came. */
export function dayText(e: Env, bars: Bars, fresh: Fresh | null = null): string {
  if (!isCounted(bars)) return e.status === 'stopped' ? 'It is off' : 'Its visits aren’t counted'
  const said = failedText(bars) ?? many(sum(bars.requests), 'request')
  return e.current
    ? `${said}, #${e.current.number} ${fresh ? (fresh.quiet ? 'came since' : 'just came') : 'serves'}`
    : said
}

/** Twenty in a row, five rows: a small widget is wider than it is tall. */
const ROW = 20
/**
 * A hundred marks as wide as their place, the fastest first: whole within 0.3 s, only an edge for the ones that took
 * longer, and the ones past 1.2 s apart from those, so that they have a color of their own.
 */
export function marksOf(s: Speed, width: number, height: number) {
  const [x, y] = [width / ROW, Math.min(Math.floor(height / 5), 16)]
  const out = { height: y * 5, quick: [] as Rect[], slow: [] as Rect[], late: [] as Rect[] }
  for (let n = 0; n < 100; n++) {
    const band = bandAt(s, n + 1)
    const box = { x: (n % ROW) * x, y: Math.floor(n / ROW) * y, w: x - 2, h: y - 3 }
    if (band < 2) out.quick.push(box)
    else (band === 2 ? out.slow : out.late).push({ ...box, edge: 1.5 })
  }
  return out
}

// ── A queue, as this device saw it ──────────────────────────────────────────

/** When it was read, and how many waited. */
export type Seen = readonly [at: number, waiting: number]
const SLOT = 5 * MINUTE
export const SLOTS = 24
export const readSeen = (raw: unknown): Seen[] =>
  list(raw).flatMap((v) => {
    const [at, waiting] = list(v)
    return typeof at === 'number' && typeof waiting === 'number' ? [[at, waiting] as const] : []
  })
/** With the newest reading; what is older than two hours is let go. */
export const seenNow = (seen: readonly Seen[], next: Seen): Seen[] =>
  [...seen.filter(([at]) => at !== next[0] && at > next[0] - SLOTS * SLOT), next].sort((a, b) => a[0] - b[0])
/** Two hours by five minutes, nothing where nobody looked; null: too few to say how it grew. iii cloud keeps only its last reading. */
export function grownOf(seen: readonly Seen[], now: number): (number | null)[] | null {
  const out: (number | null)[] = Array.from({ length: SLOTS }, () => null)
  for (const [at, waiting] of seen) {
    const i = SLOTS - 1 - Math.floor((now - at) / SLOT)
    if (i >= 0 && i < SLOTS) out[i] = waiting
  }
  return out.filter((n) => n !== null).length < 3 ? null : out
}

/** How many of these fit one under the other, each a line of its own and two of words at most. */
export function fitting(texts: readonly string[], width: number, height: number): number {
  let left = height
  const n = texts.findIndex((t) => {
    left -= 22 + 16 * Math.min(2, Math.ceil((t.length * LETTER) / width))
    return left < 0
  })
  return Math.max(1, n < 0 ? texts.length : n)
}
/** One of the code face, in dp. */
const LETTER = 6.8

/**
 * The apps' cells leave a widget from 86 to 106 dp of height, and twice that and a gap for the large: where it is
 * little, its lines stand close together.
 */
export const isLow = (height: number): boolean => height < 108

/** Between a title of one or two lines and a row of buttons, how many lines of detail there is room for. */
export function detailLines(title: string, box: { w: number; h: number }): number {
  const lines = Math.min(2, Math.ceil((title.length * 7.6) / box.w))
  const gaps = isLow(box.h) ? 0 : 8
  return Math.max(0, Math.min(2, Math.floor((box.h - 32 - 20 * lines - gaps) / 16)))
}

/** How many of `n` lanes there is room for: all, or as many as leave a line to count the others. */
export const lanesIn = (n: number, height: number, lane: number): number =>
  n * lane <= height ? n : Math.max(1, Math.floor((height - 16) / lane))

/** A line of a large number is this much of its size. */
const TALL = 1.1
/** How large a number may be, the largest first. */
const LARGE = [40, 36, 32, 28] as const
/** Under the words in a vessel, and between what stands in it and its line. */
const EDGE = 3
export interface Vessel {
  /** How large the number is, and how many lines the words have. */
  size: number
  lines: number
  /** How many of the two stand over the line, the number first; the others are inside. */
  over: 0 | 1 | 2
}
/**
 * Where the number and the words of a vessel stand, so that its line crosses neither: both inside, both over it, or
 * the number over it and the words inside. `level`: how high the line is, of `height`; `lines`: how many the words
 * would have. They keep all of them as long as the number is still a large one.
 */
export function vesselOf(height: number, level: number, lines: number): Vessel {
  for (let n = lines; n > 0; n--)
    for (const size of LARGE) {
      const [number, words] = [size * TALL, 16 * n]
      if (level >= number + words + 2 * EDGE) return { size, lines: n, over: 0 }
      if (level >= words + 2 * EDGE && height - level >= number) return { size, lines: n, over: 1 }
      if (height - level >= number + words) return { size, lines: n, over: 2 }
    }
  return { size: LARGE[LARGE.length - 1], lines: 1, over: 0 }
}

/**
 * How tall the bars of a queue may be under its number and over what is said of it, each with its line; null: there
 * is no room for bars worth looking at, or none beside the number for its words.
 */
export function queueBars(count: string, box: { w: number; h: number }): number | null {
  const left = box.w - count.length * 0.62 * 32 - 8
  const tall = Math.floor(box.h - 32 * TALL - 2 * 16 - EDGE - (isLow(box.h) ? 0 : 12))
  return left < 52 || tall < 12 ? null : Math.min(44, tall)
}
