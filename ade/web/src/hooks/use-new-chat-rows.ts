import { useEffect, useMemo, useState } from 'react'
import { useUnsentRows } from '@/hooks/use-unsent-rows'
import type { NeedItem } from '@/lib/backend/needs-you'
import { type GitSummary, readGitSummary } from '@/lib/chat-aside'
import { getIiiClient } from '@/lib/iii-client'
import { liveDraftText } from '@/lib/live-drafts'
import {
  changesRow,
  type LeftOffRow,
  type NewChatRow,
  newChatRows,
  shortHash,
  waitingRows,
} from '@/lib/new-chat-rows'
import { usePutAway } from '@/lib/put-away'
import { unsentText } from '@/lib/unsent-chats'
import type { Conversation } from '@/types/chat'

/** What the chat list knows about the chats beside this new one. */
export interface NewChatFacts {
  conversations: Conversation[]
  /** What the harness says waits; absent until it was asked. */
  needs: readonly NeedItem[] | undefined
  finishedUnseen: ReadonlySet<string>
  seenFailures: ReadonlySet<string>
  /** Chats on screen, this one included. */
  inSight: ReadonlySet<string>
}

/**
 * The folder's uncommitted changes, never read on a timer. `null` while an
 * agent works there: nobody left those. They are read again when it is done,
 * and when the person comes back to the page from their editor.
 */
function useFolderChanges(folder: string | null, busy: boolean) {
  const [read, setRead] = useState<{ folder: string; git: GitSummary | null }>()
  useEffect(() => {
    if (!folder || busy) return
    // The newest read counts, whichever answers last.
    let newest = 0
    const look = () => {
      const mine = ++newest
      void getIiiClient()
        .then((client) => readGitSummary(client.call.bind(client), folder))
        .catch(() => null)
        .then((git) => {
          if (mine === newest) setRead({ folder, git })
        })
    }
    look()
    window.addEventListener('focus', look)
    return () => {
      window.removeEventListener('focus', look)
      newest = -1
      setRead(undefined)
    }
  }, [folder, busy])
  return useMemo(
    () =>
      read && read.folder === folder ? changesRow(folder, read.git) : null,
    [read, folder],
  )
}

/** The draft and all that is in it: more written is something new. */
const unsentWords = (draft: Conversation) =>
  JSON.stringify([
    draft.id,
    unsentText(draft, liveDraftText(draft.id)),
    draft.draftAttachments?.map((file) => file.id),
  ])

/** What an empty new chat offers. `folder`: the project's, once it can be read. */
export function useNewChatRows(
  facts: NewChatFacts,
  chatId: string,
  folder: string | null,
): { rows: NewChatRow[]; more: number } {
  const { conversations, inSight } = facts
  const putAway = usePutAway(true)
  const changes = useFolderChanges(
    folder,
    conversations.some(
      (chat) => chat.status === 'working' && chat.workingDir === folder,
    ),
  )
  const unsent = useUnsentRows(conversations, chatId)
  return useMemo(() => {
    const leftOff: LeftOffRow[] = []
    if (changes) leftOff.push(changes)
    for (const { conversation, preview } of unsent) {
      if (inSight.has(conversation.id) || conversation.id === chatId) continue
      leftOff.push({
        group: 'left-off',
        kind: 'unsent',
        key: `unsent:${shortHash(unsentWords(conversation))}`,
        chatId: conversation.id,
        title: preview,
        at: conversation.updatedAt,
      })
    }
    return newChatRows(waitingRows(facts), leftOff, putAway)
  }, [facts, inSight, chatId, changes, unsent, putAway])
}
