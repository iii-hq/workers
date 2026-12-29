/** The versions of an environment as a history: how each went up, how long it served, and what a version did on its way. */

import type { Bars, Deployment, Line, Stage, Vitals } from './api'
import { beganAt, endOf, isBad, looseBy, mayBefore, slice, startOf, sum } from './day'
import { isSame } from './up'
import { type Back, backTo, isGoing, leftOf, wayBack, wentLive } from './versions'
import { grouped, HOUR, lasting, many, SECOND, stageName } from './words'

/** `3:56`, `1:02:09`: how long something took, as a clock has it. */
export function clock(ms: number): string {
  const s = Math.max(0, Math.round(ms / SECOND))
  const [h, m, two] = [Math.floor(s / 3600), Math.floor(s / 60) % 60, String(s % 60).padStart(2, '0')]
  return h ? `${h}:${String(m).padStart(2, '0')}:${two}` : `${m}:${two}`
}

/** From when it began to when it was over; null while it isn't, or when it never began. */
export const tookOf = (d: Deployment): number | null =>
  d.finishedAt !== null && d.startedAt !== null && d.finishedAt >= d.startedAt ? d.finishedAt - d.startedAt : null

const middle = (all: readonly number[]): number | null => {
  const sorted = [...all].sort((a, b) => a - b)
  // As iii cloud has it: of an even count, the lower of the two.
  return sorted.length ? sorted[Math.floor((sorted.length - 1) / 2)] : null
}

/** The versions that went live before it and were made the same way: one that went back builds nothing. */
const alike = (all: readonly Deployment[], d: Deployment): Deployment[] =>
  all.filter(
    (x) =>
      x.id !== d.id &&
      x.number < d.number &&
      x.status === 'ready' &&
      (x.type === 'rollback') === (d.type === 'rollback'),
  )
/** How long one like it usually takes; null: too few to say. */
export function usualOf(all: readonly Deployment[], d: Deployment): number | null {
  const took = alike(all, d).flatMap((x) => tookOf(x) ?? [])
  return took.length < 2 ? null : middle(took)
}

// ── The history ─────────────────────────────────────────────────────────────

export type Went = 'live' | 'past' | 'coming' | 'failed' | 'never'
/** `never`: canceled, or another one took its place before it went live. */
export const wentOf = (d: Deployment): Went =>
  d.current
    ? 'live'
    : d.status === 'ready'
      ? 'past'
      : d.status === 'failed'
        ? 'failed'
        : isGoing(d) || d.status === 'needs_action'
          ? 'coming'
          : 'never'

/** One version among the others. */
export interface Turn {
  d: Deployment
  went: Went
  took: number | null
  /** When it went live and when the next one took over; null: it never did, or serves still. */
  from: number | null
  until: number | null
  /** The first one after a failure that went live. */
  fixedBy: Deployment | null
  /** What came of one that never served: the version in its place, and whether it is this one, let go on. */
  next: { d: Deployment; same: boolean } | null
}

/**
 * A yes to a version that waits, or a value for it, makes a new version of
 * the same commit: this one is over then without ever going live, and what
 * the person did is in that one. iii cloud says which it is; where it doesn't,
 * only the very next one can be it, and one that came later still never is.
 */
export function nextOf(d: Deployment, all: readonly Deployment[]): Turn['next'] {
  if (d.status !== 'replaced') return null
  const next = d.replacedBy ? all.find((x) => x.id === d.replacedBy) : afterOf(d, all)
  return next ? { d: next, same: isSame(d.sha, next.sha) } : null
}
/** The very next version after that one. */
const afterOf = (d: Deployment, all: readonly Deployment[]): Deployment | null =>
  all.reduce<Deployment | null>((a, x) => (x.number > d.number && (!a || x.number < a.number) ? x : a), null)
