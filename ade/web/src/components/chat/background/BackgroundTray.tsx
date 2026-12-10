import { ChevronUp, LoaderCircle, Square } from 'lucide-react'
import { useState } from 'react'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/shadcn/popover'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { IconButton } from '@/components/ui/IconButton'
import { StatusDot } from '@/components/ui/StatusDot'
import { Tray, TrayButton } from '@/components/ui/TrayButton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { BackgroundStatusDot } from './BackgroundStatusDot'
import {
  type BackgroundItem,
  formatClock,
  isLive,
  itemMetaParts,
  itemName,
  itemTitle,
  itemTone,
  oldestLiveStart,
  traySummary,
} from './background-items'

/** "npm test · Exited 1 · 15 s": the status in red for a nonzero exit or lost, as the apps. */
function BackgroundRowMeta({
  item,
  now,
}: {
  item: BackgroundItem
  now: number
}) {
  const { head, tail } = itemMetaParts(item, now)
  const tone = itemTone(item)
  return (
    <span className="truncate font-mono text-body text-ink-faint tabular-nums">
      {head}
      {tail ? (
        <>
          {' · '}
          <span
            className={tone === 'alert' ? 'text-alert' : undefined}
            data-background-status={tone}
          >
            {tail}
          </span>
        </>
      ) : null}
    </span>
  )
}

export interface BackgroundTrayProps {
  /** What runs, and what ended in the last minute, oldest first. */
  items: readonly BackgroundItem[]
  now: number
  /** Opens an item's output or feed. */
  onOpen: (id: string) => void
  onStop: (id: string) => void
  stopError: (id: string) => string | undefined
  /** Starts with the list open (stories, screenshots). */
  defaultOpen?: boolean
}

/**
 * The conversation's background work, above the composer (acp-agents §3,
 * option A): one row in the queue strip's look, "2 shells · 1 monitor" with
 * the oldest one's clock, shown only while something runs. It opens the
 * list: a popover above it on a desktop, a bottom sheet on a phone. The row
 * stays while the list is open, so an item that ends under the pointer
 * does not take the list away.
 */
export function BackgroundTray({
  items,
  now,
  onOpen,
  onStop,
  stopError,
  defaultOpen = false,
}: BackgroundTrayProps) {
  const [open, setOpen] = useState(defaultOpen)
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const running = items.some(isLive)
  if (!running && !open) return null

  const summary = traySummary(items) || 'Nothing running now'
  const oldest = oldestLiveStart(items)
  const label = running
    ? `Background: ${summary} running. Show them`
    : 'Background: nothing running now. Show what ended'
  const openItem = (id: string) => {
    setOpen(false)
    onOpen(id)
  }
  const list = (
    <BackgroundList
      items={items}
      now={now}
      onOpen={openItem}
      onStop={onStop}
      stopError={stopError}
    />
  )
  const icon = (
    <span className="flex size-4 items-center justify-center">
      <StatusDot tone={running ? 'ok' : 'ghost'} pulse={running} />
    </span>
  )
  const trailing = (
    <>
      {oldest !== undefined ? (
        <span className="font-mono text-xs tabular-nums">
          {formatClock(now - oldest)}
        </span>
      ) : null}
      <ChevronUp aria-hidden="true" className="size-4" />
    </>
  )
  const row = (
    <TrayButton
      data-background-tray=""
      aria-label={label}
      icon={icon}
      trailing={trailing}
    >
      {summary}
    </TrayButton>
  )

  if (phone) {
    return (
      <Tray className="mb-1">
        <TrayButton
          data-background-tray=""
          aria-label={label}
          aria-expanded={open}
          // Tapping the row must not take the caret: on a phone the blur
          // folds the composer under it, so the tap would land on a
          // surface that just moved (the composer's toolbar does the same).
          // The sheet opens on click, which a cancelled pointerdown leaves.
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => setOpen(true)}
          icon={icon}
          trailing={trailing}
        >
          {summary}
        </TrayButton>
        <BottomSheet open={open} onOpenChange={setOpen}>
          <BottomSheetContent
            heading="Background"
            description="This conversation"
            closeLabel="Close"
          >
            <div className="flex min-h-0 flex-col overflow-y-auto px-2 pb-4">
              {list}
            </div>
          </BottomSheetContent>
        </BottomSheet>
      </Tray>
    )
  }

  return (
    <Tray className="mb-1">
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger render={row} />
        <PopoverContent
          side="top"
          align="start"
          sideOffset={6}
          collisionPadding={12}
          aria-label="Background work of this conversation"
          className="max-h-[min(30rem,var(--available-height))] w-[min(30rem,calc(100vw-24px))] overflow-y-auto overscroll-contain"
        >
          {list}
        </PopoverContent>
      </Popover>
    </Tray>
  )
}

