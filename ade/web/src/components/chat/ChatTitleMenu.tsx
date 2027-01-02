import { ChevronDown } from '@iii-workers/icons'
import { type RefObject, useState } from 'react'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ConversationRowMenu } from '@/components/sidebar/ConversationRowMenu'
import { ChatMenuContent } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import { isChildSession } from '@/lib/archive-calls'
import { type ArchiveHold, archiveHolds } from '@/lib/archive-hold'
import type { SettleView } from '@/lib/chat-settled'
import { approvalHolds } from '@/lib/chat-snooze'
import type { Conversation } from '@/types/chat'
import type { SettleActions } from './use-settle-actions'
import type { SnoozeActions } from './use-snooze-actions'

export interface ChatTitleActions {
  conversations: readonly Conversation[]
  pinned: boolean
  /** The keys for this chat work in its pane. */
  keys: boolean
  archived: boolean
  archiveInEngine: boolean
  onTogglePin: (id: string) => void
  onArchive: (id: string, hold?: ArchiveHold) => void
  snooze: SnoozeActions
  asleep: boolean
  settle: SettleActions
  view: SettleView
}

/** The list can be a screen away. Use the open chat's palette actions here too. */
export function ChatTitleMenu({
  conversation,
  title,
  onDetails,
  triggerRef,
  actions: {
    conversations,
    pinned,
    keys,
    archived,
    archiveInEngine,
    onTogglePin,
    onArchive,
    snooze,
    asleep,
    settle,
    view,
  },
}: {
  conversation: Conversation
  title: string
  onDetails: () => void
  triggerRef: RefObject<HTMLButtonElement | null>
  actions: ChatTitleActions
}) {
  const [open, setOpen] = useState(false)
  const { id } = conversation
  // Look through the chats below this one only while the menu is open.
  const hold =
    open && !archived && archiveInEngine
      ? archiveHolds(conversations).get(id)
      : undefined
  const approval =
    open &&
    !archived &&
    snooze.available &&
    approvalHolds(conversations).has(id)
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger
        // The first click opens the menu at once: nobody waits for a second one.
        onDoubleClick={() => {
          setOpen(false)
          onDetails()
        }}
        render={
          <Pressable
            ref={triggerRef}
            className="group/title flex h-control-md max-w-full cursor-pointer items-center text-left pointer-coarse:h-control-touch"
          />
        }
      >
        <span className="flex min-w-0 items-center gap-1">
          <span className="truncate">{title}</span>
          <ChevronDown
            aria-hidden
            className="size-4 shrink-0 text-ink-faint opacity-0 group-hover/title:opacity-100 group-focus-visible/title:opacity-100 group-aria-expanded/title:opacity-100 pointer-coarse:opacity-100"
          />
        </span>
      </DropdownMenuTrigger>
      <ChatMenuContent data-row-menu="" align="start">
        <ConversationRowMenu
          keys={keys && !isChildSession(conversation)}
          conversation={conversation}
          onDetails={onDetails}
          pinned={archived ? undefined : pinned}
          onTogglePin={archived ? undefined : () => onTogglePin(id)}
          snooze={
            !archived && snooze.available
              ? {
                  asleep,
                  hold: approval ? 'Needs your approval first' : undefined,
                  onSnooze: (to, keyboard) =>
                    snooze.snooze([id], to, { keyboard }),
                  onWake: (keyboard) => snooze.wake([id], { keyboard }),
                }
              : undefined
          }
          settle={
            !archived && settle.available
              ? {
                  ...view,
                  onToggle: (keyboard) =>
                    view.state === 'open'
                      ? settle.settle([id], { keyboard })
                      : settle.reopen([id], { keyboard }),
                }
              : undefined
          }
          archived={archived}
          archivedWith={hold === 'work' ? 'Still working' : undefined}
          onToggleArchive={
            hold === 'work' ? undefined : () => onArchive(id, hold)
          }
        />
      </ChatMenuContent>
    </DropdownMenu>
  )
}
