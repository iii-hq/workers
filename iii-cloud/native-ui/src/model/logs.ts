/**
 * What the log says: lines that differ only in their values are one sentence
 * (`iii-cloud::logs::said`). Everything in a line was written by whoever
 * wrote the worker, or by its visitors: it is shown as it reads, never
 * followed, and what would change how a screen reads is taken out.
 */

import { type Level, list, num, obj, str, time } from './api'
import { clean, oneLine } from './text'
import { and, DAY, grouped, lasting, MINUTE, many, plain, SECOND } from './words'

export { clean, oneLine }

// ── Reading ─────────────────────────────────────────────────────────────────

export type HoleKind = 'number' | 'duration' | 'size' | 'time' | 'id' | 'address' | 'email' | 'text'
export interface Hole {
  kind: HoleKind
  /** The commonest first, five at most. */
  values: readonly { value: string; count: number }[]
  distinct: number
  min: number | null
  max: number | null
  /** What was never there before the version: the words are old, what they are about is new. */
  fresh: readonly { value: string; count: number }[]
}
export type SaidState = 'new' | 'more' | 'same' | 'gone' | 'unknown'
export interface LogText {
  at: number
  text: string
  /** The lines under it: a stack trace's frames, a printed object. */
  body: string | null
  trace: string | null
}
export interface Sentence {
  id: string
  /** The words, with `{0}`, `{1}` where its values were. */
  say: string
  holes: readonly Hole[]
  /** Who says it: a worker, or the part of iii cloud that did. */
  who: string
  /** null: not a worker's own line. */
  worker: string | null
  level: Level
  count: number
  first: number | null
  last: number | null
  /** null: not every line of then was read, and none was found. */
  buckets: readonly (number | null)[]
  state: SaidState
  sample: LogText | null
  before: number | null
  /** How often it was said before, over the same length of time. */
  beforeBuckets: readonly (number | null)[]
}
export interface Compared {
  deployment: string
  number: number | null
  live: number | null
  /** Why nobody can say what is new, and why not of all of it. */
  unknown: string | null
  partly: string | null
}
/** What wasn't read, and why. */
export interface Capped {
  /** Every line since then was; null: what is missing is all over the time told. */
  at: number | null
  message: string
}
export interface SaidLog {
  read: number
  /** How many there are, where iii cloud says it. */
  total: number | null
  /** Which were read to the last one: what went wrong, and the rest. */
  whole: { problems: boolean; others: boolean }
  /** Whose secrets couldn't be told, so that one of them may stand in a line. */
  unhidden: string | null
  capped: Capped | null
  compared: Compared | null
  sentences: readonly Sentence[]
  /** Those an answer has no room for. */
  rest: { sentences: number; lines: number } | null
}

const LEVELS: Record<string, Level> = { debug: 'debug', info: 'info', warn: 'warn', error: 'error' }
export const levelOf = (v: unknown): Level => LEVELS[String(v)] ?? 'info'
const KINDS = new Set<string>(['number', 'duration', 'size', 'time', 'id', 'address', 'email', 'text'])
const STATES = new Set<string>(['new', 'more', 'same', 'gone'])
const count = (v: unknown): number => Math.max(0, num(v) ?? 0)
/** `iii` is what the engine is called on every other page. */
const SOURCES: Record<string, string> = {
  engine: 'iii',
  build: 'the build',
  provisioning: 'the setup',
  release: 'the release',
}
export const whoOf = (worker: unknown, source: unknown): string =>
  oneLine(str(worker) ?? '', 60) || SOURCES[String(source)] || 'a worker'

/** A sentence of the worker's own, in one line. */
export const told = (v: unknown): string | null => oneLine(plain(str(v) ?? ''), 300) || null
const readCapped = (raw: unknown): Capped | null => {
  const o = obj(raw)
  return o ? { at: time(o.at), message: told(o.message) ?? 'Not all of it was read.' } : null
}

const perhaps = (v: unknown): number | null => (v === null ? null : count(v))
const valuesOf = (raw: unknown): { value: string; count: number }[] =>
  list(raw).flatMap((v) => {
    const one = obj(v)
    return typeof one?.value === 'string' ? [{ value: oneLine(one.value, 120), count: count(one.count) }] : []
  })

