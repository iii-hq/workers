/** What the pages say of a problem, in the person's words. */

import type { Tone } from '@iii-dev/native-ui'
import type { Health, Hours, Look, Problem, Rule } from './api'
import { likeLastWeek, paceText } from './hours'
import { asksYou, type Card, gaveNothing, isLooking, isOpen, sawAll, silence, type Watch } from './problems'
import {
  type Clock,
  clockTime,
  count,
  DAY,
  dateText,
  daysAway,
  grouped,
  HOUR,
  MINUTE,
  MONTH_NAMES,
  parts,
  WEEKDAY_NAMES,
} from './time'

/** `today`, `yesterday`, `Monday` within a week, else `27 November`. */
export function dayName(clock: Clock, at: number, now: number): string {
  const days = daysAway(clock, at, now)
  if (days === 0) return 'today'
  if (days === -1) return 'yesterday'
  const p = parts(clock, at)
  if (days < 0 && days > -7) return WEEKDAY_NAMES[p.weekday]
  if (days > 0 && days < 7) return days === 1 ? 'tomorrow' : `${WEEKDAY_NAMES[p.weekday]} ${p.day}`
  const year = p.year === parts(clock, now).year ? '' : ` ${p.year}`
  return `${p.day} ${MONTH_NAMES[p.month - 1]}${year}`
}

/** `13:11` today, else `Fri 14:22` within a week, else `27 Nov`. */
export function sinceText(clock: Clock, at: number, now: number): string {
  const days = daysAway(clock, at, now)
  const time = clockTime(clock, at).slice(0, 5)
  if (days === 0) return time
  if (days > -7 && days < 0) return `${WEEKDAY_NAMES[parts(clock, at).weekday].slice(0, 3)} ${time}`
  return dateText(clock, at, now)
}

/** The same after a noun: `at 13:11`, `Fri 14:22`, `on 27 Nov`. */
export function atText(clock: Clock, at: number, now: number): string {
  const said = sinceText(clock, at, now)
  const days = daysAway(clock, at, now)
  return days === 0 ? `at ${said}` : days > -7 && days < 0 ? said : `on ${said}`
}

/** What a gap in the reading means for the hours on screen, which begin at `from`; null when there is none. */
export const gapText = (watch: Watch, from: number, clock: Clock, now: number): string | null => {
  if (!watch.on || watch.since === null || sawAll(watch, from)) return null
  return watch.since > from
    ? `It has been reading since ${sinceText(clock, watch.since, now)}. Errors before that may be missing.`
    : 'Some errors were lost: there may be more than these.'
}

/** Whose errors were not read for some of the time since `from`: they were ignored. */
export function unheardText(
  heard: ReadonlyMap<string, number> | undefined,
  from: number,
  clock: Clock,
  now: number,
): string | null {
  const late = [...(heard ?? [])].filter(([, at]) => at > from)
  if (!late.length) return null
  const who = late.length === 1 ? late[0][0] : count(late.length, 'worker')
  const until = sinceText(clock, Math.max(...late.map(([, at]) => at)), now)
  return `It was told to ignore ${who} until ${until}. What failed there meanwhile is not here.`
}

/** So many wait that what is on screen is behind. */
export const FAR = 25
/** What failed lately may not be here yet. */
export const isBehind = (h: Health): boolean => h.cleaning || h.waiting >= FAR

/** `412 still to read`, `3 lost since 14:05`: what is known to be missing here. */
export const missingText = (h: Health, clock: Clock, now: number): string[] => [
  ...(h.waiting ? [`${grouped(h.waiting)} still to read`] : []),
  ...(h.lost ? [`${grouped(h.lost)} lost${h.lostSince ? ` since ${sinceText(clock, h.lostSince, now)}` : ''}`] : []),
]

/** The heading of the first page. */
export const headerDay = (clock: Clock, now: number): string => {
  const p = parts(clock, now)
  return `${WEEKDAY_NAMES[p.weekday]} ${p.day} ${MONTH_NAMES[p.month - 1]}`
}

export interface Label {
  word: string
  tone: Tone
  /** An icon in place of the dot. */
  icon?: string
  detail: string
}

/** `until 50 more`, `for good`: how long a problem stays silent. */
const silentFor = (rule: Rule | null): string => {
  if (rule?.kind === 'occurrences') return `until ${grouped(rule.count)} more`
  return rule?.kind === 'version_change' ? 'until a new version runs' : 'for good'
}

