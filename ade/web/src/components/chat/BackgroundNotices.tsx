import { X } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import {
  dismissBackgroundNotice,
  noticeKey,
  useBackgroundNotices,
} from '@/lib/background-notices'

interface Shown {
  key: string
  chatId: string
  title: string
  state: 'starting' | 'started' | 'draft'
  text: string
  dismiss?: () => void
}

/**
 * Chats that were started in the background, over the head of the chat that
 * took their place, so nothing moves when a notice comes and goes.
 */
export function BackgroundNotices({
  openId,
  onOpen,
}: {
  /** The chat on screen: nothing to open there. */
  openId?: string
  onOpen: (chatId: string) => void
}) {
  const notices = useBackgroundNotices().map((notice): Shown => {
    const { chatId, title, reason, unsure, several } = notice
    const key = noticeKey(notice)
    if (reason !== undefined)
      return {
        key,
        chatId,
        title,
        state: 'draft',
        text: `${unsure ? 'May have been sent' : 'Not sent'}: ${reason}`,
        dismiss: () => dismissBackgroundNotice(key),
      }
    if (several && several.started === undefined)
      return {
        key,
        chatId,
        title,
        state: 'starting',
        text: `Starting ${several.of} chats…`,
      }
    return {
      key,
      chatId,
      title,
      state: 'started',
      text: several
        ? `${several.started} of ${several.of} started in background`
        : 'Started in background',
    }
  })
  return (
    <div
      role="status"
      className="pointer-events-none absolute inset-x-3 top-14 z-20 flex flex-col items-center gap-2"
    >
      {notices.map(({ key, chatId, title, state, text, dismiss }) => (
        <div
          key={key}
          data-background-notice={state}
          className="pointer-events-auto flex max-w-full items-center gap-1 rounded-md border border-border bg-popover py-1 pr-1 pl-3 text-body text-popover-foreground shadow-md"
        >
          <span className="min-w-0" title={title}>
            <span className="block truncate font-medium">{title}</span>
            <span className="line-clamp-4 wrap-anywhere">{text}</span>
          </span>
          {state === 'starting' || chatId === openId ? null : (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                dismissBackgroundNotice(key)
                onOpen(chatId)
              }}
            >
              Open
            </Button>
          )}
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
