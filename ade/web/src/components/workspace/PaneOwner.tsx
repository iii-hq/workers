import { MessageSquare } from '@iii-workers/icons'
import { chatOfPanel, chatsShownIn } from '@/lib/chats-on-screen'
import { useConversationsCtx } from '@/lib/conversations-context'
import type { WorkspaceTab } from '@/lib/workspace-tabs'

interface PaneOwnerProps {
  tab: WorkspaceTab
  paneId: string
}

/**
 * Whose panel this is, with several chats side by side: two of them can each
 * have a browser, and the pages look alike. With one chat on screen there is
 * nothing to tell apart.
 */
export function PaneOwner({ tab, paneId }: PaneOwnerProps) {
  const { conversations, conversationRecords } = useConversationsCtx()
  const chats = new Set(chatsShownIn(tab).map(({ chatId }) => chatId))
  const beside = chatOfPanel(tab, paneId)?.chatId
  const owner = tab.paneChats?.[paneId]
  if (chats.size < 2 || beside === undefined || owner === undefined) return null
  // A sub-agent's or a side chat's panel: its chat first, then its own name.
  const names = [...new Set([beside, owner])].flatMap(
    (id) =>
      (conversationRecords ?? conversations).find((row) => row.id === id)
        ?.title || [],
  )
  if (names.length === 0) return null
  const name = names.join(' › ')
  return (
    <div
      className="flex h-7 shrink-0 items-center gap-1.5 border-b border-edge px-3 text-xs text-muted-foreground"
      data-pane-owner
    >
      <MessageSquare className="size-3.5 shrink-0" aria-hidden />
      <span className="truncate" title={name}>
        <span className="sr-only">Panel of </span>
        {name}
      </span>
    </div>
  )
}