/** Where a yes to that one went, when its answer didn't say: the very next version, and only with the same commit. */
export const wentTo = (d: Deployment, all: readonly Deployment[]): Deployment | null => {
  const next = nextOf(d, all)?.d ?? afterOf(d, all)
  return next && isSame(d.sha, next.sha) ? next : null
}
const ENDS: Partial<Record<Deployment['status'], string>> = {
  failed: 'failed',
  needs_action: 'waits',
  canceled: 'was canceled',
  replaced: 'another one replaced',
}
/** What that one came to, after `#88`: `went up as #89`, `was sent as #89, which failed`. */
export function cameTo(next: Deployment): string {
  const end = ENDS[next.status]
  if (end) return `was sent as #${next.number}, which ${end}`
  return `${isGoing(next) ? 'goes' : 'went'} up as #${next.number}`
}
/** Whether it asks for more than values: a yes to that is given only where all of it is said. */
export const asksMore = (d: Deployment): boolean => d.asks.some((a) => a.code !== 'SECRET_MISSING')
/** `It was approved and went up as #89`. That it was is known only where iii cloud says what it became, and what it asked. */
export function nextSays(d: Deployment, next: NonNullable<Turn['next']>): string {
  if (!next.same) return `#${next.d.number} took its place before it went live`
  // It asks again: whether anybody said yes to the first one nobody can say.
  if (asksMore(d) && next.d.status === 'needs_action') return `It ${cameTo(next.d)}`
  const how =
    !d.replacedBy || !d.asks.length
      ? 'It was sent again'
      : asksMore(d)
        ? 'It was approved'
        : 'It got what it waited for'
  return `${how} and ${cameTo(next.d)}`
}

/** Every version, newest first, with what the ones around it say of it. */
export function turnsOf(all: readonly Deployment[]): Turn[] {
  const live = wentLive(all)
  return all.map((d) => {
    const at = live.findIndex((x) => x.id === d.id)
    const after = at > 0 ? live[at - 1] : null
    return {
      d,
      went: wentOf(d),
      took: tookOf(d),
      from: at >= 0 ? d.finishedAt : null,
      until: after?.finishedAt ?? null,
      fixedBy:
        d.status === 'failed' ? (all.filter((x) => x.number > d.number && x.status === 'ready').pop() ?? null) : null,
      next: nextOf(d, all),
    }
  })
}
/** How long it served, up to now for the one that serves. null: it never did. */
export const servedFor = (t: Turn, now: number): number | null =>
  t.from === null ? null : Math.max(0, (t.until ?? now) - t.from)

/**
 * The requests of a version, by the bars that are wholly its own. One that two versions share is nobody's: the first
 * failures of a new one would be the last of the one before. `to`: null for the one that serves, which has the bar
 * that still fills too. null: it began before the bars do, or none of them is all its own.
 */
export function cutOf(b: Bars | null, from: number, to: number | null): Bars | null {
  if (!b || b.asOf === null || from < b.from) return null
  const bar = (at: number, edge: (n: number) => number) => startOf(b, edge((at - b.from) / b.every))
  const cut = slice(b, bar(from, Math.ceil), to === null ? endOf(b) : bar(to, Math.floor))
  return cut.requests.length ? cut : null
}
/** Bars wide enough to be seen: neighbors go together until there are at most `most`. */
export function fewer(b: Bars, most: number): Bars {
  const each = Math.ceil(b.requests.length / most)
  if (each < 2) return b
  const join = (all: readonly number[]) =>
    Array.from({ length: Math.ceil(all.length / each) }, (_, i) => sum(all.slice(i * each, (i + 1) * each)))
  return {
    ...b,
    every: b.every * each,
    requests: join(b.requests),
    errors: join(b.errors),
    timed: null,
    quick: null,
    within: undefined,
  }
}
/** How many came while a version served, how many of them failed, and of how much of its time that is. */
export interface Count {
  requests: number
  errors: number
  ms: number
}
/** `b`: its own bars. null: nobody knows, or of less than half of its time: that all of it was well doesn't say how the rest was. */
export function countOf(b: Bars | null, served: number | null): Count | null {
  if (!b || b.asOf === null) return null
  const c = { requests: sum(b.requests), errors: sum(b.errors), ms: Math.max(0, Math.min(endOf(b), b.asOf) - b.from) }
  return c.requests && (2 * c.ms >= (served ?? 0) || isBad(c.requests, c.errors)) ? c : null
}
/** ` in 2 h 45 min`, where they aren't of all of its time. */
export const timeOf = (c: Count, served: number | null, says = (time: string) => ` in ${time}`): string =>
  lasting(c.ms) === lasting(served ?? 0) ? '' : says(lasting(c.ms))
/** Why no number is said of a version. null: not all is read. */
export function unsaidOf(t: Turn, all: readonly (Bars | null)[]): string | null {
  const [from, read] = [t.from ?? 0, all.flatMap((b) => b ?? [])]
  if (read.length < all.length) return null
  const none = (b: Bars) => b.asOf === null || cutOf(b, from, t.until)?.requests.every((n) => !n)
  if (read.some(none)) return 'No requests were counted'
  if (read.every((b) => from < b.from)) return 'Its requests aren’t counted any more'
  return `Its requests can’t be told apart${t.until === null ? ' yet' : ''}`
}

