/** What `usage::report` answers, and the numbers the page makes of it. */

export type View = 'cost' | 'tokens' | 'calls'
export type By = 'model' | 'agent' | 'day'

export interface Used {
  turns: number
  input_tokens: number
  output_tokens: number
  cache_read_tokens: number
  cache_write_tokens: number
  cost_usd: number
}

export type ModelUsed = Used & { model: string }

export interface Models extends Used {
  complete: boolean
  by_model: ModelUsed[]
  /** Left out by a harness that is too old for it. */
  days?: { day: string; complete: boolean; by_model: ModelUsed[] }[]
}

/** The tokens and the cost of some days. */
export interface Spent {
  from: string
  to: string
  models: Models | null
  models_missing?: string
}

export interface Report extends Spent {
  calls: {
    complete: boolean
    total: number
    days: { day: string; calls: number; complete: boolean }[]
    groups: { group: string; calls: number }[]
    groups_left_out: number
    functions: { function: string; calls: number }[]
    functions_left_out: number
  }
}

const DAY_MS = 86_400_000
const NAME_LENGTH = 80
/** Colours there are for agents; the rest are drawn together. */
const AGENTS = 6
/** No agent is called this: `agentOf` answers no empty name. */
export const OTHER = ''

/** Shows nothing, or turns or changes the text around it. */
const UNSEEN = /[\p{C}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]/u

/**
 * A name from anybody, as text for the page: characters that can't be seen are
 * written out, and it has an end.
 */
export function shown(name: string): string {
  const visible = Array.from(name.slice(0, 8 * NAME_LENGTH), (c) =>
    UNSEEN.test(c) || (/\p{Zs}/u.test(c) && c !== ' ') ? `\\u{${(c.codePointAt(0) ?? 0).toString(16)}}` : c,
  )
  const text = Array.from(visible.join(''))
  return text.length > NAME_LENGTH ? `${text.slice(0, NAME_LENGTH).join('')}…` : text.join('')
}

/** The first and the last of `count` UTC days that end today. */
export function period(count: number, now: number): { from: string; to: string } {
  const label = (ms: number) => new Date(ms).toISOString().slice(0, 10)
  return { from: label(now - (count - 1) * DAY_MS), to: label(now) }
}

function daysOf({ from, to }: { from: string; to: string }): string[] {
  const days: string[] = []
  for (let ms = Date.parse(from); ms <= Date.parse(to); ms += DAY_MS) {
    days.push(new Date(ms).toISOString().slice(0, 10))
  }
  return days
}

export function tokens(used: Used): number {
  return used.input_tokens + used.output_tokens + used.cache_read_tokens + used.cache_write_tokens
}

/** Of the harness's `<provider>::<model>`: an agent such as `acp-codex`. */
export function agentOf(model: string): string {
  return model.split('::')[0] || 'unknown'
}

export interface Column {
  day: string
  /** The last day of a column that is several. */
  to?: string
  /** Undefined: nobody counted that day. */
  bands?: { name: string; value: number }[]
  total: number
  complete: boolean
}

export interface Chart {
  /** In the order they are drawn, the one with the most tokens first. */
  names: string[]
  columns: Column[]
}

/** The agents that have a colour, the one with the most tokens first. */
export interface Bands {
  names: string[]
  of: (agent: string) => string
}

/** By tokens in every view, so that an agent keeps its colour. */
export function bandsOf(models: Models): Bands {
  const all = new Map<string, number>()
  for (const used of models.by_model) add(all, agentOf(used.model), tokens(used))
  const agents = [...all].sort((a, b) => b[1] - a[1]).map(([name]) => name)
  const own = new Set(agents.slice(0, AGENTS))
  return {
    names: agents.length > AGENTS ? [...own, OTHER] : agents,
    of: (agent) => (own.has(agent) ? agent : OTHER),
  }
}

/** The bands of which every agent of `agents` is among the `hidden`. */
export function outOf({ names, of }: Bands, agents: readonly string[], hidden: ReadonlySet<string>): Set<string> {
  return new Set(names.filter((name) => agents.every((agent) => of(agent) !== name || hidden.has(agent))))
}

