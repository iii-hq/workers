import { AppWindow, Sidebar } from '@iii-workers/icons'
import { type ReactNode, useEffect, useState } from 'react'
import { Button } from '@/components/ui/Button'
import { IconButton } from '@/components/ui/IconButton'
import { PageHeader } from '@/components/ui/PageChrome'
import type { ChatWindows } from '@/lib/chat-windows'
import {
  ComposerMayFocus,
  useChatPlace,
  useChatPlaceNote,
  useChatWasCalled,
  useChatWindowNotice,
  useChatWindows,
} from '@/lib/chat-windows-context'
import { takeChatMessage } from '@/lib/trace-links'
import type { Conversation } from '@/types/chat'
import { ChatWindowNotice } from './ChatWindowNotice'
import { ConversationSkeleton } from './ConversationSkeleton'

/** How long a notice about a window stays up. */
export const CHAT_WINDOW_NOTICE_MS = 10_000

const WHERE = {
  opening: 'This chat is on its way to its own window',
  away: 'This chat is in its own window',
  asked: 'This chat is on its way back',
}

/**
 * A chat, unless it is in a window of its own: then this place says so, with
 * the two ways to it. The chat itself is not mounted meanwhile, so nobody
 * writes the same draft in two places. Nor is it as long as what is unsent in
 * it could not be read: an empty composer would save over that.
 */
export function ChatUnlessInItsWindow({
  conversation,
  header = true,
  onClose,
  onBack,
  children,
}: {
  conversation: Pick<Conversation, 'id' | 'title'>
  /** Off where the chat shows without one (a side chat in the side panel). */
  header?: boolean
  onClose?: () => void
  /** Back to the list, in a narrow pane. */
  onBack?: () => void
  children: ReactNode
}) {
  const windows = useChatWindows()
  const place = useChatPlace(conversation.id)
  const note = useChatPlaceNote(conversation.id)
  const called = useChatWasCalled(conversation.id)
  // Whether the chat was elsewhere while this place showed it.
  const [seen, setSeen] = useState({ id: conversation.id, away: false })
  const away = place !== 'here'
  if (seen.id !== conversation.id) setSeen({ id: conversation.id, away })
  else if (away && !seen.away) setSeen({ ...seen, away })
  if (!windows || !away)
    return (
      <ComposerMayFocus value={!seen.away || called}>
        {children}
      </ComposerMayFocus>
    )
  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      data-chat-in-its-window={place}
    >
      {header ? (
        <PageHeader
          title={onBack ? undefined : conversation.title || 'Chat'}
          onClose={onClose}
        >
          {onBack ? (
            <>
              <IconButton label="Show chats" size="sm" onClick={onBack}>
                <Sidebar aria-hidden />
              </IconButton>
              <h2 className="min-w-0 truncate font-sans text-sm font-medium text-ink">
                {conversation.title || 'Chat'}
              </h2>
            </>
          ) : null}
        </PageHeader>
      ) : null}
      {place === 'moving' ? (
        <div className="min-h-0 flex-1 overflow-hidden">
          <ConversationSkeleton />
        </div>
      ) : place === 'unread' ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-4 px-4 text-center font-sans">
          <p role="alert" className="text-base text-ink">
            What is unsent in this chat could not be read.
          </p>
          <Button
            variant="primary"
            onClick={() => windows.tryAgain(conversation.id)}
          >
            Try again
          </Button>
        </div>
      ) : (
        <div className="flex flex-1 flex-col items-center justify-center gap-4 px-4 text-center font-sans">
          <AppWindow aria-hidden className="size-6 text-ink-faint" />
          <div role="status">
            <p className="text-base text-ink">{WHERE[place]}</p>
            {note ? <p className="text-sm text-ink-faint">{note}</p> : null}
          </div>
          <div className="flex flex-wrap justify-center gap-2">
            <Button
              variant="secondary"
              disabled={place !== 'away'}
              onClick={() => windows.bringBack(conversation.id)}
            >
              Bring back here
            </Button>
            <Button
              variant="primary"
              disabled={place !== 'away'}
              onClick={() =>
                windows.open(conversation.id, takeChatMessage(conversation.id))
              }
            >
              Show window
            </Button>
          </div>
        </div>
      )}
    </section>
  )
}

/** What went wrong with a window, until it is read or old. */
export function ChatWindowsNotice({ windows }: { windows: ChatWindows }) {
  const notice = useChatWindowNotice(windows)
  useEffect(() => {
    if (notice === null) return
    const timer = window.setTimeout(windows.clearNotice, CHAT_WINDOW_NOTICE_MS)
    return () => window.clearTimeout(timer)
  }, [notice, windows])
  return (
    <div role="alert">
      {notice === null ? null : (
        <ChatWindowNotice onDismiss={windows.clearNotice}>
          {notice}
        </ChatWindowNotice>
      )}
    </div>
  )
}
