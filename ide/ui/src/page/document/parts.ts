/* A long document in parts that the console formats: its renderer takes a
   limited text at a time, of so many characters and elements, because the time
   it needs grows with the square of the length. A table that is too large for
   one part becomes a grid, which draws only the cells in view. */

import type { DelimitedTable } from '../delimited'
import { cutAt, FENCE } from './text'

export const PART_CHARS = 4_000
/** Cells of all tables in one part: each is two elements. */
const PART_CELLS = 400

export type DocumentPart = { kind: 'text'; text: string } | { kind: 'table'; table: DelimitedTable }

/** The second line of a table as the converter writes it. */
const TABLE_LINE = /^\|(?: --- \|)+$/

export function splitDocument(text: string, max: number = PART_CHARS): DocumentPart[] {
  const parts: DocumentPart[] = []
  let part = ''
  /** Spaces taken off a part that begins inside a list: four of them would
      make code of it. */
  let shift = 0
  let cells = 0
  const end = () => {
    if (part !== '') parts.push({ kind: 'text', text: part })
    part = ''
    cells = 0
  }
  for (const block of blocksOf(text)) {
    const found = tableOf(block)
    if (found !== null && !found.certain) {
      end()
      parts.push(...asWritten(block, max))
      continue
    }
    const size = found === null ? 0 : found.table.columns * (found.table.rows.length + 1)
    if (found !== null && (block.length > max || size > PART_CELLS || !found.even)) {
      end()
      parts.push({ kind: 'table', table: found.table })
      continue
    }
    for (const piece of block.length > max ? pieces(block, max) : [block]) {
      const indent = piece.length - piece.trimStart().length
      if (part !== '' && (part.length + piece.length + 2 > max || cells + size > PART_CELLS)) end()
      cells += size
      shift = part === '' ? indent : Math.min(shift, indent)
      part += (part === '' ? '' : '\n\n') + unindent(piece, shift)
    }
  }
  end()
  return parts
}

function unindent(piece: string, spaces: number): string {
  if (spaces === 0) return piece
  return piece
    .split('\n')
    .map((line) => line.slice(Math.min(spaces, line.length - line.trimStart().length)))
    .join('\n')
}

/** What stands between blank lines; a fence keeps its own. */
function blocksOf(text: string): string[] {
  const blocks: string[] = []
  let lines: string[] = []
  let fence = ''
  for (const line of text.split('\n')) {
    const mark = FENCE.exec(line)?.[1]
    if (mark !== undefined) {
      if (fence === '') fence = mark
      else if (mark.startsWith(fence)) fence = ''
    }
    if (line.trim() !== '' || fence !== '') lines.push(line)
    else if (lines.length > 0) {
      blocks.push(lines.join('\n'))
      lines = []
    }
  }
  if (lines.length > 0) blocks.push(lines.join('\n'))
  return blocks
}

/** A block that is too long by itself, cut between lines. A fence stays whole
    and is shown as it is written. */
function pieces(block: string, max: number): string[] {
  if (FENCE.test(block)) return [block]
  const found: string[] = []
  let piece = ''
  const end = () => {
    if (piece !== '') found.push(piece)
    piece = ''
  }
  for (const line of block.split('\n')) {
    if (piece.length + line.length + 1 > max) end()
    let rest = line
    while (rest.length > max) {
      // Always forward, also where one character or escape is longer.
      const at = cutAt(rest, max) || max
      found.push(rest.slice(0, at))
      rest = rest.slice(at).trimStart()
    }
    if (rest.length < line.length) piece = rest
    else piece += piece === '' ? line : `\n${line}`
  }
  end()
  return found
}

const UNCERTAIN = 'The columns of this table could not be told apart for certain, so it is shown as it was read.'

/** No line of a table begins like it, and it has no backticks to clash with. */
const SOURCE_FENCE = '~~~~~~~~'

/** A table as its source. */
function asWritten(block: string, max: number): DocumentPart[] {
  const sources = pieces(block, max).map((piece) => `${SOURCE_FENCE}\n${piece}\n${SOURCE_FENCE}`)
  return [`${UNCERTAIN}\n\n${sources[0]}`, ...sources.slice(1)].map((text) => ({ kind: 'text', text }))
}

interface FoundTable {
  table: DelimitedTable
  /** Markdown would show it with all of its values. */
  even: boolean
  /** Every row can be split into the columns of the header in one way only. */
  certain: boolean
}

function tableOf(block: string): FoundTable | null {
  const lines = block.split('\n')
  if (lines.length < 2 || !lines[0].startsWith('|') || !TABLE_LINE.test(lines[1])) return null
  const columns = lines[1].split('|').length - 2
  let even = true
  let certain = true
  const [header, ...rows] = [lines[0], ...lines.slice(2)].map((line) => {
    // The converter fills every row and escapes a bar, but not one in code. So
    // a row of too many cells has code with a bar, and any other has none.
    const bars = barsOf(line)
    const more = bars.length - columns
    if (more <= 0) return cellsAt(line, bars).map(plainCell)
    even = false
    const code = barsInCode(line, bars, more)
    if (code === null) certain = false
    return cellsAt(line, bars.filter((bar) => !code?.has(bar))).map(plainCell)
  })
  return { table: { header, rows, columns, moreRows: false, moreColumns: false, openQuoteLine: null }, even, certain }
}

