/**
 * The rows of a query that the agent asked to show, as the message has them: few, in words, and without what looks
 * private. Pure: no `iii`.
 */

import type { JsonObject, MessageCall } from '@iii-dev/native-ui'
import { isSecretName, isSecretValue, personalOf } from './private'

/** What a message holds: 480 dp tall at the most. */
export const ROWS = 8
export const COLUMNS = 4
export const NARROW_COLUMNS = 2
/** Of one row, its columns stand under each other. */
export const FIELDS = 8
const CELL = 120
const TITLE = 80

/** What a credential's cell has, wherever it goes: its value never left `params`. */
export type Cell = string | null | 0

export type Column = {
  title: string
  number: boolean
  /** Never shown. */
  secret: boolean
  /** Of a person: shown once somebody asks. What a button calls it. */
  personal: string | null
}

export type Answer = {
  title: string
  columns: Column[]
  rows: Cell[][]
  /** The bars' lengths, when the rows are one: what each is, and how many of it. */
  bars: number[] | null
  /** Rows and columns that aren't here. */
  moreRows: number
  moreColumns: number
  /** How many rows came at all; `most`: there were more, and nobody knows how many. */
  count: number
  most: boolean
}

/** `order_count` → `Order count`; a name with capitals of its own stays. */
export const titleOf = (name: string): string => {
  const words = name.replace(/_+/g, ' ').trim()
  return /[A-Z]/.test(words) ? words : words.charAt(0).toUpperCase() + words.slice(1)
}

const NUMBER = /^-?\d+(\.\d+)?$/
const NUMERIC = /int|numeric|decimal|real|double|float|money|serial|number/i
const BINARY = /blob|bytea|binary/i
const MOMENT = /^(\d{4}-\d\d-\d\d)T(\d\d:\d\d)(:\d\d(?:\.\d+)?)?(Z|[+-]\d\d:?\d\d)?$/

function textOf(value: unknown, type: string): string | null {
  if (value == null) return null
  if (typeof value === 'boolean') return value ? 'Yes' : 'No'
  if (typeof value === 'object' || (typeof value === 'string' && /^\s*[[{][\s\S]*[\]}]\s*$/.test(value))) return 'JSON'
  if (BINARY.test(type)) return 'Binary'
  const text = String(value)
  const at = MOMENT.exec(text)
  if (at) return `${at[1]} ${at[2]}${at[4] === 'Z' ? ' UTC' : (at[4] ?? '')}`
  const line = text.replace(/\s+/g, ' ').trim()
  return line.length > CELL ? `${line.slice(0, CELL - 1)}…` : line
}

/** `smtp_password` in a cell; `auth` there is a kind of thing. */
const namesOne = (text: string): boolean => /^[\w.-]+$/.test(text) && !/^auth\w*$/i.test(text) && isSecretName(text)

type Fields = Record<string, unknown>
const isFields = (v: unknown): v is Fields => v !== null && typeof v === 'object' && !Array.isArray(v)
const object = (v: unknown): Fields | null => (isFields(v) ? v : null)
const listOf = (v: unknown): Fields[] => (Array.isArray(v) ? (v as unknown[]).filter(isFields) : [])