function readSentence(entry: unknown): Sentence | null {
  const g = obj(entry)
  const [id, say] = [str(g?.id), str(g?.say)]
  if (!g || !id || !say) return null
  const sample = obj(g.sample)
  const at = time(sample?.at)
  const before = obj(g.before)
  return {
    id,
    say: oneLine(say, 600),
    holes: list(g.holes).map((h): Hole => {
      const x = obj(h)
      return {
        kind: (KINDS.has(String(x?.kind)) ? x?.kind : 'text') as HoleKind,
        values: valuesOf(x?.values),
        distinct: count(x?.distinct),
        min: num(x?.min),
        max: num(x?.max),
        fresh: valuesOf(x?.new),
      }
    }),
    who: whoOf(g.worker, g.source),
    worker: str(g.worker),
    level: levelOf(g.level),
    count: count(g.count),
    first: time(g.first),
    last: time(g.last),
    buckets: list(g.buckets).map(perhaps),
    state: STATES.has(String(g.state)) ? (g.state as SaidState) : 'unknown',
    sample:
      sample && at !== null
        ? { at, text: str(sample.text) ?? '', body: str(sample.body), trace: str(sample.trace_id) }
        : null,
    before: num(before?.count),
    beforeBuckets: list(before?.buckets).map(perhaps),
  }
}

/** All of an answer but its sentences: those are read a few at a time (`readSome`). */
export function readSaidLog(raw: unknown, sentences?: readonly Sentence[]): SaidLog | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.groups)) return null
  const c = obj(o.compared)
  const deployment = str(c?.deployment_id)
  const [rest, whole] = [obj(o.rest), obj(o.whole)]
  // One that doesn't say it read everything alike: all of it, or not.
  const all = obj(o.capped) === null
  return {
    read: count(o.read),
    total: num(o.total),
    unhidden: told(o.unhidden),
    whole: whole
      ? { problems: whole.problems === true, others: whole.others === true }
      : { problems: all, others: all },
    capped: readCapped(o.capped),
    compared: deployment
      ? {
          deployment,
          number: num(c?.number),
          live: time(c?.live_at),
          unknown: told(c?.unknown),
          partly: told(c?.partly),
        }
      : null,
    sentences: sentences ?? readSome(o.groups),
    rest: rest ? { sentences: count(rest.groups), lines: count(rest.lines) } : null,
  }
}
/** Each once, by its id: `seen` goes from one part of an answer to the next. */
export const readSome = (groups: readonly unknown[], seen = new Set<string>()): Sentence[] =>
  groups.flatMap((entry) => {
    const s = readSentence(entry)
    if (!s || seen.has(s.id)) return []
    seen.add(s.id)
    return [s]
  })

/** Lines of one sentence, newest first (`iii-cloud::logs::lines`). */
export interface SaidLine extends LogText {
  level: Level
  who: string
  worker: string | null
}
export interface SaidLines {
  lines: readonly SaidLine[]
  cursor: string | null
  capped: Capped | null
  /** As of a log: a value kept secret may stand in a line. */
  unhidden: string | null
}
export function readSaidLines(raw: unknown): SaidLines | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.lines)) return null
  return {
    lines: o.lines.flatMap((entry): SaidLine[] => {
      const l = obj(entry)
      const at = time(l?.at)
      return l && at !== null
        ? [
            {
              at,
              text: str(l.text) ?? '',
              body: str(l.body),
              trace: str(l.trace_id),
              level: levelOf(l.level),
              who: whoOf(l.worker, null),
              worker: str(l.worker),
            },
          ]
        : []
    }),
    cursor: str(o.cursor),
    capped: readCapped(o.capped),
    unhidden: told(o.unhidden),
  }
}

// ── A sentence in words ─────────────────────────────────────────────────────

