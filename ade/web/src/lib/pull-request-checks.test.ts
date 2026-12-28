import { describe, expect, it } from 'vitest'
import { checksLabel, checksShort, countChecks } from './pull-request-checks'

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

  it.each([
    [{ pending: 9, pass: 13 }, '9/22'],
    [{ pending: 9, pass: 11, fail: 2 }, '2/22'],
    [{ pass: 22, skipping: 3 }, null],
    [{ skipping: 3 }, null],
  ])('says %j in short as %s', (buckets, short) => {
    expect(checksShort(countChecks(checks(buckets)))).toBe(short)
  })

  it('adds up to what ran', () => {
    expect(
      countChecks([
        ...checks({ pending: 1, pass: 2, fail: 3, cancel: 4, skipping: 5 }),
        {},
      ]),
    ).toEqual({ total: 10, passed: 2, failed: 7, running: 1 })
  })
})
