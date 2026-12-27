/** The calendar without `Intl`, checked against Node's, over zones that jump. */
import { describe, expect, it } from 'vitest'
import {
  type Clock,
  clockTime,
  count,
  DAY,
  dateText,
  daysAway,
  fields,
  HOUR,
  instant,
  listText,
  MINUTE,
  midnight,
  parts,
  spanText,
  tookText,
  wall,
  whenText,
  zoneText,
} from '../src/model/time'

const NOW = Date.UTC(2026, 11, 18, 17, 26, 48)

/** The offset of a timezone at an instant, as Node knows it. */
function offset(timezone: string, at: number): number {
  const text = new Intl.DateTimeFormat('en-US', { timeZone: timezone, timeZoneName: 'longOffset' })
    .formatToParts(at)
    .find((p) => p.type === 'timeZoneName')?.value
  const m = /GMT([+-])(\d\d):(\d\d)/.exec(text ?? '')
  return m ? (m[1] === '-' ? -1 : 1) * (Number(m[2]) * 3600 + Number(m[3]) * 60) : 0
}

/** What the worker sends: from each change on, the offset, over 35 days back and 400 ahead. */
function clock(timezone: string): Clock {
  // Clocks change on a quarter of an hour.
  const quarter = 15 * MINUTE
  let from = Math.floor(NOW / quarter) * quarter - 35 * DAY
  const offsets = [{ from, seconds: offset(timezone, from) }]
  for (; from < NOW + 400 * DAY; from += DAY) {
    if (offset(timezone, from + DAY) === offsets[offsets.length - 1].seconds) continue
    let at = from
    while (offset(timezone, at) === offsets[offsets.length - 1].seconds) at += quarter
    offsets.push({ from: at, seconds: offset(timezone, at) })
  }
  return { timezone, now: NOW, offsets }
}

const ZONES = ['America/Sao_Paulo', 'America/New_York', 'Europe/Lisbon', 'Australia/Lord_Howe', 'Asia/Kolkata', 'UTC']

describe('a clock from the worker’s offsets', () => {
  for (const zone of ZONES) {
    it(`reads ${zone} as Node does, and back`, () => {
      const c = clock(zone)
      const node = new Intl.DateTimeFormat('en-GB', {
        timeZone: zone,
        dateStyle: 'short',
        timeStyle: 'medium',
        hour12: false,
      })
      // A step that shares no factor with a day, so every hour and minute is met.
      for (let t = NOW - 34 * DAY; t < NOW + 399 * DAY; t += 7 * HOUR + 13 * MINUTE) {
        const p = parts(c, t)
        const two = (n: number) => String(n).padStart(2, '0')
        expect(
          `${two(p.day)}/${two(p.month)}/${p.year}, ${two(p.hour)}:${two(p.minute)}:${two(p.second)}`,
          new Date(t).toISOString(),
        ).toBe(node.format(t))
        const back = instant(c, wall(c, t))
        // An hour that comes twice is the first of the two.
        if (back !== t) {
          expect(back).toBeLessThan(t)
          expect(wall(c, back)).toBe(wall(c, t))
        }
      }
    })
  }

  it('New York’s days of 23 and 25 hours, and the time that does not exist', () => {
    const c = clock('America/New_York')
    const spring = instant(c, Date.UTC(2027, 2, 14, 12))
    expect(midnight(c, spring, 1) - midnight(c, spring)).toBe(23 * HOUR)
    const autumn = instant(c, Date.UTC(2027, 10, 7, 12))
    expect(midnight(c, autumn, 1) - midnight(c, autumn)).toBe(25 * HOUR)
    // 02:30 is jumped over: an hour later on the clock.
    expect(clockTime(c, instant(c, Date.UTC(2027, 2, 14, 2, 30)))).toBe('03:30')
    // 01:30 comes twice: the first, before the clock goes back.
    const twice = instant(c, Date.UTC(2027, 10, 7, 1, 30))
    expect(clockTime(c, twice)).toBe('01:30')
    expect(clockTime(c, twice + HOUR)).toBe('01:30')
  })

  it('Lord Howe moves by half an hour', () => {
    const c = clock('Australia/Lord_Howe')
    const day = instant(c, Date.UTC(2027, 3, 4, 12))
    expect(midnight(c, day, 1) - midnight(c, day)).toBe(24.5 * HOUR)
  })
})

describe('words for time', () => {
  const c = clock('America/Sao_Paulo')
  const at = (day: number, h: number, m = 0) => Date.UTC(2026, 11, 18 + day, h + 3, m)

  it('days as a person says them', () => {
    expect(whenText(c, at(0, 16), NOW)).toBe('Today at 16:00')
    expect(whenText(c, at(1, 3), NOW)).toBe('Tomorrow at 03:00')
    expect(whenText(c, at(-1, 23, 45), NOW)).toBe('Yesterday at 23:45')
    expect(whenText(c, at(3, 8), NOW)).toBe('Mon 08:00')
    expect(whenText(c, at(7, 8), NOW)).toBe('25 Dec at 08:00')
    expect(whenText(c, at(14, 8), NOW)).toBe('1 Jan 2027 at 08:00')
    expect(dateText(c, at(0, 1), NOW)).toBe('18 Dec')
    // 23:59 and 00:01 are a day apart, two minutes from each other.
    expect(daysAway(c, at(1, 0, 1), at(0, 23, 59))).toBe(1)
    expect(fields(Date.UTC(2026, 11, 20)).weekday).toBe(6)
  })

  it('lengths, counts and lists', () => {
    expect([20, 240, 1200, 41_000, 72_000, 18 * 60_000, 93 * 60_000].map(tookText)).toEqual([
      'under 0.1 s',
      '0.2 s',
      '1.2 s',
      '41 s',
      '1 min 12 s',
      '18 min',
      '1 h 33 min',
    ])
    expect([1000, 90_000, 15 * MINUTE, HOUR, 2 * DAY].map(spanText)).toEqual([
      '1 second',
      '90 seconds',
      '15 minutes',
      '1 hour',
      '2 days',
    ])
    expect([spanText(1500), spanText(0)]).toEqual([null, null])
    expect([count(1, 'run'), count(18204, 'time')]).toEqual(['1 run', '18,204 times'])
    expect([listText([]), listText(['a']), listText(['a', 'b']), listText(['a', 'b', 'c'])]).toEqual([
      '',
      'a',
      'a and b',
      'a, b and c',
    ])
    expect(['America/Sao_Paulo', 'America/New_York', 'UTC', 'Etc/GMT+3'].map(zoneText)).toEqual([
      'São Paulo',
      'New York',
      'UTC',
      'Etc/GMT+3',
    ])
  })
})