/** The way back to the version before, with what is known of how it was while it served. */
export interface Way extends Back {
  /** null: nobody can say how it was. */
  count: Count | null
  /** Nobody is led to it by its number: as many failed as would be told of what serves now, or there is a doubt. */
  bad: boolean
  /** What fails now may have been there while it served, or somebody went back from it. */
  doubt: string | null
  /** The one that came after it, where that isn't the one that serves. */
  next: number | null
}
export function wayOf(
  all: readonly Deployment[],
  bars: Bars | null,
  vitals: Vitals | null | undefined,
  id?: string,
): Way | null {
  const back = wayBack(all, id)
  if (!back) return null
  const { from, until } = turnsOf(all).find((t) => t.d.id === back.target.id) as Turn
  const next = all.find((d) => d.finishedAt === until)
  const left = leftOf(all, back.target)
  // Past one that somebody went back from it leads only to one that is known to have been well, while something fails.
  const past = !id && backTo(all)[0] !== back.target
  let [count, may, sure]: [Count | null, boolean, boolean] = [null, false, !past]
  if (from !== null && until !== null) {
    // Of one from before the bars, the part that they have: six hours of it at least, as few minutes don't speak for days.
    const first = Math.max(from, bars?.from ?? 0)
    count = countOf(cutOf(bars, first, until), Math.max(until - first, Math.min(until - from, 12 * HOUR)))
    // A restart is known to the second, and one from before the next was on its way can't be of that one.
    const began = beganAt(bars, vitals)
    may =
      (began !== null && !looseBy(bars, began) && began < (next?.startedAt ?? 0)) ||
      (!!bars && mayBefore(bars, until, from))
    sure ||= began !== null && !!count?.requests
  }
  return {
    ...back,
    count,
    bad: !!left || may || !sure || (!!count && isBad(count.requests, count.errors)),
    doubt: left ?? (may ? `It may have failed before #${next?.number} came.` : null),
    next: next && next.id !== back.serving.id ? next.number : null,
  }
}
/** What it gives, in a line: `#58 served for 3 hours before it, and 75 of 852 requests failed in the 2 h 45 min that can be told apart.` */
export function wayText(b: Way): string {
  if (!b.served) return ''
  const c = b.count
  const of = (time: string) => ` in the ${time} that can be told apart`
  // None of its own bars failed: beside a doubt that would say too much.
  const n =
    c && (c.errors || !b.doubt)
      ? `, and ${c.errors ? grouped(c.errors) : 'none'} of ${many(c.requests, 'request')} failed${timeOf(c, b.served, of)}`
      : ''
  return `#${b.target.number} served for ${lasting(b.served)} before ${b.next ? `#${b.next}` : 'it'}${n}.${b.doubt ? ` ${b.doubt}` : ''}`
}

/** A page of a list that has its newest at the end: at most `most`, `back` pages before the newest. */
export function pageOf<T>(newestFirst: readonly T[], most: number, back: number): { items: T[]; older: boolean } {
  const start = back * most
  return { items: newestFirst.slice(start, start + most).reverse(), older: newestFirst.length > start + most }
}

/** One week that ends at `to`, cut into `slots`: which version went up in each. Two in one slot stand side by side. */
export function slotsOf(turns: readonly Turn[], from: number, to: number, slots: number, now: number): (Turn | null)[] {
  const out: (Turn | null)[] = Array.from({ length: slots }, () => null)
  for (const t of [...turns].reverse()) {
    const at = t.d.finishedAt ?? (t.went === 'coming' ? now : t.d.createdAt)
    if (at <= from || at > to) continue
    let i = Math.min(slots - 1, Math.floor(((at - from) / (to - from)) * slots))
    while (i < slots && out[i]) i++
    if (i >= slots) {
      i = slots - 1
      while (i >= 0 && out[i]) i--
    }
    if (i >= 0) out[i] = t
  }
  return out
}

/** How many slots a number is wide. */
const NUMBER = 4
/**
 * Where the number of the version in slot `i` stands: to the right of its bar, or to the left when another version
 * stands there, and how far over the foot at least, so that it doesn't lie on the requests (`under`: their heights).
 * Not `free`: it would lie on the number of the one before it.
 */
export function numberAt(
  slots: readonly unknown[],
  i: number,
  under: readonly number[],
): { left: boolean; over: number; free: boolean } {
  const beside = slots.slice(i + 1, i + NUMBER).some((x) => x)
  const left = i >= NUMBER && (beside || i > slots.length - NUMBER)
  const lies = left ? under.slice(i - NUMBER + 1, i + 1) : under.slice(i, i + NUMBER)
  const before = slots.reduce<number>((last, x, k) => (x && k < i ? k : last), -1)
  // The one before stands to its own left, but at the very start, where it has no room.
  const free = before < 0 || i - before >= NUMBER || (!left && before >= NUMBER)
  return { left, over: Math.max(0, ...lies), free }
}

