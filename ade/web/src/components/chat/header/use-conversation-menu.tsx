import type { ComponentProps } from 'react'
import type { ConversationMenuItems } from '@/components/sidebar/ConversationMenuItems'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatListArrangement } from '@/lib/chat-list-arrangement'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'

/**
 * The chat list's menu for one chat, outside its row. Without Move up / down:
 * those step through the list on screen.
 */
export function useConversationMenu(
  conversation: Conversation | undefined,
  {
    onOpenDetails,
    onRemove,
  }: { onOpenDetails: () => void; onRemove?: (id: string) => void },
): ComponentProps<typeof ConversationMenuItems> | null {
  const ctx = useConversationsCtxOptional()
  const { available, loaded, projects } = useChatProjects(
    ctx?.backend?.id === 'real',
  )
  const { pinned, togglePin } = usePinnedConversations()
  const { archivedChats, toggleArchiveChat } = useChatListArrangement()
  if (!ctx || !conversation || conversation.draft) return null
  const { id } = conversation
  // A sub-agent's project and place in the list are its parent's.
  const root = !conversation.parentId
  const isPinned = pinned.has(id)
  const archived = root && archivedChats.has(id)
  return {
    projectId: conversation.projectId,
    onOpenDetails,
    projects: root && available && loaded ? projects : undefined,
    onMoveToProject: (projectId) => ctx.moveToProject(id, projectId),
    pinned: isPinned,
    onTogglePin: archived ? undefined : () => togglePin(id),
    archived,
    onToggleArchive: root
      ? () => {
          // An archived chat leaves Pinned too, as from its row.
          if (!archived && isPinned) togglePin(id)
          toggleArchiveChat(id)
        }
      : undefined,
    onRemove: onRemove ? () => onRemove(id) : undefined,
  }
}
