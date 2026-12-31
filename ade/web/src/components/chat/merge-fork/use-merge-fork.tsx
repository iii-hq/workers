import { type ReactNode, useState } from 'react'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { forkSourceId, mergeFork, takesMerge } from '@/lib/backend/merge-fork'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { openMentionSession } from '@/lib/mentions/open-session'
import type { Conversation } from '@/types/chat'

const LABEL_TITLE_MAX = 32

export interface MergeForkAction {
  /** The menu item's words: "Merge into Fix login". */
  label: string
  /** Asks first, then merges and opens the source. */
  request: () => void
  /** Render it beside the menu, not inside: the menu unmounts when it closes. */
  dialog: ReactNode
}

/**
 * "Merge into *source*" for any row's menu. `null` when there is nothing to
 * offer: the chat is no fork, is a side chat, its source can never take the
 * text, or the harness is too old. `conversations` gives the source's record;
 * without it the harness decides.
 */
export function useMergeFork(
  conversation: Conversation,
  conversations?: readonly Conversation[],
): MergeForkAction | null {
  const available = useKnownChatCapabilities().mergeFork
  const [asking, setAsking] = useState(false)
  const sourceId = forkSourceId(conversation)
  if (!available || !sourceId) return null

  const source = conversations?.find((c) => c.id === sourceId)
  if (source && !takesMerge(source)) return null
  const title = source?.title.trim()
  const short =
    title && title.length > LABEL_TITLE_MAX
      ? `${title.slice(0, LABEL_TITLE_MAX).trimEnd()}…`
      : title
  return {
    label: short ? `Merge into ${short}` : 'Merge into its source',
    request: () => setAsking(true),
    dialog: (
      // A row that opens on click is often the parent, and React events
      // bubble out of the dialog's portal to it.
      // biome-ignore lint/a11y/noStaticElementInteractions: a propagation boundary, not a control.
      <span
        className="contents"
        onClick={(event) => event.stopPropagation()}
        onDoubleClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => event.stopPropagation()}
      >
        <ConfirmDialog
          open={asking}
          onOpenChange={setAsking}
          title={
            title ? `Merge into “${title}”?` : 'Merge into the source chat?'
          }
          description="What was added here since the fork, or since the last merge, goes into that chat. Its agent reads it with your next message there. Nothing starts by itself."
          confirmLabel="Merge"
          busyLabel="Merging…"
          returnFocus="cancel"
          onConfirm={async () => {
            await mergeFork(conversation.id)
            openMentionSession(sourceId)
          }}
        />
      </span>
    ),
  }
}
