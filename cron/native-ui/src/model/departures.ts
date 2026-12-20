/**
 * The departures board (C1): the next run, the schedules that fire every few
 * seconds as live rows, what is left of today, tomorrow, and the rest once
 * each. A schedule that repeats takes one row and a count, not a page.
 */

import type { Hue } from '@iii-dev/native-ui'
import type { Fires, Listing, Schedule, Skip, Window } from './api'
import { countIn, firstIn, momentOf, nextOf, rarestFirst, skipOf, togetherIn } from './fires'
import { type Clock, count, DAY, dateText, daysAway, dayText, midnight, parts, WEEKDAYS } from './time'
import { brokenText, cadenceBeside, detailOf, isBad, isDense, nameOf, skippedText, stateOf } from './words'

/** More fires than this of one schedule in a section are one row and a count. */
export const REPEATS = 4

export interface Departure {
  key: string
  /** null: it does not run. */
  at: number | null
  /** The schedules that start then, the rarest first. */
  ids: readonly string[]
  title: string
  detail: string
  /** The detail without what it calls, for a row with little room; none when the detail is short already. */
  brief?: string
  hue: Hue
  /** Two or more start in the same second. */
  together: boolean
  /** Somebody asked for it not to run. */
  skipped: boolean
}

export interface Section {
  key: 'today' | 'tomorrow' | 'later' | 'idle'
  title: string
  /** `37 more runs of Sync inventory`. */
  more: string | null
  rows: readonly Departure[]
}

export interface Next {
  at: number
  /** When the wait for it began. */
  from: number
  schedule: Schedule
  /** What else starts then. */
  others: readonly Schedule[]
}

export interface Departures {
  next: Next | null
  /** The times somebody asked to skip that come before the next run. The later ones are rows of their section. */
  skipped: readonly { schedule: Schedule; skip: Skip }[]
  live: readonly Schedule[]
  sections: readonly Section[]
}

export function withText(others: readonly Schedule[]): string {
  const names = others.map(nameOf)
  return names.length > 2 ? `${names[0]} and ${names.length - 1} more` : names.join(' and ')
}

function moreText(hidden: readonly { schedule: Schedule; runs: number; exact: boolean }[]): string | null {
  const runs = hidden.reduce((n, h) => n + h.runs, 0)
  if (!runs) return null
  const whose = hidden.length === 1 ? nameOf(hidden[0].schedule) : `${hidden.length} schedules`
  return `${hidden.every((h) => h.exact) ? '' : 'about '}${count(runs, 'more run', 'more runs')} of ${whose}`
}

/** When the wait for the fire at `at` began: its fire before, else the day's start. */
function waitFrom(s: Schedule, f: Fires | undefined, at: number, clock: Clock): number {
  const skipped = s.saved?.skip?.at
  if (skipped !== undefined && skipped < at) return waitFrom({ ...s, saved: null }, f, skipped, clock)
  if (s.cadence.kind === 'every') return at - s.cadence.everyMs
  const before = f?.at.filter((t) => t < at).pop()
  return before ?? Math.min(midnight(clock, at), at - DAY / 24)
}

/** Monday to Sunday within a week, `1 Jan` after it. */
const farDay = (clock: Clock, at: number, now: number) =>
  at - now < 6 * DAY ? `${WEEKDAYS[parts(clock, at).weekday]} ${parts(clock, at).day}` : dateText(clock, at, now)

const idleText = (s: Schedule) => (s.enabled ? 'Ended: nothing left to run' : stateOf(s))

