// From T3 Code (MIT), see ade/NOTICE.

import { EmptyState } from '@/components/ui/EmptyState'
import { Skeleton } from '@/components/ui/Skeleton'
import { cn } from '@/lib/utils'
import type { ItemKind } from '../types'
import { type EmptyReason, nounOf } from './words'

const TITLES = ['w-3/5', 'w-2/5', 'w-1/2', 'w-2/3', 'w-2/5', 'w-3/5', 'w-1/2']
const FACTS = ['w-2/5', 'w-1/3', 'w-2/5', 'w-1/4', 'w-1/3', 'w-2/5', 'w-1/3']

/** The rows to come. */
export function ListGhost({ caption }: { caption: string }) {
  return (
    <div role="status">
      <p className="sr-only">{caption}</p>
      {TITLES.map((title, index) => (
        <div
          // biome-ignore lint/suspicious/noArrayIndexKey: they never move
          key={index}
          className="flex items-center gap-2 px-3 py-2.5"
        >
          <Skeleton className="size-4" />
          <span className="flex min-w-0 flex-1 flex-col gap-1.5">
            <span className={cn('flex', title)}>
              <Skeleton className="h-4 w-full" />
            </span>
            <span className={cn('flex', FACTS[index])}>
              <Skeleton className="h-3.5 w-full" />
            </span>
          </span>
          <Skeleton className="h-3 w-12" />
        </div>
      ))}
    </div>
  )
}

export function EmptyList({
  kind,
  reason,
  query,
  onClear,
  onLoadMore,
  onRetry,
}: {
  kind: ItemKind
  reason: EmptyReason
  query: string
  onClear: () => void
  /** Only when the services have more. */
  onLoadMore?: () => void
  onRetry: () => void
}) {
  const noun = nounOf(kind)
  const words = query.length > 48 ? `${query.slice(0, 47).trimEnd()}…` : query
  const texts: Record<EmptyReason, { title: string; description: string }> = {
    unread: {
      title: 'Nothing could be read',
      description: `There may well be ${noun}. What went wrong stands above.`,
    },
    partly: {
      title: 'Nothing found where it could be read',
      description: 'Something is missing: what could not be read stands above.',
    },
    no_match: words
      ? {
          title: `Nothing matches “${words}”`,
          description: onLoadMore
            ? 'Nothing loaded so far matches. Load more, or try fewer words or filters.'
            : 'Try fewer words, or take a filter away.',
        }
      : {
          title: 'Nothing matches these filters',
          description: 'Take a filter away to see more.',
        },
    nothing_open: {
      title: `No open ${noun}`,
      description:
        kind === 'issue'
          ? 'What you open or what is assigned to you shows here.'
          : 'What you write, or what waits for your review, shows here.',
    },
  }
  const isError = reason === 'unread' || reason === 'partly'
  return (
    <EmptyState
      {...texts[reason]}
      actions={[
        ...(isError ? [{ label: 'Try again', onClick: onRetry }] : []),
        ...(onLoadMore ? [{ label: 'Load more', onClick: onLoadMore }] : []),
        ...(reason === 'no_match'
          ? [{ label: 'Clear search and filters', onClick: onClear }]
          : []),
      ]}
    />
  )
}
