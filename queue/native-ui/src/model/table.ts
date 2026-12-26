/** What gave up as a table: a column for each field that has something to say, with how its values are spread. */

import type { GridColumn, GridSort, GridSummary } from '@iii-dev/native-ui'
import type { Letter } from './api'
import { fieldsOf, instantOf, type Reading, toldSent } from './letters'
import { type Clock, daysAway, whenText } from './time'

/** When each was sent, or gave up. */
export const WHEN = '$when'
export const TRIES = '$tries'
/** The title, the kind and so many more: the panel shows the rest. */
const MORE = 5

/** The most room a column of numbers takes: what one of text has. */
const MOST = 180
/** The room of words of 12 under a title, a cell's sides included, in the app's Inter: test/widths.ts measures them. */
const roomOf = (words: string): number =>
  [...words].reduce((n, c) => n + (c >= '0' && c <= '9' ? 7.8 : c === ' ' || c === '.' ? 3.5 : c === 't' ? 4 : 7.4), 24)
/** For a column's title with the arrow of the order, the words under it and its longest number, in the app's code face. */
const widthOf = (title: string, words: string, longest: number): number =>
  // The names of fields are of any length: a long one ends in “…”.
  Math.ceil(Math.max(Math.min(110, title.length * 7.2 + 54), roomOf(words), longest * 8.4 + 24))

/** How many there are in each sixth of the time they span. */
function spread(times: readonly number[], clock: Clock, now: number): GridSummary | undefined {
  const [from, to] = [Math.min(...times), Math.max(...times)]
  if (times.length < 2 || from === to) return undefined
  const bars = new Array<number>(6).fill(0)
  for (const at of times) bars[Math.min(5, Math.floor(((at - from) / (to - from)) * 6))]++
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
  const sent = toldSent(letters)
  const when = (l: Letter) => (sent ? l.sentAt : l.failedAt)
  const times = letters.flatMap((l) => when(l) ?? [])
  const columns: GridColumn<Letter>[] = []
  if (times.length || !letters.length) {
    const title = sent || !letters.length ? 'sent' : 'gave up'
    // One that is not of today has its day before the time.
    const width = times.every((at) => daysAway(clock, at, now) === 0) ? 110 : 120
    columns.push({ id: WHEN, title, type: 'time', width, value: when, summary: spread(times, clock, now) })
  }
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
        selected: r.kinds.some((k) => k.value === kind) ? r.kinds.findIndex((k) => k.value === kind) : null,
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
      const words = whole ? `${Math.min(...numbers)} to ${Math.max(...numbers)}` : `avg ${average.toFixed(2)}`
      // As each is written, a word among them too: `1234567890` is longer than `1e+21`.
      const written = [...numbers.map((n) => (whole ? String(n) : n.toFixed(2))), ...seen.texts.keys()]
      const longest = written.reduce((most, text) => Math.max(most, text.length), 0)
      column.type = 'number'
      if (!whole) column.decimals = 2
      // Ids and dates of many digits: how many there are says more than half of where they begin and end.
      const text = roomOf(words) > MOST ? `${seen.different} different` : words
      column.width = Math.min(MOST, widthOf(name, text, longest))
      column.summary = { kind: 'text', text }
    } else {
      const n = seen.different
      column.summary = { kind: 'text', text: n === 1 && seen.count === r.count ? 'all the same' : `${n} different` }
    }
    return column
  }
  const names = [...r.fields.values()].filter((f) => !f.types.has('list') && !f.types.has('object')).map((f) => f.name)
  const first = [r.title, r.kind].filter((name): name is string => name !== null)
  // The same in every one says nothing in a table.
  const rest = names.filter((name) => {
    const seen = r.fields.get(name)
    return !first.includes(name) && !!seen && !(r.count > 2 && seen.count === r.count && seen.different === 1)
  })
  for (const name of [...first, ...rest.slice(0, MORE)]) columns.push(field(name))
  if (!first.length && !rest.length) {
    columns.push({ id: '$id', title: 'message', value: (l) => (typeof l.data === 'string' ? l.data : l.id) })
  }
  const tries = letters.map((l) => l.attempts)
  const [least, most] = [Math.min(...tries), Math.max(...tries)]
  const text = letters.length ? (least === most ? `all ${most}` : `${least} to ${most}`) : ''
  columns.push({
    id: TRIES,
    title: 'tries',
    type: 'number',
    // The most there are is in its head, with a word more.
    width: widthOf('tries', text, 0),
    value: (l) => l.attempts || null,
    summary: text ? { kind: 'text', text } : undefined,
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
