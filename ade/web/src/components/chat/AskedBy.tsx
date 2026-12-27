import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { chatNameOf } from './active-subagents'
import { ChatLink } from './ChatLink'

/** Whose call a card holds, when that is another chat than the one it shows in. */
export function AskedBy({ sessionId }: { sessionId: string }) {
  const ctx = useConversationsCtxOptional()
  const chat = (ctx?.conversationRecords ?? ctx?.conversations)?.find(
    (c) => c.id === sessionId,
  )
  return (
    <p className="border-t border-edge px-3 py-2.5 font-inter text-body text-ink-faint">
      <ChatLink
        sessionId={sessionId}
        name={(chat && chatNameOf(chat)) || 'Another chat'}
      />{' '}
      asks
    </p>
  )
}