// ── One on its way ──────────────────────────────────────────────────────────

export interface Step {
  name: string
  title: string
  status: Stage['status']
  /** `3 of 5`. */
  detail: string | null
  /** When it began, epoch ms, and how long it took once it is over. */
  startedAt: number | null
  took: number | null
  usual: number | null
}

/** The stages of a version in their order, each with how long it usually takes. */
export function stepsOf(d: Deployment, all: readonly Deployment[]): Step[] {
  const others = alike(all, d)
  const took = (s: Stage): number | null =>
    s.startedAt !== null && s.finishedAt !== null && s.status !== 'skipped'
      ? Math.max(0, s.finishedAt - s.startedAt)
      : null
  return d.stages.map((s) => {
    const before = others.flatMap((x) => {
      const same = x.stages.find((y) => y.name === s.name && y.status === 'passed')
      return same ? (took(same) ?? []) : []
    })
    return {
      name: s.name,
      title: stageName(s.name),
      status: s.status,
      detail: s.detail?.replace(/^(\d+)\/(\d+)$/, '$1 of $2') ?? null,
      startedAt: s.startedAt,
      took: took(s),
      usual: before.length < 2 ? null : middle(before),
    }
  })
}

/** Where each stage lies on a line that begins with the first: what it took, or what it usually takes where it isn't over. */
export function laidOut(steps: readonly Step[], now: number): { from: number; to: number; usualTo: number | null }[] {
  const began = Math.min(...steps.flatMap((s) => s.startedAt ?? []))
  let end = 0
  return steps.map((s) => {
    const from = s.startedAt !== null && Number.isFinite(began) ? s.startedAt - began : end
    const length = s.took ?? (s.status === 'running' && s.startedAt !== null ? now - s.startedAt : 0)
    const to = from + Math.max(0, length)
    end = Math.max(to, s.status === 'passed' ? to : from + (s.usual ?? 0))
    return { from, to, usualTo: s.usual === null ? null : from + s.usual }
  })
}

/** `workers, being made, api and web`: what a row of the tower says to who doesn't see it. */
export function stepHeard(s: Step, says: string | null): string {
  const how = { passed: 'done', running: 'being made', pending: 'to come' } as Partial<Record<Step['status'], string>>
  return [
    s.title,
    `${how[s.status] ?? s.status}${s.took ? ` in ${lasting(s.took)}` : ''}`,
    says,
    s.took === null && s.usual !== null && `usually ${lasting(s.usual)}`,
  ]
    .filter((x) => x)
    .join(', ')
}

/** How much of a stage is done, 0 to 1: by its count where it has one, else by the time it usually takes, never whole before it is. */
export function doneOf(s: Step, now: number): number {
  if (s.status === 'passed' || s.status === 'skipped') return 1
  if (s.status !== 'running') return 0
  const [, n, of] = /^(\d+) of (\d+)$/.exec(s.detail ?? '') ?? []
  if (Number(of) > 0) return Math.min(0.95, Number(n) / Number(of))
  return s.usual && s.startedAt !== null ? Math.min(0.95, Math.max(0, (now - s.startedAt) / s.usual)) : 0.5
}

/** Whether it still can be stopped: once the address moves to it, iii cloud says no. */
export const canCancel = (d: Deployment): boolean =>
  (isGoing(d) || d.status === 'needs_action') &&
  !d.stages.some((s) => s.name === 'routes_tls' && s.status !== 'pending' && s.status !== 'skipped')

// ── One that failed ─────────────────────────────────────────────────────────

/** A place in the code that a log line names. */
export interface Spot {
  file: string
  line: number
  /** What the line says of it, without the place. */
  says: string
}
/** `src/address.tsx:41:6 TS2741: …`, `address.tsx(41,6): …`. */
const SPOT = /((?:[\w@.-]+\/)*[\w@.-]+\.[a-z]{1,5})[:(](\d{1,6})(?:[:,]\d{1,6})?\)?:?\s*/i

