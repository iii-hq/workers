import { X } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import {
  dismissBackgroundNotice,
  useBackgroundNotices,
} from '@/lib/background-notices'

interface Shown {
  chatId: string
  title: string
  state: 'started' | 'waits' | 'draft' | 'asks'
  text: string
  dismiss?: () => void
}

/**
 * Chats that were started in the background, over the head of the chat that
 * took their place, so nothing moves when a notice comes and goes.
 */
export function BackgroundNotices({
  onOpen,
}: {
  onOpen: (chatId: string) => void
}) {
  const notices: Shown[] = useBackgroundNotices().map(
    ({ chatId, title, reason, unsure, waits, asks, holds }) => {
      if (asks !== undefined)
        return {
          chatId,
          title,
          state: 'asks' as const,
          text: `${asks} waits for your answer there.${holds ? ' The message goes out after it.' : ''}`,
          dismiss: () => dismissBackgroundNotice(chatId),
        }
      return reason === undefined
        ? {
            chatId,
            title,
            state: 'started' as const,
            text: 'Started in background',
          }
        : {
            chatId,
            title,
            state: waits ? ('waits' as const) : ('draft' as const),
            text: `${waits ? 'Waits for you' : unsure ? 'May have been sent' : 'Not sent'}: ${reason}`,
            dismiss: () => dismissBackgroundNotice(chatId),
          }
    },
  )
  return (
    <div
      role="status"
      className="pointer-events-none absolute inset-x-3 top-14 z-20 flex flex-col items-center gap-2"
    >
      {notices.map(({ chatId, title, state, text, dismiss }) => (
        <div
          key={chatId}
          data-background-notice={state}
          className="pointer-events-auto flex max-w-full items-center gap-1 rounded-md border border-border bg-popover py-1 pr-1 pl-3 text-body text-popover-foreground shadow-md"
        >
          <span className="min-w-0" title={title}>
            <span className="block truncate font-medium">{title}</span>
            <span className="line-clamp-4 wrap-anywhere">{text}</span>
          </span>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              // A question is there until somebody has answered it.
              if (state !== 'asks') dismissBackgroundNotice(chatId)
              onOpen(chatId)
            }}
          >
            Open
          </Button>
          {dismiss ? (
            <IconButton
              label="Dismiss notice"
              tooltip={false}
              size="sm"
              onClick={dismiss}
            >
              <X aria-hidden />
            </IconButton>
          ) : null}
        </div>
      ))}
    </div>
  )
}
