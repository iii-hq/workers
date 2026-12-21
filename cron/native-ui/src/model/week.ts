/**
 * The next seven days by hour (C7): what starts in each, the hours where two
 * start in the same second, and the longest stretch in which nothing does.
 */

import type { HeatCell, Hue } from '@iii-dev/native-ui'
import type { Asker, Listing, Schedule, Window } from './api'
import { countIn, firstIn, rarestFirst, skipOf, togetherIn } from './fires'
import {
  type Clock,
  count,
  DAY,
  fields,
  HOUR,
  hourSpans,
  instant,
  listText,
  MINUTE,
  MONTHS,
  midnight,
  two,
  WEEKDAY_NAMES,
  WEEKDAYS,
  wall,
} from './time'
import { cadenceBeside, doesOf, isFrequent, nameOf, skippedText } from './words'

export const HOURS = Array.from({ length: 24 }, (_, h) => two(h))

export const weekWindow = (clock: Clock, now: number): { from: number; to: number } => ({
  from: midnight(clock, now),
  to: midnight(clock, now, 7),
})

/** What starts in an hour. */
export interface Hour {
  schedule: Schedule
  /** Its first start in it. */
  at: number
  runs: number
}

export interface Quiet {
  /** Hours from today's midnight. */
  from: number
  hours: number
}

export interface Week {
  rows: string[]
  details: string[]
  cells: HeatCell[]
  /** By hour from today's midnight, 168 of them. */
  hours: readonly (readonly Hour[])[]
  /** The times in an hour that somebody asked to skip: nothing starts then. */
  skips: ReadonlyMap<number, readonly { schedule: Schedule; at: number; by: Asker | null }[]>
  /** The hours with two starts in the same second. */
  clashes: ReadonlySet<number>
  quiet: Quiet | null
  quietText: string
  /** Where it opens: the first hour from now on where two start together, else this hour. */
  first: number
}

/** The hours in which nothing starts, the longest stretch from this hour on; null under two hours. */
export function quietStretch(busy: readonly boolean[], nowHour: number): Quiet | null {
  let best: Quiet = { from: 0, hours: 0 }
  let from = nowHour
  for (let h = nowHour; h <= busy.length; h++) {
    if (h < busy.length && !busy[h]) continue
    if (h - from > best.hours) best = { from, hours: h - from }
    from = h + 1
  }
  return best.hours > 1 ? best : null
}

const startsIn = (window: Window, id: string) => {
  const f = window.fires.get(id)
  return !!f && (f.at.length > 0 || f.band !== null)
}

/** Nothing on the grid starts in the week: unless what is turned off does. */
function onlyOffText(off: readonly Schedule[]): string {
  if (!off.length) return 'Nothing starts in these seven days'
  if (off.length === 1) return `Only ${nameOf(off[0])}, turned off, starts in these seven days`
  return `Only the ${off.length} turned off start in these seven days`
}

/** `today 22:00`, `Mon 04:00`. */
const hourName = (days: readonly { name: string }[], h: number) => {
  const day = Math.floor(h / 24)
  return `${day === 0 ? 'today' : days[day].name} ${two(h % 24)}:00`
}

