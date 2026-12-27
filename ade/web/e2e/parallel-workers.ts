import { availableParallelism } from 'node:os'

/**
 * How many tests run at once, from the cores a test keeps busy: a larger CI
 * machine runs more of them with no change here. `PLAYWRIGHT_WORKERS`
 * overrides it (1 to debug).
 */
export function parallelWorkers(coresPerTest: number): number {
  const requested = Number(process.env.PLAYWRIGHT_WORKERS)
  if (Number.isInteger(requested) && requested > 0) return requested
  return Math.max(1, Math.floor(availableParallelism() / coresPerTest))
}
