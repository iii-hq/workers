import { describe, expect, it } from 'vitest'
import type { AccountUsage, UsageWindow } from '@/lib/backend/account-usage'
import {
  contextTone,
  leftOf,
  limitTone,
  orderedWindows,
  readText,
  windowName,
} from './usage-words'

const MIN = 60_000
const now = 1_000 * MIN
const window = (extra: Partial<UsageWindow> = {}): UsageWindow => ({
  kind: 'week',
  used_percent: 37,
  resets_at_ms: now + MIN,
  ...extra,
})
const usage = (extra: Partial<AccountUsage> = {}): AccountUsage => ({
  as_of_ms: now,
  windows: [],
  ...extra,
})

describe('what is left of a limit', () => {
  it('says what is left, never less than nothing', () => {
    expect(leftOf(window(), now)).toBe(63)
    expect(leftOf(window({ used_percent: 104 }), now)).toBe(0)
  })

  it('has no number once the window began again', () => {
    expect(leftOf(window({ reset_since_read: true }), now)).toBeNull()
    expect(leftOf(window({ resets_at_ms: now }), now)).toBeNull()
    expect(leftOf(window({ resets_at_ms: null }), now)).toBe(63)
  })

  it('turns amber at 20 % and red at 10 % left', () => {
    expect([21, 20, 11, 10, 0, null].map(limitTone)).toEqual([
      'normal',
      'warn',
      'warn',
      'danger',
      'danger',
      'normal',
    ])
  })

  it('puts the week for all models first', () => {
    const windows = [
      window({ kind: 'five_hour' }),
      window({ model: 'Opus' }),
      window(),
    ]
    expect(orderedWindows(usage({ windows })).map(windowName)).toEqual([
      'This week',
      'Five hours',
      'This week, Opus',
    ])
  })

  it('says how old a reading is, when it is old or the last one failed', () => {
    const error = { code: 'network', message: 'no answer' }
    expect(readText(usage({ as_of_ms: now - 10 * MIN }), now)).toBeNull()
    expect(readText(usage({ as_of_ms: now - 40 * MIN }), now)).toBe(
      'read 40 min ago',
    )
    expect(readText(usage({ as_of_ms: now - 180 * MIN }), now)).toBe(
      'read 3 h ago',
    )
    expect(readText(usage({ as_of_ms: now - 4 * MIN, error }), now)).toBe(
      'read 4 min ago',
    )
  })
})

it('turns the context amber at 80 % and red at 90 % used', () => {
  expect([79, 80, 89, 90].map(contextTone)).toEqual([
    'normal',
    'warn',
    'warn',
    'danger',
  ])
})
