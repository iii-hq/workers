/** What gave up as a table: a column for each field that has something to say, with how its values are spread. */

import type { GridColumn, GridSort, GridSummary, JsonValue } from '@iii-dev/native-ui'
import type { Letter } from './api'
import { fieldsOf, instantOf, type Reading } from './letters'
import { type Clock, whenText } from './time'

export const SENT = '$sent'
export const TRIES = '$tries'
/** The title, the kind and so many more: the panel shows the rest. */
const MORE = 5

const scalar = (v: JsonValue | undefined): boolean => v === null || v === undefined || typeof v !== 'object'

/** How many were sent in each sixth of the time they span. */
function spread(letters: readonly Letter[], clock: Clock, now: number): GridSummary | undefined {
  const sent = letters.flatMap((l) => (l.sentAt ? [l.sentAt] : []))
  const [from, to] = [Math.min(...sent), Math.max(...sent)]
  if (sent.length < 2 || from === to) return undefined
  const bars = new Array<number>(6).fill(0)
  for (const at of sent) bars[Math.min(5, Math.floor(((at - from) / (to - from)) * 6))]++
  return {
    kind: 'bars',
    parts: bars.map((value, i) => ({ value, label: whenText(clock, from + ((to - from) * i) / 6, now) })),
  }
}

export function columnsOf(
  letters: readonly Letter[],
  r: Reading,
  kind: string | null,
  clock: Clock,
  now: number,
): GridColumn<Letter>[] {
  const columns: GridColumn<Letter>[] = [
    { id: SENT, title: 'sent', type: 'time', width: 110, value: (l) => l.sentAt, summary: spread(letters, clock, now) },
  ]
  const field = (name: string): GridColumn<Letter> => {
    const seen = r.fields.get(name)
    const column: GridColumn<Letter> = {
      id: name,
      title: name,
      value: (l) => fieldsOf(l.data)?.[name] ?? null,
      empty: '–',
      tone: (l) => (r.odd.get(l.id)?.field === name ? 'attention' : null),
    }
    if (!seen) return column
    const numbers = seen.numbers
    if (name === r.kind) {
      column.type = 'choice'
      column.options = r.kinds.map((k) => ({ value: k.value, label: k.value, hue: k.hue }))
      column.summary = {
        kind: 'split',
        parts: r.kinds.map((k) => ({ value: k.count, label: k.value, hue: k.hue, filter: k.value })),
        selected: kind === null ? null : r.kinds.findIndex((k) => k.value === kind),
      }
    } else if (name === r.expires) {
      const times = letters.flatMap((l) => instantOf(fieldsOf(l.data)?.[name]) ?? [])
      const past = times.filter((at) => at <= now).length
      column.type = 'time'
      column.value = (l) => instantOf(fieldsOf(l.data)?.[name])
      column.summary = {
        kind: 'text',
        text: past === times.length ? `${past}, all past` : `${past} of ${times.length} past`,
      }
    } else if (numbers.length > 1) {
      const whole = numbers.every(Number.isInteger)
      const average = numbers.reduce((a, b) => a + b, 0) / numbers.length
      column.type = 'number'
      if (!whole) column.decimals = 2
      column.width = 110
      column.summary = {
        kind: 'text',
        text: whole ? `${Math.min(...numbers)} to ${Math.max(...numbers)}` : `average ${average.toFixed(2)}`,
      }
    } else {
      const n = seen.distinct.size
      column.summary = { kind: 'text', text: n === 1 && seen.count === r.count ? 'all the same' : `${n} different` }
    }
    return column
  }
  const names = [...r.fields.keys()].filter((name) => letters.some((l) => !scalar(fieldsOf(l.data)?.[name])) === false)
  const first = [r.title, r.kind].filter((name): name is string => name !== null)
  // The same in every one says nothing in a table.
  const rest = names.filter((name) => {
    const seen = r.fields.get(name)
    return !first.includes(name) && !!seen && !(r.count > 2 && seen.count === r.count && seen.distinct.size === 1)
  })
  for (const name of [...first, ...rest.slice(0, MORE)]) columns.push(field(name))
  if (!first.length && !rest.length) {
    columns.push({ id: '$id', title: 'message', value: (l) => (typeof l.data === 'string' ? l.data : l.id) })
  }
  const tries = letters.map((l) => l.attempts)
  const [least, most] = [Math.min(...tries), Math.max(...tries)]
  columns.push({
    id: TRIES,
    title: 'tries',
    type: 'number',
    width: 72,
    value: (l) => l.attempts || null,
    summary: letters.length
      ? { kind: 'text', text: least === most ? `all ${most}` : `${least} to ${most}` }
      : undefined,
  })
  return columns
}

/** The letters in the order of a column; without a value, last. */
export function sorted(letters: readonly Letter[], columns: readonly GridColumn<Letter>[], sort: GridSort): Letter[] {
  const value = columns.find((c) => c.id === sort.id)?.value
  if (!value) return [...letters]
  const way = sort.dir === 'desc' ? -1 : 1
  return [...letters].sort((a, b) => {
    const [x, y] = [value(a), value(b)]
    if (x == null || y == null) return x == null ? (y == null ? 0 : 1) : -1
    return x < y ? -way : x > y ? way : 0
  })
}
