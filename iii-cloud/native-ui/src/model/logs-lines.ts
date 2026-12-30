/**
 * Every line, as a person reads a log: what repeats is said once with how
 * often, what is routine is a murmur, and a worker that went quiet is
 * noticed. All of it is worked out from the few hundred lines at hand.
 */

import { type Level, type Line, list, obj, str, time } from './api'
import { clean, levelOf, oneLine, whoOf, wrong } from './logs'
import { grouped, lasting, MINUTE, many, SECOND } from './words'

export interface LogLine {
  /** The same line has the same key, from the search and from the stream. */
  key: string
  at: number
  /** As iii cloud wrote it: finer than a millisecond. */
  time: string
  who: string
  worker: string | null
  source: string
  level: Level
  /** On one line. */
  text: string
  body: string | null
  trace: string | null
  deployment: string | null
  /** Its words without its values: lines of one shape say the same. */
  shape: string
}

/** A run of letters and digits with a digit in it is a value: a number, an id, an address. */
const VALUES = /[\w.:%-]*\d[\w.:%-]*/g
export const shapeOf = (text: string): string => text.slice(0, 200).replace(VALUES, '#')

export function readLogLine(raw: unknown): LogLine | null {
  const l = obj(raw)
  const [at, message] = [time(l?.time), typeof l?.message === 'string' ? l.message : null]
  if (!l || at === null || message === null) return null
  // The first line with something in it; what comes under it is its body.
  const end = message.indexOf('\n', Math.max(0, message.search(/\S/)))
  const text = oneLine(end < 0 ? message : message.slice(0, end), 600) || '(an empty line)'
  const who = whoOf(l.worker, l.source)
  return {
    key: `${l.time} ${who} ${text.slice(0, 60)}`,
    at,
    time: String(l.time),
    who,
    worker: str(l.worker),
    source: str(l.source) ?? 'worker',
    level: levelOf(l.level),
    text,
    body: end < 0 ? null : clean(message.slice(end + 1), 8000).trimEnd() || null,
    trace: str(l.trace_id),
    deployment: str(l.deployment_id),
    shape: `${who} ${levelOf(l.level)} ${shapeOf(text)}`,
  }
}
/** A page of the log search: oldest first, though it comes newest first. */
export function readPage(raw: unknown): { lines: LogLine[]; cursor: string | null } | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.lines)) return null
  const lines = o.lines.flatMap((l) => readLogLine(l) ?? []).reverse()
  const seen = new Map<string, number>()
  for (const l of lines) {
    const n = seen.get(l.key) ?? 0
    seen.set(l.key, n + 1)
    if (n) l.key += ` #${n}`
  }
  return { lines, cursor: str(o.next_cursor) }
}

/** All that a line says, with what comes under it. */
export const wholeLine = (l: Pick<LogLine, 'text' | 'body'>): string => (l.body ? `${l.text}\n${l.body}` : l.text)
/** The same as one text each, the newest first, for who shows only a few of them. */
export const readLines = (raw: unknown): Line[] | null =>
  readPage(raw)
    ?.lines.map((l) => ({ at: l.at, level: l.level, worker: l.who, text: wholeLine(l) }))
    .reverse() ?? null

/** Both in their order, each line once: two that are the very same in one page are two. */
export function join(a: readonly LogLine[], b: readonly LogLine[]): LogLine[] {
  if (!a.length) return [...b]
  const from = b[0]?.at ?? 0
  const near = new Set<string>()
  for (let i = a.length - 1; i >= 0 && a[i].at >= from; i--) near.add(a[i].key)
  const more = near.size ? b.filter((l) => !near.has(l.key)) : b
  const out = [...a, ...more]
  // Two copies of a worker don't write in one order: only then is it sorted.
  return more.length && more[0].at < a[a.length - 1].at ? out.sort((x, y) => x.at - y.at) : out
}

// ── The rows ────────────────────────────────────────────────────────────────

export type LogRow =
  | { kind: 'minute'; key: string; at: number }
  | {
      kind: 'line'
      key: string
      line: LogLine
      times: number
      text: string
      until: number
      named: boolean
      /** It is where the trouble began. */
      broke: boolean
    }
  | { kind: 'murmur'; key: string; at: number; lines: number; who: string[]; each: number[] }
  | { kind: 'note'; key: string; at: number; text: string; tone: 'secondary' | 'warning' }

/** What isn't there: lines that got lost on the way, or that were too many to read. */
export interface Hole {
  at: number
  text: string
}

