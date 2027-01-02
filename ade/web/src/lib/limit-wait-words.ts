import {
  daysBetween,
  resetCompact,
  type TimeStyle,
} from '@/lib/claude-accounts-words'
import type { LimitWait } from '@/lib/limit-waits'

const REACHED = 'Usage limit reached'

const NO_ANSWER = 'No answer came through'

/** "at 23:00", "tomorrow 09:00", "Sat 09:00", "Nov 22". */
function until(at: number, style: TimeStyle): string {
  const when = resetCompact(at, style)
  return daysBetween(at, style) <= 0 ? `at ${when}` : when
}

function waitLine(
  untilMs: number,
  style: TimeStyle,
  verb = 'Carries on',
): string {
  // Its time has come and something still holds it.
  if (untilMs <= style.now) return `${REACHED}. Carries on as soon as it can`
  return `${REACHED}. ${verb} ${until(untilMs, style)}`
}

function triesAgainLine(why: string, at: number, style: TimeStyle): string {
  const when = at <= style.now ? 'as soon as it can' : until(at, style)
  return `${why}. Tries again ${when}`
}

/**
 * A waiting chat's row in a list: the short words beside its name, and the
 * whole sentence for whoever hears it.
 */
export function limitWaitRowWords(
  untilMs: number,
  style: TimeStyle,
  reason: LimitWait['reason'] = 'limit',
): { short: string; long: string } {
  const short =
    untilMs <= style.now
      ? 'Waits to carry on'
      : `Waits until ${resetCompact(untilMs, style)}`
  const long =
    reason === 'limit'
      ? waitLine(untilMs, style)
      : triesAgainLine(NO_ANSWER, untilMs, style)
  return { short, long }
}
