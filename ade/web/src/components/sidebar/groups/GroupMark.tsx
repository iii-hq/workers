import type { CSSProperties } from 'react'
import { type ChatGroup, chatGroupColor } from '@/lib/chat-groups'
import { cn } from '@/lib/utils'

/** A group's letters or emoji on its colour, or its colour alone. */
export function GroupMark({
  group,
  className,
}: {
  group: Pick<ChatGroup, 'icon' | 'color'>
  className?: string
}) {
  const color = chatGroupColor(group)
  if (!group.icon && !color) return null
  return (
    <span
      aria-hidden
      data-group-color={color}
      style={
        color
          ? ({
              '--group-tint': `var(--color-project-${color}-bottom)`,
            } as CSSProperties)
          : undefined
      }
      className={cn(
        'inline-flex h-4.5 min-w-4.5 shrink-0 items-center justify-center rounded-sm px-0.5 font-inter text-meta leading-none font-semibold text-ink',
        !color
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
