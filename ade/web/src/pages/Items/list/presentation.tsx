// From T3 Code (MIT), see ade/NOTICE.
import {
  CircleCheck,
  CircleDot,
  CircleX,
  GitMerge,
  GitPullRequest,
  GitPullRequestDraft,
  type IconComponent,
  Lock,
  TriangleAlert,
  UserRound,
  UserX,
} from '@iii-workers/icons'
import {
  Children,
  type CSSProperties,
  isValidElement,
  type ReactNode,
} from 'react'
import { Avatar, AvatarFallback, AvatarImage } from '@/components/shadcn/avatar'
import { useRelativeClock } from '@/hooks/use-relative-clock'
import { formatRelative } from '@/lib/relative-age'
import { cn } from '@/lib/utils'
import type { Item, ItemLabel, Person, StateCategory } from '../types'
import { Hint } from './hint'
import './item-list.css'

export interface Look {
  label: string
  tone: string
  Icon: IconComponent
}

const PULL_REQUEST_STATES: Record<StateCategory, Look> = {
  open: { label: 'Open', tone: 'text-ok', Icon: GitPullRequest },
  draft: { label: 'Draft', tone: 'text-ink-faint', Icon: GitPullRequestDraft },
  closed: { label: 'Closed', tone: 'text-alert', Icon: CircleX },
  merged: { label: 'Merged', tone: 'text-glyph-purple', Icon: GitMerge },
}

/** An issue that is done wears the tone of a merged pull request. */
const ISSUE_STATES: Record<StateCategory, Look> = {
  open: { label: 'Open', tone: 'text-ok', Icon: CircleDot },
  draft: { label: 'Draft', tone: 'text-ink-faint', Icon: CircleDot },
  closed: { label: 'Closed', tone: 'text-glyph-purple', Icon: CircleCheck },
  merged: { label: 'Merged', tone: 'text-glyph-purple', Icon: CircleCheck },
}

/** The state's look, under the service's own name for it. */
export function stateLook({ kind, state }: Pick<Item, 'kind' | 'state'>): Look {
  const look = (kind === 'issue' ? ISSUE_STATES : PULL_REQUEST_STATES)[
    state.category
  ]
  return state.name ? { ...look, label: state.name } : look
}

export function StateGlyph({
  item,
  className,
}: {
  item: Pick<Item, 'kind' | 'state'>
  className?: string
}) {
  const { label, tone, Icon } = stateLook(item)
  return (
    <Hint label={label} className="shrink-0">
      <Icon
        role="img"
        aria-label={label}
        className={cn('size-4 shrink-0', tone, className)}
      />
    </Hint>
  )
}

/** Only an open one can be in the way of its base; `null` otherwise. */
export function conflictOf(
  item: Pick<Item, 'state' | 'merge' | 'branch'>,
): string | null {
  const { category } = item.state
  if (item.merge?.state !== 'conflict') return null
  if (category !== 'open' && category !== 'draft') return null
  return item.branch?.base
    ? `Conflicts with ${item.branch.base}`
    : 'Has conflicts'
}

export function ConflictGlyph({
  item,
  className,
}: {
  item: Pick<Item, 'state' | 'merge' | 'branch'>
  className?: string
}) {
  const label = conflictOf(item)
  if (!label) return null
  return (
    <Hint label={label} className="shrink-0">
      <TriangleAlert
        role="img"
        aria-label={label}
        className={cn('size-4 shrink-0 text-alert', className)}
      />
    </Hint>
  )
}

/** The same on a row's state glyph, where a second glyph has no room. */
export function ConflictDot({
  item,
}: {
  item: Pick<Item, 'state' | 'merge' | 'branch'>
}) {
  const label = conflictOf(item)
  if (!label) return null
  return (
    <Hint label={label}>
      <span
        role="img"
        aria-label={label}
        className="size-2 rounded-full bg-alert ring-2 ring-background"
      />
    </Hint>
  )
}

/** How the reviews stand; `none` has nothing to say. */
export function reviewLook(
  state: NonNullable<Item['review']>['state'],
): Look | null {
  switch (state) {
    case 'approved':
      return { label: 'Approved', tone: 'text-ok', Icon: CircleCheck }
    case 'changes_requested':
      return { label: 'Changes requested', tone: 'text-warn', Icon: UserX }
    case 'waiting':
      return {
        label: 'Review required',
        tone: 'text-ink-faint',
        Icon: UserRound,
      }
    case 'none':
      return null
  }
}

