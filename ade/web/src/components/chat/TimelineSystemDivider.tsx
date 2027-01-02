/*
 * From T3 Code (`apps/web/src/components/chat/TimelineSystemDivider.tsx`, with
 * the row it draws from `WorkLog.tsx`). Changed here: the console's colours
 * and icon sizes; a line with details opens, as a real button over them; a
 * note under the line that shows without opening it.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { ChevronDown, ChevronRight, type LucideIcon } from '@iii-workers/icons'
import { type ReactNode, useId, useState } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

const ROW =
  'relative flex w-full min-w-0 items-start gap-1.5 rounded-md px-0.5 py-0.5 text-left text-sm leading-relaxed text-ink-faint'

/**
 * A line about the chat itself, between its messages. The line, or the button
 * it is with details, is named by what it says, so `label` and `detail` hold
 * text a screen reader can read in order.
 */
export function TimelineSystemDivider({
  label,
  detail,
  note,
  action,
  tone = 'neutral',
  icon: Icon,
  children,
}: {
  label: string
  detail: ReactNode
  /** Shows under the line whether it is open or not. */
  note?: ReactNode
  /** What can be done about a line that doesn't open. */
  action?: ReactNode
  tone?: 'neutral' | 'danger'
  icon: LucideIcon
  /** What the line opens to; without it the line is only read. */
  children?: ReactNode
}) {
  const [open, setOpen] = useState(false)
  const detailsId = useId()
  const lineId = useId()
  const danger = tone === 'danger'
  const Chevron = open ? ChevronDown : ChevronRight
  const line = (
    <>
      <span
        className={cn(
          'flex h-6 min-w-6 shrink-0 items-center justify-center',
          danger ? 'text-alert' : 'text-ink-faint',
        )}
      >
        <Icon aria-hidden className="block size-4 shrink-0" />
      </span>
      <span
        id={lineId}
        className={cn(
          'flex min-w-0 flex-1 flex-wrap items-center gap-x-1.5 wrap-anywhere',
          danger ? 'text-alert' : 'group-hover/timeline-row:text-ink',
        )}
      >
        <span className="max-w-full shrink-0">{label}</span>
        <span className="inline-flex min-w-0 items-center text-ink-faint">
          {detail}
        </span>
      </span>
    </>
  )
  const underLine = note ? (
    <p className="ms-8 pe-6 text-sm leading-relaxed text-pretty wrap-anywhere text-ink-faint">
      {note}
    </p>
  ) : null
  if (!children)
    return (
      // biome-ignore lint/a11y/useSemanticElements: a fieldset is for a form's fields
      <div role="group" aria-labelledby={lineId} className="py-1 font-sans">
        <div className={ROW}>{line}</div>
        {underLine}
        {action ? (
          <div className="ms-8 flex flex-wrap gap-2 pt-1.5">{action}</div>
        ) : null}
      </div>
    )
  return (
    <div className="py-1 font-sans">
      <Pressable
        aria-expanded={open}
        aria-controls={detailsId}
        onClick={() => setOpen((value) => !value)}
        className={cn(
          ROW,
          'group/timeline-row cursor-pointer transition-colors select-none pointer-coarse:min-h-11',
        )}
      >
        {line}
        <span className="flex h-6 shrink-0 items-center">
          <Chevron aria-hidden className="size-4 shrink-0 text-ink-ghost" />
        </span>
      </Pressable>
      {underLine}
      <div id={detailsId} hidden={!open} className="ms-8 pt-1 pb-2">
        {open ? children : null}
      </div>
    </div>
  )
}