/** Lines of one shape so near each other are one row. */
const NEAR = 15 * SECOND
/** A row tells no more than so much time: what comes after it must still come after it. */
const LONG = MINUTE
/** A line seen so often among those at hand is routine. */
const USUAL = 5
/** A murmur of fewer lines saves nothing. */
const FEW = 3
/** A worker that speaks so often a minute and then not at all for so long has gone quiet. */
const TALKS = 5
const SILENCE = 20 * SECOND
/** An error after so long without one is a new trouble. */
const CALM = MINUTE
/** The newest lines begin anywhere: an error counts as the first after so long without one in sight. */
const SEEN = 10 * SECOND

/**
 * The lines trouble began with: the first error after a while without any.
 * `opened`: a person went to the moment these begin at, and they begin right
 * before what went wrong.
 */
export function brokeOf(lines: readonly LogLine[], opened: boolean): ReadonlySet<string> {
  const out = new Set<string>()
  let last: number | null = null
  for (const l of lines) {
    if (l.level !== 'error') continue
    if (last === null ? opened || l.at - lines[0].at >= SEEN : l.at - last >= CALM) out.add(l.key)
    last = l.at
  }
  return out
}

const NONE: ReadonlySet<string> = new Set()

/** The first line's words, with `…` where the others differ. */
function common(first: string, others: readonly string[]): string {
  const words = first.split(' ')
  const vary = new Set<number>()
  for (const other of others) {
    const o = other.split(' ')
    if (o.length !== words.length) continue
    for (let i = 0; i < words.length; i++) if (o[i] !== words[i]) vary.add(i)
  }
  return words.map((w, i) => (vary.has(i) ? w.replace(VALUES, '…') : w)).join(' ')
}

export function rowsOf(
  lines: readonly LogLine[],
  /** `folded`: false where a person looks for something: then each line is there. `open`: the rows opened by hand. */
  {
    folded,
    open,
    holes = [],
    whole = true,
    broke = NONE,
    column = false,
  }: {
    folded: boolean
    open: ReadonlySet<string>
    holes?: readonly Hole[]
    /** Every line of these voices is here: only then is a silence one. */
    whole?: boolean
    /** The lines trouble began with (`brokeOf`). */
    broke?: ReadonlySet<string>
    /** They are one voice of several side by side: its silence stands where it began. */
    column?: boolean
  },
): LogRow[] {
  const out: LogRow[] = []
  const shapes = new Map<string, number>()
  const talk = new Map<string, number>()
  if (folded)
    for (const l of lines) {
      shapes.set(l.shape, (shapes.get(l.shape) ?? 0) + 1)
      talk.set(l.who, (talk.get(l.who) ?? 0) + 1)
    }
  const span = lines.length ? Math.max(MINUTE, lines[lines.length - 1].at - lines[0].at) : MINUTE
  const usual = (l: LogLine) => folded && !wrong(l.level) && (shapes.get(l.shape) ?? 0) >= USUAL
  const last = new Map<string, LogLine>()
  /** The rows still taking lines of their shape. */
  const runs = new Map<string, { row: LogRow & { kind: 'line' }; texts: string[]; last: number }>()
  let murmur: LogLine[] = []
  let minute = -1
  let voice = ''
  let hole = 0

  const line = (l: LogLine) => {
    out.push({
      kind: 'line',
      key: l.key,
      line: l,
      times: 1,
      text: l.text,
      until: l.at,
      named: l.who !== voice,
      broke: broke.has(l.key),
    })
    voice = l.who
  }
  const hush = () => {
    if (!murmur.length) return
    const key = `usual ${murmur[0].key}`
    if (murmur.length < FEW || open.has(key)) for (const l of murmur) line(l)
    else {
      const each = new Map<string, number>()
      for (const l of murmur) each.set(l.who, (each.get(l.who) ?? 0) + 1)
      out.push({
        kind: 'murmur',
        key,
        at: murmur[0].at,
        lines: murmur.length,
        who: [...each.keys()],
        each: [...each.values()],
      })
      voice = ''
    }
    murmur = []
  }
  for (const l of lines) {
    while (hole < holes.length && holes[hole].at <= l.at) {
      hush()
      out.push({
        kind: 'note',
        key: `hole ${holes[hole].at} ${hole}`,
        at: holes[hole].at,
        text: holes[hole++].text,
        tone: 'warning',
      })
    }
    const m = Math.floor(l.at / MINUTE)
    if (m !== minute) {
      hush()
      out.push({ kind: 'minute', key: `m ${m}`, at: m * MINUTE })
      minute = m
      voice = ''
    }
    if (folded && whole) {
      const before = last.get(l.who)
      last.set(l.who, l)
      // One that broke and then says nothing is the story, however little it speaks.
      const talks = before?.level === 'error' || (talk.get(l.who) ?? 0) / (span / MINUTE) >= TALKS
      if (before && l.at - before.at > SILENCE && talks) {
        hush()
        out.push({
          kind: 'note',
          key: `quiet ${l.key}`,
          at: column ? before.at + 1 : l.at - 1,
          text: `${l.who} said nothing for ${lasting(l.at - before.at)}`,
          tone: 'secondary',
        })
        voice = ''
      }
    }
    if (usual(l)) {
      murmur.push(l)
      continue
    }
    const run = folded ? runs.get(l.shape) : undefined
    if (run && l.at - run.last < NEAR && l.at - run.row.line.at < LONG) {
      run.last = l.at
      if (open.has(run.row.key)) {
        hush()
        line(l)
        continue
      }
      run.row.times++
      run.row.until = l.at
      // A few are enough to tell what varies.
      if (run.texts.length < 12) run.texts.push(l.text)
      continue
    }
    hush()
    line(l)
    if (folded) runs.set(l.shape, { row: out[out.length - 1] as LogRow & { kind: 'line' }, texts: [], last: l.at })
  }
  hush()
  for (; hole < holes.length; hole++)
    out.push({
      kind: 'note',
      key: `hole ${holes[hole].at} ${hole}`,
      at: holes[hole].at,
      text: holes[hole].text,
      tone: 'warning',
    })
  for (const { row, texts } of runs.values()) if (texts.length) row.text = common(row.text, texts)
  return out
}

