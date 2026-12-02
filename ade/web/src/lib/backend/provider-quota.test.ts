import { describe, expect, it } from 'vitest'
import {
  moreUsed,
  providerQuota,
  quotaLabel,
  quotaLine,
  quotaStatusProviders,
} from './provider-quota'

// Thu 2026-12-03 12:00 UTC; the week resets Wed 2026-12-09 09:40.
const NOW = Date.UTC(2026, 11, 3, 12)
const WEEK_RESET = Date.UTC(2026, 11, 9, 9, 40)
const UTC = { now: NOW, timeZone: 'UTC', hour24: true }

/** provider-antigravity's status, quota part (README "Quota"). */
function status(groups: unknown, error: string | null = null) {
  return {
    host: 'box',
    signed_in: true,
    quota: { read_at_ms: NOW, bin: 'agy', error, groups },
  }
}

const GEMINI = {
  name: 'Gemini Models',
  buckets: [
    {
      id: 'gemini-5h',
      window: 'five_hour',
      remaining_fraction: 1,
      resets_at_ms: null,
    },
    {
      id: 'gemini-weekly',
      window: 'week',
      remaining_fraction: 0.99,
      resets_at_ms: WEEK_RESET,
    },
  ],
}

describe('quotaStatusProviders', () => {
  it('picks provider::<id>::status, once each, never Claude Code', () => {
    const catalog = {
      functions: [
        { function_id: 'provider::antigravity::status' },
        { function_id: 'provider::antigravity::stream' },
        { function_id: 'provider::claude-code::status' },
        { function_id: 'provider::github-copilot::status' },
        { function_id: 'provider::a::b::status' },
        { function_id: 'tmux::accounts::list' },
        { function_id: 'provider::antigravity::status' },
        { function_id: 7 },
        null,
      ],
    }
    expect(quotaStatusProviders(catalog)).toEqual([
      'antigravity',
      'github-copilot',
    ])
  })

  it('reads nothing from a malformed answer', () => {
    expect(quotaStatusProviders(null)).toEqual([])
    expect(quotaStatusProviders({})).toEqual([])
    expect(quotaStatusProviders({ functions: 'no' })).toEqual([])
  })
})

describe('providerQuota', () => {
  it('turns what is left into used percent', () => {
    expect(providerQuota('antigravity', status([GEMINI]), NOW)).toEqual({
      id: 'antigravity',
      groups: [
        {
          name: 'Gemini Models',
          fiveHour: { usedPercent: 0, resetsAtMs: null, resetSinceRead: false },
          week: {
            usedPercent: expect.closeTo(1, 6),
            resetsAtMs: WEEK_RESET,
            resetSinceRead: false,
          },
        },
      ],
    })
  })

  it('reads a window whose reset has passed as reset, 0 % used', () => {
    const spent = {
      name: 'Claude and GPT models',
      buckets: [
        {
          window: 'five_hour',
          remaining_fraction: 0,
          resets_at_ms: NOW - 180_000,
        },
        { window: 'week', remaining_fraction: 0.5, resets_at_ms: WEEK_RESET },
      ],
    }
    const q = providerQuota('antigravity', status([spent]), NOW)
    expect(q?.groups[0]?.fiveHour).toEqual({
      usedPercent: 0,
      resetsAtMs: null,
      resetSinceRead: true,
    })
    expect(q?.groups[0]?.week?.usedPercent).toBe(50)
  })

  it('drops a group with no five-hour or week window', () => {
    const odd = {
      name: 'Other',
      buckets: [{ id: 'x', window: 'day', remaining_fraction: 0.5 }],
    }
    const nameless = { buckets: GEMINI.buckets }
    const q = providerQuota('antigravity', status([odd, nameless, GEMINI]), NOW)
    expect(q?.groups.map((g) => g.name)).toEqual(['Gemini Models'])
    expect(providerQuota('antigravity', status([odd]))).toBeNull()
  })

  it('is nothing for an error-only reading, no reading or no quota', () => {
    expect(providerQuota('antigravity', status([], 'no network'))).toBeNull()
    expect(providerQuota('antigravity', { quota: null })).toBeNull()
    expect(providerQuota('antigravity', { host: 'box' })).toBeNull()
    expect(providerQuota('antigravity', null)).toBeNull()
  })
})

describe('moreUsed', () => {
  const limit = (usedPercent: number) => ({
    usedPercent,
    resetsAtMs: null,
    resetSinceRead: false,
  })
  it('shows the fuller window, or the only one', () => {
    const five = limit(40)
    const week = limit(70)
    expect(moreUsed({ name: 'g', fiveHour: five, week })).toBe(week)
    expect(
      moreUsed({ name: 'g', fiveHour: limit(90), week })?.usedPercent,
    ).toBe(90)
    expect(moreUsed({ name: 'g', fiveHour: null, week })).toBe(week)
    expect(moreUsed({ name: 'g', fiveHour: five, week: null })).toBe(five)
  })
})

describe('words', () => {
  const quota = providerQuota('antigravity', status([GEMINI]), NOW)
  it('a ring names its group and both windows', () => {
    expect(quota && quotaLine(quota.groups[0], UTC)).toBe(
      'Gemini Models: 5 hours 100% left · this week 99% left, resets Wed 09:40',
    )
  })
  it('the row says every group and where it opens', () => {
    expect(quota && quotaLabel('Antigravity (CLI)', quota, UTC)).toBe(
      'Antigravity (CLI) usage: Gemini Models: 5 hours 100% left · ' +
        'this week 99% left, resets Wed 09:40. Opens Antigravity (CLI) settings.',
    )
  })
})
