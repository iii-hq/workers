import { type RefObject, useCallback, useMemo, useRef } from 'react'
import { isOffset } from '@/lib/attachments/placement'
import {
  promptClipboardEntries,
  promptClipboardPayload,
} from '@/lib/attachments/prompt-clipboard'
import type { Attachment, UserMessage } from '@/types/chat'
import type { MessageActions } from './MessageMenu'

/**
 * A sent message's files as new draft chips. The stored ones stay the sent
 * message's: removing a chip from the draft deletes what it points to. A
 * file that could not be read back comes as its name in `missing`.
 */
export async function filesToEdit(
  message: UserMessage,
  sessionId: string,
): Promise<{ attachments: Attachment[]; missing: string[] }> {
  // A skill's chip is drawn from the words, which bring it back themselves.
  const sent = (message.attachments ?? []).filter(
    (a) => a.type !== 'text/x-skill',
  )
  const payload = promptClipboardPayload(sent, sessionId)
  if (!payload) return { attachments: [], missing: [] }
  const entries = await promptClipboardEntries(payload)
  const attachments: Attachment[] = []
  const missing: string[] = []
  for (const [index, entry] of entries.entries()) {
    const { name, offset, trailing } = sent[index]
    if (!entry) missing.push(name)
    else if (isOffset(offset) && !trailing) {
      attachments.push({ ...entry, offset })
    } else attachments.push(entry)
  }
  return { attachments, missing }
}

/**
 * What this chat does for the messages of its transcript: put a sent one
 * back in the composer, where it is changed and sent as a new message (the
 * old one stays in the conversation, which the agent has read), and run the
 * last turn again when it failed.
 */
export function useChatMessageActions({
  sessionId,
  viewRef,
  canEdit,
  restoreDraft,
  onMissingFiles,
  failureId,
  retry,
}: {
  sessionId: string
  viewRef: RefObject<HTMLElement | null>
  canEdit: boolean
  restoreDraft: (draft: { text: string; attachments: Attachment[] }) => unknown
  onMissingFiles: (names: string[]) => void
  /** The failure `retry` would run again; none while a turn runs. */
  failureId: string | undefined
  retry: () => Promise<void>
}): MessageActions {
  const latest = useRef({ restoreDraft, onMissingFiles })
  latest.current = { restoreDraft, onMissingFiles }
  const edit = useCallback(
    async (message: UserMessage) => {
      const { attachments, missing } = await filesToEdit(message, sessionId)
      latest.current.restoreDraft({ text: message.content, attachments })
      viewRef.current
        ?.querySelector<HTMLElement>('.composer-editor')
        ?.focus({ preventScroll: true })
      if (missing.length > 0) latest.current.onMissingFiles(missing)
    },
    [sessionId, viewRef],
  )
  return useMemo(
    () => ({
      edit: canEdit ? (message) => void edit(message) : undefined,
      retry: failureId ? { failureId, run: retry } : undefined,
    }),
    [canEdit, edit, failureId, retry],
  )
}