/** The list's rows, in two groups: Shells, then Monitors. */
export function BackgroundList({
  items,
  now,
  onOpen,
  onStop,
  stopError,
}: Omit<BackgroundTrayProps, 'defaultOpen'>) {
  const shells = items.filter((item) => item.kind === 'shell')
  const monitors = items.filter((item) => item.kind === 'monitor')
  const group = (word: string, members: readonly BackgroundItem[]) => {
    if (members.length === 0) return null
    const running = members.filter(isLive).length
    return (
      <section
        aria-label={word}
        className="flex flex-col"
        data-background-group={word}
      >
        <h3 className="px-2 pt-1.5 pb-1 text-xs font-medium text-ink-faint">
          {running > 0 ? `${word} · ${running} running` : word}
        </h3>
        <ul className="flex flex-col">
          {members.map((item) => (
            <BackgroundRow
              key={item.id}
              item={item}
              now={now}
              onOpen={onOpen}
              onStop={onStop}
              stopError={stopError(item.id)}
            />
          ))}
        </ul>
      </section>
    )
  }
  return (
    <div className="flex min-w-0 flex-col gap-1" data-background-list="">
      {group('Shells', shells)}
      {group('Monitors', monitors)}
      <p className="px-2 pt-1 text-xs text-ink-faint">
        Finished ones stay here for a minute. Select one for its output.
      </p>
    </div>
  )
}

function BackgroundRow({
  item,
  now,
  onOpen,
  onStop,
  stopError,
}: {
  item: BackgroundItem
  now: number
  onOpen: (id: string) => void
  onStop: (id: string) => void
  stopError?: string
}) {
  const title = itemTitle(item)
  const live = isLive(item)
  const stopping = item.state === 'stopping'
  return (
    <li
      className="flex min-w-0 flex-col rounded-lg"
      data-background-row={item.id}
      data-state={item.state}
    >
      <div className="flex min-w-0 items-start gap-1">
        <button
          type="button"
          className="flex min-w-0 flex-1 items-start gap-2.5 rounded-lg px-2 py-1.5 text-start transition-colors duration-(--motion-duration-control) hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
          aria-label={`${title}, ${itemName(item)}: show its ${item.kind === 'monitor' ? 'events' : 'output'}`}
          onClick={() => onOpen(item.id)}
        >
          <span className="flex h-5 shrink-0 items-center">
            <BackgroundStatusDot item={item} />
          </span>
          <span className="flex min-w-0 flex-1 flex-col">
            <span className="truncate text-sm text-ink" title={title}>
              {title}
            </span>
            <BackgroundRowMeta item={item} now={now} />
            {item.lastLine ? (
              <span
                className="truncate font-mono text-body text-ink-faint"
                title={item.lastLine}
                data-background-last-line=""
              >
                {item.lastLine}
              </span>
            ) : null}
          </span>
        </button>
        {live ? (
          // One button in both states, so focus stays on it while it stops.
          <IconButton
            label={
              stopping
                ? `Stopping ${itemName(item)}…`
                : `Stop ${itemName(item)}`
            }
            data-background-stop={item.id}
            data-background-stopping={stopping ? '' : undefined}
            aria-disabled={stopping || undefined}
            aria-busy={stopping || undefined}
            onClick={stopping ? undefined : () => onStop(item.id)}
          >
            {stopping ? (
              <LoaderCircle
                aria-hidden="true"
                className="size-4 animate-spin motion-reduce:animate-none"
              />
            ) : (
              <Square aria-hidden="true" className="size-4 fill-current" />
            )}
          </IconButton>
        ) : null}
      </div>
      {stopError ? (
        <p role="alert" className="px-2 pb-1.5 pl-7 text-xs text-alert">
          Couldn't stop it: {stopError}
        </p>
      ) : null}
    </li>
  )
}
