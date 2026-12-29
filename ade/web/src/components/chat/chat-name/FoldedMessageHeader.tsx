/*
 * From T3 Code (apps/web/src/components/chat/TimelineUserMessageRow.tsx),
 * adapted. Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { ChevronDown, type LucideIcon } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

/** The one line a folded message shows, and the toggle that opens it. */
export function FoldedMessageHeader(props: {
  icon: LucideIcon
  label: string
  /** Who it is in full, under the pointer: the icon alone says what kind. */
  labelTitle?: string
  /** A generic label (not a chat's title) never truncates. */
  fitLabel?: boolean
  summary: string
  expanded: boolean
  onToggle: () => void
  /** `label` as a link, which then sits beside the toggle instead of in it. */
  labelLink?: ReactNode
}) {
  const Icon = props.icon
  const icon = (
    <Icon
      aria-hidden
      className="size-4 shrink-0 stroke-2 text-muted-foreground"
    />
  )
  const labelClassName = cn(
    'shrink-0 text-muted-foreground',
    props.fitLabel !== true && 'max-w-1/2 truncate',
  )
  return (
    <div
      className={cn(
        'relative flex w-full min-w-0 items-center gap-1.5 text-sm',
        props.labelLink && 'pl-3',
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
        data-message-action="toggle"
        aria-expanded={props.expanded}
        // A message without a summary has its name in the link beside this.
        aria-label={props.labelLink && !props.summary ? props.label : undefined}
        onClick={props.onToggle}
        // Beside a link, it still takes clicks anywhere else on the row.
        className={cn(
          'flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded-2xl py-2 pr-3 text-left text-sm',
          props.labelLink ? 'before:absolute before:inset-0' : 'pl-3',
        )}
      >
        {props.labelLink ? null : (
          <>
            {icon}
            <span
              className={labelClassName}
              dir="auto"
              title={props.labelTitle}
            >
              {props.label}
            </span>
          </>
        )}
        {/* Mentioned macOS paths can be NFD; compose them like the body. */}
        <span className="min-w-0 flex-1 truncate" dir="auto">
          {props.summary.normalize('NFC')}
        </span>
        <ChevronDown
          aria-hidden
          className={cn(
            'size-3.5 shrink-0 text-muted-foreground transition-transform',
            props.expanded && 'rotate-180',
          )}
        />
      </Pressable>
    </div>
  )
}
