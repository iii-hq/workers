import { ChevronRight } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { type BackgroundItem, chipLabel, itemTone } from './background-items'
import './background.css'

/**
 * The second line of the call that left something running (§3.4): "Running
 * in background · shell 2", then how it ended ("Exited 0 · 4m 00s"). It
 * opens the same live view as the tray's row.
 */
export function BackgroundCallLine({
  item,
  label = chipLabel(item),
  action,
  onOpen,
  children,
  ...hooks
}: {
  item: BackgroundItem
  label?: string
  /** The line for who cannot see it. */
  action: string
  onOpen: (id: string) => void
  /** Under the words: the last line it printed. */
  children?: ReactNode
} & { [hook: `data-${string}`]: string | undefined }) {
  return (
    <Pressable
      className="background-line"
      data-tone={itemTone(item)}
      aria-label={action}
      onClick={() => onOpen(item.id)}
      {...hooks}
    >
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="background-line__words">{label}</span>
        {children}
      </span>
      <ChevronRight
        aria-hidden="true"
        className="size-4 shrink-0 text-ink-ghost"
      />
    </Pressable>
  )
}
