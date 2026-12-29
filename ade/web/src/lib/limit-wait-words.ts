/**
 * What a chat at a usage limit says and offers, pure: the harness's record
 * and the clock in, words out. The sentence changes with the clock at the
 * times {@link nextWordsChange} names, never in between.
 */
import {
  clock,
  daysBetween,
  monthDay,
  resetCompact,
  type TimeStyle,
  weekday,
} from '@/lib/claude-accounts-words'
import type { LimitWait } from '@/lib/limit-waits'

/** The switch in Settings › Chat. */
export const CARRY_ON_TITLE = 'Carry on after a usage limit'
export const CARRY_ON_DESCRIPTION =
  'A chat that hit its limit goes on by itself once the limit is back, also while you are away.'

/** Under the failure in the transcript, while its chat waits. */
export const CARRIES_ON_LATER =
  'The chat carries on by itself once the limit is back.'

export const DONT_WAIT = "Don't wait"
export const TRY_NOW = 'Try now'

/** Maybe nobody asked the provider: the router or an agent can be away too. */
const NO_ANSWER = 'No answer came through'
const REACHED = 'Usage limit reached'
const IS_BACK = 'The limit is back'

export type LimitWaitAction = 'dont-wait' | 'carry-on' | 'try-now'

export interface LimitWaitWords {
  line: string
  /** The buttons, in order. */
  actions: { action: LimitWaitAction; label: string }[]
  /** It carries on by itself: no failure, and nothing for the person to do. */
  waits: boolean
}

/** "at 23:00", "tomorrow 09:00", "Sat 09:00", "Nov 22". */
function until(at: number, style: TimeStyle): string {
  const when = resetCompact(at, style)
  return daysBetween(at, style) <= 0 ? `at ${when}` : when
}

/** A time that has passed: "23:22", "Sat 09:00", "Nov 22 09:00". */
function past(at: number, style: TimeStyle): string {
  const days = daysBetween(at, style)
  if (days >= 0) return clock(at, style)
  const day = days > -7 ? weekday(at, style) : monthDay(at, style)
  return `${day} ${clock(at, style)}`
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

/** Null for a chat that no longer waits: its failure says what is wrong. */
function providerWaitWords(
  { reason, state, dueAtMs }: LimitWait,
  style: TimeStyle,
): LimitWaitWords | null {
  if (state !== 'waiting') return null
  const signedOut = reason === 'signed_out'
  return {
    line: triesAgainLine(
      signedOut ? 'A new sign-in is needed' : NO_ANSWER,
      dueAtMs ?? 0,
      style,
    ),
    actions: [
      { action: 'dont-wait', label: DONT_WAIT },
      { action: 'try-now', label: TRY_NOW },
    ],
    // A sign-in is the person's to do.
    waits: !signedOut,
  }
}

/** Null while an answer runs that tries it again: nothing waits then. */
export function limitWaitWords(
  wait: LimitWait,
  style: TimeStyle,
): LimitWaitWords | null {
  if (wait.trying) return null
  if (wait.reason !== 'limit') return providerWaitWords(wait, style)
  const { resetsAtMs, dueAtMs, lastTriedAtMs, canCarryOn } = wait
  const tryNow = { action: 'try-now', label: TRY_NOW } as const

  if (wait.state === 'waiting') {
    const verb = wait.ownTry ? 'Tries again' : 'Carries on'
    const line = waitLine(dueAtMs ?? 0, style, verb)
    const dontWait = { action: 'dont-wait', label: DONT_WAIT } as const
    return { line, actions: [dontWait, tryNow], waits: true }
  }

  const ahead = resetsAtMs !== null && resetsAtMs > style.now
  let line = REACHED
  if (ahead) line = `${REACHED}. Back ${until(resetsAtMs, style)}`
  else if (resetsAtMs !== null)
    line =
      wait.state === 'late'
        ? `${IS_BACK} since ${past(resetsAtMs, style)}`
        : IS_BACK
  else if (wait.state === 'gave_up')
    line =
      lastTriedAtMs === null
        ? 'The limit still holds'
        : `The limit still holds. Last tried at ${past(lastTriedAtMs, style)}`
  // A button that couldn't keep its promise is worse than none.
  if (!canCarryOn) return { line, actions: [], waits: false }
  return {
    line,
    actions: ahead
      ? [
          {
            action: 'carry-on',
            label: `Carry on ${until(resetsAtMs, style)}`,
          },
          tryNow,
        ]
      : [tryNow],
    waits: false,
  }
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

const QUARTER_HOUR = 15 * 60_000

/**
 * When the words have to be looked at again: when one of the record's times
 * comes, or at the next quarter of an hour, where midnight lies in every
 * time zone and "tomorrow" becomes "at".
 */
export function nextWordsChange(wait: LimitWait, now: number): number {
  const quarter = (Math.floor(now / QUARTER_HOUR) + 1) * QUARTER_HOUR
  const times = [wait.dueAtMs, wait.resetsAtMs].filter(
    (at): at is number => at !== null && at > now,
  )
  return Math.min(quarter, ...times)
}