export function departures(
  listing: Listing,
  window: Window,
  hues: ReadonlyMap<string, Hue>,
  now: number,
  matches: (s: Schedule) => boolean = () => true,
): Departures {
  const { clock } = listing
  const shown = listing.schedules.filter(matches)
  const live = shown.filter((s) => isDense(s) && s.enabled)
  const others = shown.filter((s) => !isDense(s) || !s.enabled)
  const upcoming = others
    .map((s) => ({ s, at: nextOf(s, window.fires.get(s.id), now) }))
    .filter((u): u is { s: Schedule; at: number } => u.at !== null)

  let next: Next | null = null
  const soonest = upcoming.reduce((least, u) => Math.min(least, u.at), Number.POSITIVE_INFINITY)
  if (upcoming.length) {
    const [schedule, ...rest] = rarestFirst(upcoming.filter((u) => u.at === soonest).map((u) => u.s))
    next = {
      at: soonest,
      from: waitFrom(schedule, window.fires.get(schedule.id), soonest, clock),
      schedule,
      others: rest,
    }
  }

  const skips = others.flatMap((schedule) => {
    const skip = skipOf(schedule, now)
    return skip ? [{ schedule, skip }] : []
  })
  skips.sort((a, b) => a.skip.at - b.skip.at)
  const skippedRow = ({ schedule, skip }: (typeof skips)[number], day = ''): Departure & { at: number } => ({
    key: `${schedule.id}@skip`,
    at: skip.at,
    ids: [schedule.id],
    title: nameOf(schedule),
    detail: day + skippedText(skip.by),
    hue: 'none',
    together: false,
    skipped: true,
  })

  const tomorrow = midnight(clock, now, 1)
  const after = midnight(clock, now, 2)
  const sections: Section[] = []

  const section = (key: 'today' | 'tomorrow', title: string, from: number, to: number) => {
    const hidden: { schedule: Schedule; runs: number; exact: boolean }[] = []
    /** The fires with a row, by instant. */
    const picked = new Map<number, Schedule[]>()
    const single = (s: Schedule, at: number) => {
      const here = picked.get(at)
      if (here) here.push(s)
      else picked.set(at, [s])
    }
    for (const { s } of upcoming) {
      const f = window.fires.get(s.id)
      // The next run has its own place above: here it would be said twice.
      const isNext =
        next !== null && (s === next.schedule || next.others.includes(s)) && soonest >= from && soonest < to
      const start = isNext ? soonest + 1 : from
      const runs = countIn(f, start, to)
      if (runs <= REPEATS && !f?.band) {
        for (const at of f?.at ?? []) if (at >= start && at < to) single(s, at)
        continue
      }
      const first = isNext ? null : firstIn(f, start, to)
      if (first !== null) single(s, first)
      const rest = runs - (first === null ? 0 : 1)
      if (rest > 0) hidden.push({ schedule: s, runs: rest, exact: !f?.band || s.cadence.kind === 'every' })
    }
    const together = new Map(togetherIn(others, window.fires, from, to).map((t) => [t.at, t.schedules]))
    const rows: Departure[] = []
    for (const [at, all] of [...picked].sort((a, b) => a[0] - b[0])) {
      const group = together.get(at) ?? []
      const row = (s: Schedule, rest: readonly Schedule[]) =>
        rows.push({
          key: `${s.id}@${at}`,
          at,
          ids: [s, ...rest].map((g) => g.id),
          title: nameOf(s),
          detail: rest.length ? `Together with ${withText(rest)}` : detailOf(s, clock, now),
          ...(rest.length ? {} : { brief: cadenceBeside(s, clock, now) }),
          hue: hues.get(s.id) ?? 'none',
          together: rest.length > 0,
          skipped: false,
        })
      // Those that start together are one row, the rarest one's.
      const [first] = rarestFirst(all.filter((s) => group.includes(s)))
      if (first)
        row(
          first,
          group.filter((s) => s !== first),
        )
      for (const s of rarestFirst(all)) if (!group.includes(s)) row(s, [])
    }
    rows.push(
      ...skips.filter(({ skip }) => skip.at > soonest && skip.at >= from && skip.at < to).map((s) => skippedRow(s)),
    )
    rows.sort((a, b) => (a.at ?? 0) - (b.at ?? 0))
    const more = moreText(hidden)
    if (rows.length || more) sections.push({ key, title, more, rows })
  }

  section('today', 'LATER TODAY', now + 1, tomorrow)
  section('tomorrow', `TOMORROW, ${dayText(clock, tomorrow).toUpperCase()}`, tomorrow, after)

  const later = upcoming
    .filter((u) => u.at >= after && u.s !== next?.schedule && !next?.others.includes(u.s))
    .map(({ s, at }): Departure & { at: number } => ({
      key: `${s.id}@${at}`,
      at,
      ids: [s.id],
      title: nameOf(s),
      detail: `${farDay(clock, at, now)} · ${detailOf(s, clock, now)}`,
      brief: `${farDay(clock, at, now)} · ${cadenceBeside(s, clock, now)}`,
      hue: hues.get(s.id) ?? 'none',
      together: false,
      skipped: false,
    }))
  for (const s of skips) {
    if (s.skip.at >= after && s.skip.at > soonest) later.push(skippedRow(s, `${farDay(clock, s.skip.at, now)} · `))
  }
  later.sort((a, b) => a.at - b.at || (a.title < b.title ? -1 : 1))
  if (later.length) sections.push({ key: 'later', title: 'LATER', more: null, rows: later })

  const going = new Set([...upcoming.map((u) => u.s.id), ...skips.map((s) => s.schedule.id)])
  const idle = others.filter((s) => !going.has(s.id))
  if (idle.length) {
    sections.push({
      key: 'idle',
      title: 'NOT RUNNING',
      more: null,
      rows: idle.map((s) => ({
        key: s.id,
        at: null,
        ids: [s.id],
        title: nameOf(s),
        detail: s.broken
          ? `${stateOf(s)}: ${brokenText(s.broken).short}`
          : `${idleText(s)} · ${detailOf(s, clock, now)}`,
        hue: hues.get(s.id) ?? 'none',
        together: false,
        skipped: false,
      })),
    })
  }
  return { next, skipped: skips.filter(({ skip }) => skip.at <= soonest), live, sections }
}

