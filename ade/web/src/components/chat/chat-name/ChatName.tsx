import { Pressable } from '@/components/ui/Pressable'
import { openMentionSession } from '@/lib/mentions/open-session'
import { useMentionView } from '@/lib/mentions/views'
import { cn } from '@/lib/utils'
import { MentionHoverCard } from '../mentions/WorkerMentionPill'

interface ChatNameProps {
  sessionId: string
  /** Its title when this was written down: what a chat that is gone goes by. */
  fallbackTitle?: string
  /** Layout only. */
  className?: string
  /** In the grey of the words around it, until the pointer is on it. */
  quiet?: boolean
}

/**
 * What a chat is called now, live and shared as its mentions are; its last
 * known title once it is deleted (`gone`). No title: none is known (yet). No id
 * reads nothing.
 */
export function useChatTitle(
  sessionId: string | null,
  fallbackTitle?: string,
): { title: string | undefined; gone: boolean } {
  const state = useMentionView('session', sessionId ?? '', { readLive: false })
  const gone = state.status === 'missing'
  return {
    title:
      (state.status === 'ready' ? state.view.label : gone && state.label) ||
      fallbackTitle?.trim() ||
      undefined,
    gone,
  }
}

/**
 * The name of a chat that something came from or is about, which opens it.
 * The `@session` mention without its pill: the same live title, the same
 * shared read for a chat this tab does not hold, the same card on hover. A
 * chat that no longer exists keeps its last known title and opens nothing.
 *
 * It is a button: never put it inside another button or a link.
 */
export function ChatName({
  sessionId,
  fallbackTitle,
  className,
  quiet = false,
}: ChatNameProps) {
  const { title: known, gone } = useChatTitle(sessionId, fallbackTitle)
  const title = known || (gone ? 'Deleted chat' : 'Chat')
  const nameClass = cn(
    'inline-block min-w-0 max-w-full truncate rounded-xs text-left align-bottom',
    className,
  )

  if (gone) {
    return (
      <span
        dir="auto"
        title="This chat was deleted"
        data-chat-name={sessionId}
        data-chat-gone=""
        className={cn(nameClass, known && 'line-through')}
      >
        {title}
        {known ? <span className="sr-only"> (deleted)</span> : null}
      </span>
    )
  }
  return (
    <MentionHoverCard name="session" id={sessionId}>
      <Pressable
        dir="auto"
        data-chat-name={sessionId}
        aria-label={`Open chat ${title}`}
        // A row this sits in must not toggle too.
        onClick={(event) => {
          event.stopPropagation()
          event.preventDefault()
          openMentionSession(sessionId)
        }}
        // Only the keys that press it: the app's shortcuts go on working.
        onKeyDown={(event) => {
          if (event.key === 'Enter' || event.key === ' ')
            event.stopPropagation()
        }}
        className={cn(
          nameClass,
          'cursor-pointer underline-offset-2 hover:underline focus-visible:underline',
          quiet
            ? 'text-muted-foreground hover:text-ink'
            : 'font-medium text-ink',
        )}
      >
        {title}
      </Pressable>
    </MentionHoverCard>
  )
}
