import {
  ChevronDown,
  FolderPlus,
  Search,
  Server,
  Sidebar,
  SquarePen,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { engineUi } from '@/components/engine/engine-ui'
import { IconButton } from '@/components/ui/IconButton'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import { Pressable } from '@/components/ui/Pressable'
import { EngineIndicator } from '@/components/workspace/EngineIndicator'
import type { ConversationListView } from '@/lib/conversation-view'
import { hoverTitle } from '@/lib/keybindings/registry'
import { cn } from '@/lib/utils'
import {
  CONVERSATION_KINDS,
  type Conversation,
  type ConversationKind,
} from '@/types/chat'

interface AddPlace {
  label: 'New project' | 'Add folder'
  onClick: () => void
}

/**
 * The head of the list as a whole page: on a phone, where the engine is
 * named and switched; in a narrow pane of a desktop, whose window already
 * says the engine, the title alone.
 */
export function ChatListPageHeader({
  phone,
  onSearch,
  onClose,
  options,
}: {
  phone: boolean
  onSearch: () => void
  /** Back to the open chat, in a pane too narrow for both. */
  onClose?: () => void
  /** Group, sort and import. */
  options: ReactNode
}) {
  return (
    <PhoneHeader
      root
      title="Chat"
      {...(phone
        ? {
            leading: (
              <span className="flex size-9 items-center justify-center rounded-md border border-edge bg-card">
                <Server aria-hidden className="size-4.5" />
              </span>
            ),
            subtitle: (
              <>
                <EngineIndicator variant="line" />
                <ChevronDown aria-hidden className="-ml-0.5 size-4 shrink-0" />
              </>
            ),
            onTitleClick: engineUi.openList,
            titleLabel: 'Chat. Switch engine',
          }
        : {})}
      actions={
        <>
          <IconButton
            label="Search chats"
            size="touch"
            tooltip={false}
            onClick={onSearch}
          >
            <Search aria-hidden className="size-5" />
          </IconButton>
          {options}
          {onClose ? (
            <IconButton
              label="Hide chats"
              size="touch"
              tooltip={false}
              onClick={onClose}
            >
              <Sidebar aria-hidden className="size-5" />
            </IconButton>
          ) : null}
        </>
      }
    />
  )
}

const CHIPS: readonly { label: string; kinds: readonly ConversationKind[] }[] =
  [
    { label: 'You', kinds: ['user'] },
    { label: 'All', kinds: CONVERSATION_KINDS },
    { label: 'Automation', kinds: ['automation'] },
    { label: 'E2E', kinds: ['e2e'] },
  ]

/** Whose chats the page lists. E2E shows once the engine has such chats. */
export function ChatListChips({
  conversations,
  view,
  onViewChange,
  add,
}: {
  conversations: readonly Conversation[]
  view: ConversationListView
  onViewChange: (next: ConversationListView) => void
  add?: AddPlace
}) {
  const isOn = (kinds: readonly ConversationKind[]) =>
    kinds.length === view.kinds.length &&
    kinds.every((kind) => view.kinds.includes(kind))
  const chips = CHIPS.filter(
    ({ label, kinds }) =>
      label !== 'E2E' ||
      isOn(kinds) ||
      conversations.some((conversation) => conversation.kind === 'e2e'),
  )
  return (
    <div className="flex shrink-0 items-center gap-1 pt-1 pr-1">
      <fieldset
        aria-label="Chats to show"
        className="chat-list-chips flex min-w-0 flex-1 gap-2 overflow-x-auto pl-4"
      >
        {chips.map(({ label, kinds }) => {
          const on = isOn(kinds)
          return (
            <Pressable
              key={label}
              aria-pressed={on}
              onClick={() => onViewChange({ ...view, kinds: [...kinds] })}
              className="flex h-11 shrink-0 items-center rounded-full"
            >
              <span
                className={cn(
                  'flex h-8 items-center rounded-full border px-3.5 text-sm font-medium',
                  on
                    ? 'border-primary bg-primary text-primary-foreground'
                    : 'border-edge text-ink-faint',
                )}
              >
                {label}
              </span>
            </Pressable>
          )
        })}
      </fieldset>
      {add ? (
        <IconButton
          label={add.label}
          size="touch"
          tooltip={false}
          onClick={add.onClick}
          className="shrink-0"
        >
          <FolderPlus aria-hidden className="size-4.5" />
        </IconButton>
      ) : null}
    </div>
  )
}

/** The sidebar's one header row: the title, and what the list can do. */
export function ChatListSidebarHeader({
  toggleGutter,
  options,
  add,
  onCreate,
}: {
  /** The pane's collapse toggle ends this row: stop short of it. */
  toggleGutter: boolean
  options: ReactNode
  add?: AddPlace
  onCreate?: () => void
}) {
  return (
    <div
      className={cn(
        'flex h-14 shrink-0 items-center gap-0.5 pl-4.5',
        toggleGutter ? 'pr-11' : 'pr-2',
      )}
    >
      <h2 className="min-w-0 flex-1 truncate text-base font-semibold text-ink">
        Chat
      </h2>
      <nav aria-label="Chat actions" className="flex items-center gap-0.5">
        {add ? (
          <IconButton
            label={add.label}
            size="sm"
            tooltip={
              add.label === 'Add folder'
                ? hoverTitle('Add folder', 'project.add')
                : undefined
            }
            onClick={add.onClick}
          >
            <FolderPlus aria-hidden />
          </IconButton>
        ) : null}
        {options}
        {onCreate ? (
          <IconButton
            label="New chat"
            size="sm"
            tooltip={hoverTitle('New chat', 'chat.new')}
            onClick={onCreate}
          >
            <SquarePen aria-hidden className="text-ink" />
          </IconButton>
        ) : null}
      </nav>
    </div>
  )
}
