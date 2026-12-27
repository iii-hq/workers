import { isSideChat } from '@/lib/chat-aside'
import { useMentionView } from '@/lib/mentions/views'
import type { Conversation } from '@/types/chat'
import { chatNameOf } from './active-subagents'
import { ChatLink } from './ChatLink'

/**
 * The chat a person writes to instead of this sub-agent's: the nearest one
 * above it that takes messages, since a sub-agent's own sub-agent hangs under
 * a chat that is read-only too. `chat` is missing when it isn't loaded here.
 */
export function chatToWriteTo(
  conversation: Conversation,
  chats: readonly Conversation[],
): { id: string; chat?: Conversation } | null {
  if (isSideChat(conversation)) return null
  const seen = new Set([conversation.id])
  let id = conversation.parentId
  while (id && !seen.has(id)) {
    seen.add(id)
    const parentId = id
    const chat = chats.find((c) => c.id === parentId)
    if (chat?.sessionMetadata?.read_only !== true) return { id, chat }
    id = chat.parentId
  }
  return null
}

function Note({ parentId, name }: { parentId?: string; name?: string | null }) {
  return (
    <p className="text-sm text-ink-faint">
      {parentId && name ? (
        <>
          This is a sub-agent's chat. Write to{' '}
          <ChatLink sessionId={parentId} name={name} />.
        </>
      ) : (
        'This conversation is read-only.'
      )}
    </p>
  )
}

/** The parent isn't loaded here: its name through the read mentions share. */
function UnloadedParentNote({ parentId }: { parentId: string }) {
  const state = useMentionView('session', parentId)
  return (
    <Note
      parentId={parentId}
      name={state.status === 'ready' ? state.view.label : null}
    />
  )
}

interface ReadOnlyNoteProps {
  conversation: Conversation
  /** The conversations loaded here, archived ones included. */
  chats: readonly Conversation[]
}

/** What stands in the composer's place in a chat nobody can write to. */
export function ReadOnlyNote({ conversation, chats }: ReadOnlyNoteProps) {
  const parent = chatToWriteTo(conversation, chats)
  if (!parent) return <Note />
  return parent.chat ? (
    <Note parentId={parent.id} name={chatNameOf(parent.chat)} />
  ) : (
    <UnloadedParentNote parentId={parent.id} />
  )
}
