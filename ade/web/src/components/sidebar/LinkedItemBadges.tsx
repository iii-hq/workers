/*
 * The badges for a chat's linked pull requests and issues. From T3 Code's
 * ThreadStatusIndicators.tsx (MIT, ade/NOTICE).
 * Copyright (c) 2026 T3 Tools Inc.
 *
 * Changed for iii: a badge for several opens its list, where T3 Code opens
 * the thread's panel of linked items, and so does its list's "+45 more". Here
 * that is a section of the Context panel, which only the open chat's own view
 * can bring up: from a row it would take a request through ChatPanel and
 * ChatView that waits until that chat is there. Until then "more" is text.
 */
import { Layers } from '@iii-workers/icons'
import {
  type ComponentProps,
  type ReactNode,
  type SyntheticEvent,
  use,
} from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { isPullRequest, type LinkedItem } from '@/lib/linked-items'
import { cn } from '@/lib/utils'
import type { ConversationBadges } from './conversation-thread'
import {
  IssueList,
  issueLook,
  type Look,
  PullRequestList,
  pullRequestLook,
} from './LinkedItemLists'
import {
  issueBadge,
  type LinkBadge,
  pullRequestBadge,
  pullRequestChains,
} from './linked-item-badge'
import { CloseHoverCard } from './thread-row/ThreadHoverCard'

/** A rest before a list opens, so crossing the sidebar opens none. */
const OPEN_DELAY_MS = 600

const stop = (event: SyntheticEvent) => event.stopPropagation()

/**
 * On a list. It is drawn at the page's root, but its events still reach the
 * chat's row through React: none of them is a click on the chat, a drag of it,
 * or the pointer or the focus resting on it. Keys pass, for the app's shortcuts; the row
 * ignores them.
 */
const APART_FROM_THE_ROW = {
  onClick: stop,
  onDoubleClick: stop,
  onContextMenu: stop,
  onDragStart: stop,
  onPointerDown: stop,
  onPointerOver: stop,
  onFocus: stop,
}

function ListScroll({ children }: { children: ReactNode }) {
  return (
    <div className="max-h-[calc(var(--available-height)-1.25rem)] min-w-0 flex-1 overflow-y-auto overscroll-contain text-xs">
      {children}
    </div>
  )
}

const BADGE =
  'inline-flex items-center gap-0.5 rounded-xs text-xs tabular-nums underline-offset-2 outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50'

/* From the width of an icon and 4rem of key, a wide one grows only into room
   that text beside it leaves over. */
const SIZE = {
  wide: 'min-w-0 max-w-max shrink grow basis-[5.125rem]',
  capped: 'shrink-0',
}

function BadgeButton({
  tone,
  wide,
  ...props
}: Omit<ComponentProps<typeof Pressable>, 'className'> & {
  tone: string
  wide: boolean
}) {
  return (
    <Pressable
      {...props}
      // Base UI's own mark of a tooltip inside another's trigger: the row's card
      // makes way as soon as the pointer is on the badge. `CloseHoverCard`
      // would close it too, but only once the list opens.
      data-base-ui-tooltip-trigger=""
      className={cn(BADGE, wide ? SIZE.wide : SIZE.capped, tone)}
    />
  )
}

/**
 * One badge. It links to its item's own page when it stands for one that has
 * a page, and hovering shows it. Otherwise it opens its list: a click, Enter
 * or a tap does at once, hovering after a rest.
 */
function LinkedItemsBadge({
  badge,
  look: { Icon, tone },
  wide = false,
  sample,
  children,
}: {
  badge: Pick<LinkBadge, 'text' | 'label' | 'item'>
  look: Look
  /** An issue's key takes the room its line has left, before it is cut: it
   *  is what tells neighbouring issues apart. */
  wide?: boolean
  sample: boolean
  children: ReactNode
}) {
  const closeCard = use(CloseHoverCard)
  const url = badge.item?.url
  const control = {
    'aria-label': badge.label,
    'data-linked-badge': '',
    onClick: stop,
    onDoubleClick: stop,
    onPointerDown: stop,
  }
  const face = (
    <>
      <Icon aria-hidden className="size-4 shrink-0" />
      <span className={cn('truncate', !wide && 'max-w-16')}>{badge.text}</span>
    </>
  )
  const className = cn(BADGE, wide ? SIZE.wide : SIZE.capped, tone)
  if (sample) {
    return (
      <span
        role="img"
        aria-label={badge.label}
        data-linked-badge=""
        className={className}
      >
        {face}
      </span>
    )
  }
  if (!url) {
    return (
      <Popover
        onOpenChange={(open) => {
          if (open) closeCard()
        }}
      >
        <PopoverTrigger
          openOnHover
          delay={OPEN_DELAY_MS}
          render={<BadgeButton tone={tone} wide={wide} {...control} />}
        >
          {face}
        </PopoverTrigger>
        <PopoverContent
          side="right"
          align="start"
          aria-label={badge.label}
          className="w-80 max-w-[calc(100vw-2rem)]"
          {...APART_FROM_THE_ROW}
        >
          <ListScroll>{children}</ListScroll>
        </PopoverContent>
      </Popover>
    )
  }
  return (
    <Tooltip>
      <TooltipTrigger
        delay={OPEN_DELAY_MS}
        render={
          <a
            href={url}
            target="_blank"
            rel="noopener noreferrer"
            // A drag that starts here moves the row, not the address.
            draggable={false}
            className={className}
            {...control}
          />
        }
      >
        {face}
      </TooltipTrigger>
      <TooltipContent
        side="right"
        align="start"
        className="w-80 max-w-[calc(100vw-2rem)]"
        {...APART_FROM_THE_ROW}
      >
        <ListScroll>{children}</ListScroll>
      </TooltipContent>
    </Tooltip>
  )
}

/**
 * What a chat is linked to, on its row: a badge for the pull requests and one
 * for the issues, tickets and anything else. One item shows its number or
 * key, several show how many, and a stack its own symbol with how many of it
 * are linked. A `sample` only shows: it links nowhere and opens nothing.
 */
export function linkedItemBadges(
  items: readonly LinkedItem[],
  sample = false,
): ConversationBadges {
  const pullRequests = items.filter(isPullRequest)
  const issues = items.filter((item) => !isPullRequest(item))
  const chains = pullRequestChains(pullRequests)
  const pulls = pullRequestBadge(pullRequests, chains)
  const others = issueBadge(issues)
  return {
    pullRequests: pulls ? (
      <LinkedItemsBadge
        sample={sample}
        badge={pulls}
        look={{
          ...pullRequestLook(pulls.state),
          ...(pulls.stack ? { Icon: Layers } : {}),
        }}
      >
        <PullRequestList chains={chains} />
      </LinkedItemsBadge>
    ) : undefined,
    issues: others ? (
      <LinkedItemsBadge
        sample={sample}
        badge={others}
        look={issueLook(others.state)}
        wide
      >
        <IssueList issues={issues} />
      </LinkedItemsBadge>
    ) : undefined,
    pullRequestList: pulls ? (
      <PullRequestList chains={chains} links={false} />
    ) : undefined,
    label:
      [pulls?.label, others?.label].filter(Boolean).join(', ') || undefined,
  }
}
