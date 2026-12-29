/**
 * A chat whose provider gave no answer, or wants a new sign-in, and that the
 * harness tries again by itself, because the message's send asked for it
 * (`options.carry_on`, a schedule's say). `harness::status` says so, not the
 * list of usage limits.
 */

import type { TimeStyle } from '@/lib/claude-accounts-words'
import {
  DONT_WAIT,
  type LimitWaitWords,
  TRY_NOW,
  until,
} from '@/lib/limit-wait-words'

export interface ProviderWait {
  sessionId: string
  /** Somebody has to sign in; else the provider is away for a while. */
  signedOut: boolean
  /** When the harness tries next. Past: something holds it. */
  untilMs: number
}

/** `waiting_for_provider` of `harness::status`; null for anything else. */
export function parseProviderWait(
  sessionId: string,
  raw: unknown,
): ProviderWait | null {
  if (!raw || typeof raw !== 'object') return null
  const { reason, until_ms: untilMs } = raw as Record<string, unknown>
  if (typeof untilMs !== 'number' || !Number.isFinite(untilMs)) return null
  return { sessionId, signedOut: reason === 'signed_out', untilMs }
}

export function providerWaitWords(
  wait: ProviderWait,
  style: TimeStyle,
): LimitWaitWords {
  const why = wait.signedOut
    ? 'A new sign-in is needed'
    : 'The provider gave no answer'
  const when =
    wait.untilMs <= style.now ? 'as soon as it can' : until(wait.untilMs, style)
  return {
    line: `${why}. Tries again ${when}`,
    actions: [
      { action: 'dont-wait', label: DONT_WAIT },
      { action: 'try-now', label: TRY_NOW },
    ],
    // A sign-in is the person's to do.
    waits: !wait.signedOut,
  }
}
