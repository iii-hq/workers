import { useEffect, useRef } from 'react'
import type { Attachment } from '@/types/chat'

interface Drafts {
  getDraftText: (id: string) => string | undefined
  getDraftAttachments: (id: string) => Attachment[] | undefined
}

/** The list can be a new one at every read: the files in it count, and where
 *  they stand in the words. */
const isSameList = (a: Attachment[] = [], b: Attachment[] = []) =>
  a.length === b.length &&
  a.every(
    ({ id, attachmentId, offset }, index) =>
      id === b[index].id &&
      attachmentId === b[index].attachmentId &&
      offset === b[index].offset,
  )

/**
 * The same chat can be open in two workspaces, and the one out of sight keeps
 * its composer as it was. When the draft changed meanwhile, or was sent, that
 * text is old: `refill` makes the composer take the chat's draft again.
 */
export function useDraftOnReturn(
  conversationId: string,
  drafts: Drafts | null | undefined,
  refill: () => void,
): void {
  const left = useRef<{ text?: string; attachments?: Attachment[] }>(null)
  const latest = useRef({ drafts, refill })
  latest.current = { drafts, refill }
  // Only as the chat is left and comes back: what is written in between came
  // from this very composer.
  useEffect(() => {
    const read = () => ({
      text: latest.current.drafts?.getDraftText(conversationId),
      attachments: latest.current.drafts?.getDraftAttachments(conversationId),
    })
    const before = left.current
    const now = read()
    if (
      before &&
      (before.text !== now.text ||
        !isSameList(before.attachments, now.attachments))
    )
      latest.current.refill()
    return () => {
      left.current = read()
    }
  }, [conversationId])
}
