import { useEffect, useState } from 'react'
import { Button } from '@/components/ui/Button'
import { PageHeader } from '@/components/ui/PageChrome'
import { Markdown } from '@/lib/markdown'
import type { SavedMessage } from '@/lib/saved-copy/chat'
import type { Saved, SavedCopy } from '@/lib/saved-copy/store'
import { shortAge } from '@/lib/short-age'
import { ConversationSkeleton } from './ConversationSkeleton'

/** The end of a chat from the last visit. */
export type SavedEnd = Saved<SavedMessage[]>

/** Read once for the chat a pane is waiting for or shows; `null` without one,
 * and as soon as `copy` may not be shown any more. */
export function useSavedEnd(
  copy: SavedCopy | null | undefined,
  sessionId: string | null | undefined,
): SavedEnd | null {
  const [read, setRead] = useState<{
    copy: SavedCopy
    sessionId: string
    end: SavedEnd | null
  } | null>(null)
  useEffect(() => {
    if (!copy || !sessionId) return setRead(null)
    let active = true
    void copy.readChat<SavedMessage>(sessionId).then((end) => {
      if (active) setRead({ copy, sessionId, end })
    })
    return () => {
      active = false
    }
  }, [copy, sessionId])
  return read && read.copy === copy && read.sessionId === sessionId
    ? read.end
    : null
}

/**
 * Stands where a chat is still loading: its end from the last visit, to read,
 * or the skeleton. It is a copy, so its messages are inert: nothing in them
 * can be pressed, and a screen reader waits for the chat itself.
 */
export function SavedChat({ end }: { end?: SavedEnd | null }) {
  if (!end) return <ConversationSkeleton />
  const age = shortAge(end.savedAt)
  return (
    <div data-saved-chat="" className="relative h-full">
      {/* Reversed, so it opens at its end without a script. */}
      <div className="pointer-events-auto flex h-full flex-col-reverse overflow-y-auto px-3 py-5 @2xl:px-6 @2xl:py-7 @5xl:px-9 @5xl:py-8">
        <div
          inert
          className="chat-message-stack mx-auto mb-auto flex w-full max-w-180 flex-col gap-y-6 @2xl:gap-y-8"
        >
          {end.value.map((message) =>
            message.role === 'user' ? (
              <article
                key={message.id}
                className="chat-message flex flex-col items-end"
              >
                <div className="chat-user-row">
                  <div className="chat-user-bubble-wrap">
                    <div className="chat-user-bubble chat-prose break-words">
                      <Markdown>{message.text}</Markdown>
                    </div>
                  </div>
                </div>
              </article>
            ) : (
              <article key={message.id} className="chat-message chat-prose">
                <Markdown>{message.text}</Markdown>
              </article>
            ),
          )}
        </div>
      </div>
      <p
        role="status"
        title="From your last visit. The chat itself is still loading."
        className="pointer-events-auto absolute top-2 right-3 rounded-sm bg-background px-1.5 text-xs text-ink-faint"
      >
        <span className="sr-only">Loading conversation, </span>
        {age === 'now' ? 'saved' : `saved ${age}`}
      </p>
    </div>
  )
}

/** A whole pane of it, while the engine hasn't said yet that the chat is there. */
export function SavedChatPane({
  end,
  title,
  onBack,
  onClose,
  onNewChat,
}: {
  end: SavedEnd
  title: string
  onBack?: () => void
  onClose?: () => void
  onNewChat: () => void
}) {
  return (
    <section className="flex min-h-0 min-w-0 flex-1 flex-col">
      <PageHeader
        title={title}
        actions={
          onBack ? (
            <Button variant="secondary" onClick={onBack}>
              Show chats
            </Button>
          ) : undefined
        }
        onClose={onClose}
      />
      <div className="min-h-0 flex-1 overflow-hidden">
        <SavedChat end={end} />
      </div>
      <footer className="flex items-center justify-center gap-3 px-4 pt-3 pb-5 text-sm text-ink-faint">
        You can write here once the chat has loaded.
        <Button variant="secondary" onClick={onNewChat}>
          New chat
        </Button>
      </footer>
    </section>
  )
}
