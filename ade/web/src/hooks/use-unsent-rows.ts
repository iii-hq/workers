import { useMemo, useState, useSyncExternalStore } from 'react'
import { deriveTitle } from '@/hooks/use-conversations'
import { hideSideChats } from '@/lib/chat-aside'
import { hasDraftSend } from '@/lib/composer-insert'
import { liveDraftText, subscribeLiveDrafts } from '@/lib/live-drafts'
import { isOnlyInTab, isUnsent, unsentText } from '@/lib/unsent-chats'
import type { Conversation } from '@/types/chat'

/** A chat that was written but never sent, as the list shows it. */
export interface UnsentRow {
  conversation: Conversation
  /** Its first words, or how many files wait in it. */
  preview: string
  /** The browser had no room for it: it goes when this tab closes. */
  onlyInTab: boolean
}

/** What a draft's row says; empty when there is nothing of the person's in it. */
export function unsentPreview(conversation: Conversation): string {
  const text = unsentText(conversation, liveDraftText(conversation.id))
  // A draft the person named goes by its name; a started chat's title is on
  // its row already.
  if (text.trim())
    return conversation.draft && conversation.titleManual
      ? conversation.title
      : deriveTitle(text)
  const files = conversation.draftAttachments?.length ?? 0
  if (files === 0) return ''
  return files === 1 ? '1 file' : `${files} files`
}

/**
 * What waits unsent in the composers of started chats, by chat: what was typed
 * here, else what the session was saved with. Not the open one, its words are
 * on screen already.
 */
export function useUnsentTexts(
  conversations: readonly Conversation[],
  openId: string | null,
): ReadonlyMap<string, string> {
  // One string for all of them: a keystroke that marks none redraws nothing.
  const read = () =>
    JSON.stringify(
      conversations.flatMap((c) => {
        if (c.draft || c.id === openId) return []
        const preview = unsentPreview(c)
        return preview ? [[c.id, preview]] : []
      }),
    )
  const unsent = useSyncExternalStore(subscribeLiveDrafts, read, read)
  return useMemo(
    () => new Map(JSON.parse(unsent) as [string, string][]),
    [unsent],
  )
}

/**
 * The unsent chats for the top of the list, the newest first. The open one
 * keeps the row it had when it was opened: its words are on screen already,
 * so typing neither redraws the list nor makes a row appear under the caret.
 */
export function useUnsentRows(
  conversations: readonly Conversation[],
  openId: string | null,
): UnsentRow[] {
  const drafts = useMemo(
    () =>
      hideSideChats(conversations.filter(isUnsent)).sort(
        (a, b) => b.createdAt - a.createdAt,
      ),
    [conversations],
  )
  const previewOnOpen = () => {
    const open = drafts.find((c) => c.id === openId)
    // One already on its way out is no draft for that moment.
    return open && !hasDraftSend(open.id) ? unsentPreview(open) : ''
  }
  const [onOpen, setOnOpen] = useState(() => ({
    id: openId,
    preview: previewOnOpen(),
  }))
  if (onOpen.id !== openId) {
    setOnOpen({ id: openId, preview: previewOnOpen() })
  }
  const openPreview = onOpen.id === openId ? onOpen.preview : previewOnOpen()
  // One string for every row: a keystroke that changes none redraws nothing.
  const read = () =>
    JSON.stringify(
      drafts.map((c) => {
        const now = unsentPreview(c)
        // Emptied while open: there is nothing left to keep a row for.
        return [now && (c.id === openId ? openPreview : now), isOnlyInTab(c.id)]
      }),
    )
  const previews = useSyncExternalStore(subscribeLiveDrafts, read, read)
  return useMemo(() => {
    const read = JSON.parse(previews) as [string, boolean][]
    return drafts.flatMap((conversation, index) => {
      const [preview, onlyInTab] = read[index]
      return preview ? [{ conversation, preview, onlyInTab }] : []
    })
  }, [drafts, previews])
}
