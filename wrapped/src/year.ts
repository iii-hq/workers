const DAY_MS = 86_400_000

/** The zone as `Intl` knows it. A zone it doesn't know would put every day and hour on the wrong clock. */
export function knownTimeZone(timeZone: string | null | undefined): string {
  try {
    return new Intl.DateTimeFormat('en-US', { timeZone: timeZone ?? 'UTC' }).resolvedOptions().timeZone
  } catch {
    throw new Error(`time_zone must be an IANA time zone such as Europe/Zurich, not ${JSON.stringify(timeZone)}`)
  }
}

/** How far the clocks of a zone are ahead of UTC at a moment. */
function offsetAt(at: number, timeZone: string): number {
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone,
    hourCycle: 'h23',
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: 'numeric',
    minute: 'numeric',
    second: 'numeric',
  }).formatToParts(at)
  const part = (type: string) => Number(parts.find((entry) => entry.type === type)?.value)
  const local = Date.UTC(part('year'), part('month') - 1, part('day'), part('hour'), part('minute'), part('second'))
  return local - Math.floor(at / 1000) * 1000
}

const newYear = (year: number, timeZone: string) => {
  const utc = Date.UTC(year, 0, 1)
  return utc - offsetAt(utc - offsetAt(utc, timeZone), timeZone)
}

/** The first moment of a year on the person's clock, and the first one after it. */
export const yearBounds = (year: number, timeZone: string) => ({
  from: newYear(year, timeZone),
  until: newYear(year + 1, timeZone),
})

/** January still looks back at the year that ended. */
export const currentYear = (now: number, timeZone: string) =>
  new Date(now + offsetAt(now, timeZone) - 31 * DAY_MS).getUTCFullYear()
