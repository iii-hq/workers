import { AppWindow } from '@iii-workers/icons'
import { useContext } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { ClosedPagesContext } from '@/lib/closed-pages'
import { requestPaneFocus } from '@/lib/pane-focus'
import { useExtPages } from '@/lib/ui-slots'
import { screenLabel } from '@/lib/workspace-tabs'
import type { Conversation } from '@/types/chat'
import { subagentName } from './active-subagents'

// viewport: phone chrome — the line is as tall as a finger on a phone.

/**
 * What a chat's sub-agents still have open after somebody closed it beside the
 * chat: one click brings it back. Nothing to say, nothing there.
 */
export function SubagentPages({
  chatId,
  conversations,
  className,
}: {
  chatId: string
  conversations: readonly Conversation[]
  className?: string
}) {
  const { elsewhere, bringBack } = useContext(ClosedPagesContext)
  const titles = new Map(useExtPages().map(({ id, title }) => [id, title]))
  const list = elsewhere(chatId)
  if (list.length === 0) return null
  return (
    <ul className={className} aria-label="Open with sub-agents">
      {list.map(({ page, owner }) => {
        const part = conversations.find((row) => row.id === owner)
        const name = (part && subagentName(part)) ?? 'A sub-agent'
        return (
          <li key={page} className="flex">
            <Pressable
              onClick={() => {
                // This button goes: the page it brings back takes the focus.
                requestPaneFocus(page)
                bringBack(chatId, page)
              }}
              className="flex min-w-0 items-center gap-1.5 rounded-md px-1.5 py-1 text-xs text-muted-foreground hover:bg-muted hover:text-foreground max-sm:min-h-12"
            >
              <AppWindow className="size-4 shrink-0" aria-hidden />
              <span className="truncate">
                {name} has {screenLabel(page, titles)} open
              </span>
            </Pressable>
          </li>
        )
      })}
    </ul>
  )
}