/**
 * `hidden` after a click on the band `name`: its agents are left out, or taken in
 * again when all of them were. It names agents and no bands, as an agent with a
 * colour in one period may be among the others in the next.
 */
export function toggled(
  bands: Bands,
  agents: readonly string[],
  hidden: ReadonlySet<string>,
  name: string,
): ReadonlySet<string> {
  const next = new Set(hidden)
  const back = outOf(bands, agents, hidden).has(name)
  for (const agent of agents.filter((agent) => bands.of(agent) === name)) {
    if (back) next.delete(agent)
    else next.add(agent)
  }
  // With the last one gone there would be nothing to see.
  return agents.every((agent) => next.has(agent)) ? new Set() : next
}

/** The numbers of the models that `keep` says yes to. */
export function only(models: Models, keep: (model: string) => boolean): Models {
  const by_model = models.by_model.filter((used) => keep(used.model))
  const sum = (of: keyof Used) => by_model.reduce((all, used) => all + used[of], 0)
  return {
    complete: models.complete,
    turns: sum('turns'),
    input_tokens: sum('input_tokens'),
    output_tokens: sum('output_tokens'),
    cache_read_tokens: sum('cache_read_tokens'),
    cache_write_tokens: sum('cache_write_tokens'),
    cost_usd: sum('cost_usd'),
    by_model,
    days: models.days?.map((day) => ({ ...day, by_model: day.by_model.filter((used) => keep(used.model)) })),
  }
}

/** The tokens by what they were. */
export function kinds(used: Used): { name: string; value: number }[] {
  return [
    { name: 'Input', value: used.input_tokens },
    { name: 'Read from cache', value: used.cache_read_tokens },
    { name: 'Written to cache', value: used.cache_write_tokens },
    { name: 'Output', value: used.output_tokens },
  ]
}

/** How much of the input came from the cache; null without input. */
export function cacheHit(used: Used): number | null {
  const input = used.input_tokens + used.cache_read_tokens + used.cache_write_tokens
  return input > 0 ? used.cache_read_tokens / input : null
}

export function percent(share: number): string {
  if (share > 0 && share < 0.01) return '<1%'
  // Something else was there too.
  return `${share < 1 ? Math.min(99, Math.round(share * 100)) : 100}%`
}

/** Days in a chart; with more, a bar is a week. */
const BARS = 100
const WEEK = 7

/** Sums of seven days each, the last one up to the last day. */
function weeks(columns: Column[]): Column[] {
  const first = columns.length % WEEK
  const starts = Array.from({ length: Math.ceil(columns.length / WEEK) }, (_, n) => (first ? first - WEEK : 0) + n * WEEK)
  return starts.map((start) => {
    const days = columns.slice(Math.max(0, start), start + WEEK)
    const counted = days.filter((day) => day.bands)
    const sums = new Map<string, number>()
    for (const { name, value } of counted.flatMap((day) => day.bands ?? [])) add(sums, name, value)
    return {
      day: days[0].day,
      to: days[days.length - 1].day,
      bands: counted.length > 0 ? [...sums].map(([name, value]) => ({ name, value })) : undefined,
      total: counted.reduce((sum, day) => sum + day.total, 0),
      complete: days.every((day) => day.complete),
    }
  })
}

/**
 * Null: there are no numbers by day. `bands` are those of all models when
 * `report` has only some.
 */
export function chart(report: Spent & { calls?: Report['calls'] }, view: View, bands?: Bands): Chart | null {
  const drawn = byDay(report, view, bands)
  return drawn && drawn.columns.length > BARS ? { ...drawn, columns: weeks(drawn.columns) } : drawn
}

