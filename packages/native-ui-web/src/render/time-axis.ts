/** A Timeline's axis: its ticks on a zone's wall clock, its months, and where a stretch of time is along it. Pure. */

const MINUTE = 60_000
export const DAY = 86_400_000

const zones = new Map<string, Intl.DateTimeFormat>()
/** A zone Intl takes: the one given when it knows it, else the device's (undefined). */
export function zoneOf(zone: string | null | undefined): string | undefined {
  if (!zone) return undefined
  try {
    new Intl.DateTimeFormat('en-US', { timeZone: zone })
    return zone
  } catch {
    return undefined
  }
}
/** The wall clock of `zone` at `at`: `[year, month from 0, day, hour, minute]`. */
function wall(at: number, zone: string | undefined): [number, number, number, number, number] {
  const key = zone ?? ''
  let f = zones.get(key)
  if (!f) {
    f = new Intl.DateTimeFormat('en-US', {
      ...{ timeZone: zone, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric' },
      ...{ hour: 'numeric', minute: 'numeric' },
    } as Intl.DateTimeFormatOptions)
    zones.set(key, f)
  }
  const part = Object.fromEntries(f.formatToParts(at).map((p) => [p.type, Number(p.value)]))
  return [part.year, part.month - 1, part.day, part.hour, part.minute]
}
/** When the wall clock of `zone` says this, or right after the hour it skips. */
export function instant(zone: string | undefined, year: number, month: number, day: number, minutes = 0): number {
  const asked = Date.UTC(year, month, day, 0, minutes)
  const off = (at: number) => {
    const [y, m, d, h, min] = wall(at, zone)
    return Date.UTC(y, m, d, h, min) - Math.floor(at / MINUTE) * MINUTE
  }
  const first = asked - off(asked)
  return asked - off(first)
}

export interface Step {
  /** Of a day's clock, or 0. */
  minutes: number
  days: number
}
const MINUTES = [1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720]

/** The smallest step that puts ticks `gap` px apart or more on `width`; null when there is nothing to put them on. */
export function stepOf(span: number, width: number, gap = 72): Step | null {
  if (!(span > 0) || !(width > 0)) return null
  const need = (span / width) * gap
  const minutes = MINUTES.find((m) => m * MINUTE >= need)
  if (minutes) return { minutes, days: 0 }
  const days = [1, 2, 7].find((d) => d * DAY >= need) ?? Math.ceil(need / (7 * DAY)) * 7
  return { minutes: 0, days }
}

/** The ticks of `step` in `from`..`to`: whole steps counted from each midnight, or days from the first one. */
export function ticksOf(from: number, to: number, zone: string | undefined, step: Step): number[] {
  const out: number[] = []
  const [y, m, first] = wall(from, zone)
  for (let d = first; out.length < 2000; d += step.days || 1) {
    const midnight = instant(zone, y, m, d)
    if (midnight > to) break
    if (step.days) {
      // Days are counted from the first midnight that isn't before the start.
      if (midnight < from) d -= step.days - 1
      else out.push(midnight)
      continue
    }
    for (let min = 0; min < 1440; min += step.minutes) {
      const at = min ? instant(zone, y, m, d, min) : midnight
      if (at >= from && at <= to && at !== out.at(-1)) out.push(at)
    }
  }
  return out
}

/** The months of `from`..`to`: when each begins there, the one under way at the start first. */
export function monthsOf(from: number, to: number, zone: string | undefined): number[] {
  const [y, m] = wall(from, zone)
  const out = [from]
  for (let i = 1; out.length < 200; i++) {
    const at = instant(zone, y, m + i, 1)
    if (at >= to) break
    out.push(at)
  }
  return out
}

/**
 * Where the stretch `at`..`end` is along `width`: `least` wide at least, from its start or around its middle, cut at the
 * axis's ends and still that wide there. Null when none of it is inside.
 */
export function stretchAt(
  [at, end]: [number, number],
  { from, to }: { from: number; to: number },
  width: number,
  least: number,
  middle = false,
): [x: number, w: number] | null {
  if (end < from || at >= to) return null
  const x = (t: number) => ((t - from) / (to - from)) * width
  let a = x(at)
  let b = x(end)
  if (b - a < least) {
    if (middle) a = (a + b - least) / 2
    b = a + least
  }
  a = Math.max(0, a)
  b = Math.min(width, b)
  if (b - a < least) {
    if (a <= 0) b = Math.min(a + least, width)
    else a = Math.max(b - least, 0)
  }
  return [a, b - a]
}