/** A moment of several voices, each in its own column. */
export interface Slot {
  kind: 'slot'
  key: string
  at: number
  cells: (LogRow | null)[]
}
const rowAt = (r: LogRow): number => (r.kind === 'line' ? r.line.at : r.at)
/** What is said within so long of each other stands side by side. */
const BESIDE = SECOND
const isWrong = (r: LogRow | null): boolean =>
  r?.kind === 'line' && (r.line.level === 'error' || r.line.level === 'warn')
/**
 * The same rows, a column for each voice and one clock for all: what one says
 * and what another answers are read across. What went wrong begins a moment of
 * its own, so that its cause and what came of it stand together. It is in
 * order, not to scale: a silence is said in its own column, beside what the
 * others say while it lasts.
 */
export function slotsOf(
  lines: readonly LogLine[],
  voices: readonly string[],
  opts: Parameters<typeof rowsOf>[1],
): (Slot | (LogRow & { kind: 'minute' }))[] {
  const all = voices
    .flatMap((who, column) =>
      rowsOf(
        lines.filter((l) => l.who === who),
        { ...opts, holes: column ? [] : opts.holes, column: true },
      ).flatMap((row) => (row.kind === 'minute' ? [] : [{ row, column, at: rowAt(row) }])),
    )
    .sort((a, b) => a.at - b.at)
  const out: ReturnType<typeof slotsOf> = []
  let slot: Slot | null = null
  let minute = -1
  /** The silences that wait for a moment with room in their column. */
  let quiet: typeof all = []
  const begin = (row: LogRow, at: number): Slot => {
    const s: Slot = { kind: 'slot', key: `slot ${row.key}`, at, cells: voices.map(() => null) }
    out.push(s)
    return s
  }
  const alone = () => {
    if (!quiet.length) return
    const s = begin(quiet[0].row, quiet[0].at)
    for (const q of quiet) s.cells[q.column] = q.row
    quiet = []
  }
  for (const one of all) {
    const { row, column, at } = one
    if (row.kind === 'note' && row.key.startsWith('quiet ')) {
      quiet.push(one)
      continue
    }
    const m = Math.floor(at / MINUTE)
    if (m !== minute) {
      alone()
      out.push({ kind: 'minute', key: `m ${m}`, at: m * MINUTE })
      minute = m
      slot = null
    }
    const breaks = isWrong(row) && !slot?.cells.some(isWrong)
    if (!slot || breaks || slot.cells[column] || at - slot.at > BESIDE) {
      // Nobody else spoke before it did again.
      if (quiet.some((q) => q.column === column)) alone()
      slot = begin(row, at)
      for (const q of quiet) slot.cells[q.column] = q.row
      quiet = []
    }
    slot.cells[column] = row
  }
  alone()
  return out
}

/** `29 usual lines from api and notify`: what the bar of a murmur stands for. */
export const murmurText = (r: LogRow & { kind: 'murmur' }): string =>
  `${grouped(r.lines)} usual lines from ${r.who.length > 2 ? `${r.who.length} voices` : r.who.join(' and ')}`

// ── How it went, above the lines ────────────────────────────────────────────

