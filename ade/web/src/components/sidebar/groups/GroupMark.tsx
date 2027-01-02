import type { CSSProperties } from 'react'
import { type ChatGroup, chatGroupColor } from '@/lib/chat-groups'
import { cn } from '@/lib/utils'

/** The same project colour for the mark and each item of the group. */
export function groupTint(group: Pick<ChatGroup, 'color'>) {
  const color = chatGroupColor(group)
  if (!color) return undefined
  return {
    'data-group-color': color,
    style: {
      '--group-tint': `var(--color-project-${color}-bottom)`,
    } as CSSProperties,
  }
}

/** A group's letters or emoji on its colour, or its colour alone. */
export function GroupMark({
  group,
  className,
}: {
  group: Pick<ChatGroup, 'icon' | 'color'>
  className?: string
}) {
  const tint = groupTint(group)
  if (!group.icon && !tint) return null
  return (
    <span
      aria-hidden
      {...tint}
      className={cn(
        'inline-flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-sm px-0.5 font-inter text-meta leading-none font-semibold text-ink',
        !tint
          ? 'bg-muted'
          : group.icon
            ? 'bg-(--group-tint)/30'
            : 'bg-(--group-tint)',
        className,
      )}
    >
      {group.icon}
    </span>
  )
}
