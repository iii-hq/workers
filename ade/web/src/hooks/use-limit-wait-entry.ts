/**
 * What a chat that waits (at its usage limit, or for its provider) says, and
 * what the person can do about it, without any looks: for the row or card that
 * shows it.
 *
 * A press changes nothing by itself: `busy` holds until the harness has said
 * how the chat stands now, so a view never says "stopped" while the chat
 * starts underneath.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { useState } from 'react'
import { readLimitWaitsAgain, useWordsNow } from '@/hooks/use-limit-waits'
import { retryTurn } from '@/lib/backend/claude-accounts'
import { errText } from '@/lib/errors'
import {
  type LimitWaitAction,
  type LimitWaitWords,
  limitWaitWords,
} from '@/lib/limit-wait-words'
import { carryOn, dontWait, type LimitWait } from '@/lib/limit-waits'

/** Somebody or something was faster: no error, the harness's record says how it stands. */
const OVERTAKEN: ReadonlySet<unknown> = new Set([
  'limit_changed',
  'limit_is_back',
  'busy',
  'nothing_to_retry',
])

export interface LimitWaitEntry extends LimitWaitWords {
  /** When it carries on by itself; null when it doesn't. May have passed. */
  untilMs: number | null
  press: (action: LimitWaitAction) => Promise<void>
  /** A press is on its way or done: the buttons are off until the record changes. */
  busy: boolean
  /** Why the last press did nothing. */
  error: string | null
}

/** Null when the chat stands at no limit, or while an answer tries it. */
export function useLimitWaitEntry(
  wait: LimitWait | null,
): LimitWaitEntry | null {
  const now = useWordsNow(wait)
  /** The last press: the record it was made on (a new one turns the buttons
   *  on), and why it did nothing. */
  const [last, setLast] = useState<{ on: LimitWait; failed?: string } | null>(
    null,
  )
  const words = wait && limitWaitWords(wait, { now })
  if (!words) return null

  const busy = last?.on === wait && last.failed === undefined
  const press = async (action: LimitWaitAction) => {
    if (busy) return
    setLast({ on: wait })
    // Only its own: the record may have changed since, and been pressed again.
    const end = (failed?: string) =>
      setLast((current) => {
        if (current?.on !== wait) return current
        return failed === undefined ? null : { on: wait, failed }
      })
    try {
      if (action === 'dont-wait') await dontWait(wait)
      else if (action === 'carry-on') await carryOn(wait)
      else await retryTurn(wait.sessionId)
    } catch (err) {
      if (!OVERTAKEN.has(errorCode(err))) {
        end(errText(err))
        return
      }
    }
    // Read, not only heard: a refusal changes no record, and an event can get
    // lost. The buttons would stay off for good.
    await readLimitWaitsAgain()
    end()
  }

  return {
    ...words,
    untilMs: words.waits ? wait.dueAtMs : null,
    press,
    busy,
    error: (last?.on === wait && last.failed) || null,
  }
}
