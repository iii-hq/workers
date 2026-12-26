/**
 * The symbol of a pull request or an issue, one look wherever it shows: the
 * Context panel's rows and the links in the chat's text.
 */
import { Ban, CircleCheck, CircleDot, GitPullRequest } from '@iii-workers/icons'
import { createContext, type ReactNode, useContext } from 'react'
import { readItemAddress } from '@/lib/item-address'
import {
  isDropped,
  isPageOf,
  isPullRequest,
  type LinkedItem,
  type LinkedItemCategory,
  linkedItemState,
} from '@/lib/linked-items'
import { cn } from '@/lib/utils'

const STATE_COLOR = {
  open: 'green',
  draft: undefined,
  merged: 'purple',
  closed: 'rose',
} as const satisfies Record<LinkedItemCategory, string | undefined>

/** A closed issue is finished work, and wears what a merged request does. */
export function linkedItemLook(item: LinkedItem) {
  const category = item.state?.category
  const color = category && STATE_COLOR[category]
  if (isPullRequest(item)) return { Icon: GitPullRequest, color }
  if (isDropped(item)) return { Icon: Ban, color: undefined }
  if (category === 'closed' || category === 'merged') {
    return { Icon: CircleCheck, color: STATE_COLOR.merged }
  }
  return { Icon: CircleDot, color }
}

const COLOR_CLASS = {
  green: 'text-glyph-green',
  purple: 'text-glyph-purple',
  rose: 'text-glyph-rose',
} as const

/** What the chat is linked to, for the links in its messages. */
export const LinkedItemsContext = createContext<readonly LinkedItem[]>([])

/**
 * What a link to a pull request or an issue shows: its symbol in front, and
 * for one that is linked to the chat the colour of its state, with its title
 * and state in words for whoever points at the link or hears it.
 */
export function useItemLink(href: string | undefined): {
  mark: ReactNode
  description?: string
} {
  const items = useContext(LinkedItemsContext)
  if (!href) return { mark: null }
  const item = items.find((linked) => isPageOf(linked, href))
  const kind = item?.kind ?? readItemAddress(href)?.kind
  if (kind !== 'pull_request' && kind !== 'issue') return { mark: null }
  const { Icon, color } = item
    ? linkedItemLook(item)
    : {
        Icon: kind === 'pull_request' ? GitPullRequest : CircleDot,
        color: undefined,
      }
  const words = item && [item.title, linkedItemState(item)].filter(Boolean)
  return {
    mark: (
      <span
        aria-hidden
        className={cn(
          'chat-link-mark',
          color ? COLOR_CLASS[color] : 'text-ink-faint',
        )}
      >
        <Icon className="size-4" />
      </span>
    ),
    description: words?.join(', ') || undefined,
  }
}
