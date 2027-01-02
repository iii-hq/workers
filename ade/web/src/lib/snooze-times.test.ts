/**
 * From T3 Code (packages/client-runtime/src/state/threadSnoozed.test.ts and
 * customSnooze.test.ts at 72387102edd), adapted.
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 */
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  pickSnoozePreset,
  resolveCustomSnooze,
  resolveSnoozePreset,
  resolveSnoozePresets,
  type SnoozePresetSetting,
  snoozeWakeLabel,
} from './snooze-times'

const at = (
  year: number,
  month: number,
  day: number,
  hour: number,
  minute = 0,
) => new Date(year, month - 1, day, hour, minute)
const formatTime = (date: Date) =>
  `${date.getHours()}:${String(date.getMinutes()).padStart(2, '0')}`
const menu = (now: Date, presets?: readonly SnoozePresetSetting[]) =>
  resolveSnoozePresets(now, {
    formatTime,
    locale: 'en-US',
    ...(presets ? { presets } : {}),
  }).map((preset) => `${preset.label} ${preset.whenLabel}`.trim())

afterEach(() => vi.unstubAllEnvs())

describe('the choices of the menu', () => {
  it('are the usual ones, the soonest first, each with when that is', () => {
    // A Wednesday.
    expect(menu(at(2026, 4, 8, 10))).toEqual([
      'In 1 hour 11:00',
      'In 3 hours 13:00',
      'This evening 18:00',
      'Tomorrow 9:00',
      'Next week Mon 9:00',
      'Indefinitely',
    ])
  })

  it('leave this evening out once it has begun', () => {
    expect(menu(at(2026, 4, 8, 19))).not.toContain('This evening 18:00')
  })

  it('mean the Monday after on a Monday', () => {
    const monday = resolveSnoozePresets(at(2026, 4, 13, 18, 30)).find(
      (preset) => preset.id === 'at:monday:09:00',
    )
    expect(monday?.until).toBe(at(2026, 4, 20, 9).getTime())
  })

  it('have one line for tomorrow on a Sunday, not two', () => {
    const lines = menu(at(2026, 4, 12, 10))
    expect(lines.filter((line) => line.startsWith('Tomorrow'))).toHaveLength(1)
    expect(lines.some((line) => line.startsWith('Next week'))).toBe(false)
  })

  it('name the day when the label does not', () => {
    expect(
      menu(at(2026, 4, 8, 20), [
        { kind: 'at', day: 'monday', time: '18:00' },
        { kind: 'at', day: 'tomorrow', time: '21:00' },
        { kind: 'after', minutes: 360 },
        { kind: 'after', minutes: 180 },
      ]),
    ).toEqual([
      'In 3 hours 23:00',
      'In 6 hours Thu 2:00',
      'Tomorrow 21:00',
      'Next week Mon 18:00',
      'Indefinitely',
    ])
  })

  it('keep tomorrow the next day where the clocks jump that night', () => {
    vi.stubEnv('TZ', 'America/Nuuk')
    const tomorrow = resolveSnoozePresets(at(2026, 3, 27, 23, 30)).find(
      (preset) => preset.id === 'at:tomorrow:09:00',
    )
    expect(tomorrow?.until).toBe(at(2026, 3, 28, 9).getTime())
  })
})

describe('a choice as picked', () => {
  const opened = at(2026, 4, 8, 17, 55)
  const shown = resolveSnoozePresets(opened)

  it('counts a duration from the click, not from when the menu opened', () => {
    const later = at(2026, 4, 8, 18, 5)
    expect(pickSnoozePreset(shown, 'after:60', later)?.until).toBe(
      at(2026, 4, 8, 19, 5).getTime(),
    )
  })

  it('is refused once a set time has passed meanwhile', () => {
    const later = at(2026, 4, 8, 18, 5)
    expect(pickSnoozePreset(shown, 'at:today:18:00', later)).toBeUndefined()
    expect(pickSnoozePreset(shown, 'at:today:18:00', opened)?.until).toBe(
      at(2026, 4, 8, 18).getTime(),
    )
  })

  it('has no time when it is for good', () => {
    const picked = pickSnoozePreset(shown, 'indefinite', opened)
    expect(picked?.label).toBe('Indefinitely')
    expect(picked?.until).toBeUndefined()
  })
})

it('says how long is left, rounded up', () => {
  const now = at(2026, 4, 8, 10).getTime()
  const inMinutes = (minutes: number) =>
    snoozeWakeLabel(now + minutes * 60_000, now)
  expect([1, 45, 61, 180, 1441].map(inMinutes)).toEqual([
    '1m',
    '45m',
    '2h',
    '3h',
    '2d',
  ])
  expect(snoozeWakeLabel(now, now)).toBe('now')
  expect(snoozeWakeLabel(undefined, now)).toBe('∞')
})

describe('a time of one’s own', () => {
  const now = at(2026, 9, 14, 14, 30)

  it('refuses one that has passed', () => {
    expect(
      resolveCustomSnooze(
        { mode: 'date', date: '2026-09-14', time: '14:30' },
        now,
      ),
    ).toBeNull()
    expect(
      resolveCustomSnooze(
        { mode: 'date', date: '2026-02-30', time: '09:00' },
        at(2026, 1, 1, 0),
      ),
    ).toBeNull()
  })

  it.each(['1.5', '1,5'])('takes %s hours', (amount) => {
    expect(
      resolveCustomSnooze({ mode: 'duration', amount, unit: 'hours' }, now),
    ).toBe(now.getTime() + 90 * 60_000)
  })

  it.each(['0', '-1', 'soon', ''])('refuses the duration "%s"', (amount) => {
    expect(
      resolveCustomSnooze({ mode: 'duration', amount, unit: 'hours' }, now),
    ).toBeNull()
  })

  it('refuses an hour that daylight saving skips', () => {
    vi.stubEnv('TZ', 'America/Los_Angeles')
    expect(
      resolveCustomSnooze(
        { mode: 'date', date: '2027-03-14', time: '02:30' },
        new Date('2027-03-01T00:00:00Z'),
      ),
    ).toBeNull()
  })

  it('takes the second of a repeated hour once the first has passed', () => {
    vi.stubEnv('TZ', 'America/Toronto')
    const between = new Date('2027-11-07T01:15:00-05:00')
    const wake = Date.parse('2027-11-07T06:30:00.000Z')
    expect(
      resolveCustomSnooze(
        { mode: 'date', date: '2027-11-07', time: '01:30' },
        between,
      ),
    ).toBe(wake)
    expect(
      resolveSnoozePreset({ kind: 'at', day: 'today', time: '01:30' }, between)
        ?.until,
    ).toBe(wake)
  })

  it('counts a day as 24 hours', () => {
    vi.stubEnv('TZ', 'America/Los_Angeles')
    expect(
      resolveCustomSnooze(
        { mode: 'duration', amount: '1', unit: 'days' },
        at(2027, 3, 13, 12),
      ),
    ).toBe(at(2027, 3, 14, 13).getTime())
  })
})
