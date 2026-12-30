/*
 * From T3 Code (apps/web/src/components/chat/TimelineUserMessageRow.tsx),
 * adapted. Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { ChevronDown, type LucideIcon } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

/** The one line a folded message shows, and the toggle that opens it: two where
 *  the message (its `@container`) is narrow, who it is and then what it says. */
export function FoldedMessageHeader(props: {
  icon: LucideIcon
  label: string
  /** A generic label (not a chat's title) never truncates. */
  fitLabel?: boolean
  summary: string
  expanded: boolean
  onToggle: () => void
  /** `label` as a link, which then sits beside the toggle instead of in it. */
  labelLink?: ReactNode
  /** What a folded message offers without opening it. */
  trailing?: ReactNode
}) {
  const Icon = props.icon
  const icon = (
    <Icon
      aria-hidden
      className="size-4 shrink-0 stroke-2 text-muted-foreground"
    />
  )
  const labelClassName = cn(
    'text-muted-foreground',
    props.fitLabel === true
      ? 'shrink-0'
      : 'min-w-0 truncate @lg:max-w-1/2 @lg:shrink-0',
  )
  return (
    <div
      className={cn(
        'relative flex w-full min-w-0 items-center gap-1.5 pl-3 text-sm',
        props.labelLink && '@max-lg:flex-wrap @max-lg:gap-y-0 @max-lg:pt-2',
      )}
    >
      {props.labelLink ? (
        <>
          {icon}
          <span className={cn(labelClassName, 'relative z-1 flex')}>
            {props.labelLink}
          </span>
        </>
      ) : null}
      <Pressable
        aria-expanded={props.expanded}
        // A message without a summary has its name in the link beside this.
        aria-label={props.labelLink && !props.summary ? props.label : undefined}
        onClick={props.onToggle}
        // Beside a link, it still takes clicks anywhere else on the row.
        className={cn(
          'flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded-2xl py-2 pr-3 text-left text-sm before:absolute before:inset-0',
          props.labelLink
            ? '@max-lg:order-1 @max-lg:basis-full @max-lg:pt-0.5'
            : '@max-lg:flex-wrap @max-lg:gap-y-0.5',
        )}
      >
        {props.labelLink ? null : (
          <>
            {icon}
            <span className={labelClassName} dir="auto">
              {props.label}
            </span>
          </>
        )}
        {/* Mentioned macOS paths can be NFD; compose them like the body. */}
        <span
          className={cn(
            'min-w-0 flex-1 truncate',
            !props.labelLink && '@max-lg:order-1 @max-lg:basis-full',
          )}
          dir="auto"
        >
          {props.summary.normalize('NFC')}
        </span>
        <ChevronDown
          aria-hidden
          className={cn(
            'ms-auto size-4 shrink-0 text-muted-foreground transition-transform',
            props.expanded && 'rotate-180',
          )}
        />
      </Pressable>
      {props.trailing ? (
        <span className="relative z-1 mr-1 ms-auto flex shrink-0">
          {props.trailing}
        </span>
      ) : null}
    </div>
  )
}
