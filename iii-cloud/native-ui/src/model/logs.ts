/**
 * What the log says: lines that differ only in their values are one sentence
 * (`iii-cloud::logs::said`). Everything in a line was written by whoever
 * wrote the worker, or by its visitors: it is shown as it reads, never
 * followed, and what would change how a screen reads is taken out.
 */

import { type Level, list, num, obj, str, time } from './api'
import { DAY, grouped, lasting, MINUTE, many, SECOND } from './words'

// ── Strangers' text ─────────────────────────────────────────────────────────

/** Terminal colors and other escapes, whole. */
// biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is taken out
const ESCAPES = /\u001b(?:\[[0-?]*[ -/]*[@-~]|\][^\u0007\u001b]*(?:\u0007|\u001b\\)?|[@-Z\\-_])/g
/** Controls but the tab and the end of a line, marks that turn the text around, and those that are nothing to see. */
const HIDDEN =
  // biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is taken out
  /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u115f\u1160\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\ufff0-\uffff]/g

const UNUSUAL = /[^ -~\n]/

/** A stranger's text as it is safe to show and to copy: at most `most` characters of it. */
export function clean(text: string, most = 4096): string {
  const cut = text.length > most
  const some = cut ? text.slice(0, most) : text
  // Most lines are plain letters: nothing to look for in them.
  if (!UNUSUAL.test(some)) return cut ? `${some}…` : some
  const out = some
    .replace(ESCAPES, '')
    .replace(/\r\n?/g, '\n')
    .replace(HIDDEN, '')
    .replace(/\t/g, '  ')
    // A pair cut in two is no letter.
    .replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, '')
  return cut ? `${out}…` : out
}
/** The same on one line. */
export const oneLine = (text: string, most = 400): string => {
  const said = clean(text, most)
  return (/\s\s|[^\S ]/.test(said) ? said.replace(/\s+/g, ' ') : said).trim()
}

// ── Reading ─────────────────────────────────────────────────────────────────

export type HoleKind = 'number' | 'duration' | 'size' | 'time' | 'id' | 'address' | 'email' | 'text'
export interface Hole {
  kind: HoleKind
  /** The commonest first, five at most. */
  values: readonly { value: string; count: number }[]
  distinct: number
  min: number | null
  max: number | null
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
  buckets: readonly number[]
  state: SaidState
  sample: LogText | null
  before: number | null
  /** How often it was said before, over the same length of time. */
  beforeBuckets: readonly number[]
}
export interface Compared {
  deployment: string
  number: number | null
  live: number | null
  /** Why nobody can say what is new. */
  unknown: string | null
}
/** Where reading stopped: nothing before that time was read. */
export interface Capped {
  at: number | null
  message: string
}
export interface SaidLog {
  read: number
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

const readCapped = (raw: unknown): Capped | null => {
  const o = obj(raw)
  return o ? { at: time(o.at), message: str(o.message) ?? 'Not all of it was read.' } : null
}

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
        values: list(x?.values).flatMap((v) => {
          const one = obj(v)
          return typeof one?.value === 'string' ? [{ value: oneLine(one.value, 120), count: count(one.count) }] : []
        }),
        distinct: count(x?.distinct),
        min: num(x?.min),
        max: num(x?.max),
      }
    }),
    who: whoOf(g.worker, g.source),
    worker: str(g.worker),
    level: levelOf(g.level),
    count: count(g.count),
    first: time(g.first),
    last: time(g.last),
    buckets: list(g.buckets).map(count),
    state: STATES.has(String(g.state)) ? (g.state as SaidState) : 'unknown',
    sample:
      sample && at !== null
        ? { at, text: str(sample.text) ?? '', body: str(sample.body), trace: str(sample.trace_id) }
        : null,
    before: num(before?.count),
    beforeBuckets: list(before?.buckets).map(count),
  }
}

