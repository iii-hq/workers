import { describe, expect, it } from 'vitest'
import {
  compactsBeforeSend,
  type IdleChat,
  offerCompactionAt,
  parseIdleCompaction,
} from './idle-compaction'

const chat: IdleChat = {
  setting: 'on_return',
  canCompact: true,
  idle: true,
  context: { tokens: 216_000, cacheExpiresAt: 5_000, answeredAt: 0 },
}

/* The whole rule: long, no longer cached, and an hour or more away. */
describe('when the button is there', () => {
  const NOW = 1_000_000_000
  const MINUTE = 60_000
  const HOUR = 60 * MINUTE
  const WEEK = 7 * 24 * HOUR
  const shown = (tokens: number, away: number, cacheFor: number) => {
    const answeredAt = NOW - away
    const at = offerCompactionAt({
      ...chat,
      context: { tokens, answeredAt, cacheExpiresAt: answeredAt + cacheFor },
    })
    return at !== null && NOW >= at
  }
  it.each<[string, number, number, number, boolean]>([
    ['long, just used', 216_000, 0, HOUR, false],
    [
      'long, five minutes away, cache gone',
      216_000,
      5 * MINUTE,
      5 * MINUTE,
      false,
    ],
    [
      'long, 59 minutes away, cache long gone',
      216_000,
      59 * MINUTE,
      5 * MINUTE,
      false,
    ],
    ['long, an hour away, cache long gone', 216_000, HOUR, 5 * MINUTE, true],
    ['long, an hour away, cache just gone', 216_000, HOUR, HOUR, true],
    ['long, two hours away, still cached', 216_000, 2 * HOUR, 24 * HOUR, false],
    ['long, left for a week', 216_000, WEEK, HOUR, true],
    ['short, just used', 40_000, 0, HOUR, false],
    ['short, left for a week', 40_000, WEEK, HOUR, false],
  ])('%s', (_, tokens, away, cacheFor, expected) => {
    expect(shown(tokens, away, cacheFor)).toBe(expected)
  })
})

describe('offerCompactionAt', () => {
  it("is the later of the cache's end and an hour, from 200k tokens on", () => {
    expect(offerCompactionAt(chat)).toBe(3_600_000)
    // Written before the cache ends, the summary still waits for the hour.
    const setting = parseIdleCompaction({
      compaction: { idle: 'before_cache_expires' },
    })
    expect(offerCompactionAt({ ...chat, setting })).toBe(3_600_000)
    const of = (tokens: number) =>
      offerCompactionAt({
        ...chat,
        context: { tokens, cacheExpiresAt: 7_200_000, answeredAt: 0 },
      })
    expect(of(200_000)).toBe(7_200_000)
    expect(of(199_999)).toBeNull()
  })

  it.each<[string, Partial<IdleChat>]>([
    [
      'nobody knows how long the provider caches',
      { context: { tokens: 216_000, answeredAt: 0 } },
    ],
    ['nothing was measured yet', { context: undefined }],
    ['the setting is never', { setting: 'never' }],
    ['the harness has no such setting', { setting: null }],
    ["the chat's agent can't compact", { canCompact: false }],
    ['a turn runs or a waiting message is edited', { idle: false }],
  ])('offers nothing when %s', (_, change) => {
    expect(offerCompactionAt({ ...chat, ...change })).toBeNull()
  })
})

it('compacts first unless the person keeps the chat or typed /compact', () => {
  expect(compactsBeforeSend('hello', true, false)).toBe(true)
  expect(compactsBeforeSend('/compactfoo', true, false)).toBe(true)
  expect(compactsBeforeSend('hello', true, true)).toBe(false)
  expect(compactsBeforeSend('hello', false, false)).toBe(false)
  expect(compactsBeforeSend('/compact', true, false)).toBe(false)
  expect(compactsBeforeSend(' /compact keep the notes', true, false)).toBe(
    false,
  )
})

it('reads the setting, and null from a harness without it', () => {
  expect(parseIdleCompaction({ compaction: { idle: 'never' } })).toBe('never')
  expect(parseIdleCompaction({ compaction: { idle: 'on_return' } })).toBe(
    'on_return',
  )
  expect(parseIdleCompaction({ compaction: { idle: 'later' } })).toBeNull()
  expect(parseIdleCompaction({})).toBeNull()
  expect(parseIdleCompaction(null)).toBeNull()
})
