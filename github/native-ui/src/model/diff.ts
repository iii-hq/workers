/** A file's patch, as rows that know their lines in both files. */

import type { Remark, Thread } from './api'
import { fitting, LINE, ROOM, threadWeight } from './much'

export interface Row {
  text: string
  kind: 'hunk' | 'same' | 'new' | 'old' | 'note'
  before: number | null
  after: number | null
}

export function rowsOf(patch: string): Row[] {
  let [before, after] = [0, 0]
  return patch
    .replace(/\n$/, '')
    .split('\n')
    .map((text) => {
      const hunk = text[0] === '@' ? /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(text) : null
      if (hunk) {
        before = Number(hunk[1])
        after = Number(hunk[2])
        return { text, kind: 'hunk', before: null, after: null }
      }
      if (text[0] === '+') return { text, kind: 'new', before: null, after: after++ }
      if (text[0] === '-') return { text, kind: 'old', before: before++, after: null }
      if (text[0] === '\\') return { text, kind: 'note', before: null, after: null }
      return { text, kind: 'same', before: before++, after: after++ }
    })
}

/** The numbers of the last rows of a hunk that ends at `line` of one side; the other side's are not known there. */
export function numbersTo(
  rows: readonly string[],
  line: number | null,
  side: 'LEFT' | 'RIGHT',
): (number | null)[] | null {
  if (line === null) return null
  const other = side === 'RIGHT' ? '-' : '+'
  let at = line
  return rows
    .map((_, i) => rows[rows.length - 1 - i])
    .map((r) => (r[0] === other || r[0] === '\\' || at < 1 ? null : at--))
    .reverse()
}

/** Where a comment on a row goes; null on a hunk's title. */
export function placeOf(row: Row | undefined): { line: number; side: 'LEFT' | 'RIGHT' } | null {
  if (!row) return null
  if (row.after !== null) return { line: row.after, side: 'RIGHT' }
  return row.before !== null ? { line: row.before, side: 'LEFT' } : null
}

export const lineOf = (row: Row): string => {
  const at = placeOf(row)
  return at ? `line ${at.line}${at.side === 'LEFT' ? ' of the old file' : ''}` : ''
}

/** Finds the row a line of a file is in, or -1. */
export function finder(rows: readonly Row[]): (line: number | null, side: 'LEFT' | 'RIGHT') => number {
  const [before, after] = [new Map<number, number>(), new Map<number, number>()]
  rows.forEach((r, i) => {
    if (r.before !== null) before.set(r.before, i)
    if (r.after !== null) after.set(r.after, i)
  })
  return (line, side) => (line === null ? -1 : ((side === 'LEFT' ? before : after).get(line) ?? -1))
}

/** A comment that waits in a review, tied to what its line said when it was written. */
export interface Draft extends Remark {
  /** The commit that was read, and the line. */
  sha: string
  text: string
}

/** The drafts on the lines as they are now: a push moves lines. Those whose line is gone come apart. */
export function settle(
  drafts: readonly Draft[],
  head: string,
  patchOf: (path: string) => string | null,
): { at: Remark[]; lost: Draft[] } {
  const [at, lost]: [Remark[], Draft[]] = [[], []]
  for (const d of drafts) {
    const { path, side, body } = d
    if (d.sha === head) {
      at.push({ path, line: d.line, side, body })
      continue
    }
    const lines = rowsOf(patchOf(path) ?? '')
      .filter((r) => r.text === d.text && placeOf(r)?.side === side)
      .map((r) => placeOf(r)?.line as number)
      .sort((a, b) => Math.abs(a - d.line) - Math.abs(b - d.line))
    if (lines.length) at.push({ path, line: lines[0], side, body })
    else lost.push(d)
  }
  return { at, lost }
}

/** How many of the rows, from the first, a part of the page has room for, with what is said under them. */
export function rowsFor(
  rows: readonly Row[],
  at: ReturnType<typeof finder>,
  threads: readonly Thread[],
  room: number,
): number {
  const said = new Map<number, number>()
  for (const t of threads) {
    const row = t.outdated ? -1 : at(t.line, t.side)
    said.set(row, (said.get(row) ?? 0) + threadWeight(t))
  }
  let i = 0
  // What is said on one line comes in parts of its own.
  return fitting(rows, () => LINE + Math.min(said.get(i++) ?? 0, ROOM), room)
}

export interface Part {
  /** Its first row's index. */
  from: number
  rows: Row[]
  /** What is said under its last row. */
  threads: Thread[]
}

/** The rows cut where somebody spoke, or writes (`cuts`); threads on lines the patch does not show come apart. */
export function partsOf(
  rows: Row[],
  threads: readonly Thread[],
  cuts: readonly number[] = [],
): { parts: Part[]; elsewhere: Thread[] } {
  const at = new Map<number, Thread[]>()
  const elsewhere: Thread[] = []
  const find = finder(rows)
  for (const cut of cuts) if (cut >= 0 && cut < rows.length) at.set(cut, [])
  for (const t of threads) {
    const row = t.outdated ? -1 : find(t.line, t.side)
    if (row < 0) elsewhere.push(t)
    else at.set(row, [...(at.get(row) ?? []), t])
  }
  const parts: Part[] = []
  let from = 0
  for (const end of [...at.keys()].sort((a, b) => a - b)) {
    parts.push({ from, rows: rows.slice(from, end + 1), threads: at.get(end) ?? [] })
    from = end + 1
  }
  if (from < rows.length || !parts.length) parts.push({ from, rows: rows.slice(from), threads: [] })
  return { parts, elsewhere }
}

const LANGUAGES: Record<string, string> = {
  ts: 'ts',
  tsx: 'tsx',
  js: 'js',
  jsx: 'js',
  mjs: 'js',
  json: 'json',
  rs: 'rust',
  py: 'python',
  go: 'go',
  swift: 'swift',
  kt: 'kotlin',
  sh: 'sh',
  yaml: 'yaml',
  yml: 'yaml',
  toml: 'toml',
  sql: 'sql',
  md: 'md',
}
export const languageOf = (path: string): string | null =>
  LANGUAGES[path.slice(path.lastIndexOf('.') + 1).toLowerCase()] ?? null
