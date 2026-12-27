/** One error: the calls that led to it, its fields, and what sets it apart from another. */

import type { JsonObject, StepItem } from '@iii-dev/native-ui'
import type { Bundle, Occurrence, Span } from './api'
import { type Clock, clockTime, count, tookText } from './time'

/** The call that failed, and those it was made in, the outermost first. */
export function chainOf(bundle: Bundle): Span[] {
  const byId = new Map(bundle.spans.map((s) => [s.id, s]))
  const failed =
    byId.get(bundle.originId) ?? bundle.spans.find((s) => s.failed) ?? bundle.spans[bundle.spans.length - 1]
  const chain: Span[] = []
  for (let s: Span | undefined = failed; s && !chain.includes(s); s = s.parent ? byId.get(s.parent) : undefined) {
    chain.unshift(s)
  }
  if (chain.length > 1 || !failed) return chain
  // Its parents were not kept: what ran around it, by when it began.
  return [...bundle.spans]
    .filter((s) => s.from <= failed.from && s !== failed)
    .sort((a, b) => a.from - b.from)
    .concat(failed)
}

const nameOf = (s: Span) => s.fn ?? s.name.replace(/^execute /, '')
const MOST = 8

/** What led to an error, step by step; the last one is the one that failed. */
export function stepsOf(bundle: Bundle, clock: Clock): StepItem[] {
  const chain = chainOf(bundle)
  const shown = chain.length > MOST ? [...chain.slice(0, 2), ...chain.slice(2 - MOST)] : chain
  const steps = shown.map((s, i): StepItem => {
    const last = i === shown.length - 1
    const took = tookText(Math.max(0, s.to - s.from))
    return {
      title: last ? `${nameOf(s)}, after ${took}` : nameOf(s),
      detail: last ? clip(s.said ?? s.worker, 300) : s.worker,
      end: clockTime(clock, s.from),
      state: last ? 'failed' : 'done',
    }
  })
  if (shown.length < chain.length) {
    steps.splice(2, 0, { title: `${count(chain.length - shown.length, 'more call')} in between`, state: 'done' })
  }
  return steps
}

/** A field as a value: the numbers an attribute holds as text are numbers again. */
const plain = (v: unknown): unknown =>
  typeof v === 'string' && /^-?(0|[1-9]\d{0,14})(\.\d+)?$/.test(v) ? Number(v) : v

/** The beginning of a text that may be long. */
export const clip = (text: string, most: number): string => (text.length > most ? `${text.slice(0, most)}…` : text)

export const fieldsOf = (bundle: Bundle): JsonObject =>
  Object.fromEntries(Object.entries(bundle.fields).map(([k, v]) => [k, plain(v)])) as JsonObject

/** The fields as they are drawn: the worker keeps up to 4 KB of each, and there may be hundreds. */
export const fieldsShown = (bundle: Bundle): JsonObject =>
  Object.fromEntries(
    Object.entries(fieldsOf(bundle)).map(([k, v]) => [k, typeof v === 'string' ? clip(v, 1000) : v]),
  ) as JsonObject

/** Fields that are another in every error: a difference there says nothing. */
const OWN = /(^|[._-])(id|ids|uuid|trace|span|time|timestamp|duration|pid|thread)$/i

/** What two errors are compared by. */
export function shapeOf(error: Occurrence, bundle: Bundle | null): JsonObject {
  const fields = bundle ? Object.entries(fieldsOf(bundle)).filter(([k]) => !OWN.test(k)) : []
  const failed = bundle && chainOf(bundle).pop()
  return Object.fromEntries([
    ...fields,
    ...(error.version ? [['worker', error.version]] : []),
    ...(failed ? [['took', tookText(Math.max(0, failed.to - failed.from))]] : []),
    ['said', error.message],
  ]) as JsonObject
}

/** Two errors side by side, over what both of them kept. */
export function apart(a: JsonObject, b: JsonObject, whole: boolean): { before: JsonObject; after: JsonObject } {
  if (whole) {
    // What it said is what the fields say, in words: it counts when nothing else tells them apart.
    const rest = ({ said: _, ...others }: JsonObject) => others
    return isSame(rest(a), rest(b)) ? { before: a, after: b } : { before: rest(a), after: rest(b) }
  }
  // Of one of them only the words are left: comparing the rest would call every field new.
  const keys = Object.keys(a).filter((k) => k in b)
  const only = (o: JsonObject) => Object.fromEntries(keys.map((k) => [k, o[k]])) as JsonObject
  return { before: only(a), after: only(b) }
}

/**
 * Two texts from a little before where they part, when they are long: what
 * makes them different is what has to be seen.
 */
export function parted(a: string, b: string, most = 400): [string, string] {
  if (a.length <= most && b.length <= most) return [a, b]
  // The first letter that differs, by halves: a text may have 64 thousand.
  let [same, not] = [0, Math.min(a.length, b.length) + 1]
  while (not - same > 1) {
    const half = (same + not) >> 1
    if (a.slice(0, half) === b.slice(0, half)) same = half
    else not = half
  }
  const from = Math.max(0, same - 40)
  const part = (t: string) => `${from ? '…' : ''}${clip(t.slice(from), most)}`
  return [part(a), part(b)]
}

/** The two sides with their long texts cut to where they part. */
export function drawn(sides: { before: JsonObject; after: JsonObject }): { before: JsonObject; after: JsonObject } {
  const [before, after] = [{ ...sides.before }, { ...sides.after }]
  for (const k of new Set([...Object.keys(before), ...Object.keys(after)])) {
    const [a, b] = [before[k], after[k]]
    if (typeof a === 'string' && typeof b === 'string') [before[k], after[k]] = parted(a, b)
    else if (typeof a === 'string') before[k] = clip(a, 400)
    else if (typeof b === 'string') after[k] = clip(b, 400)
  }
  return { before, after }
}

export const isSame = (a: JsonObject, b: JsonObject): boolean => {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)])
  return [...keys].every((k) => JSON.stringify(a[k]) === JSON.stringify(b[k]))
}

export const logText = (bundle: Bundle, clock: Clock): string =>
  bundle.logs.map((l) => `${clockTime(clock, l.at)} ${l.level.padEnd(5)} ${l.text}`).join('\n')

/** All of it as text, to paste somewhere. */
export function wholeText(head: string, error: Occurrence, bundle: Bundle | null, clock: Clock): string {
  const parts = [head, error.message]
  if (error.traceId) parts.push(`trace ${error.traceId}`)
  if (bundle) {
    const steps = stepsOf(bundle, clock).map(
      (s) => `- ${[s.end, s.title].filter(Boolean).join(' ')}${s.detail ? ` (${s.detail})` : ''}`,
    )
    if (steps.length) parts.push(`What led to it:\n${steps.join('\n')}`)
    if (Object.keys(bundle.fields).length) parts.push(`Its fields:\n${JSON.stringify(fieldsOf(bundle), null, 2)}`)
    if (bundle.logs.length) parts.push(`Its log:\n${logText(bundle, clock)}`)
  }
  return parts.join('\n\n')
}
