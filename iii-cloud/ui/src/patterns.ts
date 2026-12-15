// Logs Explore's logic, apart from its rendering: a line's pattern (its words with the parts that change masked),
// the patterns of the lines the page read, which of them are new since a deployment went live, and the note that
// says the counts are of a sample. Pure: no reads, so a test pins each rule.

import type { LogLine } from './follow'
import { plain } from './loglines'
import { plural } from './model'

const RANK: Record<string, number> = { debug: 0, info: 1, warn: 2, error: 3 }

/**
 * A line's pattern: what it says with the parts that change from one line to the next replaced by placeholders, so
 * "timeout after 5s for 7f3a9c1e…" and "timeout after 12s for 91bc04d2…" are one. Quoted strings first (they hold ids
 * and numbers), then ids, hashes, durations and numbers.
 */
export function patternOf(message: string): string {
  return (
    plain(message)
      // A quote opens after a space or a bracket and closes before one: the apostrophe of "can't" is a letter.
      .replace(/"[^"\n]*"|(?<![\p{L}\p{N}])'[^'\n]*'(?![\p{L}\p{N}])/gu, '"…"')
      .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, '<id>')
      .replace(/\b0x[0-9a-f]+\b|\b(?=[0-9a-f]*\d)[0-9a-f]{8,}\b/gi, '<hex>')
      .replace(/\b\d+(?:\.\d+)?(?:ms|µs|us|ns|s|m|h)\b/g, '<duration>')
      // ponytail: every number is one placeholder, so "status 500" and "status 404" are one pattern; a pattern that
      // keeps its status code is the upgrade if it shows.
      .replace(/\b\d+(?:\.\d+)*\b/g, '<n>')
      .trim()
  )
}

/** The placeholders `patternOf` writes, to draw them apart from the words around them. */
export const PLACEHOLDER = /(<id>|<hex>|<duration>|<n>|"…")/

/** What makes two lines one pattern: the same words, level, source, worker and group. */
export const foldKey = (l: LogLine) =>
  [l.level ?? 'info', l.source ?? '', l.worker ?? '', l.group ?? '', patternOf(l.message)].join('|')

export type Pattern = {
  key: string
  template: string
  /** One of its lines: the level, source, worker and group of the pattern. */
  head: LogLine
  /** Its lines, in the order they were read (newest first). */
  lines: LogLine[]
  /** Every worker its lines came from. */
  workers: string[]
  /** The time of its oldest and newest line, when they carry one. */
  first?: string
  last?: string
}

const byTime = (a: string | undefined, b: string | undefined) => Date.parse(a ?? '') - Date.parse(b ?? '')

/** The lines grouped by `foldKey`: the most severe level first, then the most lines, then by its words. */
export function patternsOf(lines: readonly LogLine[]): Pattern[] {
  const by = new Map<string, Pattern>()
  for (const line of lines) {
    const key = foldKey(line)
    const p = by.get(key)
    if (p) p.lines.push(line)
    else by.set(key, { key, template: patternOf(line.message), head: line, lines: [line], workers: [] })
  }
  for (const p of by.values()) {
    p.workers = [...new Set(p.lines.flatMap((l) => (l.worker ? [l.worker] : [])))].sort()
    const times = p.lines.flatMap((l) => (l.time ? [l.time] : [])).sort(byTime)
    p.first = times[0]
    p.last = times.at(-1)
  }
  return [...by.values()].sort(
    (a, b) =>
      (RANK[b.head.level ?? 'info'] ?? 1) - (RANK[a.head.level ?? 'info'] ?? 1) ||
      b.lines.length - a.lines.length ||
      a.template.localeCompare(b.template),
  )
}

/**
 * The patterns that are new since a deployment went live: those none of the lines before it (`before`) has.
 * `null` when there is nothing to say (no deployment to measure from, or its lines are older than iii cloud keeps).
 */
export function newSince(patterns: readonly Pattern[], before: readonly LogLine[] | null): Set<string> | null {
  if (!before) return null
  const seen = new Set(before.map(foldKey))
  return new Set(patterns.filter((p) => !seen.has(p.key)).map((p) => p.key))
}

/**
 * "Counts in the newest 100 of 2,340 lines" when the page read fewer lines than the window holds; null when it read
 * them all (or does not know how many there are).
 */
export function sampleNote(read: number, total: number | null): string | null {
  if (total === null || read >= total) return null
  return `Counts in the newest ${read.toLocaleString('en-US')} of ${total.toLocaleString('en-US')} lines`
}

/** "5 lines" for a pattern's count. */
export const linesOf = (n: number) => plural(n, 'line')

/** The lines of each of `n` equal buckets from `from` to `to` (ms); a line outside them is in none. */
export function buckets(lines: readonly LogLine[], from: number, to: number, n = 24): number[] {
  const out = new Array<number>(n).fill(0)
  const step = (to - from) / n
  if (!(step > 0)) return out
  for (const l of lines) {
    const i = Math.floor((Date.parse(l.time ?? '') - from) / step)
    if (i >= 0 && i < n) out[i]++
    else if (i === n) out[n - 1]++
  }
  return out
}
