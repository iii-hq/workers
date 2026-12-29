/* CSV and TSV as rows and columns. React-free, so the reader, the column
   widths and the keyboard are tested without a page.

   Files come from anywhere: every loop moves forward through the text once,
   and rows and columns stop at a limit that is reported, never silently. */

export type Delimiter = ',' | ';' | '\t' | '|'

export interface DelimitedTable {
  /** The first record. */
  header: string[]
  rows: string[][]
  /** Columns of the widest record kept, the header included. */
  columns: number
  moreRows: boolean
  moreColumns: boolean
  /** The line of a quote that never closes: the rest of the file is its cell. */
  openQuoteLine: number | null
}

export type DelimitedRead = { kind: 'table'; table: DelimitedTable } | { kind: 'empty' | 'sheet' | 'encoding' }

export interface DelimitedLimits {
  rows: number
  columns: number
}

/** An 8 MiB file of one-letter lines has four million rows: the table stops
    well before that costs the tab its memory. */
export const TABLE_LIMITS: DelimitedLimits = { rows: 100_000, columns: 1_000 }

const DELIMITERS: readonly Delimiter[] = [',', ';', '\t', '|']
const SAMPLE_CHARS = 64 * 1024
const SAMPLE_RECORDS = 25

const QUOTE = 34
const LF = 10
const CR = 13

/** One pass over the text (RFC 4180, forgiving: any line ending, a quote
    inside an unquoted field is text, blank lines are skipped). */
export function parseDelimited(text: string, delimiter: Delimiter, limits: DelimitedLimits = TABLE_LIMITS): DelimitedTable {
  const separator = delimiter.charCodeAt(0)
  let header: string[] | null = null
  const rows: string[][] = []
  let columns = 0
  let moreColumns = false
  let openQuoteLine: number | null = null
  let at = text.charCodeAt(0) === 0xfeff ? 1 : 0

  const plainEnd = (from: number) => {
    let end = from
    while (end < text.length) {
      const code = text.charCodeAt(end)
      if (code === separator || code === LF || code === CR) break
      end++
    }
    return end
  }

  while (at < text.length && rows.length < limits.rows) {
    const record: string[] = []
    let fields = 0
    let quoted = false
    for (;;) {
      let value = ''
      if (text.charCodeAt(at) === QUOTE) {
        const opened = at
        quoted = true
        at++
        for (;;) {
          const close = text.indexOf('"', at)
          if (close === -1) {
            value += text.slice(at)
            at = text.length
            openQuoteLine = lineAt(text, opened)
            break
          }
          value += text.slice(at, close)
          at = close + 1
          if (text.charCodeAt(at) !== QUOTE) break
          value += '"'
          at++
        }
      }
      const end = plainEnd(at)
      value += text.slice(at, end)
      at = end
      fields++
      if (fields <= limits.columns) record.push(value)
      else moreColumns = true
      if (at >= text.length || text.charCodeAt(at) !== separator) break
      at++
    }
    if (text.charCodeAt(at) === CR) at++
    if (text.charCodeAt(at) === LF) at++
    // A blank line is no record, except where a single column has no value. A
    // value in quotes is one, also when it is empty.
    if (fields === 1 && record[0] === '' && !quoted && columns !== 1) continue
    columns = Math.max(columns, record.length)
    if (header === null) header = record
    else rows.push(record)
  }
  return { header: header ?? [], rows, columns, moreRows: at < text.length, moreColumns, openQuoteLine }
}

function lineAt(text: string, index: number): number {
  let line = 1
  for (let at = 0; at < index; at++) {
    const code = text.charCodeAt(at)
    // CRLF is one line ending.
    if (code === LF || (code === CR && text.charCodeAt(at + 1) !== LF)) line++
  }
  return line
}

/** Fields per record. A delimiter that also ends the line adds no field. */
function fieldCounts(rows: string[][], trimmed: boolean): number[] {
  return rows.map((row) => (trimmed && row.length > 2 && row[row.length - 1] === '' ? row.length - 1 : row.length))
}

interface Split {
  /** The share of records with the same number of fields, two or more. */
  even: number
  fields: number
}

/** Not measured by the first record, which may be a title above the table. */
function splitOf(counts: number[]): Split {
  const seen = new Map<number, number>()
  for (const count of counts) if (count > 1) seen.set(count, (seen.get(count) ?? 0) + 1)
  let best: Split = { even: 0, fields: 0 }
  for (const [fields, records] of seen) best = better({ even: records / counts.length, fields }, best)
  return best
}

/** The more even one, then the one with more fields: `Doe, Jane;5;Bern` has a
    comma in every record too. */
function better(a: Split, b: Split): Split {
  return a.even > b.even || (a.even === b.even && a.fields > b.fields) ? a : b
}

/** The delimiter that splits the first records most evenly; a comma when
    nothing splits them. */