export function week(
  listing: Listing,
  window: Window,
  hues: ReadonlyMap<string, Hue>,
  off: ReadonlySet<string>,
  now: number,
): Week {
  const { clock } = listing
  // The grid is the clock's on the wall: a day that has 23 or 25 hours still has 24 cells.
  const start = Math.floor(wall(clock, now) / DAY) * DAY
  const nowHour = Math.floor((wall(clock, now) - start) / HOUR)
  const on = rarestFirst(listing.schedules.filter((s) => s.enabled && !off.has(s.id)))
  const days = Array.from({ length: 7 }, (_, d) => {
    const p = fields(start + d * DAY)
    return {
      name: d === 0 ? 'Today' : WEEKDAYS[p.weekday],
      date: `${p.day} ${MONTHS[p.month - 1]}`,
      weekday: p.weekday,
    }
  })

  const hours: Hour[][] = Array.from({ length: 7 * 24 }, () => [])
  for (const schedule of on) {
    const f = window.fires.get(schedule.id)
    if (!f) continue
    if (f.band) {
      for (let h = 0; h < hours.length; h++) {
        const spans = hourSpans(clock, start + h * HOUR)
        const runs = spans.reduce((n, { from, to }) => n + countIn(f, from, to), 0)
        const at = spans.reduce<number | null>((at, { from, to }) => at ?? firstIn(f, from, to), null)
        if (at !== null) hours[h].push({ schedule, at, runs })
      }
      continue
    }
    for (const at of f.at) {
      const h = Math.floor((wall(clock, at) - start) / HOUR)
      if (h < 0 || h >= hours.length) continue
      const last = hours[h][hours[h].length - 1]
      if (last?.schedule === schedule) last.runs++
      else hours[h].push({ schedule, at, runs: 1 })
    }
  }

  const skips = new Map<number, { schedule: Schedule; at: number; by: Asker | null }[]>()
  for (const schedule of on) {
    const skip = skipOf(schedule, now)
    const h = skip ? Math.floor((wall(clock, skip.at) - start) / HOUR) : -1
    if (skip && h >= 0 && h < hours.length) skips.set(h, [...(skips.get(h) ?? []), { schedule, ...skip }])
  }

  const clashes = new Set<number>()
  for (const g of togetherIn(on, window.fires, window.from, window.to)) {
    clashes.add(Math.floor((wall(clock, g.at) - start) / HOUR))
  }
  const quiet = quietStretch(
    hours.map((h) => h.length > 0),
    nowHour,
  )

  const cells: HeatCell[] = []
  hours.forEach((all, h) => {
    const r = Math.floor(h / 24)
    const c = h % 24
    const inQuiet = quiet !== null && h >= quiet.from && h < quiet.from + quiet.hours
    const gone = h < nowHour
    const skipped = skips.get(h) ?? []
    if (!all.length && !skipped.length && !inQuiet && !gone) return
    const said = all
      .map((one) => nameOf(one.schedule))
      .concat(skipped.map((one) => `${nameOf(one.schedule)} ${skippedText(one.by).toLowerCase()}`))
    const dots = [...all.map((one) => hues.get(one.schedule.id) ?? 'none'), ...skipped.map(() => 'none' as const)]
    const when = `${WEEKDAY_NAMES[days[r].weekday]} ${two(c)}:00`
    cells.push({
      r,
      c,
      ...(dots.length ? { dots } : {}),
      ...(clashes.has(h) ? { tone: 'warning' as const } : inQuiet ? { tone: 'success' as const } : {}),
      ...(gone ? { dim: true } : {}),
      label: `${when}, ${said.length ? listText(said) : 'nothing'}`,
    })
  })

  return {
    rows: days.map((d) => d.name),
    details: days.map((d) => d.date),
    cells,
    hours,
    skips,
    clashes,
    quiet,
    first: [...clashes].filter((h) => h >= nowHour).sort((a, b) => a - b)[0] ?? nowHour,
    quietText: !quiet
      ? 'No quiet stretch with these schedules'
      : quiet.from === nowHour && quiet.from + quiet.hours === hours.length
        ? onlyOffText(listing.schedules.filter((s) => s.enabled && off.has(s.id) && startsIn(window, s.id)))
        : `Longest quiet stretch, ${quiet.hours} h from ${hourName(days, quiet.from)}`,
  }
}

export interface Cell {
  title: string
  subtitle: string
  rows: { id: string; at: number; title: string; detail: string; hue: Hue; skipped: boolean }[]
  /** The schedules that start in the same second in it, the rarest first. */
  together: readonly Schedule[]
  /** For a new schedule: the weekday (0 is Monday) and a time of the hour that is free. */
  weekday: number
  time: string
}

/** What the panel beside the grid says of the hour `h` (from today's midnight). */
export function cellOf(
  w: Week,
  window: Window,
  listing: Listing,
  hues: ReadonlyMap<string, Hue>,
  h: number,
  now: number,
): Cell {
  const { clock } = listing
  const p = fields(Math.floor(wall(clock, now) / DAY) * DAY + h * HOUR)
  const all = w.hours[h] ?? []
  const runs = all.reduce((n, one) => n + one.runs, 0)
  const groups = togetherIn(
    all.map((one) => one.schedule),
    window.fires,
    window.from,
    window.to,
  ).filter((g) => Math.floor((wall(clock, g.at) - Math.floor(wall(clock, now) / DAY) * DAY) / HOUR) === h)
  // Where a new one would start: the first quarter of the hour that nothing here starts at.
  const from = instant(clock, Math.floor(wall(clock, now) / DAY) * DAY + h * HOUR)
  const taken = (m: number) =>
    all.some((one) => {
      const f = window.fires.get(one.schedule.id)
      return !!f && countIn(f, from + m * MINUTE, from + (m + 1) * MINUTE) > 0
    })
  const free = [0, 15, 30, 45].find((m) => !taken(m)) ?? 0
  return {
    title: `${WEEKDAY_NAMES[p.weekday]} ${p.day}, ${two(p.hour)}:00`,
    subtitle: runs ? `${count(runs, 'run')} in this hour` : 'Nothing runs in this hour',
    rows: [
      ...all.map(({ schedule, at, runs: n }) => ({
        id: schedule.id,
        at,
        title: nameOf(schedule),
        detail: `${cadenceBeside(schedule, clock, now)}, ${n > 1 ? count(n, 'run') : doesOf(schedule)}`,
        hue: hues.get(schedule.id) ?? 'none',
        skipped: false,
      })),
      ...(w.skips.get(h) ?? []).map(({ schedule, at, by }) => ({
        id: schedule.id,
        at,
        title: nameOf(schedule),
        detail: skippedText(by),
        hue: 'none' as const,
        skipped: true,
      })),
    ].sort((a, b) => a.at - b.at),
    together: groups[0]?.schedules ?? [],
    weekday: p.weekday,
    time: `${two(p.hour)}:${two(free)}`,
  }
}

/** Off at first: what fires every hour or more often would put a dot in every cell and leave nothing quiet. */
export const offAtFirst = (schedules: readonly Schedule[]): string[] => schedules.filter(isFrequent).map((s) => s.id)