/** 1.3, 3,355. */
const figure = (n: number): string => (Number.isInteger(n) ? grouped(n) : String(Math.round(n * 100) / 100))
/** `84 ms`, `2.7 s`, `4 minutes`. */
export function took(ms: number): string {
  if (ms < SECOND) return `${figure(ms < 10 ? ms : Math.round(ms))} ms`
  if (ms < MINUTE) return `${figure(Math.round(ms / 100) / 10)} s`
  return lasting(ms)
}
const size = (n: number): string => {
  const units = ['bytes', 'KiB', 'MiB', 'GiB', 'TiB']
  let [value, i] = [n, 0]
  while (value >= 1000 && i < units.length - 1) {
    value /= 1024
    i++
  }
  return `${figure(Math.round(value * 10) / 10)} ${units[i]}`
}
const NOUN: Record<HoleKind, [string, string]> = {
  number: ['number', 'numbers'],
  duration: ['time', 'times'],
  size: ['size', 'sizes'],
  time: ['time', 'times'],
  id: ['id', 'ids'],
  address: ['address', 'addresses'],
  email: ['email', 'emails'],
  text: ['value', 'values'],
}
/** `131 ids`, in what the hole holds. */
export const manyOf = (h: Hole): string => many(h.distinct, ...NOUN[h.kind])

/** What stood in a place of a sentence, in little room: `131 ids`, `1.3 to 7.3`, or the one value it had. */
export function holeText(h: Hole | undefined): string {
  if (!h) return '…'
  if (h.fresh.length) return `${and(h.fresh.map((v) => v.value.slice(0, 40)))}, new here`
  if (h.distinct <= 1 && h.values[0]) return h.values[0].value || '…'
  if (h.min !== null && h.max !== null && h.min < h.max && h.kind !== 'id') {
    const say = h.kind === 'duration' ? took : h.kind === 'size' ? size : figure
    return `${say(h.min)} to ${say(h.max)}`
  }
  return h.distinct ? manyOf(h) : '…'
}

const HOLE = /\{(\d{1,3})\}/g
/** What varied, or is new, is a place; the one value it always had is only a word. */
const isPlace = (h: Hole | undefined): boolean => !!h && (h.distinct > 1 || h.fresh.length > 0)
/** The sentence as one text: what varies stands in ‹›, what doesn't is only there. */
export const sayText = (s: Pick<Sentence, 'say' | 'holes'>): string =>
  s.say.replace(HOLE, (_, i) => {
    const h = s.holes[Number(i)]
    return h && isPlace(h) ? `‹${holeText(h)}›` : holeText(h)
  })

const LEFTWARD = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufefc]/
/** `sayText` for the screen: in a sentence that runs from right to left, each place is held together, so `3 to 4` isn't read as `4 to 3`. */
export const drawnText = (s: Pick<Sentence, 'say' | 'holes'>): string =>
  LEFTWARD.test(s.say) ? sayText({ ...s, say: s.say.replace(HOLE, (hole) => `\u2066${hole}\u2069`) }) : sayText(s)

/** The sentence with its places to tap, for `Sentence`: a word that holds one is the place, so nothing is torn apart. */
export type SayPart = string | { id: string; text: string; label: string }
export function sayParts(s: Pick<Sentence, 'say' | 'holes'>): SayPart[] {
  const out: SayPart[] = []
  let words: string[] = []
  const flush = () => {
    if (words.length) out.push(words.join(' '))
    words = []
  }
  for (const word of s.say.split(' ')) {
    const holes = [...word.matchAll(HOLE)].map((m) => Number(m[1])).filter((i) => isPlace(s.holes[i]))
    const text = word.replace(HOLE, (_, i) => holeText(s.holes[Number(i)]))
    // The host draws 64 parts: what is left is words.
    if (!holes.length || out.length >= 60) words.push(text)
    else {
      flush()
      const h = s.holes[holes[0]]
      out.push({ id: String(holes[0]), text: text.replace(/ /g, '\u00a0'), label: manyOf(h) })
    }
  }
  flush()
  return out
}
/** The sentence as it was said most often: its commonest value in each place. */
export const usualText = (s: Pick<Sentence, 'say' | 'holes'>): string =>
  s.say.replace(HOLE, (_, i) => s.holes[Number(i)]?.values[0]?.value || '…')