/** Where a problem stands: red only while it goes on, amber when it came back; one put aside says how. */
export function labelOf(c: Card, clock: Clock, now: number): Label {
  const p = c.problem
  if (p.status === 'ignored') return { word: 'Silenced', tone: 'default', icon: 'bell', detail: silentFor(p.rule) }
  if (p.status === 'resolved') {
    const when = p.closedAt === null ? '' : atText(clock, p.closedAt, now)
    return {
      word: 'Closed',
      tone: 'default',
      icon: 'circle-check',
      detail: p.untilVersion ? 'until a new version runs' : when,
    }
  }
  const closed = p.closedAt === null ? 'it came back' : `you closed it ${dayName(clock, p.closedAt, now)}`
  const begun =
    daysAway(clock, p.first, now) === 0
      ? p.count > 1
        ? `new today, since ${clockTime(clock, p.first).slice(0, 5)}`
        : `new today, at ${clockTime(clock, p.first).slice(0, 5)}`
      : `since ${sinceText(clock, c.stretch.since, now)}`
  if (c.going) return { word: 'Still going', tone: 'danger', detail: c.back ? closed : begun }
  if (c.back) return { word: 'Came back', tone: 'warning', icon: 'undo-2', detail: closed }
  if (c.found) return { word: 'Cause found', tone: 'default', icon: 'circle-check', detail: begun }
  const fresh = daysAway(clock, p.first, now) === 0
  return { word: fresh ? 'New' : 'Open', tone: 'default', detail: begun.replace(/^new today, /, '') }
}

/** Why nobody hears whether one goes on, or comes back. */
export const UNREAD = 'its worker is ignored now'

/** `backup`; `backup, ignored now`: beside the name, where a narrow row does not cut it. */
export const workerOf = (c: Card): string => (c.ignored ? `${c.problem.worker}, ignored now` : c.problem.worker)

/** `quiet since 11:30`; `the last one at 11:30` when nobody can tell whether it stopped. */
const stoppedText = (c: Card, clock: Clock, now: number): string =>
  c.stopped
    ? `quiet since ${sinceText(clock, c.problem.last, now)}`
    : `the last one ${atText(clock, c.problem.last, now)}`

/** Under a problem's title, without the time that moves. */
export function lineOf(c: Card, h: Hours, clock: Clock, now: number): string {
  const p = c.problem
  const pace = c.going ? paceText(c.stretch) : null
  if (c.going) return [p.worker, pace].filter(Boolean).join(' · ')
  const like = likeLastWeek(h, clock, now)
  const quiet = `${stoppedText(c, clock, now)}${like ? `, ${like}` : ''}`
  const deaf = c.ignored ? `, ${UNREAD}` : ''
  const why = c.found && p.brief ? `. The cause is found: ${firstSentence(p.brief.summary)}` : ''
  return `${p.worker} · ${p.count === 1 && !c.back ? 'once' : quiet}${deaf}${why}`
}

/** The first sentence of what an agent wrote, short enough for a card. */
export function firstSentence(text: string, most = 120): string {
  const flat = text.replace(/\s+/g, ' ').trim()
  const end = flat.search(/[.!?](\s|$)/)
  const one = end > 0 ? flat.slice(0, end + 1) : flat
  return one.length > most ? `${one.slice(0, most - 1).trimEnd()}…` : one
}

/** The row of one that does not need a person now. */
export function rowLine(c: Card, _h: Hours, clock: Clock, now: number, daily: string | null): string {
  const p = c.problem
  const said = [workerOf(c)]
  if (c.taken) said.push(p.link ? 'its fix is linked' : 'its fix was sent to a chat')
  else if (asksYou(c)) said.push('its agent waits for your answer')
  else if (isLooking(c)) said.push('an agent is looking')
  else if (daily) said.push(`${daily}${gaveNothing(c) ? ', no cause found' : ''}`)
  else if (gaveNothing(c)) said.push('no cause found')
  else if (c.going) said.push('still going')
  else {
    const [a, b] = [c.stretch.since, c.stretch.last].map((t) => clockTime(clock, t).slice(0, 5))
    said.push(
      daysAway(clock, p.last, now) !== 0
        ? `last ${sinceText(clock, p.last, now)}`
        : c.stretch.count > 1 && a === b
          ? `all at ${a}`
          : `${c.stopped ? 'stopped' : 'last'} at ${b}`,
    )
  }
  return said.join(' · ')
}

