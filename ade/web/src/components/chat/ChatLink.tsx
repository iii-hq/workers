import { Pressable } from '@/components/ui/Pressable'
import { openMentionSession } from '@/lib/mentions/open-session'
import { truncateInline } from './coder/parsers'

interface ChatLinkProps {
  sessionId: string
  /** The chat's name as the caller knows it now. */
  name: string
}

/** A chat's name inside a sentence, which opens the chat. */
export function ChatLink({ sessionId, name }: ChatLinkProps) {
  return (
    <Pressable
      title={name}
      aria-label={`Open chat ${name}`}
      onClick={() => openMentionSession(sessionId)}
      // The line keeps its height on a phone: only the area to hit grows.
      className="relative inline-flex max-w-full rounded-xs align-bottom font-medium text-ink underline underline-offset-2 pointer-coarse:after:absolute pointer-coarse:after:inset-x-0 pointer-coarse:after:-inset-y-3"
    >
      <span dir="auto" className="min-w-0 truncate">
        {/* Cut as text: a CSS ellipsis leaves a gap before what follows. */}
        {truncateInline(name, 40)}
      </span>
    </Pressable>
  )
}