function byDay(report: Spent & { calls?: Report['calls'] }, view: View, bands?: Bands): Chart | null {
  const days = daysOf(report)
  if (view === 'calls') {
    if (!report.calls) return null
    const counted = new Map(report.calls.days.map((day) => [day.day, day]))
    const columns = days.map((day): Column => {
      const found = counted.get(day)
      if (!found) return { day, total: 0, complete: false }
      const bands = [{ name: 'Calls', value: found.calls }]
      return { day, bands, total: found.calls, complete: found.complete }
    })
    return { names: ['Calls'], columns }
  }
  if (!report.models?.days) return null
  const value = (used: Used) => (view === 'cost' ? used.cost_usd : tokens(used))
  const { names, of } = bands ?? bandsOf(report.models)
  const counted = new Map(report.models.days.map((day) => [day.day, day]))
  const columns = days.map((day): Column => {
    const found = counted.get(day)
    if (!found) return { day, total: 0, complete: false }
    const sums = new Map<string, number>()
    for (const used of found.by_model) add(sums, of(agentOf(used.model)), value(used))
    const bands = names.map((name) => ({ name, value: sums.get(name) ?? 0 }))
    const total = bands.reduce((sum, band) => sum + band.value, 0)
    return { day, bands, total, complete: found.complete }
  })
  return { names, columns }
}

function add(sums: Map<string, number>, name: string, value: number): void {
  sums.set(name, (sums.get(name) ?? 0) + value)
}

export interface Row {
  name: string
  turns: number
  tokens: number
  cost: number
  complete: boolean
}

/** The table's rows, the highest first; days the newest first. */
export function rows(models: Models, by: By, view: View): Row[] {
  const sum = (name: string, used: Used[], complete: boolean): Row => ({
    name,
    turns: used.reduce((n, u) => n + u.turns, 0),
    tokens: used.reduce((n, u) => n + tokens(u), 0),
    cost: used.reduce((n, u) => n + u.cost_usd, 0),
    complete,
  })
  if (by === 'day') {
    const days = models.days ?? []
    return days.map((day) => sum(day.day, day.by_model, day.complete)).reverse()
  }
  const groups = new Map<string, ModelUsed[]>()
  for (const used of models.by_model) {
    const name = by === 'agent' ? agentOf(used.model) : used.model
    groups.set(name, [...(groups.get(name) ?? []), used])
  }
  const list = [...groups].map(([name, used]) => sum(name, used, models.complete))
  const order = (row: Row) => (view === 'cost' ? row.cost : row.tokens)
  return list.sort((a, b) => order(b) - order(a) || b.tokens - a.tokens)
}

/** The next number up of 1, 2 or 5 and zeros: the top of a chart. */
export function top(peak: number): number {
  if (!(peak > 0)) return 1
  const unit = 10 ** Math.floor(Math.log10(peak))
  return ([1, 2, 5].find((step) => step * unit >= peak) ?? 10) * unit
}

const compact = { notation: 'compact', maximumFractionDigits: 1 } as const
const short = new Intl.NumberFormat('en', compact)
const shortDown = new Intl.NumberFormat('en', { ...compact, roundingMode: 'floor' } as Intl.NumberFormatOptions)
const whole = new Intl.NumberFormat('en')

export function amount(value: number, view: View): string {
  if (view !== 'cost') return value < 10_000 ? whole.format(value) : short.format(value)
  if (value > 0 && value < 0.01) return '<$0.01'
  return value < 1_000 ? `$${value.toFixed(2)}` : `$${short.format(value)}`
}

/** `amount`, marked and rounded down when something is missing in it. */
export function atLeast(value: number, view: View, complete: boolean): string {
  if (complete) return amount(value, view)
  if (view !== 'cost') return `≥ ${value < 10_000 ? whole.format(value) : shortDown.format(value)}`
  // Who names tokens and no cost, as Codex does, didn't work for nothing.
  if (value === 0) return 'None reported'
  if (value >= 1_000) return `≥ $${shortDown.format(value)}`
  // Rounding down alone would make $0.28 of 0.29, which is a little less in binary.
  const down = (digits: number) => {
    const near = Math.round(value * 10 ** digits)
    return ((near / 10 ** digits > value ? near - 1 : near) / 10 ** digits).toFixed(digits)
  }
  if (value >= 0.01) return `≥ $${down(2)}`
  return value >= 0.0001 ? `≥ $${down(4)}` : '> $0'
}

/** What throwing away takes, for a question. */
export function takes(report: Report): string {
  const { days, total } = report.calls
  const from = days[0]?.day
  const to = days[days.length - 1]?.day
  const when = from === to ? `on ${from}` : `on ${days.length} days, ${from} to ${to}`
  return `${whole.format(total)} counted calls ${when}`
}