/** The places of a sentence to look into. */
export const varied = (s: Pick<Sentence, 'say' | 'holes'>): number[] =>
  s.holes.flatMap((h, i) => (isPlace(h) ? [i] : []))

/** The sentence with nothing of a visitor's in it: only the worker's own words. For whoever acts on what it reads. */
export const bareText = (s: Pick<Sentence, 'say' | 'holes'>): string =>
  s.say
    .replace(HOLE, (_, i) => {
      const h = s.holes[Number(i)]
      return h && (h.kind === 'number' || h.kind === 'duration' || h.kind === 'size') ? holeText(h) : '…'
    })
    .replace(/["“”]/g, '')
    .slice(0, 240)

/** `6 times`, `once`. */
export const timesText = (n: number): string => (n === 1 ? 'once' : `${grouped(n)} times`)

/** `Read in part, 40,000 of 412,318 lines`: what there is to say of how it was read, in one line; null: nothing. */
export function partText(log: SaidLog): string | null {
  if (log.capped)
    return `Read in part, ${log.total !== null && log.total > log.read ? `${grouped(log.read)} of ${grouped(log.total)} lines` : many(log.read, 'line')}`
  if (log.compared?.partly) return `Read in part before ${nameOf(log.compared)}`
  if (log.rest)
    return `${many(log.rest.sentences, 'more thing')} it said ${log.rest.sentences === 1 ? 'isn’t' : 'aren’t'} here`
  return log.unhidden ? 'A secret may stand in it' : null
}

/** Where a page reads the log by itself no pipe is opened for it. Who opens the log asks for that, and has it hidden. */
export const isShut = (why: string | null | undefined): boolean => / wasn.t opened/.test(why ?? '')
export const shutText = (why: string | null | undefined): string | null =>
  why ? (isShut(why) ? `${why} Open the log to hide it.` : why) : null
/** The same in one line, where a press opens the log. */
export const shutLine = (why: string | null | undefined): string | null =>
  why ? `A secret may stand in it${isShut(why) ? '. Open it to hide it' : ''}` : null

/** That nothing went wrong, of what was read: `whole` only where all of it was. */
export const nothingWrong = (log: Pick<SaidLog, 'whole' | 'read'> | null, hours: number): string =>
  !log || log.whole.problems
    ? `Nothing went wrong in ${hours} hours`
    : `Nothing went wrong in the ${many(log.read, 'line')} that ${log.read === 1 ? 'was' : 'were'} read. There are more`
/** Whether a sentence may have been said more often than it was found. */
export const atLeast = (log: Pick<SaidLog, 'whole'>, s: Pick<Sentence, 'level'>): boolean =>
  !(wrong(s.level) ? log.whole.problems : log.whole.others)
/** `at least 312 times`. */
export const saidText = (log: Pick<SaidLog, 'whole'> | null, s: Pick<Sentence, 'level' | 'count'>): string =>
  `${log && atLeast(log, s) ? 'at least ' : ''}${timesText(s.count)}`
/** Whether a line says this sentence: its own words, in their order, from its beginning. */
export function says(s: Pick<Sentence, 'say'>, text: string): boolean {
  const line = oneLine(text, 4096)
  const words = s.say.split(/\{\d{1,3}\}/)
  if (!words.some((w) => w.trim())) return false
  let from = 0
  for (let i = 0; i < words.length; i++) {
    const at = line.indexOf(words[i], from)
    if (at < 0 || (i === 0 && at > 0)) return false
    from = at + words[i].length
  }
  return words[words.length - 1] ? line.endsWith(words[words.length - 1]) : true
}

// ── What the page says ──────────────────────────────────────────────────────

const NTH = ['', 'first', '2nd', '3rd']
/** `6th`. */
export const nth = (n: number): string =>
  NTH[n] ?? `${grouped(n)}${n % 100 > 10 && n % 100 < 14 ? 'th' : (['th', 'st', 'nd', 'rd'][n % 10] ?? 'th')}`
/**
 * `the 6th time`, for what was said at a moment: only where it was said once
 * in that stretch, so that nobody counts wrong. What a version before said
 * too is counted within the hours that were read.
 */
export function timeText(
  s: Sentence,
  log: Pick<SaidLog, 'whole'> & { from: number; to: number },
  at: number,
): string | null {
  const n = s.buckets.length
  if (!n || atLeast(log, s) || at < log.from || at >= log.to) return null
  const i = Math.floor((at - log.from) / ((log.to - log.from) / n))
  if (s.buckets[i] !== 1) return null
  const time = `the ${nth(s.buckets.slice(0, i + 1).reduce<number>((a, x) => a + (x ?? 0), 0))} time`
  return s.state === 'new' ? time : `${time} in ${lasting(log.to - log.from)}`
}

export const wrong = (level: Level): boolean => level === 'warn' || level === 'error'
/** `#57`, or what it is called without a number. */
export const nameOf = (c: Compared | null): string => (c?.number ? `#${c.number}` : 'this version')

/** `12,099 lines say 18 things`. */
export function headline(log: SaidLog, shown: readonly Sentence[] = log.sentences, all = true): string {
  const said = shown.filter((s) => s.state !== 'gone')
  const lines = all ? (log.total ?? log.read) : said.reduce((a, s) => a + s.count, 0)
  const part = !(log.whole.problems && log.whole.others)
  const things = said.length + (all ? (log.rest?.sentences ?? 0) : 0)
  if (!lines && !things) return 'It said nothing'
  if (!things) return `${many(lines, 'line')}, nothing to read in ${lines === 1 ? 'it' : 'them'}`
  const least = !all && said.some((s) => atLeast(log, s)) ? 'At least ' : ''
  return `${least}${many(lines, 'line')} ${lines === 1 ? 'says' : 'say'} ${all && part ? 'at least ' : ''}${many(things, 'thing')}`
}

/** Said before, with something in it that never was. */
const isNamed = (s: Sentence): boolean =>
  (s.state === 'same' || s.state === 'more') && s.holes.some((h) => h.fresh.length > 0)
/** `8 are new since #57, 1 is gone`; null: there is nothing to compare with, and `whyUnknown` says so. */
export function newsLine(log: SaidLog, shown: readonly Sentence[] = log.sentences): string | null {
  const c = log.compared
  if (!c || c.unknown) return null
  const n = (state: SaidState) => shown.filter((s) => s.state === state).length
  const [fresh, more, gone] = [n('new'), n('more'), n('gone')]
  const named = shown.filter(isNamed).length
  const parts = [
    fresh
      ? `${grouped(fresh)} ${fresh === 1 ? 'is' : 'are'} new since ${nameOf(c)}`
      : `${n('unknown') ? 'Nothing new was found' : 'Nothing is new'} since ${nameOf(c)}`,
    ...(named ? [`${grouped(named)} ${named === 1 ? 'names' : 'name'} something new`] : []),
    ...(more ? [`${grouped(more)} said more often`] : []),
    ...(gone ? [`${grouped(gone)} ${gone === 1 ? 'is' : 'are'} gone`] : []),
  ]
  return parts.join(', ')
}
/** Why nobody can say what is new; null: it can be said. */
export function whyUnknown(log: SaidLog): string | null {
  if (!log.compared) return 'No version serves here: what is new can’t be told.'
  return log.compared.unknown ? `What is new can’t be told. ${log.compared.unknown}` : null
}

export interface Section {
  id: 'new' | 'named' | 'wrong' | 'more' | 'same' | 'gone'
  title: string
  sentences: readonly Sentence[]
}
export const GRAVE: Record<Level, number> = { error: 0, warn: 1, info: 2, debug: 3 }
/** The gravest first, then the commonest. */
const byWeight = (a: Sentence, b: Sentence): number =>
  GRAVE[a.level] - GRAVE[b.level] || b.count - a.count || a.id.localeCompare(b.id)

/** What is new, as it came: of two equally grave ones, the first said is nearer the cause. */
const byCause = (a: Sentence, b: Sentence): number =>
  GRAVE[a.level] - GRAVE[b.level] || (a.first ?? 0) - (b.first ?? 0) || a.id.localeCompare(b.id)

/** What is new, what is said more, what stopped and what was there before; with nothing to compare, what went wrong first. */
export function sections(shown: readonly Sentence[], compared: Compared | null = null): Section[] {
  const name = nameOf(compared)
  const of = (state: SaidState) => shown.filter((s) => s.state === state && !isNamed(s)).sort(byWeight)
  const rest = of('unknown')
  const bad = rest.filter((s) => wrong(s.level))
  const all: Section[] = [
    { id: 'new', title: `NEW SINCE ${name}`, sentences: of('new').sort(byCause) },
    { id: 'named', title: 'SAME WORDS, NEW VALUES', sentences: shown.filter(isNamed).sort(byWeight) },
    { id: 'wrong', title: 'WHAT WENT WRONG', sentences: bad },
    { id: 'more', title: `MORE OFTEN SINCE ${name}`, sentences: of('more') },
    // The gone are few and say what a version took away: before the long list of what stays.
    { id: 'gone', title: `GONE SINCE ${name}`, sentences: shown.filter((s) => s.state === 'gone') },
    { id: 'same', title: 'AS BEFORE', sentences: of('same') },
    { id: 'same', title: bad.length ? 'THE REST' : 'WHAT IT SAYS', sentences: rest.filter((s) => !wrong(s.level)) },
  ]
  return all.filter((s) => s.sentences.length > 0)
}

// ── Choosing ────────────────────────────────────────────────────────────────

export interface Filter {
  /** Only what went wrong. */
  problems: boolean
  worker: string | null
  search: string
  /** Only the lines of one version, by its id. */
  version: string | null
}
export const ALL: Filter = { problems: false, worker: null, search: '', version: null }
export const isNarrow = (f: Filter): boolean => f.problems || f.worker !== null || !!f.search || f.version !== null
/** The sentences a person asked for, the quiet ones left out unless they are asked for. */
export const chosen = (all: readonly Sentence[], f: Filter, quiet: ReadonlySet<string>): Sentence[] =>
  all.filter((s) => !quiet.has(s.id) && (!f.problems || wrong(s.level)) && (f.worker === null || s.who === f.worker))

/** Who speaks, the ones with the most problems first, with how many lines each. */
export interface Voice {
  who: string
  lines: number
  wrong: number
}
export function voices(all: readonly Sentence[]): Voice[] {
  const by = new Map<string, Voice>()
  for (const s of all) {
    const v = by.get(s.who) ?? { who: s.who, lines: 0, wrong: 0 }
    v.lines += s.count
    if (wrong(s.level)) v.wrong += s.count
    by.set(s.who, v)
  }
  return [...by.values()].sort((a, b) => b.lines - a.lines || a.who.localeCompare(b.who))
}

/** How far from now a time has its day named with it: the same hour of yesterday, or of tomorrow, reads the same. */
export const isFar = (at: number, now: number): boolean => Math.abs(now - at) > 20 * 60 * MINUTE

/** `16 minutes after #57 went live`: how soon a version said it first. */
export function sinceLive(s: Sentence, c: Compared | null): string | null {
  if (!c?.live || s.first === null || s.first < c.live || s.state !== 'new') return null
  const after = s.first - c.live
  return `${after < MINUTE ? 'Right' : lasting(after)} after ${nameOf(c)} went live, and never before`
}
/** `1,204 times before`, of what isn't said any more. */
export const goneText = (s: Pick<Sentence, 'before'>): string =>
  s.before === null ? 'said before, not counted' : `${timesText(s.before)} before`
/** `once before, 208 times since`. */
export function thenAndNow(s: Sentence): string | null {
  if (s.before === null) return null
  if (s.state === 'gone') return `${timesText(s.before)} before, never since`
  return s.before ? `${timesText(s.before)} before, ${timesText(s.count)} in this time` : null
}

/** The seconds of a time, `11.951`: the same in every zone, so the host's hour and minute go before them. */
export function seconds(at: number): string {
  const ms = ((Math.floor(at) % MINUTE) + MINUTE) % MINUTE
  return `${String(Math.floor(ms / SECOND)).padStart(2, '0')}.${String(ms % SECOND).padStart(3, '0')}`
}
/** iii cloud keeps the log for so long. */
export const KEPT = 7 * DAY
