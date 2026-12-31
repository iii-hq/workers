/** What the page makes of an export: the table it shows, and the file it saves. */

export interface Sum {
  input: number
  cached_input: number
  cache_write: number
  output: number
  cost_usd: number
}

export interface ModelSum extends Sum {
  provider: string
  model: string
}

/** What `usage::export` answers, as far as it is read here. */
export interface Exported {
  /** The Monday of the first week. */
  from: string
  weeks: {
    week: string
    complete: boolean
    days_counted: number
    by_model: ModelSum[]
    days?: { day: string; complete: boolean; by_model: ModelSum[] }[]
  }[]
}

export type Format = 'json' | 'csv'

export interface WeekRow {
  week: string
  /** Its Monday. */
  from: string
  tokens: number
  cost: number
  complete: boolean
  /** Nothing was counted on any of its days. */
  missing: boolean
}

const DAY_MS = 86_400_000

/** A line per week, the last one first: that is the one somebody remembers. */
export function weekRows({ from, weeks }: Exported): WeekRow[] {
  const rows = weeks.map(({ week, complete, days_counted, by_model }, at) => ({
    week,
    from: new Date(Date.parse(from) + at * 7 * DAY_MS).toISOString().slice(0, 10),
    tokens: by_model.reduce((sum, used) => sum + used.input + used.cached_input + used.cache_write + used.output, 0),
    cost: by_model.reduce((sum, used) => sum + used.cost_usd, 0),
    complete,
    missing: days_counted === 0,
  }))
  return rows.reverse()
}

/** The text of the file: what is shown and what is saved. */
export function fileText(exported: Exported, format: Format): string {
  return format === 'json' ? `${JSON.stringify(exported, null, 2)}\n` : csv(exported)
}

const NUMBERS = ['input', 'cached_input', 'cache_write', 'output', 'cost_usd'] as const

/**
 * A line per model of a week, or of a day when the days are in it: never both,
 * a column added up would have everything twice. A week of which no day was
 * counted has a line without a day.
 */
function csv({ weeks }: Exported): string {
  const byDay = weeks.some(({ days }) => days)
  const head = ['week', 'days_counted', ...(byDay ? ['day'] : []), 'complete', 'provider', 'model', ...NUMBERS]
  const lines = weeks.flatMap(({ week, complete, days_counted, by_model, days }) =>
    byDay
      ? (days?.length ? days : [{ day: '', complete, by_model: [] }]).flatMap((day) =>
          models(day.by_model).map((used) => [week, days_counted, day.day, day.complete, ...used]),
        )
      : models(by_model).map((used) => [week, days_counted, complete, ...used]),
  )
  return [head, ...lines].map((line) => `${line.map(cell).join(',')}\n`).join('')
}

/** A time without use has a line too, or it would look forgotten. */
function models(used: ModelSum[]): (string | number)[][] {
  if (used.length === 0) return [['', '', ...NUMBERS.map(() => 0)]]
  return used.map((sum) => [sum.provider, sum.model, ...NUMBERS.map((name) => sum[name])])
}

function cell(value: string | number | boolean): string {
  const text = String(value)
  return /[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text
}

/** The weeks and nothing else: the name of a file says whose it is easily. */
export function fileName({ weeks }: { weeks: { week: string }[] }, format: Format): string {
  const first = weeks[0]?.week ?? ''
  const last = weeks[weeks.length - 1]?.week ?? ''
  const to = last.slice(0, 5) === first.slice(0, 5) ? last.slice(5) : last
  const safe = first === last ? first : `${first}-${to}`
  return `iii-usage-${safe.replace(/[^\dW-]/g, '')}.${format}`
}
