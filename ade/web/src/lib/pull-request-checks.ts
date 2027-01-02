/**
 * How many of a pull request's checks run, passed and failed, and how that
 * is said. `total` is their sum: a skipped or neutral check never ran, so
 * counting it would make "3 of 46 running" out of 3 of 24.
 */
export interface CheckCounts {
  total: number
  passed: number
  failed: number
  running: number
}

/** One check as `gh pr checks --json bucket` gives it. */
export interface CheckBucket {
  bucket?: string
}

export function countChecks(checks: readonly CheckBucket[]): CheckCounts {
  const counts = { total: 0, passed: 0, failed: 0, running: 0 }
  for (const { bucket } of checks) {
    if (bucket === 'pass') counts.passed += 1
    else if (bucket === 'fail' || bucket === 'cancel') counts.failed += 1
    else if (bucket === 'pending') counts.running += 1
    else continue
    counts.total += 1
  }
  return counts
}

/** Counts another worker sent; undefined unless they add up. */
export function readCheckCounts(value: unknown): CheckCounts | undefined {
  if (!value || typeof value !== 'object') return undefined
  const { total, passed, failed, running } = value as CheckCounts
  const whole = [total, passed, failed, running].every(
    (n) => Number.isSafeInteger(n) && n >= 0,
  )
  return whole && total === passed + failed + running
    ? { total, passed, failed, running }
    : undefined
}

export type ChecksState = 'pass' | 'fail' | 'pending'

/** One word for the checks, the worst first. */
export function checksState(counts: CheckCounts): ChecksState {
  if (counts.failed > 0) return 'fail'
  return counts.running > 0 ? 'pending' : 'pass'
}

/** `9 of 22 running`, `2 failing · 9 running`, `2 failing`, `22 passed`. */
export function checksLabel(counts: CheckCounts): string {
  const { total, passed, failed, running } = counts
  if (failed > 0) {
    return running > 0
      ? `${failed} failing · ${running} running`
      : `${failed} failing`
  }
  if (running > 0) return `${running} of ${total} running`
  return passed > 0 ? `${passed} passed` : 'checks skipped'
}
