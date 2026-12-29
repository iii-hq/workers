import { useEffect, useRef } from 'react'
import { type KeptMessage, takeOverMessages } from '@/lib/outbox'
import type { Attachment } from '@/types/chat'
import { missingFromComposer, type QueuedRow } from './stop-queued'

type Copy = QueuedRow & { attachments: Attachment[] }

export interface KeptMessagesOptions {
  /** The chat to look in; `null` while it can't take anything back. */
  conversationId: string | null
  /** It has no session yet: it takes what other such chats never sent. */
  isNew: boolean
  /** Whether the harness has the message, `undefined` when nobody can tell. */
  hasMessage?: (
    conversationId: string,
    id: string,
  ) => Promise<boolean | undefined>
  draft: (conversationId: string) => { text: string; attachments: Attachment[] }
  /** Joins it to the draft, in every view of the chat. */
  putBack: (conversationId: string, copy: Copy) => void
  /** The draft still showed a message that was sent. */
  clearDraft: (conversationId: string) => void
  saveDraft: (conversationId: string) => Promise<unknown>
  /** `unsure`: it may have arrived. */
  tell: (conversationId: string, copy: Copy, unsure: boolean) => void
}

/**
 * Brings back what a page that is gone was still sending: into the composer when the
 * harness never got it, or when nobody can tell. The draft is saved before the copy goes,
 * so another reload loses nothing.
 */
export function useKeptMessages(options: KeptMessagesOptions): void {
  const latest = useRef(options)
  latest.current = options
  const { conversationId, isNew } = options
  useEffect(() => {
    if (conversationId === null) return
    const bringBack = async () => {
      const left = await takeOverMessages(conversationId, isNew)
      for (const message of left) {
        await settle(latest.current, conversationId, message)
        await message.done()
      }
    }
    bringBack().catch((error) => {
      if (import.meta.env.DEV) console.warn('[outbox]', error)
    })
  }, [conversationId, isNew])
}

async function settle(
  {
    hasMessage,
    draft,
    putBack,
    clearDraft,
    saveDraft,
    tell,
  }: KeptMessagesOptions,
  conversationId: string,
  { id, state, text, attachments }: KeptMessage,
): Promise<void> {
  const arrived =
    state === 'preparing' ? false : await hasMessage?.(conversationId, id)
  const now = draft(conversationId)
  if (arrived) {
    // The saved draft can lag behind the send.
    if (now.text.trim() === text.trim()) clearDraft(conversationId)
  } else {
    // A file that was stored with the draft stands there under its stored id.
    const files = attachments.map((a) => ({ ...a, id: a.attachmentId ?? a.id }))
    const copy = { id, text, attachments: files }
    const missing = missingFromComposer(copy, now.text, now.attachments)
    if (missing) putBack(conversationId, missing)
    tell(conversationId, copy, arrived === undefined)
  }
  await saveDraft(conversationId)
}
