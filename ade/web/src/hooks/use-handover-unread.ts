import { useEffect, useRef } from 'react'
import {
  refreshChatCapabilities,
  useKnownChatCapabilities,
} from '@/lib/chat-capabilities'
import { refreshHarnessCatalog, useHarnessCatalogRead } from '@/lib/harnesses'

/** The pauses before each new try. The page's own first read is under way. */
export const HANDOVER_READ_PAUSES_MS = [2_000, 4_000, 8_000, 16_000]

/**
 * Whether a chat with an agent picked for its next message has to wait, because
 * the page doesn't know yet what the harness can do or which agents there are:
 * the pick isn't shown then, and a message would go there all the same. What
 * failed is read again a few times, and anew with each connection.
 */
export function useHandoverUnread({
  picked,
  connection,
  onGivenUp,
}: {
  /** The chat's metadata names an agent for its next message. */
  picked: boolean
  connection?: string
  /** All tries failed; said once for each open chat. */
  onGivenUp: () => void
}): boolean {
  const capabilities = useKnownChatCapabilities()
  const catalogRead = useHarnessCatalogRead()
  const known = capabilities.loaded && (!capabilities.harnesses || catalogRead)
  const unread = picked && !known
  const givenUp = useRef({ call: onGivenUp, said: false })
  givenUp.current.call = onGivenUp

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new connection starts the tries again.
  useEffect(() => {
    if (!unread) return
    let over = false
    let timer: ReturnType<typeof setTimeout>
    const tryAfter = (turn: number) => {
      timer = setTimeout(async () => {
        const { loaded, harnesses } = await refreshChatCapabilities()
        if (loaded && harnesses) await refreshHarnessCatalog()
        if (over) return
        if (turn + 1 < HANDOVER_READ_PAUSES_MS.length) tryAfter(turn + 1)
        else if (!givenUp.current.said) {
          givenUp.current.said = true
          givenUp.current.call()
        }
      }, HANDOVER_READ_PAUSES_MS[turn])
    }
    tryAfter(0)
    return () => {
      over = true
      clearTimeout(timer)
    }
  }, [unread, connection])

  return unread
}