/** Where the bars of a row are that end a cell, but for the first. */
function barsOf(row: string): number[] {
  const bars: number[] = []
  for (let at = 1; at < row.length; at++) {
    if (row[at] === '\\') at++
    else if (row[at] === '|') bars.push(at)
  }
  return bars
}

/** So many ways to read a row are tried. */
const TRIES = 2_000

/** The bars inside of code when there is exactly one way to have `count` of
    them there, or null. A stray backtick can pair with one that begins code. */
function barsInCode(row: string, bars: number[], count: number): Set<number> | null {
  const codes: { from: number; last: number; bars: number[] }[] = []
  let next = 0
  /** The end of the last code between several backticks. */
  let read = 0
  for (let at = 1; at < row.length; at++) {
    if (row[at] === '\\') at++
    else if (row[at] === '`') {
      const code = codeEnd(row, at)
      while (bars[next] < at) next++
      let end = next
      while (code !== null && bars[end] < code.last && end - next <= count) end++
      const isCode = code !== null && isWrittenCode(code)
      if (isCode && end > next && end - next <= count) codes.push({ from: at, last: code.last, bars: bars.slice(next, end) })
      const alone = row[at + 1] !== '`'
      while (row[at + 1] === '`') at++
      // A text has no two bare backticks side by side: code and text have run
      // into each other, and nobody can tell where.
      if (!alone && isCode) read = Math.max(read, code.last)
      else if (!alone && at > read) return null
    }
  }
  /** How many bars there are in this code and all after it. */
  const after = Array<number>(codes.length + 1).fill(0)
  for (let at = codes.length - 1; at >= 0; at--) after[at] = after[at + 1] + codes[at].bars.length
  const ways = new Map<string, number[]>()
  let tries = 0
  const open: { at: number; from: number; inside: number[] }[] = [{ at: 0, from: 0, inside: [] }]
  for (let way = open.pop(); way !== undefined; way = open.pop()) {
    if (++tries > TRIES) return null
    const { at, from, inside } = way
    if (inside.length === count) {
      ways.set(inside.join(), inside)
      if (ways.size > 1) return null
      continue
    }
    if (at === codes.length || inside.length + after[at] < count) continue
    const code = codes[at]
    open.push({ at: at + 1, from, inside })
    if (code.from > from && inside.length + code.bars.length <= count) open.push({ at: at + 1, from: code.last, inside: [...inside, ...code.bars] })
  }
  const [only] = ways.values()
  if (only === undefined) return null
  const inCode = new Set(only)
  // Code that this way leaves unread speaks against it.
  return codes.some((code) => !code.bars.some((bar) => inCode.has(bar))) ? null : inCode
}

/** The converter trims code, pads it only beside a backtick, and sets it between
    one backtick more than the code has in a row. Anything else is no code. */
function isWrittenCode({ raw, ticks }: Code): boolean {
  const inside = raw.match(/`+/g)?.reduce((most, run) => Math.max(most, run.length), 0) ?? 0
  if (ticks !== inside + 1) return false
  if (!raw.startsWith(' ')) return raw !== '' && raw === raw.trim()
  const code = raw.slice(1, -1)
  return raw.endsWith(' ') && code === code.trim() && (code.startsWith('`') || code.endsWith('`'))
}

function cellsAt(row: string, bars: number[]): string[] {
  return bars.map((bar, at) => row.slice(at === 0 ? 1 : bars[at - 1] + 1, bar))
}

/** A cell as plain text: a grid formats nothing. */
function plainCell(cell: string): string {
  let text = ''
  for (let at = 0; at < cell.length; at++) {
    const char = cell[at]
    const code = char === '`' ? codeEnd(cell, at) : null
    if (code !== null) {
      text += code.raw.trim()
      at = code.last
    } else if (char === '`') {
      text += char
      while (cell[at + 1] === '`') text += cell[++at]
    } else if (char === '\\' && at + 1 < cell.length) text += cell[++at]
    // The one character that it writes as HTML.
    else if (cell.startsWith('&amp;', at)) {
      text += '&'
      at += 4
    }
    else if (char === '*' && cell[at + 1] === '*') at++
    else text += char
  }
  return text.trim()
}

interface Code {
  /** What is between the backticks, and how many of them stand on each side. */
  raw: string
  ticks: number
  last: number
}

function codeEnd(row: string, at: number): Code | null {
  let from = at
  while (row[from] === '`') from++
  const ticks = from - at
  for (let next = row.indexOf('`', from); next !== -1; next = row.indexOf('`', next)) {
    const start = next
    while (row[next] === '`') next++
    if (next - start === ticks) return { raw: row.slice(from, start), ticks, last: next - 1 }
  }
  return null
}
