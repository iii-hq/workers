/** The largest of thousands first, in little time. */

/**
 * Those of the largest `of` first; the ones of the same stay as they were.
 * A sort that is told how to compare asks 60,000 times for 5,000 of them;
 * numbers alone are sorted without asking: each is how far its value is from
 * the largest, and its place.
 */
export function descending<T>(all: readonly T[], of: (one: T) => number): T[] {
  const n = all.length
  const values = all.map(of)
  let top = Number.NEGATIVE_INFINITY
  for (const value of values) if (value > top) top = value
  // Instants are 50 years apart at most, for them to be told apart.
  const far = Math.floor(Number.MAX_SAFE_INTEGER / Math.max(1, n)) - 1
  const keys = Float64Array.from(values, (value, i) => Math.min(top - value, far) * n + i).sort()
  return Array.from(keys, (key) => all[key % n])
}
