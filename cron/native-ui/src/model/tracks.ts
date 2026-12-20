/**
 * Every schedule on one time axis (C6): a lane each, how many start in each
 * stretch of it, and the instants at which two or more start together.
 */

import type { DialMark, Hue, TimelineHighlight, TimelineMark, TimelineTrack, Tone } from '@iii-dev/native-ui'
import type { Fires, Listing, Schedule, Window } from './api'
import { countIn, nextOf, skipOf, togetherIn } from './fires'
import { type Clock, clockTime, dateText, daysAway, HOUR, listText, MINUTE, midnight, parts, WEEKDAYS } from './time'
import { cadenceOf, isBad, isDense, isFrequent, markOf, nameOf, skippedText, stamp } from './words'

export const ZOOMS = ['6 h', 'Today', '7 days'] as const
export type Zoom = 0 | 1 | 2

/** A fire further than this many from being drawn one by one is a stripe. */
const MAX_MARKS = 2000
const MAX_HIGHLIGHTS = 200
const MAX_DIAL_MARKS = 96

/** The axis: three hours each way, from today's midnight to the next, or seven days from today's. */
export function zoomWindow(zoom: Zoom, clock: Clock, now: number): { from: number; to: number } {
  if (zoom === 0) {
    const from = Math.floor(now / (30 * MINUTE)) * 30 * MINUTE - 3 * HOUR
    return { from, to: from + 6 * HOUR }
  }
  return { from: midnight(clock, now), to: midnight(clock, now, zoom === 1 ? 1 : 7) }
}

/** How long each bar of the load strip is, and what its title says. */
const STRETCH: Record<Zoom, { every: number; title: string }> = {
  0: { every: 10 * MINUTE, title: 'Starts per 10 minutes' },
  1: { every: 30 * MINUTE, title: 'Starts per half hour' },
  2: { every: 3 * HOUR, title: 'Starts per 3 hours' },
}

export interface Load {
  title: string
  /** `Without Poll payments`: what fires every few seconds would bury the rest. */
  without: string | null
  counts: number[]
  tones: (Tone | null)[]
  labels: string[]
}

export interface Tracks {
  from: number
  to: number
  tracks: TimelineTrack[]
  highlights: TimelineHighlight[]
  load: Load
  /** `03:00, 09:00 and 21:00 each start two jobs`. */
  together: string | null
}

/** Why a lane is empty: `Next Mon 08:00`, `Paused`. */
function noteFor(s: Schedule, f: Fires | undefined, clock: Clock, now: number): string {
  if (!s.enabled) return s.origin === 'saved' ? 'Paused' : 'Its worker is away'
  const at = nextOf(s, f, now)
  if (at === null) return 'Nothing left to run'
  const days = daysAway(clock, at, now)
  const day = days === 0 ? 'today' : days < 7 ? WEEKDAYS[parts(clock, at).weekday] : dateText(clock, at, now)
  return `Next ${day} ${clockTime(clock, at)}`
}

/** The lanes' order: what fires most first, then what comes first. */
const order = (a: Schedule, b: Schedule) =>
  b.perDay - a.perDay ||
  (a.nextAt ?? Number.POSITIVE_INFINITY) - (b.nextAt ?? Number.POSITIVE_INFINITY) ||
  (nameOf(a) < nameOf(b) ? -1 : 1)

/** The marks of a schedule: each fire, with the state of the runs that did not simply go well. */
function marksOf(f: Fires): TimelineMark[] {
  const special = new Map(f.marks.map((m) => [m.at, m]))
  const marks = f.at.filter((at) => !special.has(at)).map((at): TimelineMark => ({ id: String(at), at }))
  for (const m of f.marks) marks.push({ id: m.id, at: m.at, state: markOf(m.status) })
  return marks.sort((a, b) => a.at - b.at)
}

/** The fire to come that somebody asked to skip, if it is in the window. */
function skipIn(s: Schedule, now: number, from: number, to: number) {
  const skip = skipOf(s, now)
  return skip && skip.at >= from && skip.at < to ? skip : null
}
/** A skip to come looks like one that was missed: it does not run. The words say which it is. */
const skipMark = (at: number): TimelineMark => ({ id: `skip@${at}`, at, state: markOf('skipped') })

/**
 * `14:30 skipped by an agent`: in a lane, a time that was skipped because
 * somebody asked looks like one that was missed, so its words say it.
 */
function skipsText(s: Schedule, f: Fires | undefined, clock: Clock, now: number, from: number, to: number) {
  const skips = (f?.marks ?? []).filter((m) => m.onRequest).map((m) => ({ at: m.at, by: m.skippedBy }))
  const coming = skipIn(s, now, from, to)
  if (coming) skips.push(coming)
  if (!skips.length) return ''
  const { at, by } = skips.reduce((a, b) => (b.at > a.at ? b : a))
  return skips.length > 1
    ? `${skips.length} skipped on request · `
    : `${stamp(clock, at, now)} ${skippedText(by).toLowerCase()} · `
}

const NUMBERS = ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine']
const inWords = (n: number) => NUMBERS[n] ?? String(n)

/** The times of day at which schedules start together, in a sentence. */
export function togetherText(
  groups: readonly { at: number; schedules: readonly unknown[] }[],
  clock: Clock,
): string | null {
  const most = new Map<string, number>()
  for (const g of groups) {
    const time = clockTime(clock, g.at)
    most.set(time, Math.max(most.get(time) ?? 0, g.schedules.length))
  }
  const times = [...most.keys()].sort()
  if (!times.length) return null
  const counts = new Set(most.values())
  const jobs = counts.size === 1 ? `${inWords([...counts][0])} jobs` : 'two or more jobs'
  if (times.length === 1) return `${times[0]} starts ${jobs}`
  const named = times.length > 5 ? [...times.slice(0, 4), `${times.length - 4} more times`] : times
  return `${listText(named)} each start ${jobs}`
}

