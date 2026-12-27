import { useEffect, useRef } from 'react'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import { useConversationsCtx } from '@/lib/conversations-context'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { isChatOpen } from '@/lib/open-chats'

const RETRY_MAX_MS = 30_000

/** Something an agent can change on the screen of the person who asked. */
export interface AgentChanges<T> {
  /** The worker's function that rings after each change. */
  doorbell: string
  /** This window's handler for it. `client.on` appends `::<browserId>`; the
   *  `iii::` prefix keeps the rings out of user-function telemetry. */
  handler: string
  read(client: IiiClient): Promise<T | null>
  /** `hasChat`: whether this window has the chat open, or the one that chat
   *  works for as a sub-agent. */
  show(
    change: T,
    hasChat: (id: string) => boolean,
    client: IiiClient,
  ): Promise<void>
}

/**
 * Read on each ring, and show the change an agent waits with. The worker rings
 * once as soon as it is observed, after each change and after each reconnect;
 * one that doesn't have the doorbell never rings, and nothing is read. `from`
 * is one object for the life of the page.
 */
export function useAgentChanges<T>(from: AgentChanges<T>): void {
  const { conversations } = useConversationsCtx()
  const latest = useRef(conversations)
  useEffect(() => {
    latest.current = conversations
  }, [conversations])

  useEffect(() => {
    let cancelled = false
    let retry: number | undefined
    let stop: (() => void) | undefined
    /** The chat itself, or the one a sub-agent works for. */
    const hasChat = (id: string) => {
      const seen = new Set<string>()
      let one: string | undefined = id
      while (one && !seen.has(one)) {
        if (isChatOpen(one)) return true
        seen.add(one)
        const here: string = one
        one = latest.current.find((chat) => chat.id === here)?.parentId
      }
      return false
    }
    const bind = async (attempt: number) => {
      try {
        const client = await getIiiClient()
        if (cancelled) return
        const { refresh, reset } = serialRefresh(
          async () => {
            const change = await from.read(client)
            if (!change || cancelled) return
            await from.show(change, hasChat, client)
          },
          () => {},
        )
        const offHandler = client.on(from.handler, refresh)
        const offObserver = client.observe(
          from.doorbell,
          `${from.handler}::${client.browserId}`,
        )
        stop = () => {
          reset()
          offObserver()
          offHandler()
        }
      } catch {
        if (cancelled) return
        retry = window.setTimeout(
          () => void bind(attempt + 1),
          Math.min(RETRY_MAX_MS, 1_000 * 2 ** attempt),
        )
      }
    }
    void bind(0)
    return () => {
      cancelled = true
      window.clearTimeout(retry)
      stop?.()
    }
  }, [from])
}
