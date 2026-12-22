/** A file's patch, as rows that know their lines in both files. */

import type { Thread } from './api'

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
      const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(text)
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

/** The row a line of a file is in, or -1. */
export const rowAt = (rows: readonly Row[], line: number | null, side: 'LEFT' | 'RIGHT'): number =>
  line === null
    ? -1
    : rows.findIndex((r) => (side === 'LEFT' ? r.before === line && r.kind !== 'new' : r.after === line))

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
  for (const cut of cuts) if (cut >= 0 && cut < rows.length) at.set(cut, [])
  for (const t of threads) {
    const row = t.outdated ? -1 : rowAt(rows, t.line, t.side)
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
