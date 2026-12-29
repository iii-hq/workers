/**
 * The wait of a chat whose provider is away or wants a sign-in, as the entry
 * that a usage limit's wait is too, so one line shows both.
 *
 * `harness::status` has it. When to ask: once the chat's turn failed, when the
 * harness says that the chat's record changed, and after a try was due.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import type { LimitWaitEntry } from '@/hooks/use-limit-wait-entry'
import { onLimitRecordChange } from '@/hooks/use-limit-waits'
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

const AGAIN_MS = 5_000
const MINUTE_MS = 60_000

export interface ProviderWaitEntry extends LimitWaitEntry {
  signedOut: boolean
}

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
): ProviderWaitEntry | null {
  // Kept while a try runs: should that fail too, the chat doesn't look failed
  // until the harness has said when the next one is.
  const [wait, setWait] = useState<ProviderWait | null>(null)
  const [now, setNow] = useState(Date.now)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const lookRef = useRef<() => Promise<void>>(async () => {})

  const start = useCallback(() => {
    let wanted = true
    let reads = 0
    let timer: ReturnType<typeof setTimeout> | undefined
    const look = async (pause = AGAIN_MS) => {
      clearTimeout(timer)
      reads += 1
      const own = reads
      const again = (after: number, next?: number) => {
        timer = setTimeout(() => void look(next), after)
      }
      try {
        const found = await read(sessionId)
        if (!wanted || own !== reads) return
        const at = Date.now()
        setWait(found)
        setNow(at)
        // Its time comes, and maybe something holds it; or it is midnight, and
        // "tomorrow" becomes "at".
        if (found)
          again(
            Math.min(
              Math.max(found.untilMs - at, 0) + MINUTE_MS,
              15 * MINUTE_MS,
            ),
          )
      } catch {
        // What it said last stands: it may well run this chat again.
        if (wanted && own === reads)
          again(pause, Math.min(pause * 2, MINUTE_MS))
      }
    }
    lookRef.current = look
    void look()
    // A timer stands still while the computer sleeps.
    const seen = () => {
      if (document.visibilityState === 'visible') void look()
    }
    document.addEventListener('visibilitychange', seen)
    const off = onLimitRecordChange((changed) => {
      if (changed === null || changed === sessionId) void look()
    })
    return () => {
      wanted = false
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', seen)
      off()
    }
  }, [sessionId])

  useEffect(() => {
    setError(null)
    return failed ? start() : undefined
  }, [failed, start])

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
    await lookRef.current()
    setBusy(false)
  }

  return {
    ...providerWaitWords(wait, { now }),
    signedOut: wait.signedOut,
    untilMs: wait.untilMs,
    press,
    busy,
    error,
  }
}
