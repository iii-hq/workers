import { ChevronUp, X } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import './background.css'

// viewport: phone chrome — a row's name is 16px on a phone; see
// viewport-breakpoint-conformance.test.ts.

/** What goes on in the conversation, one row each, tucked behind the
 *  composer: the checklist, and what runs now. */
export function WorkTray({ children }: { children: ReactNode }) {
  return (
    <div className="chat-work-tray" data-work-tray="">
      {children}
    </div>
  )
}

export interface WorkTrayRowProps {
  icon: ReactNode
  /** The row's words. */
  children: ReactNode
  /** At the right, before the chevron. */
  trailing?: ReactNode
  /** The row for who cannot see it: what it says, and that it opens. */
  label: string
  /** The list's own name. */
  title: string
  subtitle?: ReactNode
  /** The list, drawn while it is open. */
  list: (close: () => void) => ReactNode
  /** Starts with the list open (stories, screenshots). */
  defaultOpen?: boolean
  onOpenChange?: (open: boolean) => void
}

/**
 * One row of the tray and the list it opens: a card over the row, as wide as
 * the tray, or a sheet on a phone.
 */
export function WorkTrayRow({
  icon,
  children,
  trailing,
  label,
  title,
  subtitle,
  list,
  defaultOpen = false,
  onOpenChange,
  ...hooks
}: WorkTrayRowProps & { [hook: `data-${string}`]: string | undefined }) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const [open, setOpen] = useState(defaultOpen)
  const change = (next: boolean) => {
    setOpen(next)
    onOpenChange?.(next)
  }
  const close = () => change(false)
  const row = (
    <Pressable
      className="chat-work-row"
      aria-label={label}
      {...(phone
        ? {
            'aria-expanded': open,
            'aria-haspopup': 'dialog' as const,
            onClick: () => change(true),
            // Tapping the row must not take the caret: the blur closes the
            // keyboard, and the row moves from under the finger. The sheet
            // opens on click, which a cancelled pointerdown leaves.
            onPointerDown: (event: React.PointerEvent) =>
              event.preventDefault(),
          }
        : {})}
      {...hooks}
    >
      <span aria-hidden className="chat-work-row__icon">
        {icon}
      </span>
      <span className="chat-work-row__words">{children}</span>
      {trailing}
      <ChevronUp aria-hidden className="size-4 shrink-0 text-ink-ghost" />
    </Pressable>
  )

  if (phone)
    return (
      <>
        {row}
        <BottomSheet open={open} onOpenChange={change}>
          <BottomSheetContent heading={title} description={subtitle}>
            <div className="min-h-0 overflow-y-auto overscroll-contain px-4 pb-2">
              {list(close)}
            </div>
          </BottomSheetContent>
        </BottomSheet>
      </>
    )

  return (
    <Popover open={open} onOpenChange={change}>
      <PopoverTrigger render={row} />
      <PopoverContent
        side="top"
        sideOffset={10}
        collisionPadding={12}
        className="max-h-[min(32rem,var(--available-height))] w-(--anchor-width)"
      >
        <div className="-m-2.5 flex min-h-0 flex-col">
          <div className="flex shrink-0 items-center gap-2 py-2 pr-2 pl-4.5">
            <div className="flex min-w-0 flex-1 items-baseline gap-2">
              <PopoverTitle>{title}</PopoverTitle>
              {subtitle ? (
                <span className="text-body text-ink-faint">{subtitle}</span>
              ) : null}
            </div>
            <IconButton label="Close" tooltip={false} onClick={close}>
              <X aria-hidden className="size-4" />
            </IconButton>
          </div>
          <div className="@container min-h-0 overflow-y-auto overscroll-contain px-4.5 pb-4">
            {list(close)}
          </div>
        </div>
      </PopoverContent>
    </Popover>
  )
}

/** A group of a list: its name and how many, over its rows. */
export function WorkGroup({
  name,
  count,
  children,
}: {
  name: string
  count: number
  children: ReactNode
}) {
  return (
    <section aria-label={name} data-background-group={name}>
      <h3 className="pt-2 pb-0.5 text-body font-medium text-ink-faint">
        {name}
        <span className="ml-2 font-normal tabular-nums">{count}</span>
      </h3>
      <ul>{children}</ul>
    </section>
  )
}

/** One of them: a mark, its name over how it goes, and what to do with it. */
export function WorkRow({
  mark,
  title,
  line,
  mono = false,
  alert = false,
  label,
  onOpen,
  action,
  error,
  ...hooks
}: {
  mark: ReactNode
  title: string
  line: ReactNode
  /** The line is a command, or a line a machine printed. */
  mono?: boolean
  alert?: boolean
  label: string
  onOpen: () => void
  action?: ReactNode
  error?: string
} & { [hook: `data-${string}`]: string | undefined }) {
  return (
    <li className="min-w-0" {...hooks}>
      <div className="flex min-w-0 items-center">
        <Pressable
          className="chat-work-item"
          aria-label={label}
          onClick={onOpen}
        >
          <span aria-hidden className="chat-work-item__mark">
            {mark}
          </span>
          <span className="flex min-w-0 flex-1 flex-col">
            <span
              className="truncate text-sm text-ink max-sm:text-base"
              title={title}
            >
              {title}
            </span>
            <span
              className="chat-work-item__line"
              data-mono={mono || undefined}
              data-tone={alert ? 'alert' : undefined}
            >
              {line}
            </span>
          </span>
        </Pressable>
        {action}
      </div>
      {error ? (
        <p role="alert" className="pb-1.5 pl-8 text-xs text-alert">
          {error}
        </p>
      ) : null}
    </li>
  )
}