/**
 * `2 problems need you`, and the line under it. `more` are open and were not
 * read: how many of those need a person is not known. `deaf`: of what was
 * closed or silenced, some worker is ignored.
 */
export function heroOf(
  needs: readonly Card[],
  looking: readonly Card[],
  more = 0,
  on: boolean | null = true,
  restless: readonly Card[] = [],
  deaf = false,
): { title: string; line: string } {
  const n = needs.length
  if (!n && restless.length) {
    const goes = restless.filter((c) => c.going).length
    const k = goes || restless.length
    return {
      title: `${more ? 'At least ' : ''}${count(k, 'problem')} ${goes ? (k === 1 ? 'is still going' : 'are still going') : 'came back'}`,
      line: looking.length
        ? `An agent is looking into ${count(looking.length, 'other', 'others')}.`
        : restless.length === 1
          ? restText(restless[0])
          : 'None of them waits for you.',
    }
  }
  if (!n) {
    const title = more
      ? 'Nothing recent needs you'
      : on === false
        ? 'Nothing it knows of needs you'
        : 'Nothing needs you'
    if (looking.length) return { title, line: `An agent is looking into ${count(looking.length, 'problem')}.` }
    if (more)
      return { title, line: `${count(more, 'older problem is', 'older problems are')} open too. Search finds them.` }
    const but = deaf ? ', unless its worker is ignored' : ''
    return { title, line: `What you closed or silenced comes back by itself if it has to${but}.` }
  }
  const going = needs.filter((c) => c.going).length
  const back = needs.filter((c) => c.back && !c.going).length
  const fixes = needs.filter((c) => !c.going && !c.back && c.found).length
  const rest = n - going - back - fixes
  if (n === 1 && !more) {
    const [c] = needs
    const line = going
      ? 'It is still going.'
      : back
        ? c.stopped
          ? 'It came back, and is quiet now.'
          : 'It came back.'
        : fixes
          ? 'Its cause is found, with a fix.'
          : c.unlooked
            ? 'Nobody has looked into it yet.'
            : 'No cause is known yet.'
    return { title: '1 problem needs you', line }
  }
  const some = (k: number, one: string, many: string) =>
    k ? [`${k === n && n > 1 ? 'all' : words(k)} ${k > 1 ? many : one}`] : []
  const said = [
    ...some(going, 'is still going', 'are still going'),
    ...some(back, 'came back', 'came back'),
    ...some(fixes, 'has a fix', 'have a fix'),
    ...some(rest, 'is new', 'are new'),
  ].join(', ')
  return more
    ? { title: `At least ${count(n, 'problem needs', 'problems need')} you`, line: `Of the latest ones ${said}.` }
    : { title: `${n} problems need you`, line: `${upper(said)}.` }
}

/** Why one that fails asks for nobody. */
const restText = (c: Card): string =>
  c.taken
    ? c.problem.link
      ? 'Its fix is linked.'
      : 'Its fix was sent to a chat.'
    : !c.problem.relevant
      ? 'Sentinel says it is not worth a look.'
      : gaveNothing(c)
        ? 'An agent looked, and found no cause.'
        : 'It came with another one, whose cause is found.'

/** How many came in the last 24 hours, else how many ever did. */
export const errorsText = (c: Card): string =>
  c.lately ? count(c.lately, 'error') : `${count(c.problem.count, 'error')}${c.problem.count > 1 ? ' in all' : ''}`

export const upper = (s: string): string => `${s[0].toUpperCase()}${s.slice(1)}`

const SMALL = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine']
export const words = (n: number): string => SMALL[n] ?? String(n)

// ── Silence ─────────────────────────────────────────────────────────────────

/** `Silent until 50 more`, once it was asked for. */
export function ruleSaid(rule: Rule, worker: string): string {
  if (rule.kind === 'forever') return 'Silent for good'
  if (rule.kind === 'version_change') return `Silent until a new version of ${worker}`
  return `Silent until ${grouped(rule.count)} more`
}

