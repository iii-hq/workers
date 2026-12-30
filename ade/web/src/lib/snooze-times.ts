/**
 * When a snoozed chat wakes: the choices of the Snooze menu, a time of one's
 * own, and the words for how long is left.
 *
 * From T3 Code (packages/client-runtime/src/state/threadSettled.ts and the
 * defaults of packages/contracts/src/settings.ts, at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: times are epoch milliseconds, "Indefinitely" has none
 * (`until` absent) instead of a date far away, plain English. Everything is
 * worked out in the person's own time zone; the engine only gets the moment.
 */

type Weekday =
  | 'sunday'
  | 'monday'
  | 'tuesday'
  | 'wednesday'
  | 'thursday'
  | 'friday'
  | 'saturday'

/** `after` wakes a fixed time from now. `at` wakes at a local time; a weekday
 *  is its next occurrence after today. */
export type SnoozePresetSetting =
  | { kind: 'after'; minutes: number }
  | { kind: 'at'; day: 'today' | 'tomorrow' | Weekday; time: string }

export const DEFAULT_SNOOZE_PRESETS: readonly SnoozePresetSetting[] = [
  { kind: 'after', minutes: 60 },
  { kind: 'after', minutes: 180 },
  { kind: 'at', day: 'today', time: '18:00' },
  { kind: 'at', day: 'tomorrow', time: '09:00' },
  { kind: 'at', day: 'monday', time: '09:00' },
]

/** One line of the menu. */
export interface SnoozePreset {
  readonly id: string
  readonly label: string
  /** When that is; empty for "Indefinitely". */
  readonly whenLabel: string
  /** When it wakes (epoch ms); absent: not by itself. */
  readonly until?: number
}

export interface SnoozePresetOptions {
  readonly presets?: readonly SnoozePresetSetting[]
  readonly formatTime?: (date: Date) => string
  readonly locale?: string
}

const MINUTE_MS = 60_000
const HOUR_MS = 60 * MINUTE_MS
const DAY_MINUTES = 24 * 60

const WEEKDAY_INDEX: Record<Weekday, number> = {
  sunday: 0,
  monday: 1,
  tuesday: 2,
  wednesday: 3,
  thursday: 4,
  friday: 5,
  saturday: 6,
}

let timeOfDayFormat: Intl.DateTimeFormat | undefined
function timeOfDay(date: Date): string {
  timeOfDayFormat ??= new Intl.DateTimeFormat(undefined, {
    hour: 'numeric',
    minute: '2-digit',
  })
  return timeOfDayFormat.format(date)
}

// The local date and time in one constructor call: moving a Date that sits in a
// daylight-saving gap can carry the skipped hour into the next day.
function dateAt(
  base: Date,
  daysAhead: number,
  hour: number,
  minute: number,
): Date {
  return new Date(
    base.getFullYear(),
    base.getMonth(),
    base.getDate() + daysAhead,
    hour,
    minute,
  )
}

/** "In 3 hours", "In 90 minutes", "In 2 days": the largest even unit. */
function durationLabel(minutes: number): string {
  const [count, unit] =
    minutes % DAY_MINUTES === 0
      ? [minutes / DAY_MINUTES, 'day']
      : minutes % 60 === 0
        ? [minutes / 60, 'hour']
        : [minutes, 'minute']
  return `In ${count} ${unit}${count === 1 ? '' : 's'}`
}

function daysAheadOf(
  setting: Extract<SnoozePresetSetting, { kind: 'at' }>,
  now: Date,
): number {
  if (setting.day === 'today') return 0
  if (setting.day === 'tomorrow') return 1
  return (WEEKDAY_INDEX[setting.day] - now.getDay() + 7) % 7 || 7
}

/** Follows the actual gap, so Monday reads "Tomorrow" on a Sunday. */
function presetLabel(setting: SnoozePresetSetting, daysAhead: number): string {
  if (setting.kind === 'after') return durationLabel(setting.minutes)
  if (daysAhead === 0) {
    const hour = Number(setting.time.slice(0, 2))
    if (hour < 12) return 'This morning'
    return hour < 17 ? 'This afternoon' : 'This evening'
  }
  if (daysAhead === 1) return 'Tomorrow'
  if (setting.day === 'monday') return 'Next week'
  const name = setting.day.charAt(0).toUpperCase() + setting.day.slice(1)
  return daysAhead === 7 ? `Next ${name}` : name
}

function presetId(setting: SnoozePresetSetting): string {
  return setting.kind === 'after'
    ? `after:${setting.minutes}`
    : `at:${setting.day}:${setting.time}`
}

// Date picks the first occurrence of a repeated local time. Once it passes, try
// the offset after the transition and check that it applies at that instant.
function nextOccurrence(wake: Date, now: Date): Date {
  if (wake > now) return wake
  const laterOffset = new Date(
    wake.getTime() + 24 * HOUR_MS,
  ).getTimezoneOffset()
  const shift = laterOffset - wake.getTimezoneOffset()
  if (shift <= 0) return wake
  const later = new Date(wake.getTime() + shift * MINUTE_MS)
  return later.getTimezoneOffset() === laterOffset ? later : wake
}

