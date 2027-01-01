import { useEffect, useRef } from 'react'
import { readThemePreference, resolveTheme } from '@/hooks/use-theme'
import { serialRefresh } from '@/lib/backend/serial-refresh'
import { useConversationsCtx } from '@/lib/conversations-context'
import { getIiiClient } from '@/lib/iii-client'
import { isChatOpen } from '@/lib/open-chats'
import { showAgentLook } from '@/lib/theme/agent-look'
import { readInstallation } from '@/lib/theme/installation'

/** `client.on` appends `::<browserId>`; the `iii::` prefix keeps the rings out
 *  of user-function telemetry. */
const CHANGED_FN = 'iii::console::themes_changed'
const RETRY_MAX_MS = 30_000

/**
 * Keep the browser's themes the installation's, and show what an agent sets
 * for a chat this window has open. The worker rings once as soon as it is
 * observed, after each change and after each reconnect; an ADE worker that
 * keeps no themes never rings, and the themes stay in this browser.
 */
export function InstalledThemes(): null {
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
            const change = await readInstallation(client)
            if (!change || cancelled) return
            const mode = resolveTheme(readThemePreference())
            await showAgentLook(change, mode, hasChat, client)
          },
          () => {},
        )
        const offHandler = client.on(CHANGED_FN, refresh)
        const offObserver = client.observe(
          'ade::themes::on-changed',
          `${CHANGED_FN}::${client.browserId}`,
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
  }, [])
  return null
}
