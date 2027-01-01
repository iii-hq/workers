/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd: the status slot and the row's small buttons).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the controls come from the list (its pin and ⋯, where T3 has
 * snooze and settle), and stand beside the time where nothing hovers.
 */
import { X } from '@iii-workers/icons'
import type { MouseEvent, ReactNode } from 'react'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import type { SidebarThreadRowProps } from './types'

export const swallow =
  (action?: (keyboard: boolean) => void) => (event: MouseEvent) => {
    event.preventDefault()
    event.stopPropagation()
    action?.(event.detail === 0)
  }

/** One of the row's small marks that is a button, named by its tooltip. */
export function RowButton({
  name,
  label,
  onClick,
  touch = false,
  className,
  children,
}: {
  name: string
  /** What its tooltip says. */
  label: string
  onClick: (event: MouseEvent) => void
  /** Finger-sized; the row's edge cuts what reaches out of it. */
  touch?: boolean
  className?: string
  children: ReactNode
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Pressable
            aria-label={name}
            onClick={onClick}
            onDoubleClick={(event) => event.stopPropagation()}
            className={cn(
              'inline-flex shrink-0 cursor-pointer items-center justify-center rounded-sm text-ink-ghost transition-colors hover:text-ink',
              touch && 'min-h-11 min-w-11',
              className,
            )}
          />
        }
      >
        {children}
      </TooltipTrigger>
      <TooltipContent side="bottom">{label}</TooltipContent>
    </Tooltip>
  )
}

/** The row's top right corner: its status or time, and on hover its controls. */
export function SidebarStatusSlot({
  row,
  children,
}: {
  row: SidebarThreadRowProps
  children: ReactNode
}) {
  const { controls, controlsHeld = false, touch = false } = row
  // On one line, and beside buttons of a finger's size, it would stand where a
  // tap that opens the chat lands: the menu has it there.
  const discard =
    row.variant === 'card' &&
    !touch &&
    row.unsentDraft &&
    row.onDiscardDraft ? (
      <RowButton
        name={`discard the draft of ${row.thread.title}`}
        label="Discard draft"
        touch={touch}
        onClick={(event) => {
          event.stopPropagation()
          row.onDiscardDraft?.(event.detail === 0)
        }}
      >
        <X aria-hidden className="size-4" />
      </RowButton>
    ) : null
  const hasStatusSlotControls = Boolean(controls) || discard !== null
  return (
    <span className="group/sidebar-status-slot relative ml-auto flex h-5 shrink-0 items-center justify-end text-xs">
      <span
        data-row-time=""
        className={cn(
          // With no controls to swap in, the label stays put and hover cannot reflow the title.
          hasStatusSlotControls &&
            !touch &&
            cn(
              'pointer-events-none group-has-[:focus-visible]/sidebar-status-slot:absolute group-has-[:focus-visible]/sidebar-status-slot:right-0 group-has-[:focus-visible]/sidebar-status-slot:opacity-0 group-hover/sidebar-row:absolute group-hover/sidebar-row:right-0 group-hover/sidebar-row:opacity-0',
              // The open menu takes the row's hover, so it holds the label where hover put it.
              controlsHeld && 'absolute right-0 opacity-0',
            ),
          'flex items-center text-ink-faint tabular-nums',
        )}
      >
        {children}
      </span>
      {hasStatusSlotControls ? (
        <span
          data-row-controls=""
          className={cn(
            'flex items-center gap-1',
            touch
              ? 'pl-1.5'
              : cn(
                  // Mouse clicks leave a control focused; focus-within would pin the controls over
                  // the status label after the pointer leaves. Use focus-visible instead.
                  'pointer-events-none absolute inset-y-0 right-0 opacity-0 has-[:focus-visible]:pointer-events-auto has-[:focus-visible]:static has-[:focus-visible]:opacity-100 group-hover/sidebar-row:pointer-events-auto group-hover/sidebar-row:static group-hover/sidebar-row:opacity-100',
                  controlsHeld && 'pointer-events-auto static opacity-100',
                ),
          )}
        >
          {discard}
          {controls}
        </span>
      ) : null}
    </span>
  )
}
