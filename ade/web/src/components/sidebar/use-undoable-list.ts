import { useCallback } from 'react'
import type { useChatListArrangement } from '@/lib/chat-list-arrangement'
import type { usePinnedConversations } from '@/lib/pinned-conversations'
import { offerUndo } from '@/lib/undo-offers'

const said = (done: string, noun: string) => (count: number) =>
  count === 1
    ? `${noun[0].toUpperCase()}${noun.slice(1)} ${done}`
    : `${count} ${noun}s ${done}`

/**
 * Pin and archive with a few seconds to take them back. Each undo names the
 * state to return to rather than flipping it, so one that comes late never
 * does the opposite.
 */
export function useUndoableList(
  {
    pinnedIds,
    togglePin,
    setPin,
  }: Pick<
    ReturnType<typeof usePinnedConversations>,
    'pinnedIds' | 'togglePin' | 'setPin'
  >,
  {
    archivedChats,
    archivedGroups,
    archiveChat,
    archiveGroup,
  }: Pick<
    ReturnType<typeof useChatListArrangement>,
    'archivedChats' | 'archivedGroups' | 'archiveChat' | 'archiveGroup'
  >,
  /** Where a chat is after each step, an undo's too. */
  onArchived?: (id: string, archived: boolean) => void,
) {
  const pin = useCallback(
    (id: string) => {
      const at = pinnedIds.indexOf(id)
      togglePin(id)
      offerUndo({
        kind: at === -1 ? 'pin' : 'unpin',
        summary: said(at === -1 ? 'pinned' : 'unpinned', 'chat'),
        undo: () => setPin(id, at === -1 ? null : at),
      })
    },
    [pinnedIds, togglePin, setPin],
  )
  const archive = useCallback(
    (id: string) => {
      const archived = archivedChats.has(id)
      // An archived chat leaves Pinned too: it is out of the way.
      const at = archived ? -1 : pinnedIds.indexOf(id)
      if (at !== -1) setPin(id, null)
      archiveChat(id, !archived)
      onArchived?.(id, !archived)
      offerUndo({
        kind: archived ? 'unarchive' : 'archive',
        summary: said(archived ? 'unarchived' : 'archived', 'chat'),
        undo: () => {
          archiveChat(id, archived)
          onArchived?.(id, archived)
          if (at !== -1) setPin(id, at)
        },
      })
    },
    [archivedChats, pinnedIds, setPin, archiveChat, onArchived],
  )
  const archiveProject = useCallback(
    (key: string) => {
      const archived = archivedGroups.has(key)
      archiveGroup(key, !archived)
      offerUndo({
        kind: archived ? 'unarchive-project' : 'archive-project',
        summary: said(archived ? 'unarchived' : 'archived', 'project'),
        undo: () => archiveGroup(key, archived),
      })
    },
    [archivedGroups, archiveGroup],
  )
  return { pin, archive, archiveProject }
}