/** The first `n` rows from now on, the next run among them: the widget, which has no headings to say the day. */
export function comingUp(
  d: Departures,
  clock: Clock,
  now: number,
  hues: ReadonlyMap<string, Hue>,
  n: number,
  /** Little room for each row: what it calls is left out, so the rest is read whole. */
  brief = false,
): Departure[] {
  const out: Departure[] = []
  if (d.next) {
    const { at, schedule, others } = d.next
    out.push({
      key: `${schedule.id}@${at}`,
      at,
      ids: [schedule, ...others].map((s) => s.id),
      title: nameOf(schedule),
      detail: others.length ? `Together with ${withText(others)}` : detailOf(schedule, clock, now),
      ...(others.length ? {} : { brief: cadenceBeside(schedule, clock, now) }),
      hue: hues.get(schedule.id) ?? 'none',
      together: others.length > 0,
      skipped: false,
    })
  }
  for (const section of d.sections) if (section.key !== 'idle') out.push(...section.rows.filter((r) => !r.skipped))
  return out.slice(0, n).map((row) => {
    const days = daysAway(clock, row.at ?? now, now)
    const detail = brief ? (row.brief ?? row.detail) : row.detail
    // A later one says its day already.
    return { ...row, detail: days === 1 ? `Tomorrow · ${detail}` : detail }
  })
}

// ── Failures ────────────────────────────────────────────────────────────────

export interface Failure {
  schedule: Schedule
  /** The latest, epoch ms. */
  at: number
  runId: string
  /** In the last day, or one when it is older. */
  times: number
}

/**
 * The schedules with a run that went wrong and nobody opened since (`seen`:
 * per schedule, the time of the last one that was opened), latest first. A
 * run that passed later does not take it away.
 */
export function failures(
  listing: Listing,
  window: Window,
  seen: Readonly<Record<string, number>>,
  now: number,
): Failure[] {
  const out: Failure[] = []
  for (const schedule of listing.schedules) {
    if (!schedule.saved) continue
    const unseen = seen[schedule.id] ?? 0
    // A run is never ahead of the time: `now` may be behind it.
    const marks = (window.fires.get(schedule.id)?.marks ?? []).filter(
      (m) => isBad(m.status) && m.at > unseen && m.at > now - DAY,
    )
    const latest = marks.reduce<(typeof marks)[number] | null>((a, b) => (a && a.at >= b.at ? a : b), null)
    if (latest) {
      out.push({ schedule, at: latest.at, runId: latest.id, times: marks.length })
      continue
    }
    // The last one that went wrong stays until it is opened, however old, and whatever ran after it.
    const { last, lastFailed } = schedule.saved
    const bad = lastFailed ?? (last && isBad(last.status) ? last : null)
    if (bad && momentOf(bad) > unseen) {
      out.push({ schedule, at: momentOf(bad), runId: bad.id, times: 1 })
    }
  }
  return out.sort((a, b) => b.at - a.at)
}

/** What the board reads: from yesterday (what failed) to the end of tomorrow. The same all day, so it is read once. */
export const boardWindow = (clock: Clock, now: number): { from: number; to: number } => ({
  from: midnight(clock, now, -1),
  to: midnight(clock, now, 2),
})
