import { useCallback } from 'react'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import type { useChatListArrangement } from '@/lib/chat-list-arrangement'
import { errText } from '@/lib/errors'
import { tellListFailure } from '@/lib/list-failure'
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
    inEngine: pinsInEngine,
  }: Pick<
    ReturnType<typeof usePinnedConversations>,
    'pinnedIds' | 'togglePin' | 'setPin' | 'inEngine'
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
  /** The archive the engine keeps; without it chats are filed in this browser. */
  engine?: Pick<ArchivedConversations, 'chats' | 'set'>,
  /** A chat is on its way into the archive; `refused`: it stays here. */
  onArchiving?: (id: string, refused: Promise<boolean>) => void,
) {
  const pin = useCallback(
    (id: string) => {
      tellListFailure(null)
      const at = pinnedIds.indexOf(id)
      const stands = togglePin(id)
      const takeBack = offerUndo({
        kind: at === -1 ? 'pin' : 'unpin',
        summary: said(at === -1 ? 'pinned' : 'unpinned', 'chat'),
        undo: () => void setPin(id, at === -1 ? null : at),
      })
      void stands.then((done) => {
        if (!done) takeBack()
      })
    },
    [pinnedIds, togglePin, setPin],
  )
  const archive = useCallback(
    (id: string, refused?: (error: unknown) => void) => {
      const inEngine = engine?.chats.some((chat) => chat.id === id) ?? false
      const archived = inEngine || archivedChats.has(id)
      // An archived chat leaves Pinned too: it is out of the way. A pin the
      // engine keeps stays with the chat, for when it comes back.
      const at = archived || pinsInEngine ? -1 : pinnedIds.indexOf(id)
      if (at !== -1) void setPin(id, null)
      /** Whether the engine refused. An undo that overtook it is no refusal. */
      const move = async (to: boolean) => {
        // On its way there or back it may be filed here as well.
        if (!to && inEngine) archiveChat(id, false)
        // One filed only in this browser is taken out of it only here.
        const result = archived && !inEngine ? null : await engine?.set(id, to)
        if (!result) archiveChat(id, to)
        else if (result.error !== undefined && result.archived !== to) {
          takeBack()
          if (at !== -1) void setPin(id, at)
          if (to && refused) refused(result.error)
          else
            tellListFailure(
              `The chat was not ${to ? 'archived' : 'unarchived'}: ${errText(result.error)}`,
            )
          return true
        }
        return false
      }
      tellListFailure(null)
      const takeBack = offerUndo({
        kind: archived ? 'unarchive' : 'archive',
        summary: said(archived ? 'unarchived' : 'archived', 'chat'),
        undo: () => {
          void move(archived)
          if (at !== -1) void setPin(id, at)
        },
      })
      const refusal = move(!archived)
      if (!archived) onArchiving?.(id, refusal)
    },
    [
      archivedChats,
      pinnedIds,
      pinsInEngine,
      setPin,
      archiveChat,
      engine,
      onArchiving,
    ],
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