/** `mailer · 7 more and you hear it`. */
export function silentLine(c: Card): string {
  const p = c.problem
  if (c.ignored) return `${p.worker} · ${UNREAD}`
  const s = silence(p)
  if (s && s.done / s.of > 0.5) return `${p.worker} · ${grouped(s.left)} more and you hear it`
  return `${p.worker} · ${silentFor(p.rule)}`
}

/** `About 7 hours, at its pace`: how long `errors` more take. */
export function aboutText(ms: number): string {
  if (ms < 90 * MINUTE) return `About ${count(Math.max(1, Math.round(ms / MINUTE)), 'minute')}`
  if (ms < 36 * HOUR) return `About ${count(Math.round(ms / HOUR), 'hour')}`
  if (ms < 60 * DAY) return `About ${count(Math.round(ms / DAY), 'day')}`
  return `About ${count(Math.round(ms / (30 * DAY)), 'month')}`
}

export const sameRule = (a: Rule | null, b: Rule | null): boolean =>
  a?.kind === b?.kind && (a?.kind !== 'occurrences' || a.count === (b as { count: number }).count)

// ── A problem's own page ────────────────────────────────────────────────────

/** `inventory · came back today`. `often` is how it comes, for one that has nothing newer to say. */
export function stateLine(c: Card, clock: Clock, now: number, often?: string | null): string {
  const p = c.problem
  const state =
    p.status === 'ignored'
      ? 'silenced'
      : p.status === 'resolved'
        ? p.untilVersion
          ? 'closed until a new version'
          : 'closed'
        : c.back
          ? `came back ${dayName(clock, p.backAt as number, now)}`
          : daysAway(clock, p.first, now) === 0
            ? 'new today'
            : c.found
              ? 'cause found'
              : (often ?? 'open')
  return `${workerOf(c)} · ${state}${c.going ? ', still going' : ''}`
}

/** The big words of a problem's page. */
export function problemHero(c: Card, clock: Clock, now: number): { title: string; line: string } {
  const p = c.problem
  const quiet = c.going
    ? 'It is still going.'
    : `${upper(stoppedText(c, clock, now))}${c.ignored ? `, ${UNREAD}` : ''}.`
  const unread = c.ignored ? `${upper(UNREAD)}.` : null
  if (p.status === 'ignored') {
    const s = silence(p)
    return {
      title: p.rule ? ruleSaid(p.rule, p.worker) : 'Silenced',
      line: unread ?? (s ? `${s.done} of ${s.of} since then. It is still counted.` : 'It is still counted.'),
    }
  }
  if (p.status === 'resolved') {
    return p.untilVersion
      ? {
          title: 'Closed until a new version',
          line: unread ?? `What ${p.closedOn ?? 'this version'} still does is counted, and stays quiet.`,
        }
      : { title: 'Closed', line: unread ?? 'The next error opens it again.' }
  }
  const errors = c.today || p.count
  if (c.back) {
    const closed =
      p.closedAt === null
        ? ''
        : `You closed it ${dayName(clock, p.closedAt, now)}${p.closedOn ? `, on ${p.closedOn}` : ''}. `
    // The errors of today are those since it came back only when it was closed before today.
    const since =
      p.closedAt !== null && daysAway(clock, p.closedAt, now) !== 0 && daysAway(clock, p.backAt as number, now) === 0
    const day = dayName(clock, p.backAt as number, now)
    return {
      title: `Came back ${day}${since && c.today ? `, ${count(c.today, 'time')}` : ''}`,
      line: `${closed}${quiet}`,
    }
  }
  if (daysAway(clock, p.first, now) === 0) {
    return { title: `New today, ${count(errors, 'error')}`, line: quiet }
  }
  return { title: count(p.count, 'error'), line: `Since ${dayName(clock, p.first, now)}. ${quiet}` }
}

/** Whether an agent looked, for one that has no answer to show. */
export function lookedText(c: Card): string {
  if (asksYou(c)) return 'Its agent waits for your answer'
  if (isLooking(c)) return 'An agent is reading it now'
  if (c.look?.status === 'failed') return 'An agent began to look, and broke off'
  if (c.look?.status === 'cancelled') return 'The agent that looked was stopped'
  if (c.look || c.problem.brief) return 'An agent looked, and found no cause'
  return c.unlooked ? 'Nobody looked yet' : 'No cause is known yet'
}

