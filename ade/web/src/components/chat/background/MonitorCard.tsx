import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import {
  Activity,
  ArrowDown,
  ChevronRight,
  LoaderCircle,
  Square,
} from '@iii-workers/icons'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { JumpPill } from '@/components/ui/JumpPill'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { withoutSecrets } from '@/lib/without-secrets'
import { BackgroundStatusDot } from './BackgroundStatusDot'
import {
  type BackgroundItem,
  formatClock,
  formatEventTime,
  isLive,
  itemSource,
  itemTitle,
  itemTone,
  type MonitorEvent,
  monitorOutcome,
} from './background-items'
import { useClock } from './use-clock'
import './background.css'

/** The card's events: the last five show; the rest scroll above them. */
const CARD_EVENTS = 50
/** Within this many pixels of the end, the list follows new events. */
const FOLLOW_SLACK_PX = 8

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`
}

/** One event: its time in the reader's clock, then the line. */
export function MonitorEventRow({ event }: { event: MonitorEvent }) {
  'use no memo' // the dates in it follow the format setting
  useDateTimeFormat()
  return (
    <li
      className="background-terminal__line flex min-w-0 gap-2.5 font-mono text-xs leading-relaxed"
      data-stderr={event.stderr === true}
      data-event-seq={event.seq}
    >
      <time
        className="shrink-0 text-ink-ghost tabular-nums"
        dateTime={new Date(event.atMs).toISOString()}
      >
        {formatEventTime(event.atMs)}
      </time>
      <span className="min-w-0 truncate" title={event.line}>
        {event.line}
      </span>
    </li>
  )
}

/**
 * A monitor in the transcript (§4), under the Monitor call that started it,
 * laid out like a live feed: "Monitoring · <description>" with the live dot
 * over "20 events · 1:21 · <command>", Open and Stop, then the last events
 * with their times (five in sight, the rest of the last 50 above), and "N new" while
 * the list is scrolled away from its end. A monitor that ended folds to one
 * line: "Ended · 34 events · 12 min" and its last event.
 */
export function MonitorCard({
  item,
  events,
  now,
  skewMs = 0,
  stopError,
  onOpen,
  onStop,
}: {
  item: BackgroundItem
  events: readonly MonitorEvent[]
  /** The clock to read; unset, the card keeps its own while it runs. */
  now?: number
  /** The worker's clock minus this tab's, for the card's own clock. */
  skewMs?: number
  stopError?: string
  onOpen: (id: string) => void
  onStop: (id: string) => void
}) {
  const live = isLive(item)
  const stopping = item.state === 'stopping'
  const clock = useClock(live && now === undefined, skewMs)
  const at = now ?? clock
  const title = itemTitle(item)
  const source = withoutSecrets(itemSource(item) ?? '')
  const count = Math.max(item.eventCount ?? 0, events.length)

  if (!live) {
    const last = events.at(-1)
    return (
      <Pressable
        className="flex w-full min-w-0 flex-col gap-1 rounded-xl bg-card px-3 py-2 text-start ring-1 ring-card-edge transition-colors duration-(--motion-duration-control) hover:bg-surface-hover"
        data-monitor-card={item.id}
        data-state={item.state}
        aria-label={`${title}: ${monitorOutcome(item)}. Show its events`}
        onClick={() => onOpen(item.id)}
      >
        <span className="flex min-w-0 items-center gap-2">
          <Activity
            aria-hidden="true"
            className="size-4 shrink-0 text-ink-faint"
          />
          <span className="min-w-0 flex-1 truncate text-body text-ink">
            {title}
          </span>
          <ChevronRight
            aria-hidden="true"
            className="size-4 shrink-0 text-ink-faint"
          />
        </span>
        {/* Lost or a nonzero exit is red; a monitor that ended well is neutral (W2-P22). */}
        <span
          className={cn(
            'truncate text-xs tabular-nums',
            itemTone(item) === 'alert' ? 'text-alert' : 'text-ink-faint',
          )}
          data-monitor-outcome={itemTone(item)}
        >
          {monitorOutcome(item)}
        </span>
        {last ? (
          <ul className="min-w-0 text-ink-faint">
            <MonitorEventRow event={last} />
          </ul>
        ) : null}
      </Pressable>
    )
  }

  return (
    <section
      className="flex min-w-0 flex-col overflow-hidden rounded-xl bg-card ring-1 ring-card-edge"
      data-monitor-card={item.id}
      data-state={item.state}
      aria-label={`Monitoring ${title}`}
    >
      <div className="flex min-w-0 items-center gap-2 py-1.5 pr-1.5 pl-3">
        <BackgroundStatusDot item={item} />
        <div className="min-w-0 flex-1">
          <p className="truncate text-body text-ink" title={title}>
            Monitoring · {title}
          </p>
          {/* Counts first, as the apps have it: the command is what truncates. */}
          <p
            className="truncate font-mono text-xs text-ink-faint tabular-nums"
            data-monitor-meta
          >
            {[
              plural(count, 'event'),
              formatClock(at - item.startedAtMs),
              source,
            ]
              .filter(Boolean)
              .join(' · ')}
          </p>
        </div>
        <Button
          variant="ghost"
          size="sm"
          data-monitor-action="open"
          onClick={() => onOpen(item.id)}
        >
          Open
        </Button>
        {/* One button in both states, so focus stays on it while it stops. */}
        <Button
          variant="ghost"
          size="sm"
          data-monitor-action="stop"
          aria-label={
            stopping
              ? `Stopping the monitor ${title}`
              : `Stop the monitor ${title}`
          }
          aria-disabled={stopping || undefined}
          aria-busy={stopping || undefined}
          onClick={stopping ? undefined : () => onStop(item.id)}
        >
          {stopping ? (
            <LoaderCircle
              aria-hidden="true"
              data-icon="inline-start"
              className="animate-spin motion-reduce:animate-none"
            />
          ) : (
            <Square
              aria-hidden="true"
              data-icon="inline-start"
              className="fill-current"
            />
          )}
          {stopping ? 'Stopping' : 'Stop'}
        </Button>
      </div>
      {stopError ? (
        <p role="alert" className="px-3 pb-1.5 text-xs text-alert">
          Couldn't stop it: {stopError}
        </p>
      ) : null}
      <MonitorCardEvents events={events} />
    </section>
  )
}

/** The card's list: pinned to the end, "N new" once the reader scrolls up. */
function MonitorCardEvents({ events }: { events: readonly MonitorEvent[] }) {
  const shown = events.slice(-CARD_EVENTS)
  const listRef = useRef<HTMLUListElement>(null)
  const [following, setFollowing] = useState(true)
  // Rows above the top edge: the list fades there instead of cutting a row.
  const [clipped, setClipped] = useState(false)
  const [seenSeq, setSeenSeq] = useState(() => shown.at(-1)?.seq ?? 0)
  const lastSeq = shown.at(-1)?.seq ?? 0

  useLayoutEffect(() => {
    const list = listRef.current
    if (!list || !following || lastSeq === 0) return
    list.scrollTop = list.scrollHeight
    setClipped(list.scrollTop > 0)
  }, [following, lastSeq])
  useEffect(() => {
    if (following) setSeenSeq(lastSeq)
  }, [following, lastSeq])

  if (shown.length === 0) {
    return (
      <p className="bg-bg px-3 py-2 text-xs text-ink-faint">No events yet.</p>
    )
  }
  const fresh = following
    ? 0
    : shown.filter((event) => event.seq > seenSeq).length
  return (
    <div className="relative bg-bg">
      <ul
        ref={listRef}
        className="monitor-card__events overflow-y-auto overscroll-contain px-3 py-1.5 font-mono text-xs leading-relaxed text-ink"
        data-clipped={clipped || undefined}
        aria-label="Latest events"
        onScroll={(event) => {
          const list = event.currentTarget
          setClipped(list.scrollTop > 0)
          setFollowing(
            list.scrollHeight - list.scrollTop - list.clientHeight <=
              FOLLOW_SLACK_PX,
          )
        }}
      >
        {shown.map((event) => (
          <MonitorEventRow key={event.seq} event={event} />
        ))}
      </ul>
      {fresh > 0 ? (
        <JumpPill
          className={cn('absolute right-2 bottom-1.5')}
          icon={<ArrowDown aria-hidden="true" className="size-4" />}
          data-monitor-new={fresh}
          onClick={() => setFollowing(true)}
        >
          {fresh} new
        </JumpPill>
      ) : null}
    </div>
  )
}