export function detectDelimiter(text: string): Delimiter {
  const sample = text.slice(0, SAMPLE_CHARS)
  // `1,5;2,5`: commas that only stand inside numbers are decimal commas.
  const decimals = /\d,\d/.test(sample) && !/(?:^|\D),|,(?:\D|$)/.test(sample)
  let best: Delimiter = ','
  let most: Split = { even: 0, fields: 0 }
  for (const delimiter of DELIMITERS) {
    const { header, rows } = parseDelimited(sample, delimiter, { rows: SAMPLE_RECORDS, columns: TABLE_LIMITS.columns })
    const records = [header, ...rows]
    // The sample may end inside its last record.
    if (sample.length < text.length && records.length > 2) records.pop()
    const split = better(splitOf(fieldCounts(records, true)), splitOf(fieldCounts(records, false)))
    // As good as any other, but no better than one.
    if (delimiter === ',' && decimals) split.fields = 0
    if (better(split, most) !== most) {
      best = delimiter
      most = split
    }
  }
  return best
}

/** Excel's own first line, naming the delimiter of the rest. */
const SEP_LINE = /^\ufeff?"?sep=([,;|\t])"?(?:\r\n|\r|\n)/i

/** The first bytes of a ZIP (.xlsx, .ods) or an old Office file (.xls). */
const SHEET_START = /^(?:PK\u0003\u0004|\ufffd\ufffd\u0011)/

/** Whether a fifth of the text is NULs (UTF-16 has one beside every plain
    letter) or characters that were no UTF-8. A stray one is no reason to
    refuse a file. */
function isOtherEncoding(text: string): boolean {
  const sample = text.slice(0, 4096)
  return sample.replace(/[^\0\ufffd]/g, '').length > sample.length / 5
}

export function readDelimited(path: string, text: string): DelimitedRead {
  if (SHEET_START.test(text)) return { kind: 'sheet' }
  if (isOtherEncoding(text)) return { kind: 'encoding' }
  const named = SEP_LINE.exec(text)
  const body = named ? text.slice(named[0].length) : text
  const delimiter = path.toLowerCase().endsWith('.tsv') ? '\t' : ((named?.[1] as Delimiter | undefined) ?? detectDelimiter(body))
  const table = parseDelimited(body, delimiter)
  if (table.columns === 0) return { kind: 'empty' }
  if (named && table.openQuoteLine !== null) table.openQuoteLine += 1
  return { kind: 'table', table }
}

export interface ColumnLayout {
  /** Where each column starts, and after the last one where it ends. */
  offsets: number[]
  /** Columns of numbers, which read right-aligned. */
  numeric: boolean[]
}

/** A mono character at the table's 12px, and a cell's side padding. */
const CHAR_WIDTH = 7.25
const CELL_PADDING = 24
const MIN_WIDTH = 72
const MAX_WIDTH = 360
const MEASURED_ROWS = 100
const NUMBER = /^[-+]?(?:\d[\d,. ]*|\.\d+)(?:e[-+]?\d+)?%?$/i
const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60]/

/** Widths from the header and the first rows: they stay put while scrolling. */
export function columnLayout(table: DelimitedTable): ColumnLayout {
  const sample = table.rows.slice(0, MEASURED_ROWS)
  const offsets = [0]
  const numeric: boolean[] = []
  for (let column = 0; column < table.columns; column++) {
    let chars = textWidth(table.header[column] ?? '')
    let values = 0
    let numbers = 0
    for (const row of sample) {
      const value = row[column] ?? ''
      if (value === '') continue
      values++
      if (value.length < 40 && NUMBER.test(value.trim())) numbers++
      chars = Math.max(chars, textWidth(value))
    }
    numeric.push(values > 0 && numbers === values)
    const width = Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.ceil(chars * CHAR_WIDTH) + CELL_PADDING))
    offsets.push(offsets[column] + width)
  }
  return { offsets, numeric }
}

/** Characters across, counted no further than the widest column. */
function textWidth(value: string): number {
  let width = 0
  for (const char of value.slice(0, 64)) width += WIDE.test(char) ? 2 : 1
  return width
}

export interface CellPosition {
  row: number
  column: number
}

/** Where a key takes the selected cell, or null for a key that is not ours. */
export function moveCell(
  key: string,
  from: CellPosition | null,
  size: { rows: number; columns: number; page: number },
): CellPosition | null {
  const step: Record<string, [number, number]> = {
    ArrowUp: [-1, 0],
    ArrowDown: [1, 0],
    ArrowLeft: [0, -1],
    ArrowRight: [0, 1],
    PageUp: [-size.page, 0],
    PageDown: [size.page, 0],
    Home: [0, -size.columns],
    End: [0, size.columns],
  }
  if (!Object.hasOwn(step, key) || size.rows === 0 || size.columns === 0) return null
  if (from === null) return { row: 0, column: 0 }
  const clamp = (value: number, count: number) => Math.min(count - 1, Math.max(0, value))
  return { row: clamp(from.row + step[key][0], size.rows), column: clamp(from.column + step[key][1], size.columns) }
}
