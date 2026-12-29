import { ChevronDown } from '@iii-workers/icons'
import { type RefObject, useState } from 'react'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ConversationRowMenu } from '@/components/sidebar/ConversationRowMenu'
import { useArchiveConfirmation } from '@/components/sidebar/use-archive-confirmation'
import { useUndoableList } from '@/components/sidebar/use-undoable-list'
import { ChatMenuContent } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import { archiveHolds } from '@/lib/archive-hold'
import { useChatListArrangement } from '@/lib/chat-list-arrangement'
import type { SettleView } from '@/lib/chat-settled'
import { approvalHolds } from '@/lib/chat-snooze'
import type { usePinnedConversations } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'
import type { SettleActions } from './use-settle-actions'
import type { SnoozeActions } from './use-snooze-actions'

export interface ChatTitleActions {
  conversations: readonly Conversation[]
  pins: ReturnType<typeof usePinnedConversations>
  archive: ArchivedConversations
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
  actions: { conversations, pins, archive, snooze, asleep, settle, view },
}: {
  conversation: Conversation
  title: string
  onDetails: () => void
  triggerRef: RefObject<HTMLButtonElement | null>
  actions: ChatTitleActions
}) {
  const [open, setOpen] = useState(false)
  const filing = useChatListArrangement()
  const undoable = useUndoableList(
    pins,
    filing,
    archive.available === false ? undefined : archive,
    settle,
  )
  const confirmation = useArchiveConfirmation(undoable.archive)
  const { id } = conversation
  const archived =
    filing.archivedChats.has(id) || archive.chats.some((c) => c.id === id)
  // Look through the chats below this one only while the menu is open.
  const hold =
    open && !archived && archive.available !== false
      ? archiveHolds(conversations).get(id)
      : undefined
  const approval =
    open && !archived && snooze.available && approvalHolds(conversations).has(id)
  return (
    <>
      <DropdownMenu open={open} onOpenChange={setOpen}>
        <DropdownMenuTrigger
          render={
            <Pressable
              ref={triggerRef}
              className="group/title flex h-control-md max-w-full cursor-pointer items-center gap-1 rounded-sm text-left focus-visible:ring-inset pointer-coarse:h-control-touch"
            />
          }
        >
          <span className="truncate">{title}</span>
          <ChevronDown
            aria-hidden
            className="size-4 shrink-0 text-ink-faint opacity-0 group-hover/title:opacity-100 group-focus-visible/title:opacity-100 group-aria-expanded/title:opacity-100 pointer-coarse:opacity-100"
          />
        </DropdownMenuTrigger>
        <ChatMenuContent data-row-menu="" align="start">
          <ConversationRowMenu
            conversation={conversation}
            onDetails={onDetails}
            pinned={archived ? undefined : pins.pinned.has(id)}
            onTogglePin={archived ? undefined : () => undoable.pin(id)}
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
              hold === 'work'
                ? undefined
                : () =>
                    hold === 'asks'
                      ? confirmation.ask(id, title)
                      : undoable.archive(id)
            }
          />
        </ChatMenuContent>
      </DropdownMenu>
      {confirmation.dialog}
    </>
  )
}