const HEX = /^#?([0-9a-f]{6})$/i

/** A service's label in its own colour, mixed so that it stays readable. */
export function LabelChip({
  label,
  className,
  children,
}: {
  label: ItemLabel
  className?: string
  children?: ReactNode
}) {
  const hex = HEX.exec(label.color ?? '')?.[1]
  return (
    <span
      className={cn(
        'inline-flex h-4.5 min-w-0 max-w-40 shrink items-center gap-1 rounded-sm px-1.5 text-meta font-medium',
        hex ? 'item-label' : 'bg-surface text-ink-faint',
        className,
      )}
      style={hex ? ({ '--label': `#${hex}` } as CSSProperties) : undefined}
    >
      <span dir="auto" className="truncate">
        {label.name}
      </span>
      {children}
    </span>
  )
}

export function PersonAvatar({
  person,
  className,
}: {
  person?: Person | null
  className?: string
}) {
  return (
    <Avatar aria-hidden className={cn('size-4', className)}>
      {person?.avatar_url ? (
        <AvatarImage src={person.avatar_url} alt="" loading="lazy" />
      ) : null}
      <AvatarFallback>
        <span className="text-meta font-medium">
          {[...(person?.name ?? '?')][0]?.toUpperCase()}
        </span>
      </AvatarFallback>
    </Avatar>
  )
}

/** Picture and name. */
export function PersonLabel({
  person,
  className,
  nameClassName,
}: {
  person?: Person | null
  className?: string
  nameClassName?: string
}) {
  // Left out by the service: it isn't known why.
  const { id, name } = person ?? { id: '', name: 'Unknown account' }
  return (
    <Hint
      label={id && id !== name ? `${name} (${id})` : name}
      className={cn('min-w-0 items-center gap-1', className)}
    >
      <PersonAvatar person={person} />
      <span dir="auto" className={cn('truncate', nameClassName)}>
        {name}
      </span>
    </Hint>
  )
}

const COUNT = new Intl.NumberFormat('en-US')

export function SizeStat({
  size,
  className,
}: {
  size: { additions?: number | null; deletions?: number | null }
  className?: string
}) {
  const { additions, deletions } = size
  if (additions == null || deletions == null) return null
  if (additions === 0 && deletions === 0) return null
  return (
    <span
      role="img"
      aria-label={`${COUNT.format(additions)} lines added, ${COUNT.format(deletions)} removed`}
      className={cn(
        'inline-flex shrink-0 items-baseline gap-1 font-mono tabular-nums',
        className,
      )}
    >
      <span className="text-diff-addition">+{COUNT.format(additions)}</span>
      <span className="text-diff-deletion">
        -{COUNT.format(deletions)}
      </span>
    </span>
  )
}

export function PrivateMark({ className }: { className?: string }) {
  return (
    <Hint label="Private" className="shrink-0">
      <Lock
        role="img"
        aria-label="Private"
        className={cn('size-4 shrink-0 text-ink-faint', className)}
      />
    </Hint>
  )
}

/** `3d`, going on by itself. A list passes its one clock as `now`. */
export function Age({
  at,
  now,
  className,
}: {
  at: string
  now?: number
  className?: string
}) {
  return now === undefined ? (
    <TickingAge at={at} className={className} />
  ) : (
    <time
      dateTime={at}
      className={cn('shrink-0 whitespace-nowrap tabular-nums', className)}
    >
      {formatRelative(Date.parse(at), now)}
    </time>
  )
}

function TickingAge({ at, className }: { at: string; className?: string }) {
  return (
    <Age at={at} now={useRelativeClock(Date.parse(at))} className={className} />
  )
}

/** Facts in one line with a dot between them. */
export function MetaLine({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) {
  return (
    <span className={cn('flex min-w-0 items-center gap-1.5', className)}>
      {Children.toArray(children).flatMap((part, index) =>
        index === 0
          ? part
          : [
              <span
                aria-hidden
                key={`dot:${isValidElement(part) ? part.key : String(part)}`}
                className="shrink-0 text-ink-ghost"
              >
                ·
              </span>,
              part,
            ],
      )}
    </span>
  )
}