export function tracks(
  listing: Listing,
  window: Window,
  hues: ReadonlyMap<string, Hue>,
  zoom: Zoom,
  now: number,
  matches: (s: Schedule) => boolean = () => true,
): Tracks {
  const { clock } = listing
  const { from, to } = window
  const shown = listing.schedules.filter(matches).sort(order)

  // Too many to draw one by one: the ones that fire most become stripes first (they come first).
  let marks = shown.reduce((n, s) => n + (window.fires.get(s.id)?.at.length ?? 0), 0)
  const lanes = shown.map((s): TimelineTrack => {
    const f = window.fires.get(s.id)
    const lane: TimelineTrack = {
      id: s.id,
      label: nameOf(s),
      detail: skipsText(s, f, clock, now, from, to) + cadenceOf(s, clock, now),
      hue: hues.get(s.id) ?? 'none',
      marks: [],
      note: noteFor(s, f, clock, now),
    }
    if (!f) return lane
    const bad = f.marks.map((m): TimelineMark => ({ id: m.id, at: m.at, state: markOf(m.status) }))
    const skip = skipIn(s, now, from, to)
    if (skip) bad.push(skipMark(skip.at))
    const spans = f.band?.spans
    if (spans?.length) {
      lane.band = { every: f.band?.everyMs ?? 0, from: spans[0].from, to: spans[spans.length - 1].to }
      lane.marks = bad
    } else if (marks > MAX_MARKS && f.at.length > 1) {
      const last = f.at[f.at.length - 1]
      marks -= f.at.length
      lane.band = { every: (last - f.at[0]) / (f.at.length - 1), from: f.at[0], to: last }
      lane.marks = bad
    } else {
      lane.marks = marksOf(f)
      if (skip) lane.marks = [...lane.marks, skipMark(skip.at)].sort((a, b) => a.at - b.at)
    }
    return lane
  })

  const groups = togetherIn(shown, window.fires, from, to)
  const highlights = groups.slice(0, MAX_HIGHLIGHTS).map(
    (g): TimelineHighlight => ({
      at: g.at,
      for: 0,
      tone: 'warning',
      label: `${listText(g.schedules.map(nameOf))} start together`,
    }),
  )

  const { every, title } = STRETCH[zoom]
  const dense = shown.filter((s) => isDense(s) && s.enabled)
  const counted = shown.filter((s) => !isDense(s))
  const load: Load = {
    title,
    without: dense.length
      ? `Without ${dense.length > 2 ? `${dense.length} that fire all the time` : listText(dense.map(nameOf))}`
      : null,
    counts: [],
    tones: [],
    labels: [],
  }
  for (let at = from; at < to; at += every) {
    const until = Math.min(at + every, to)
    load.counts.push(counted.reduce((n, s) => n + countIn(window.fires.get(s.id), at, until), 0))
    load.tones.push(groups.some((g) => g.at >= at && g.at < until) ? 'warning' : 'muted')
    load.labels.push(
      zoom === 2 ? `${WEEKDAYS[parts(clock, at).weekday]} ${clockTime(clock, at)}` : clockTime(clock, at),
    )
  }
  return { from, to, tracks: lanes, highlights, load, together: togetherText(groups, clock) }
}

/** Today around a clock: a mark per run, without what fires every hour or more, which would fill the ring. */
export function dialMarks(listing: Listing, window: Window, hues: ReadonlyMap<string, Hue>, now: number): DialMark[] {
  const { clock } = listing
  const [from, to] = [midnight(clock, now), midnight(clock, now, 1)]
  const out: (DialMark & { minute: number })[] = []
  for (const s of listing.schedules) {
    const f = window.fires.get(s.id)
    if (!f || isFrequent(s)) continue
    const skip = skipIn(s, now, from, to)
    const onRequest = new Map(f.marks.filter((m) => m.onRequest).map((m) => [m.at, m.skippedBy]))
    if (skip) onRequest.set(skip.at, skip.by)
    for (const { id, at, state } of [...marksOf(f), ...(skip ? [skipMark(skip.at)] : [])]) {
      if (at < from || at >= to) continue
      const { hour, minute } = parts(clock, at)
      const by = onRequest.get(at)
      const label = `${nameOf(s)}, ${clockTime(clock, at)}${by === undefined ? '' : `, ${skippedText(by).toLowerCase()}`}`
      out.push({ id: `${s.id}@${id}`, minute: hour * 60 + minute, hue: hues.get(s.id) ?? 'none', state, label })
    }
  }
  return out.sort((a, b) => a.minute - b.minute).slice(0, MAX_DIAL_MARKS)
}

/** The runs still to come today, and the ones that went wrong: the tracks widget's badge. */
export function leftToday(listing: Listing, window: Window, now: number): { left: number; failed: number } {
  const [from, to] = [midnight(listing.clock, now), midnight(listing.clock, now, 1)]
  let left = 0
  let failed = 0
  for (const s of listing.schedules) {
    const f = window.fires.get(s.id)
    if (!isDense(s)) left += countIn(f, now + 1, to)
    failed += (f?.marks ?? []).filter((m) => isBad(m.status) && m.at >= from && m.at < to).length
  }
  return { left, failed }
}
