import { useRef, useState } from 'react'
import {
  ContextMenu,
  ContextMenuTrigger,
} from '@/components/shadcn/context-menu'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ConversationMenuItems } from '@/components/sidebar/ConversationMenuItems'
import { ChatMenuContent } from '@/components/ui/ChatMenu'
import { Pressable } from '@/components/ui/Pressable'
import { useChatProjects } from '@/hooks/use-chat-projects'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { openMentionSession } from '@/lib/mentions/open-session'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import { ConversationDetailsDialog } from '../ConversationDetailsDialog'
import { type ChatOrigin, chatOriginDescription } from './chat-origin'
import { TouchTarget } from './TouchTarget'
import { useConversationMenu } from './use-conversation-menu'
import { WorkspaceBreadcrumbText } from './WorkspaceBreadcrumb'

/** The chat this one came from: a click opens it, its menu is the list's. */
export function OriginCrumb({
  origin,
  title,
  gone,
  collapsed,
  onRemove,
}: {
  origin: ChatOrigin
  title: string
  /** It was deleted: its last title, and nothing to open. */
  gone: boolean
  /** No room for the title: "…" in its place. */
  collapsed: boolean
  onRemove?: (id: string) => void
}) {
  const ctx = useConversationsCtxOptional()
  // Only a chat this tab holds has a menu; a click loads any other.
  const conversation = gone
    ? undefined
    : (ctx?.conversationRecords ?? ctx?.conversations)?.find(
        (c) => c.id === origin.sessionId,
      )
  const [menuOpen, setMenuOpen] = useState(false)
  const [detailsOpen, setDetailsOpen] = useState(false)
  const buttonRef = useRef<HTMLButtonElement>(null)
  const menu = useConversationMenu(conversation, {
    onOpenDetails: () => setDetailsOpen(true),
    onRemove,
  })
  const text = (
    <>
      <WorkspaceBreadcrumbText
        aria-hidden={gone ? undefined : true}
        dir="auto"
        className={cn(collapsed && 'w-0', gone && 'line-through')}
      >
        {title}
      </WorkspaceBreadcrumbText>
      {collapsed ? (
        <span aria-hidden data-parent-breadcrumb-ellipsis="">
          …
        </span>
      ) : null}
    </>
  )
  if (gone) {
    return (
      <Tooltip>
        <TooltipTrigger
          render={
            <span
              data-origin-crumb=""
              className="inline-flex min-w-0 max-w-full items-center"
            />
          }
        >
          {text}
          <span className="sr-only"> (deleted)</span>
        </TooltipTrigger>
        <TooltipContent side="bottom">{title} was deleted</TooltipContent>
      </Tooltip>
    )
  }
  const description = chatOriginDescription(origin.kind, title)
  return (
    <ContextMenu
      open={menuOpen}
      onOpenChange={setMenuOpen}
      disabled={menu === null}
    >
      <ContextMenuTrigger className="inline-flex min-w-0 max-w-full">
        <Tooltip>
          <TooltipTrigger
            render={
              <Pressable
                ref={buttonRef}
                data-origin-crumb=""
                data-abandons-rename=""
                aria-label={description}
                // The end of a long press clicks too.
                onClick={() =>
                  !menuOpen && openMentionSession(origin.sessionId)
                }
                className="relative inline-flex min-w-0 max-w-full cursor-pointer items-center rounded-sm text-muted-foreground transition-colors hover:text-foreground"
              />
            }
          >
            <TouchTarget />
            {text}
          </TooltipTrigger>
          <TooltipContent side="bottom">{description}</TooltipContent>
        </Tooltip>
      </ContextMenuTrigger>
      {menu && conversation ? (
        <>
          <ChatMenuContent data-row-menu="" className="min-w-44">
            <ConversationMenuItems {...menu} />
          </ChatMenuContent>
          <OriginDetails
            conversation={conversation}
            open={detailsOpen}
            onOpenChange={setDetailsOpen}
            returnFocusTo={buttonRef}
          />
        </>
      ) : null}
    </ContextMenu>
  )
}

/** The parent's "Conversation details", as its row in the list opens it. */
function OriginDetails({
  conversation,
  open,
  onOpenChange,
  returnFocusTo,
}: {
  conversation: Conversation
  open: boolean
  onOpenChange: (open: boolean) => void
  returnFocusTo: React.RefObject<HTMLButtonElement | null>
}) {
  const ctx = useConversationsCtxOptional()
  const real = ctx?.backend?.id === 'real'
  const { available, projects } = useChatProjects(real)
  const caps = useChatCapabilities(real)
  const settings = useChatSettings(real)
  if (!ctx) return null
  return (
    <ConversationDetailsDialog
      open={open}
      conversation={conversation}
      onOpenChange={onOpenChange}
      onSave={(draft) => ctx.saveDetails(conversation.id, draft)}
      returnFocusTo={returnFocusTo}
      projects={available && !conversation.parentId ? projects : undefined}
      agentSwitch={caps.setDescription && settings.agentWrites}
      conversations={ctx.conversations}
    />
  )
}
