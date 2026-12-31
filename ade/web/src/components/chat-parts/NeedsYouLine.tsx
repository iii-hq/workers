import { CircleAlert } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ChatMenuContent, ChatMenuItem } from '@/components/ui/ChatMenu'
import type { Conversation } from '@/types/chat'

/**
 * The chats that wait for the person, above a list a worker draws: always
 * there while any does, whatever that list shows.
 */
export function NeedsYouLine({
  waiting,
  conversations,
  narrow = false,
  onSelect,
}: {
  waiting: ReadonlySet<string>
  conversations: readonly Conversation[]
  narrow?: boolean
  onSelect: (id: string) => void
}) {
  const chats = conversations.filter((c) => waiting.has(c.id))
  if (chats.length === 0) return null
  const line = (
    <>
      <CircleAlert className="text-warn" aria-hidden />
      <span className="min-w-0 truncate">
        {chats.length === 1
          ? '1 chat needs you'
          : `${chats.length} chats need you`}
      </span>
    </>
  )
  const look = {
    variant: 'muted',
    size: narrow ? 'touch' : 'default',
    className: 'mx-2 mb-1 justify-start',
  } as const
  if (chats.length === 1)
    return (
      <Button
        {...look}
        title={chats[0].title}
        onClick={() => onSelect(chats[0].id)}
      >
        {line}
      </Button>
    )
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button {...look} />}>
        {line}
      </DropdownMenuTrigger>
      <ChatMenuContent align="start">
        {chats.map((chat) => (
          <ChatMenuItem key={chat.id} onClick={() => onSelect(chat.id)}>
            {chat.title || 'New chat'}
          </ChatMenuItem>
        ))}
      </ChatMenuContent>
    </DropdownMenu>
  )
}
