/**
 * The wait of a chat whose provider is away or wants a sign-in, as the entry
 * that a usage limit's wait is too, so one line shows both.
 *
 * The harness announces no change of it, but the chat's status moves with each:
 * a try makes it `working`, and its end `error` again.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useState } from 'react'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'
import { retryTurn } from '@/lib/backend/claude-accounts'
import { errText } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import type { LimitWaitAction } from '@/lib/limit-wait-words'
import { LIMITS_DONT_WAIT_FUNCTION_ID } from '@/lib/limit-waits'
import {
  type ProviderWait,
  parseProviderWait,
  providerWaitWords,
} from '@/lib/provider-wait'

/** How long after a try was due the harness is asked again, and the words with it. */
const LOOK_AGAIN_MS = 60_000

async function read(sessionId: string): Promise<ProviderWait | null> {
  const client = await getIiiClient()
  const status = await client.call<{ waiting_for_provider?: unknown } | null>(
    'harness::status',
    { session_id: sessionId },
    { timeoutMs: 10_000 },
  )
  return parseProviderWait(sessionId, status?.waiting_for_provider)
}

/** Null when the chat waits for no provider. `failed`: its last turn did, and
 *  nothing runs. */
export function useProviderWait(
  sessionId: string,
  failed: boolean,
): LimitWaitEntry | null {
  const [wait, setWait] = useState<ProviderWait | null>(null)
  const [now, setNow] = useState(Date.now)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const look = useCallback(
    async (stillWanted: () => boolean) => {
      // Unread, the chat shows its failure as before.
      const found = await read(sessionId).catch(() => null)
      if (!stillWanted()) return
      setWait(found)
      setNow(Date.now())
    },
    [sessionId],
  )

  useEffect(() => {
    setWait(null)
    setError(null)
    if (!failed) return
    let wanted = true
    void look(() => wanted)
    return () => {
      wanted = false
    }
  }, [look, failed])

  // A try can come and go between two looks at the status, or be held.
  useEffect(() => {
    if (!wait) return
    let wanted = true
    const pause = Math.max(wait.untilMs - Date.now(), 0) + LOOK_AGAIN_MS
    // Also at midnight's sake: "tomorrow" becomes "at".
    const timer = setTimeout(
      () => void look(() => wanted),
      Math.min(pause, 15 * LOOK_AGAIN_MS),
    )
    return () => {
      wanted = false
      clearTimeout(timer)
    }
  }, [wait, look])

  if (!failed || wait?.sessionId !== sessionId) return null

  const press = async (action: LimitWaitAction) => {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      if (action === 'try-now') await retryTurn(sessionId)
      else {
        const client = await getIiiClient()
        await client.call(LIMITS_DONT_WAIT_FUNCTION_ID, {
          session_id: sessionId,
        })
      }
    } catch (err) {
      // The harness was faster, and its next answer says how the chat stands.
      if (errorCode(err) !== 'busy' && errorCode(err) !== 'nothing_to_retry')
        setError(errText(err))
    }
    await look(() => true)
    setBusy(false)
  }

  return {
    ...providerWaitWords(wait, { now }),
    untilMs: wait.untilMs,
    press,
    busy,
    error,
  }
}
