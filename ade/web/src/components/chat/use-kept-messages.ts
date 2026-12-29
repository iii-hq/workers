import { useEffect, useRef, useState } from 'react'
import type { QueuedMessagePreview } from '@/lib/backend/types'
import { type KeptMessage, takeOverEdits, takeOverMessages } from '@/lib/outbox'
import type { Attachment } from '@/types/chat'
import { missingFromComposer, type QueuedRow } from './stop-queued'
import type { QueuedEditPayload } from './use-queued-edits'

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
  // Asked in any case. Nobody can tell, and it never went out: then it did not arrive.
  const answer = await hasMessage?.(conversationId, id)
  const arrived = answer ?? (state === 'preparing' ? false : undefined)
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

export interface KeptEditOptions {
  /** The chat to look in; `null` while it can't open an edit. */
  conversationId: string | null
  listQueued?: (conversationId: string) => Promise<QueuedMessagePreview[]>
  /** The queued messages that can be opened for an edit now. */
  editable: readonly { id: string }[]
  open: (id: string, edit: QueuedEditPayload) => void
  /** Its message has gone, or can't be edited from here. */
  keepAsDraft: (conversationId: string, edit: QueuedEditPayload) => void
}

/**
 * Opens the edit of a queued message again that a page that is gone left unsaved. The
 * message itself is still held in the queue for it.
 */
export function useKeptEdit(options: KeptEditOptions): void {
  const latest = useRef(options)
  latest.current = options
  const { conversationId, editable } = options
  const [waiting, setWaiting] = useState<{
    conversationId: string
    id: string
    edit: QueuedEditPayload
  } | null>(null)
  useEffect(() => {
    if (conversationId === null) return
    const look = async () => {
      const left = await takeOverEdits(conversationId)
      const { listQueued, keepAsDraft } = latest.current
      if (left.length === 0 || !listQueued) return
      const rows = await listQueued(conversationId)
      // The composer holds one at a time: the last one is what they were at.
      let last = true
      for (const { editOf: id, text, attachments, done } of left.reverse()) {
        const edit = { text, attachments }
        const row = rows.find((row) => row.id === id)
        if (id && last && row?.plain && (row.held || row.afterTurn)) {
          last = false
          setWaiting({ conversationId, id, edit })
          continue
        }
        keepAsDraft(conversationId, edit)
        await done()
      }
    }
    look().catch((error) => {
      if (import.meta.env.DEV) console.warn('[outbox]', error)
    })
  }, [conversationId])
  useEffect(() => {
    if (!waiting || waiting.conversationId !== conversationId) return
    if (!editable.some((row) => row.id === waiting.id)) return
    setWaiting(null)
    latest.current.open(waiting.id, waiting.edit)
  }, [waiting, conversationId, editable])
}
