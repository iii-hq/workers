/**
 * The host's clock, as this browser can tell it. A phone or a laptop is often
 * some seconds or minutes off, and "running for 3 s" counted from the host's
 * start time to the device's own now is wrong by just that.
 *
 * Most session events and some answers carry the host's time of the moment
 * they were made. They arrive late (a slow line, a replay), never early, so
 * of those of the last minutes the largest difference is nearest to the truth.
 */

/** So long a sample counts: past a burst of late ones, and no longer than a clock that was set needs. */
const COUNTS_FOR_MS = 5 * 60_000
/** Less than this may be the way here, and not the clock. */
const SLACK_MS = 500
/** Further off than this it is no clock, but a time that means something else. */
const MOST_MS = 24 * 60 * 60_000

/** Oldest first, each larger than every later one: a smaller older one can't count any more. */
let samples: { at: number; ahead: number }[] = []

/** `hostMs`: the host's time in something that was made just now. */
export function noteHostTime(hostMs: unknown, now = Date.now()): void {
  if (typeof hostMs !== 'number' || !(Math.abs(hostMs - now) < MOST_MS)) return
  const ahead = hostMs - now
  samples = samples.filter(
    (sample) =>
      sample.ahead > ahead && Math.abs(now - sample.at) < COUNTS_FOR_MS,
  )
  samples.push({ at: now, ahead })
}

/** Now, to be compared with a time the host wrote down. */
export function hostNow(now = Date.now()): number {
  const ahead = samples[0]?.ahead ?? 0
  return Math.abs(ahead) < SLACK_MS ? now : now + ahead
}

export function forgetHostTimeForTests(): void {
  samples = []
}