export const SURE = { high: 'sure', medium: 'fairly sure', low: 'not sure' } as const

/** What a problem's history says happened. */
export function moveText(move: {
  from: string | null
  to: string
  reason: string | null
  actor: string
  approved?: boolean
}): string {
  const who = move.actor === 'console' ? 'You' : move.actor === 'agent' ? 'An agent' : 'Somebody'
  const ok = move.approved ? ' with your approval' : ''
  switch (move.reason) {
    case 'regression':
      return 'Came back'
    case 'ignore_expired':
      return 'Its silence ended'
    case 'resolved':
      return `${who} closed it${ok}`
    case 'ignored':
      return `${who} ${move.from === 'ignored' ? 'changed its silence' : 'silenced it'}${ok}`
    case 'diagnosed':
      return 'An agent found the cause'
    case 'reopened':
      return move.from === 'ignored' ? `${who} asked to hear it again` : `${who} opened it again`
    case 'investigating':
      return 'An agent began to look'
    case 'undone':
      return `${who} took it back${ok}`
    default:
      return move.from === 'investigating' ? 'The agent stopped' : `It is ${move.to} now`
  }
}

export const openOr = (p: Problem): 'open' | 'silenced' | 'closed' =>
  isOpen(p) ? 'open' : p.status === 'ignored' ? 'silenced' : 'closed'

/** The two last looks that ended: `The last two took 4 min.`; null before one did. */
export function tookLine(looks: readonly Look[]): string | null {
  const ended = looks
    .filter((l) => l.status !== 'running' && l.status !== 'cancelled' && l.status !== 'failed' && l.tookMs)
    .sort((a, b) => b.startedAt - a.startedAt)
    .slice(0, 2)
    .map((l) => Math.max(1, Math.round((l.tookMs as number) / MINUTE)))
  if (!ended.length) return null
  const [a, b = a] = ended
  const span = a === b ? `${a}` : `${Math.min(a, b)} to ${Math.max(a, b)}`
  return ended.length > 1 ? `The last two took ${span} min.` : `The last one took ${span} min.`
}

/** The worker's own code of an error: `no_model` of `sentinel/no_model: …`. */
export const codeOfError = (e: unknown): string | null =>
  /sentinel\/([a-z_]+): /.exec(String((e as { message?: string } | null)?.message ?? e ?? ''))?.[1] ?? null

/** The words of an error of the worker's, without its code. */
export function why(e: unknown): string {
  const { code, message } = (e ?? {}) as { code?: string; message?: string }
  const said = String(message ?? e ?? '')
  if (code === 'timeout') return 'the engine did not answer in time'
  if (code === 'function_not_found') return 'the sentinel worker is not running, or this version of it cannot do it'
  const known = /sentinel\/([a-z_]+): (.*)/s.exec(said)
  if (!known) return said || 'it did not say why'
  const [, kind, rest] = known
  if (kind === 'no_model') return 'no model is set for it. Choose one in the sentinel worker’s configuration'
  if (kind === 'harness_unavailable') return 'the harness worker is not running, and the agent runs in it'
  if (kind === 'invalid_transition') return 'something else happened to it meanwhile'
  return rest
}

// biome-ignore lint/suspicious/noControlCharactersInRegex: what a terminal reads as an order, colours among them
const ORDERS = /\u001b(?:\[[0-?]*[ -/]*[@-~]|\][^\n\u0007\u001b]*(?:\u0007|\u001b\\))/g
// biome-ignore lint/suspicious/noControlCharactersInRegex: every sign that begins a line somewhere
const BREAKS = /\r\n?|[\u000b\u000c\u0085\u2028\u2029]/g
// biome-ignore lint/suspicious/noControlCharactersInRegex: signs nobody sees, and those that turn the reading around
const UNSEEN = /[\u0000-\u0008\u000e-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g

/** What somebody else wrote, with nothing in it that is not seen: no Escape, no line that begins unnoticed. */
export const seen = (text: string): string => text.replace(ORDERS, '').replace(BREAKS, '\n').replace(UNSEEN, '')

/** The same, quoted: each line of it stands behind a `>`, so that none begins with a sign that a chat obeys. */
export const quoted = (text: string): string =>
  seen(text)
    .trim()
    .split('\n')
    .map((line) => `> ${line}`.trimEnd())
    .join('\n')
