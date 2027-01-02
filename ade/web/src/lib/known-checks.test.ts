import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  itemChecks,
  KNOWN_FOR_MS,
  knownChecks,
  noteChecks,
  readSharedChecks,
  resetKnownChecksForTests,
  sharedSource,
  subscribeKnownChecks,
} from './known-checks'
import type { LinkedItem, LinkedItemCategory } from './linked-items'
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

describe('the checks of linked items', () => {
  const item = (
    host: string,
    checks?: CheckCounts,
    category: LinkedItemCategory = 'open',
  ): LinkedItem => ({
    id: `pull_request:${host}/o/r#1`,
    kind: 'pull_request',
    provider: host.split('.')[0],
    host,
    scope: 'o/r',
    key: '1',
    label: '#1',
    url: `https://${host}/o/r/pull/1`,
    state: { category },
    checks,
  })

  const github = item('github.com', counts(9))

  it('are what this page read, else what the service of each said last', () => {
    const items = [github, item('gitlab.com', counts(0))]
    expect(itemChecks(items)).toEqual({
      counts: { total: 44, passed: 35, failed: 0, running: 9 },
      known: 2,
      of: 2,
      runningNow: 0,
      last: 'all',
    })
    noteChecks(pr(1), counts(3))
    expect(itemChecks(items)).toMatchObject({
      counts: { running: 3 },
      runningNow: 3,
      last: 'some',
    })
    expect(itemChecks([github])?.last).toBeUndefined()
  })

  it('never go back to an older reading', () => {
    noteChecks(pr(1), counts(0))
    vi.advanceTimersByTime(KNOWN_FOR_MS)
    // Not what the item was read with before that: nine running.
    expect(itemChecks([github])).toMatchObject({
      counts: { running: 0 },
      last: 'all',
    })
    const later = { ...github, readAtMs: Date.now() + 1 }
    expect(itemChecks([later])?.counts.running).toBe(9)
  })

  it('take other numbers that come later for the newer ones', () => {
    itemChecks([github])
    vi.advanceTimersByTime(1)
    noteChecks(pr(1), { total: 22, passed: 20, failed: 2, running: 0 })
    vi.advanceTimersByTime(KNOWN_FOR_MS)
    expect(itemChecks([github])?.counts.failed).toBe(2)
    // The harness read it again after a turn, and doesn't say when.
    const fixed = { ...github, checks: counts(0) }
    expect(itemChecks([fixed])).toMatchObject({
      counts: { failed: 0, passed: 22 },
      last: 'all',
    })
    vi.advanceTimersByTime(1)
    noteChecks(pr(1), counts(4))
    expect(itemChecks([fixed])?.counts.running).toBe(4)
    vi.advanceTimersByTime(KNOWN_FOR_MS)
    expect(itemChecks([fixed])?.counts.running).toBe(4)
  })

  it('are green again when they pass a second time', () => {
    const passed = { ...github, checks: counts(0) }
    const failed = { total: 22, passed: 20, failed: 2, running: 0 }
    itemChecks([passed])
    vi.advanceTimersByTime(1)
    noteChecks(pr(1), failed)
    vi.advanceTimersByTime(KNOWN_FOR_MS)
    expect(itemChecks([{ ...github, checks: failed }])?.counts.failed).toBe(2)
    vi.advanceTimersByTime(1)
    expect(itemChecks([passed])?.counts).toEqual(counts(0))
  })

  it('are not taken from another chat with the same pull request', () => {
    itemChecks([{ ...github, linkedAtMs: 1 }])
    noteChecks(pr(1), counts(0))
    vi.advanceTimersByTime(KNOWN_FOR_MS)
    // Drawn only now, with numbers of last week.
    const other = { ...github, linkedAtMs: 2, checks: counts(5) }
    expect(itemChecks([other])?.counts.running).toBe(0)
  })

  it('are none once this page read that there are none', () => {
    const heard = vi.fn()
    const off = subscribeKnownChecks(heard)
    noteChecks(pr(1), null)
    noteChecks(pr(1), null)
    off()
    expect(heard).toHaveBeenCalled()
    expect(itemChecks([github])).toBeNull()
  })

  it('say nothing of finished items, and count one linked twice once', () => {
    expect(itemChecks([item('gitlab.com', counts(9), 'merged')])).toBeNull()
    expect(itemChecks([item('gitlab.com')])).toBeNull()
    expect(itemChecks([github, github, item('gitlab.com')])).toMatchObject({
      counts: { total: 22 },
      known: 1,
      of: 2,
    })
  })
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