/** Of a call of `database::query` that says how its rows are called; null for any other, and for no rows. */
export function answerOf({ input, output }: Pick<MessageCall, 'input' | 'output'>): Answer | null {
  const title = object((input as JsonObject).show)?.title
  const answer = object(output)
  if (typeof title !== 'string' || !title.trim() || !answer) return null
  const rows = listOf(answer.rows)
  if (!rows.length) return null
  const types = new Map(
    listOf(answer.columns).flatMap((c) =>
      typeof c.name === 'string' ? [[c.name, typeof c.type === 'string' ? c.type : ''] as const] : [],
    ),
  )
  const names = types.size ? [...types.keys()] : Object.keys(rows[0])
  const shown = names.slice(0, rows.length === 1 ? FIELDS : COLUMNS)
  const columns = shown.map((name): Column => {
    const values = rows.map((r) => r[name])
    const secret = isSecretName(name) || values.some((v) => typeof v === 'string' && isSecretValue(v))
    const filled = values.filter((v) => v != null)
    const number = (v: unknown) =>
      typeof v === 'number' || (typeof v === 'string' && NUMBER.test(v) && NUMERIC.test(types.get(name) ?? ''))
    return {
      title: titleOf(name),
      number: filled.length > 0 && filled.every(number),
      secret,
      personal: secret ? null : personalOf(name, values),
    }
  })
  const few = rows.slice(0, ROWS)
  const cells = few.map((row) => {
    const own = shown.map((name) => row[name])
    // A row of a table of settings: one cell has the name of a credential, and another the credential.
    const names = own.map((v) => typeof v === 'string' && namesOne(v))
    const guarded = names.some(Boolean)
    return own.map((v, i): Cell => {
      if (columns[i].secret || (guarded && !names[i] && typeof v === 'string')) return 0
      return textOf(v, types.get(shown[i]) ?? '')
    })
  })
  const at = columns.findIndex((c) => c.number)
  const lengths = few.map((r) => Number(r[shown[at]] ?? 0))
  const bars =
    names.length === 2 &&
    rows.length > 1 &&
    rows.length <= ROWS &&
    answer.truncated !== true &&
    columns.filter((c) => c.number).length === 1 &&
    columns.every((c) => !c.secret && !c.personal) &&
    cells.every((r) => r.every((c) => c !== 0)) &&
    lengths.every((n) => n >= 0) &&
    lengths.some((n) => n > 0)
  return {
    title: title.trim().slice(0, TITLE),
    columns,
    rows: cells,
    bars: bars ? lengths : null,
    moreRows: rows.length - few.length,
    moreColumns: names.length - shown.length,
    count: rows.length,
    most: answer.truncated === true,
  }
}

/** Each answer once by its title, where the first of them was: one that was asked again is the newer one. */
export const latest = (all: readonly Answer[]): Answer[] => [...new Map(all.map((a) => [a.title, a])).values()]

/** `412` → `412`, `12840` → `12,840`: how many there are of something, never a year or an id in a table. */
export const amount = (text: string): string => {
  const [whole, part] = text.split('.')
  if (!NUMBER.test(text) || whole.replace('-', '').length < 5) return text
  return whole.replace(/\B(?=(\d{3})+$)/g, ',') + (part ? `.${part}` : '')
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`
export const listed = (all: readonly string[]): string =>
  all.length < 2 ? (all[0] ?? '') : `${all.slice(0, -1).join(', ')} and ${all[all.length - 1]}`

/** What isn't there, of `columns` in sight: `And 12 more rows, 3 more columns`. */
export function restOf(a: Answer, columns: number): string {
  const left = a.moreColumns + a.columns.length - columns
  const rows = a.most
    ? `At least ${plural(a.count, 'row')}`
    : a.moreRows
      ? `And ${a.moreRows} more ${a.moreRows === 1 ? 'row' : 'rows'}`
      : ''
  const more = left ? `${left} more ${left === 1 ? 'column' : 'columns'}` : ''
  return rows && more ? `${rows}, ${more}` : rows || (more && `And ${more}`)
}

/** What anybody may read of a cell. */
const open = (a: Answer, row: Cell[]): string[] =>
  row.flatMap((c, i) => (c && !a.columns[i].personal ? [a.bars ? amount(c) : c] : []))

/** The answer in words: what is found, copied and read aloud. Nothing hidden is in it. */
export const words = (all: readonly Answer[]): string =>
  latest(all)
    .map((a) => {
      const rows = a.rows.map((r) => open(a, r).join(' ')).filter(Boolean)
      return rows.length ? `${a.title}: ${rows.join(', ')}` : a.title
    })
    .join('\n')

/** What is on the screen, for the clipboard: a line for each row, with tabs. `columns`: those in sight. */
export function copied(a: Answer, columns: readonly number[]): string {
  const line = (cells: string[]) => cells.map((c) => c.replace(/\t/g, ' ')).join('\t')
  return [
    line(columns.map((i) => a.columns[i].title)),
    ...a.rows.map((r) => line(columns.map((i) => r[i] || ''))),
  ].join('\n')
}
