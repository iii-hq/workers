import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  KNOWN_FOR_MS,
  knownChecks,
  noteChecks,
  readSharedChecks,
  resetKnownChecksForTests,
  sharedSource,
  subscribeKnownChecks,
} from './known-checks'
import type { CheckBucket, CheckCounts } from './pull-request-checks'

const pr = (number: number, repo = 'o/r') => ({ repo, number })
const counts = (running: number): CheckCounts => ({
  total: 22,
  passed: 22 - running,
  failed: 0,
  running,
})

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  resetKnownChecksForTests()
  vi.useRealTimers()
})

describe('known checks', () => {
  it('counts together only what was read lately, and says how many', () => {
    noteChecks(pr(1), counts(9))
    noteChecks(pr(2, 'O/R'), counts(1))
    expect(knownChecks([pr(1), pr(2), pr(3)])).toEqual({
      counts: { total: 44, passed: 34, failed: 0, running: 10 },
      known: 2,
      of: 3,
    })
    expect(knownChecks([pr(1), pr(1, 'O/r')])).toMatchObject({ of: 1 })
    expect(knownChecks([pr(3)])).toBeNull()
  })

  it('forgets a reading nobody renews, and tells who shows it', () => {
    const told = vi.fn()
    const stop = subscribeKnownChecks(told)
    noteChecks(pr(1), counts(9))
    vi.advanceTimersByTime(KNOWN_FOR_MS - 1)
    noteChecks(pr(1), counts(8))
    vi.advanceTimersByTime(KNOWN_FOR_MS - 1)
    expect(knownChecks([pr(1)])?.counts.running).toBe(8)
    told.mockClear()
    vi.advanceTimersByTime(1)
    expect(told).toHaveBeenCalledTimes(1)
    expect(knownChecks([pr(1)])).toBeNull()
    stop()
  })

  it('forgets one that has no checks any more', () => {
    noteChecks(pr(1), counts(9))
    noteChecks(pr(1), null)
    expect(knownChecks([pr(1)])).toBeNull()
  })
})

describe('readSharedChecks', () => {
  const running: CheckBucket[] = [{ bucket: 'pending' }, { bucket: 'pass' }]

  it('asks once for two who ask together, and both hear the answer', async () => {
    const read = vi.fn(async () => running)
    const answers = await Promise.all([
      readSharedChecks(pr(1), read),
      readSharedChecks(pr(1, 'O/R'), read),
    ])
    expect(read).toHaveBeenCalledTimes(1)
    expect(answers).toEqual([running, running])
    expect(knownChecks([pr(1)])?.counts).toMatchObject({ total: 2, running: 1 })
    vi.advanceTimersByTime(20_000)
    await readSharedChecks(pr(1), read)
    expect(read).toHaveBeenCalledTimes(2)
  })

  it('asks again at once when something changed or nobody answered', async () => {
    const read = vi.fn<() => Promise<CheckBucket[] | null>>()
    read.mockRejectedValueOnce(new Error('offline')).mockResolvedValue(running)
    expect(await readSharedChecks(pr(1), read)).toBeNull()
    expect(await readSharedChecks(pr(1), read)).toBe(running)
    await readSharedChecks(pr(1), read, { fresh: true })
    expect(read).toHaveBeenCalledTimes(3)
  })

  it('does not let a late answer cover a newer one', async () => {
    let late: (checks: CheckBucket[]) => void = () => {}
    const slow = readSharedChecks(
      pr(1),
      () => new Promise((resolve) => (late = resolve)),
    )
    await readSharedChecks(pr(1), async () => [{ bucket: 'pass' }], {
      fresh: true,
    })
    late(running)
    await slow
    expect(knownChecks([pr(1)])?.counts.running).toBe(0)
  })
})

it('a shared source asks for the checks alone, and once', async () => {
  const checks = vi.fn(async () => [{ bucket: 'pending' }])
  const source = { list: vi.fn(), view: vi.fn(), checks }
  await Promise.all([
    sharedSource(source).checks('o/r', 1),
    sharedSource(source).checks('O/R', 1),
  ])
  expect(checks).toHaveBeenCalledTimes(1)
  expect(knownChecks([pr(1)])?.counts.running).toBe(1)
  await sharedSource(source, { fresh: true }).checks('o/r', 1)
  expect(checks).toHaveBeenCalledTimes(2)
  expect(sharedSource(source).view).toBe(source.view)
})