/** The first place an error of the log names among the files that changed; the lines come newest first. */
export function spotIn(lines: readonly Line[], files: readonly string[]): Spot | null {
  for (const l of [...lines].reverse()) {
    if (l.level !== 'error') continue
    const m = SPOT.exec(l.text)
    if (!m) continue
    const named = m[1].replace(/^\.\//, '')
    // A tool names a file from its own folder: the one it ends like.
    const file = files.find((f) => f === named || f.endsWith(`/${named}`))
    if (file) return { file, line: Number(m[2]), says: l.text.slice(m.index + m[0].length).trim() || l.text }
  }
  return null
}

/** The lines around one, as they are numbered in the file. */
export function around(text: string, line: number, each = 4): { text: string; from: number } | null {
  const all = text.split('\n')
  if (line < 1 || line > all.length) return null
  const from = Math.max(1, line - each)
  return { text: all.slice(from - 1, line + each).join('\n'), from }
}

/** Of a log, the end that tells: the last lines before it stopped, oldest first. */
export const lastWords = (lines: readonly Line[], most: number): Line[] =>
  [...lines]
    .sort((a, b) => b.at - a.at)
    .slice(0, most)
    .reverse()

/** A line with the name of the worker that said it. What isn't a worker (`the build`) isn't named: the page says so already. */
export const spoken = (l: Pick<Line, 'worker' | 'text'>): string =>
  l.worker && !l.worker.includes(' ') && !l.text.startsWith(l.worker) ? `${l.worker} ${l.text}` : l.text

// ── What changed in a file ──────────────────────────────────────────────────

/** A patch: its text, each line with ` `, `+` or `-`, and the number each has in its own version. */
export interface Patch {
  text: string
  numbers: (number | null)[]
  added: number
  removed: number
  /** There is more than is shown. */
  cut: boolean
}

/** At most so many lines are compared one by one: a rewritten file is shown as one block gone and one come. */
const COMPARED = 300
export function patchOf(before: string, after: string, context = 3, most = 240): Patch {
  const [a, b] = [before.split('\n'), after.split('\n')]
  let head = 0
  while (head < a.length && head < b.length && a[head] === b[head]) head++
  let tail = 0
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++
  const [x, y] = [a.slice(head, a.length - tail), b.slice(head, b.length - tail)]
  /** Each line with its sign and its number: of the new version, or of the old one for what is gone. */
  const rows: { sign: ' ' | '+' | '-'; text: string; at: number }[] = []
  for (let i = 0; i < head; i++) rows.push({ sign: ' ', text: b[i], at: i + 1 })
  if (x.length <= COMPARED && y.length <= COMPARED) {
    // The longest lines in common, from the end: which way to go at each pair.
    const w = y.length + 1
    const long = new Uint16Array((x.length + 1) * w)
    for (let i = x.length - 1; i >= 0; i--)
      for (let j = y.length - 1; j >= 0; j--)
        long[i * w + j] =
          x[i] === y[j] ? long[(i + 1) * w + j + 1] + 1 : Math.max(long[(i + 1) * w + j], long[i * w + j + 1])
    let [i, j] = [0, 0]
    while (i < x.length || j < y.length) {
      if (i < x.length && j < y.length && x[i] === y[j]) {
        rows.push({ sign: ' ', text: y[j], at: head + ++j })
        i++
      } else if (i < x.length && (j >= y.length || long[(i + 1) * w + j] >= long[i * w + j + 1]))
        rows.push({ sign: '-', text: x[i], at: head + ++i })
      else rows.push({ sign: '+', text: y[j], at: head + ++j })
    }
  } else {
    for (let i = 0; i < x.length; i++) rows.push({ sign: '-', text: x[i], at: head + i + 1 })
    for (let j = 0; j < y.length; j++) rows.push({ sign: '+', text: y[j], at: head + j + 1 })
  }
  for (let i = b.length - tail; i < b.length; i++) rows.push({ sign: ' ', text: b[i], at: i + 1 })

  const near = new Uint8Array(rows.length)
  rows.forEach((r, i) => {
    if (r.sign === ' ') return
    for (let k = Math.max(0, i - context); k <= Math.min(rows.length - 1, i + context); k++) near[k] = 1
  })
  const [out, numbers]: [string[], (number | null)[]] = [[], []]
  let cut = false
  for (let i = 0; i < rows.length; i++) {
    if (!near[i]) continue
    if (out.length >= most) {
      cut = true
      break
    }
    if (out.length && !near[i - 1]) {
      out.push(' ⋯')
      numbers.push(null)
    }
    out.push(rows[i].sign + rows[i].text)
    numbers.push(rows[i].at)
  }
  return {
    text: out.join('\n'),
    numbers,
    added: rows.filter((r) => r.sign === '+').length,
    removed: rows.filter((r) => r.sign === '-').length,
    cut,
  }
}

/** The names of the settings that changed, short: `inventory: WAREHOUSE_TRIES`. */
export const settingName = (s: { container: string | null; key: string }): string => {
  const last = s.key.split('.').pop() ?? s.key
  return s.container ? `${s.container}: ${last}` : last
}
