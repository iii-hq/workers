import { useEffect, useRef } from 'react'
import type { Attachment } from '@/types/chat'

interface Drafts {
  getDraftText: (id: string) => string | undefined
  getDraftAttachments: (id: string) => Attachment[] | undefined
}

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
  const refillRef = useRef(refill)
  refillRef.current = refill
  const getDraftText = drafts?.getDraftText
  const getDraftAttachments = drafts?.getDraftAttachments
  useEffect(() => {
    const read = () => ({
      text: getDraftText?.(conversationId),
      attachments: getDraftAttachments?.(conversationId),
    })
    const before = left.current
    const now = read()
    if (
      before &&
      (before.text !== now.text || before.attachments !== now.attachments)
    )
      refillRef.current()
    return () => {
      left.current = read()
    }
  }, [conversationId, getDraftText, getDraftAttachments])
}