/** All of an answer but its sentences: those are read a few at a time (`readSome`). */
export function readSaidLog(raw: unknown, sentences?: readonly Sentence[]): SaidLog | null {
  const o = obj(raw)
  if (!o || !Array.isArray(o.groups)) return null
  const c = obj(o.compared)
  const deployment = str(c?.deployment_id)
  const rest = obj(o.rest)
  return {
    read: count(o.read),
    capped: readCapped(o.capped),
    compared: deployment
      ? { deployment, number: num(c?.number), live: time(c?.live_at), unknown: str(c?.unknown) }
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
  if (h.distinct <= 1 && h.values[0]) return h.values[0].value || '…'
  if (h.min !== null && h.max !== null && h.min < h.max && h.kind !== 'id') {
    const say = h.kind === 'duration' ? took : h.kind === 'size' ? size : figure
    return `${say(h.min)} to ${say(h.max)}`
  }
  return h.distinct ? manyOf(h) : '…'
}

const HOLE = /\{(\d{1,3})\}/g
/** The sentence as one text: what varies stands in ‹›, what doesn't is only there. */
export const sayText = (s: Pick<Sentence, 'say' | 'holes'>): string =>
  s.say.replace(HOLE, (_, i) => {
    const h = s.holes[Number(i)]
    return h && h.distinct > 1 ? `‹${holeText(h)}›` : holeText(h)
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
    const holes = [...word.matchAll(HOLE)].map((m) => Number(m[1])).filter((i) => (s.holes[i]?.distinct ?? 0) > 1)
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

/** The places of a sentence that varied. */
export const varied = (s: Pick<Sentence, 'say' | 'holes'>): number[] =>
  s.holes.flatMap((h, i) => (h.distinct > 1 ? [i] : []))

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
  log: { from: number; to: number; capped: Capped | null },
  at: number,
): string | null {
  const n = s.buckets.length
  if (!n || log.capped || at < log.from || at >= log.to) return null
  const i = Math.floor((at - log.from) / ((log.to - log.from) / n))
  if (s.buckets[i] !== 1) return null
  const time = `the ${nth(s.buckets.slice(0, i + 1).reduce((a, x) => a + x, 0))} time`
  return s.state === 'new' ? time : `${time} in ${lasting(log.to - log.from)}`
}

export const wrong = (level: Level): boolean => level === 'warn' || level === 'error'
/** `#57`, or what it is called without a number. */
export const nameOf = (c: Compared | null): string => (c?.number ? `#${c.number}` : 'this version')

/** `12,099 lines say 18 things`. */
export function headline(log: SaidLog, shown: readonly Sentence[] = log.sentences, all = true): string {
  const said = shown.filter((s) => s.state !== 'gone')
  const lines = all ? log.read : said.reduce((a, s) => a + s.count, 0)
  const things = said.length + (all ? (log.rest?.sentences ?? 0) : 0)
  if (!lines && !things) return 'It said nothing'
  if (!things) return `${many(lines, 'line')}, nothing to read in ${lines === 1 ? 'it' : 'them'}`
  return `${many(lines, 'line')} ${lines === 1 ? 'says' : 'say'} ${many(things, 'thing')}`
}

/** `8 are new since #57, 1 is gone`; null: there is nothing to compare with, and `whyUnknown` says so. */
export function newsLine(log: SaidLog, shown: readonly Sentence[] = log.sentences): string | null {
  const c = log.compared
  if (!c || c.unknown) return null
  const n = (state: SaidState) => shown.filter((s) => s.state === state).length
  const [fresh, more, gone] = [n('new'), n('more'), n('gone')]
  const parts = [
    fresh
      ? `${grouped(fresh)} ${fresh === 1 ? 'is' : 'are'} new since ${nameOf(c)}`
      : `Nothing is new since ${nameOf(c)}`,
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
  id: 'new' | 'wrong' | 'more' | 'same' | 'gone'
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
  const of = (...states: SaidState[]) => shown.filter((s) => states.includes(s.state)).sort(byWeight)
  const rest = of('unknown')
  const bad = rest.filter((s) => wrong(s.level))
  const all: Section[] = [
    { id: 'new', title: `NEW SINCE ${name}`, sentences: of('new').sort(byCause) },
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

/** How long before a time a day must be named with it: the same hour of yesterday reads the same. */
export const isFar = (at: number, now: number): boolean => now - at > 20 * 60 * MINUTE

/** `16 minutes after #57 went live`: how soon a version said it first. */
export function sinceLive(s: Sentence, c: Compared | null): string | null {
  if (!c?.live || s.first === null || s.first < c.live || s.state !== 'new') return null
  const after = s.first - c.live
  return `${after < MINUTE ? 'Right' : lasting(after)} after ${nameOf(c)} went live, and never before`
}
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
