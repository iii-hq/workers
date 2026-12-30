import { useMemo, useState } from 'react'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import type { ChatPinning } from '@/hooks/use-chat-pinning'
import { isChildSession } from '@/lib/archive-calls'
import { archiveHolds } from '@/lib/archive-hold'
import { useChatListArrangement } from '@/lib/chat-list-arrangement'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'
import type { PageCommandsApi } from '@/types/injectable-ui'
import type { ChatArchiving } from '../chat/use-leave-archived'
import { ArchiveQuestion } from './ArchiveQuestion'
import { archiveSeveral } from './archive-several'
import { useListCommands } from './use-list-commands'
import { useUndoableList } from './use-undoable-list'

/**
 * Archive and pin for the open chat while its list is out of sight, as in a
 * narrow pane, which shows one of the two. With the list there it does this.
 */
export function OpenChatFiling({
  commands,
  openId,
  conversations,
  archive,
  pinning,
  onArchiving,
}: {
  commands: PageCommandsApi | undefined
  openId: string
  /** The list's chats, with what waits on the person. */
  conversations: readonly Conversation[]
  archive: ArchivedConversations
  /** The pins the engine keeps; without them they are this browser's. */
  pinning: ChatPinning | undefined
  onArchiving: ChatArchiving
}) {
  const pins = usePinnedConversations(pinning)
  const filing = useChatListArrangement()
  const undoable = useUndoableList(pins, filing, archive, (id, refused) =>
    onArchiving(
      id,
      refused,
      conversations
        .filter((c) => !c.draft && !isChildSession(c))
        .sort((a, b) => b.updatedAt - a.updatedAt)
        .map((c) => c.id),
    ),
  )
  const held = useMemo(
    () => [...conversations, ...archive.chats, ...archive.below],
    [conversations, archive.chats, archive.below],
  )
  const chat = held.find((c) => c.id === openId)
  const archived =
    archive.chats.some((c) => c.id === openId) ||
    filing.archivedChats.has(openId)
  // A chat that is only filed in this browser is still seen.
  const hold =
    archive.available === false ? undefined : archiveHolds(held).get(openId)
  const [asking, setAsking] = useState<Conversation | null>(null)
  const put = (chat: Conversation, allowed?: ReadonlySet<string>) =>
    archiveSeveral([chat], {
      holds: hold ? new Map([[chat.id, hold]]) : new Map(),
      pinned: pins.pinned,
      archivedIds: new Set(),
      archive: undoable.archive,
      allowed,
    })
  useListCommands({
    commands,
    chat:
      chat && !chat.draft && !isChildSession(chat)
        ? {
            id: openId,
            archived,
            pinned: pins.pinned.has(openId),
            canPin: !archived,
          }
        : null,
    toggleArchive: () => {
      if (archived) undoable.archive(openId)
      else if (chat && hold === 'asks') setAsking(chat)
      else if (chat) put(chat)
    },
    togglePin: undoable.pin,
  })
  return (
    <ArchiveQuestion
      waiting={asking && [asking]}
      count={1}
      onClose={() => setAsking(null)}
      onConfirm={() => {
        if (asking) put(asking, new Set([asking.id]))
      }}
    />
  )
}
