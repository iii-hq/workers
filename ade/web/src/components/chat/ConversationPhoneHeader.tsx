import {
  ChevronDown,
  Ellipsis,
  Folder,
  GitBranch,
  Hand,
  LoaderCircle,
  MessageSquarePlus,
  PanelRight,
  Settings2,
  SquarePen,
} from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { IconButton } from '@/components/ui/IconButton'
import { PhoneHeader } from '@/components/ui/PhoneHeader'
import type { HarnessEntry } from '@/lib/harnesses'

interface ConversationPhoneHeaderProps {
  title: string
  /** Absent for a chat pinned to its pane: nothing to go back to. */
  onBack?: () => void
  harness: HarnessEntry | null
  working: boolean
  /** The agent stands still on a permission or a question. */
  waiting?: boolean
  /** Said after the title, for a failed chat. */
  failed?: string | null
  folder: string | null
  branch: string | null
  /** Shown in the folder's place: read-only, a named agent. */
  note?: ReactNode
  /** Opens where this chat runs. */
  onPlace?: () => void
  /** The context meter: a worker's own chip, or the built-in ring. */
  meter?: ReactNode
  contextCount: number
  onContext?: () => void
  onNewChat?: () => void
  onSideChat?: () => void
  onDetails?: () => void
  /** Close the pane of a pinned chat. */
  onClose?: () => void
}

/**
 * An open conversation's top bar on a phone: back to the chats, which
 * harness runs it, its name over the folder and branch it works in, the
 * context meter, the context sheet and everything else behind ⋯.
 */
export function ConversationPhoneHeader({
  title,
  onBack,
  harness,
  working,
  waiting = false,
  failed,
  folder,
  branch,
  note,
  onPlace,
  meter,
  contextCount,
  onContext,
  onNewChat,
  onSideChat,
  onDetails,
  onClose,
}: ConversationPhoneHeaderProps) {
  const place = [folder, branch].filter(Boolean).join(', ')
  const menu = Boolean(onNewChat || onSideChat || onDetails || onClose)
  return (
    <PhoneHeader
      onBack={onBack}
      backLabel="Show chats"
      leading={
        harness ? (
          <span
            role="img"
            aria-label={`Harness: ${harness.name}`}
            data-chat-harness-mark={harness.id}
            className="flex items-center"
          >
            <HarnessMark harness={harness} className="size-4" />
          </span>
        ) : null
      }
      title={
        <>
          {waiting ? (
            <Hand aria-hidden className="size-4 shrink-0 text-attention" />
          ) : working ? (
            <LoaderCircle
              aria-hidden
              className="size-4 shrink-0 motion-safe:animate-spin"
            />
          ) : null}
          <h2 className="min-w-0 truncate" title={title}>
            {title}
          </h2>
          <span role="status" className="sr-only">
            {waiting
              ? 'needs you'
              : working
                ? 'working'
                : failed
                  ? 'error'
                  : 'ready'}
          </span>
        </>
      }
      subtitle={
        folder || note ? (
          <>
            {folder ? (
              <>
                <Folder aria-hidden className="size-4 shrink-0" />
                <span className="max-w-[45%] shrink-0 truncate font-mono">
                  {folder}
                </span>
              </>
            ) : null}
            {branch ? (
              <>
                <GitBranch aria-hidden className="size-4 shrink-0" />
                <span className="min-w-0 truncate font-mono">{branch}</span>
              </>
            ) : null}
            {note ? <span className="min-w-0 truncate">{note}</span> : null}
            {onPlace ? (
              <ChevronDown aria-hidden className="size-4 shrink-0" />
            ) : null}
          </>
        ) : null
      }
      onTitleClick={onPlace}
      titleLabel={
        place
          ? `${title}. Runs in ${place}. Change or see details`
          : `${title}. Conversation details`
      }
      actions={
        <>
          {meter}
          {onContext ? (
            <IconButton
              label={
                contextCount > 0 ? `Context, ${contextCount} items` : 'Context'
              }
              data-context-pane-button=""
              size="touch"
              tooltip={false}
              className="relative"
              onClick={onContext}
            >
              <PanelRight aria-hidden className="size-5" />
              {contextCount > 0 ? (
                <span
                  aria-hidden
                  className="absolute top-1 right-0.5 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-meta font-semibold text-primary-foreground tabular-nums"
                >
                  {contextCount > 99 ? '99+' : contextCount}
                </span>
              ) : null}
            </IconButton>
          ) : null}
          {menu ? (
            <DropdownMenu>
              <DropdownMenuTrigger
                render={
                  <IconButton
                    label="Conversation actions"
                    size="touch"
                    tooltip={false}
                  >
                    <Ellipsis aria-hidden className="size-5" />
                  </IconButton>
                }
              />
              <DropdownMenuContent align="end">
                {onNewChat ? (
                  <DropdownMenuItem onClick={onNewChat}>
                    <SquarePen aria-hidden />
                    New chat
                  </DropdownMenuItem>
                ) : null}
                {onSideChat ? (
                  <DropdownMenuItem onClick={onSideChat}>
                    <MessageSquarePlus aria-hidden />
                    Ask in side chat
                  </DropdownMenuItem>
                ) : null}
                {onDetails ? (
                  <DropdownMenuItem onClick={onDetails}>
                    <Settings2 aria-hidden />
                    Conversation details
                  </DropdownMenuItem>
                ) : null}
                {onClose ? (
                  <DropdownMenuItem onClick={onClose}>
                    Close this chat’s pane
                  </DropdownMenuItem>
                ) : null}
              </DropdownMenuContent>
            </DropdownMenu>
          ) : null}
        </>
      }
    />
  )
}