export interface Tally {
  from: number
  every: number
  rest: readonly number[]
  warn: readonly number[]
  error: readonly number[]
}
/** `/logs/histogram`, with what isn't a problem too. */
export function readTally(raw: unknown): Tally | null {
  const o = obj(raw)
  const every = typeof o?.step_seconds === 'number' && o.step_seconds > 0 ? o.step_seconds * SECOND : 0
  if (!o || !every || !Array.isArray(o.buckets)) return null
  const n = (v: unknown): number => (typeof v === 'number' && v > 0 ? v : 0)
  const rows = list(o.buckets).flatMap((b) => {
    const [x, at] = [obj(b), time(obj(b)?.start)]
    return x && at !== null ? [{ at, rest: n(x.debug) + n(x.info), warn: n(x.warn), error: n(x.error) }] : []
  })
  return {
    from: rows[0]?.at ?? 0,
    every,
    rest: rows.map((r) => r.rest),
    warn: rows.map((r) => r.warn),
    error: rows.map((r) => r.error),
  }
}
/** Several stretches side by side as one; a part not read yet is a gap (null), never a silence. */
export function tallies(parts: readonly (Tally | null | undefined)[], from: number, every: number, count: number) {
  const row = () => Array.from({ length: count }, (): number | null => null)
  const [rest, warn, error] = [row(), row(), row()]
  for (const p of parts) {
    if (!p) continue
    for (let i = 0; i < p.rest.length; i++) {
      const at = Math.floor((p.from + i * p.every - from) / every)
      if (at < 0 || at >= count) continue
      rest[at] = (rest[at] ?? 0) + p.rest[i]
      warn[at] = (warn[at] ?? 0) + p.warn[i]
      error[at] = (error[at] ?? 0) + p.error[i]
    }
  }
  return { rest, warn, error }
}
export type Hour = ReturnType<typeof tallies>

/** Where trouble begins: a stretch with errors after one without, or with warnings where there is no error at all. */
export function troubles(h: Hour): number[] {
  const of = h.error.some((n) => n) ? h.error : h.warn
  return of.flatMap((n, i) => (n && !of[i - 1] ? [i] : []))
}
/** `FATAL ERROR:` and the like say how bad it is, not what it was. */
const LOUD = /^(?:(?:fatal error|error|fatal|panic|uncaught)\s*:\s*)+/i
/** What went wrong, in few words: a worker out of memory is said as that, anything else in its own words. */
export function wrongText(l: Pick<LogLine, 'who' | 'text' | 'source'>): string {
  if (l.source !== 'worker') return l.text
  if (/\bout of memory\b|\bheap limit\b/i.test(l.text)) return `${l.who} ran out of memory`
  return `${l.who}: ${l.text.replace(LOUD, '') || l.text}`
}
/** `27 errors, 4 warnings and 214 other lines`. */
export function countsText(h: Hour, i: number): string {
  if (h.rest[i] === null || h.rest[i] === undefined) return 'Not read yet'
  const [e, w, r] = [h.error[i] ?? 0, h.warn[i] ?? 0, h.rest[i] ?? 0]
  const parts = [e ? many(e, 'error') : null, w ? many(w, 'warning') : null].filter((x): x is string => !!x)
  if (!parts.length) return r ? many(r, 'line') : 'It said nothing'
  return `${parts.join(', ')}${r ? ` and ${many(r, 'other line')}` : ''}`
}

// ── Who speaks ──────────────────────────────────────────────────────────────

export interface Facets {
  problems: number
  /** The most talkative first. */
  voices: readonly { who: string; count: number }[]
  /** Voices there was no room for. */
  others: number
}
export function readFacets(raw: unknown): Facets | null {
  const o = obj(raw)
  if (!o) return null
  const pairs = (v: unknown) =>
    list(Array.isArray(v) ? v : obj(v)?.values).flatMap((x) => {
      const [value, n] = [str(obj(x)?.value), obj(x)?.count]
      return value && typeof n === 'number' ? [{ value, count: n }] : []
    })
  const others = obj(obj(o.workers)?.other)?.values
  return {
    problems: pairs(o.levels).reduce((a, l) => a + (l.value === 'warn' || l.value === 'error' ? l.count : 0), 0),
    voices: [
      ...pairs(o.workers).map((w) => ({ who: whoOf(w.value, null), count: w.count })),
      ...pairs(o.sources)
        .filter((s) => s.value !== 'worker')
        .map((s) => ({ who: whoOf(null, s.value), count: s.count })),
    ],
    others: typeof others === 'number' ? others : 0,
  }
}

/** A line's own offset from another: `+57 ms`, `−1.1 s`. */
export function offset(ms: number): string {
  const n = Math.abs(ms)
  const said = n < SECOND ? `${n} ms` : n < MINUTE ? `${Math.round(n / 100) / 10} s` : `${Math.round(n / MINUTE)} min`
  return ms === 0 ? 'here' : `${ms < 0 ? '−' : '+'}${said}`
}

/** A request's id, whole: iii cloud looks for it by itself, not among the words. */
export const isTrace = (words: string): boolean => /^[0-9a-f]{32}$/i.test(words.trim())