export function resolveSnoozePreset(
  setting: SnoozePresetSetting,
  now: Date,
  { formatTime = timeOfDay, locale }: SnoozePresetOptions = {},
): SnoozePreset | null {
  let wake: Date
  let daysAhead = 0
  if (setting.kind === 'after') {
    wake = new Date(now.getTime() + setting.minutes * MINUTE_MS)
  } else {
    daysAhead = daysAheadOf(setting, now)
    wake = nextOccurrence(
      dateAt(
        now,
        daysAhead,
        Number(setting.time.slice(0, 2)),
        Number(setting.time.slice(3)),
      ),
      now,
    )
    // One of today whose time has passed is left out until tomorrow.
    if (wake.getTime() <= now.getTime()) return null
  }
  // Durations and "Next week" don't name the day, so one on another day shows it.
  const namesDay =
    setting.kind === 'at' && !(daysAhead > 1 && setting.day === 'monday')
  const time = formatTime(wake)
  // A weekday alone is ambiguous a week or more ahead, so name the date.
  const day: Intl.DateTimeFormatOptions =
    wake < dateAt(now, 7, 0, 0)
      ? { weekday: 'short' }
      : {
          month: 'short',
          day: 'numeric',
          year:
            wake.getFullYear() === now.getFullYear() ? undefined : 'numeric',
        }
  return {
    id: presetId(setting),
    label: presetLabel(setting, daysAhead),
    whenLabel:
      namesDay || wake.toDateString() === now.toDateString()
        ? time
        : `${wake.toLocaleDateString(locale, day)} ${time}`,
    until: wake.getTime(),
  }
}

/** The menu: the soonest first, one line for each minute, "Indefinitely" last. */
export function resolveSnoozePresets(
  now: Date,
  options: SnoozePresetOptions = {},
): readonly SnoozePreset[] {
  // By minute: a duration keeps the clock's seconds, a set time has none.
  const minuteOf = (preset: SnoozePreset) =>
    Math.floor((preset.until ?? 0) / MINUTE_MS)
  const seen = new Set<number>()
  const timed = (options.presets ?? DEFAULT_SNOOZE_PRESETS)
    .flatMap((setting) => resolveSnoozePreset(setting, now, options) ?? [])
    .sort((a, b) => minuteOf(a) - minuteOf(b))
    .filter((preset) => {
      if (seen.has(minuteOf(preset))) return false
      seen.add(minuteOf(preset))
      return true
    })
  return [...timed, { id: 'indefinite', label: 'Indefinitely', whenLabel: '' }]
}

/**
 * A line as picked. A duration counts from now, not from when the menu opened;
 * a set time stays what was shown. `undefined`: its time has passed meanwhile.
 */
export function pickSnoozePreset(
  shown: readonly SnoozePreset[],
  id: string,
  now: Date,
  options: SnoozePresetOptions = {},
): SnoozePreset | undefined {
  const setting = (options.presets ?? DEFAULT_SNOOZE_PRESETS).find(
    (candidate) => candidate.kind === 'after' && presetId(candidate) === id,
  )
  if (setting) return resolveSnoozePreset(setting, now, options) ?? undefined
  const original = shown.find((preset) => preset.id === id)
  if (original?.until !== undefined && original.until <= now.getTime())
    return undefined
  return original
}

/** How long is left, as a row says it: "45m", "3h", "2d", or "∞". */
export function snoozeWakeLabel(
  until: number | undefined,
  now: number,
): string {
  if (until === undefined) return '∞'
  if (until <= now) return 'now'
  // Clock minutes: a duration keeps its seconds.
  const minutes = Math.max(
    1,
    Math.floor(until / MINUTE_MS) - Math.floor(now / MINUTE_MS),
  )
  if (minutes < 60) return `${minutes}m`
  if (minutes < DAY_MINUTES) return `${Math.ceil(minutes / 60)}h`
  return `${Math.ceil(minutes / DAY_MINUTES)}d`
}

/** The same for a screen reader, which hears a moment and no countdown. */
export function snoozedUntilText(until: number | undefined): string {
  if (until === undefined) return 'snoozed until you wake it'
  const when = new Date(until).toLocaleString(undefined, {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
  return `snoozed until ${when}`
}

export type SnoozeUnit = 'minutes' | 'hours' | 'days'

export type CustomSnoozeInput =
  | { readonly mode: 'date'; readonly date: string; readonly time: string }
  | {
      readonly mode: 'duration'
      readonly amount: string
      readonly unit: SnoozeUnit
    }

const UNIT_MS: Record<SnoozeUnit, number> = {
  minutes: MINUTE_MS,
  hours: HOUR_MS,
  days: 24 * HOUR_MS,
}

/** The moment that was written, or `null`: it has passed, or never comes. */
export function resolveCustomSnooze(
  input: CustomSnoozeInput,
  now: Date,
): number | null {
  let wake: Date
  if (input.mode === 'duration') {
    // A decimal comma ("1,5") counts too.
    const amount = Number(input.amount.trim().replace(',', '.'))
    if (!Number.isFinite(amount) || amount <= 0) return null
    wake = new Date(now.getTime() + amount * UNIT_MS[input.unit])
  } else {
    if (
      !/^\d{4}-\d{2}-\d{2}$/.test(input.date) ||
      !/^\d{2}:\d{2}$/.test(input.time)
    )
      return null
    wake = new Date(`${input.date}T${input.time}:00`)
    // No rolled-over dates, and no hour that daylight saving skips.
    if (
      localSnoozeDate(wake) !== input.date ||
      localSnoozeTime(wake) !== input.time
    )
      return null
    wake = nextOccurrence(wake, now)
  }
  const at = Math.round(wake.getTime())
  return Number.isFinite(at) && at > now.getTime() ? at : null
}

const pad = (value: number, length = 2) => String(value).padStart(length, '0')

/** The date as a date field takes it, in local time. */
export function localSnoozeDate(date: Date): string {
  return `${pad(date.getFullYear(), 4)}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`
}

/** The time as a time field takes it, in local time. */
export function localSnoozeTime(date: Date): string {
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`
}
