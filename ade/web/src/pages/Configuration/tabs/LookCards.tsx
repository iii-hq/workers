import type { KeyboardEvent, ReactNode } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

export interface LookCard {
  key: string
  title: string
  /** Whose it is, where that isn't plain. */
  note?: string
  preview: ReactNode
}

/**
 * Looks to choose from, each with a small picture, as a radio group: the arrow
 * keys move the choice, and it shows at once.
 */
export function LookCards({
  label,
  looks,
  at,
  onChoose,
  onPoint,
  children,
}: {
  label: string
  looks: readonly LookCard[]
  /** The chosen one; -1 for none of them. */
  at: number
  onChoose: (index: number) => void
  /** The one under the mouse, `null` once it left them all. */
  onPoint?: (index: number | null) => void
  children?: ReactNode
}) {
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const forward = event.key === 'ArrowRight' || event.key === 'ArrowDown'
    const back = event.key === 'ArrowLeft' || event.key === 'ArrowUp'
    // Alt and an arrow is the browser's way back.
    if (event.altKey || event.ctrlKey || event.metaKey) return
    if (!forward && !back) return
    event.preventDefault()
    const cards = [
      ...event.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]'),
    ]
    // From the card with the focus: one that couldn't be chosen has it all the
    // same.
    const from = Math.max(
      0,
      cards.findIndex((card) => card === event.target),
    )
    const next = (from + (forward ? 1 : -1) + looks.length) % looks.length
    onChoose(next)
    cards[next]?.focus()
  }

  return (
    <div
      role="radiogroup"
      aria-label={label}
      onKeyDown={onKeyDown}
      onPointerLeave={onPoint ? () => onPoint(null) : undefined}
      className="grid w-full grid-cols-[repeat(auto-fill,minmax(7.5rem,1fr))] gap-3"
    >
      {looks.map(({ key, title, note, preview }, index) => (
        <Pressable
          key={key}
          role="radio"
          aria-checked={index === at}
          tabIndex={index === Math.max(0, at) ? 0 : -1}
          onClick={() => onChoose(index)}
          onPointerEnter={(event) => {
            if (event.pointerType === 'mouse') onPoint?.(index)
          }}
          className={cn(
            'flex min-w-0 flex-col gap-2 rounded-xl border p-1.5 text-left text-sm hover:bg-surface-hover',
            index === at
              ? 'border-ink bg-surface-selected text-ink'
              : 'border-border text-ink-faint',
          )}
        >
          {preview}
          <span className="flex min-w-0 flex-wrap items-baseline gap-x-1.5 px-1 pb-0.5">
            <span className="max-w-full truncate">
              <bdi>{title}</bdi>
            </span>
            {note ? (
              <span className="shrink-0 text-xs text-ink-ghost">{note}</span>
            ) : null}
          </span>
        </Pressable>
      ))}
      {children}
    </div>
  )
}
