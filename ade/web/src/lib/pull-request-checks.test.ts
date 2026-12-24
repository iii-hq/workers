import { describe, expect, it } from 'vitest'
import {
  checksLabel,
  countChecks,
  readCheckCounts,
} from './pull-request-checks'

const checks = (buckets: Record<string, number>) =>
  Object.entries(buckets).flatMap(([bucket, n]) =>
    Array.from({ length: n }, () => ({ bucket })),
  )

describe('pull request checks', () => {
  it.each([
    [{ pending: 9, pass: 13 }, '9 of 22 running'],
    [{ pending: 9, pass: 13, skipping: 24 }, '9 of 22 running'],
    [{ pending: 9, pass: 11, fail: 2 }, '2 failing · 9 running'],
    [{ pass: 20, fail: 1, cancel: 1 }, '2 failing'],
    [{ pass: 22, skipping: 3 }, '22 passed'],
    [{ skipping: 3 }, 'checks skipped'],
  ])('says %j as "%s"', (buckets, label) => {
    expect(checksLabel(countChecks(checks(buckets)))).toBe(label)
  })

  it('adds up to what ran', () => {
    expect(
      countChecks([
        ...checks({ pending: 1, pass: 2, fail: 3, cancel: 4, skipping: 5 }),
        {},
      ]),
    ).toEqual({ total: 10, passed: 2, failed: 7, running: 1 })
  })

  it('takes counts from another worker only when they add up', () => {
    const counts = { total: 22, passed: 13, failed: 0, running: 9 }
    expect(readCheckCounts({ ...counts, more: 1 })).toEqual(counts)
    for (const bad of [
      undefined,
      null,
      9,
      {},
      { ...counts, total: 21 },
      { ...counts, running: '9' },
      { total: 0, passed: 1, failed: -1, running: 0 },
    ]) {
      expect(readCheckCounts(bad)).toBeUndefined()
    }
  })
})
