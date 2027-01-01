import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { Activity, ArrowDown, LoaderCircle, Square } from '@iii-workers/icons'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { BackgroundCallLine } from './BackgroundCallLine'
import {
  type BackgroundItem,
  formatClock,
  formatEventTime,
  isLive,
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

/** One event: its time in the reader's clock, then the line, which an
 *  opened feed shows whole. */
export function MonitorEventRow({
  event,
  whole = false,
}: {
  event: MonitorEvent
  whole?: boolean
}) {
  useDateTimeFormat()
  return (
    <li
      className="background-event"
      data-stderr={event.stderr === true}
      data-event-seq={event.seq}
    >
      <time
        className="shrink-0 text-ink-faint tabular-nums"
        dateTime={new Date(event.atMs).toISOString()}
      >
        {formatEventTime(event.atMs)}
      </time>
      <span
        className={whole ? 'min-w-0 break-words' : 'min-w-0 truncate'}
        title={whole ? undefined : event.line}
      >
        {event.line}
      </span>
    </li>
  )
}

/**
 * A monitor in the transcript (§4), under the Monitor call that started it:
 * what it watches over "9 events · 3m 05s", its stop, then the last events
 * with their times (five in sight, the rest of the last 50 above), and "3
 * new" while the list is scrolled away from its end. The title opens the
 * whole feed. A monitor that ended folds to the call's second line: "Ended ·
 * 34 events · 12m 04s" and its last event.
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
  const count = Math.max(item.eventCount ?? 0, events.length)

  const shown = events.slice(-CARD_EVENTS)
  const lastSeq = shown.at(-1)?.seq ?? 0
  const [following, setFollowing] = useState(true)
  const [seenSeq, setSeenSeq] = useState(lastSeq)
  useEffect(() => {
    if (following) setSeenSeq(lastSeq)
  }, [following, lastSeq])
  const fresh = following
    ? 0
    : shown.filter((event) => event.seq > seenSeq).length

  if (!live) {
    const last = events.at(-1)
    const outcome = monitorOutcome(item) ?? ''
    return (
      <BackgroundCallLine
        item={item}
        label={outcome}
        action={`${title}: ${outcome}. Show its events`}
        data-monitor-card={item.id}
        data-state={item.state}
        data-monitor-outcome={itemTone(item)}
        onOpen={onOpen}
      >
        {last ? (
          <span className="truncate font-geist-mono text-xs text-ink-faint">
            {last.line}
          </span>
        ) : null}
      </BackgroundCallLine>
    )
  }

  return (
    <section
      className="background-monitor"
      data-monitor-card={item.id}
      data-state={item.state}
      aria-label={`Monitoring ${title}`}
    >
      <div className="flex min-w-0 items-center pr-1">
        <Pressable
          className="background-monitor__head"
          data-monitor-action="open"
          aria-label={`${title}: show every event`}
          onClick={() => onOpen(item.id)}
        >
          <Activity
            aria-hidden="true"
            className="size-4 shrink-0 text-ink-faint"
          />
          <span className="flex min-w-0 flex-1 flex-col">
            <span
              className="truncate text-sm font-medium text-ink"
              title={title}
            >
              {title}
            </span>
            <span
              className="truncate text-body text-ink-faint tabular-nums"
              data-monitor-meta=""
            >
              {stopping ? 'Stopping · ' : ''}
              {plural(count, 'event')} · {formatClock(at - item.startedAtMs)}
            </span>
          </span>
        </Pressable>
        {fresh > 0 ? (
          <Button
            variant="ghost"
            size="sm"
            data-monitor-new={fresh}
            onClick={() => setFollowing(true)}
          >
            <ArrowDown aria-hidden="true" data-icon="inline-start" />
            {fresh} new
          </Button>
        ) : null}
        {/* One button in both states, so focus stays on it while it stops. */}
        <IconButton
          label={
            stopping
              ? `Stopping the monitor ${title}`
              : `Stop the monitor ${title}`
          }
          size="lg"
          className="pointer-coarse:size-control-touch"
          data-monitor-action="stop"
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
      </div>
      {stopError ? (
        <p role="alert" className="px-3.5 pb-1.5 text-body text-alert">
          Couldn't stop it: {stopError}
        </p>
      ) : null}
      <MonitorCardEvents
        events={shown}
        following={following}
        onFollowing={setFollowing}
      />
    </section>
  )
}

/** The card's list, pinned to its end until the reader scrolls up. */
function MonitorCardEvents({
  events,
  following,
  onFollowing,
}: {
  events: readonly MonitorEvent[]
  following: boolean
  onFollowing: (following: boolean) => void
}) {
  const listRef = useRef<HTMLUListElement>(null)
  // Rows above the top edge: the list fades there instead of cutting a row.
  const [clipped, setClipped] = useState(false)
  const lastSeq = events.at(-1)?.seq ?? 0

  useLayoutEffect(() => {
    const list = listRef.current
    if (!list || !following || lastSeq === 0) return
    list.scrollTop = list.scrollHeight
    setClipped(list.scrollTop > 0)
  }, [following, lastSeq])

  if (events.length === 0) {
    return (
      <p className="px-3.5 pb-3 text-body text-ink-faint">No events yet.</p>
    )
  }
  return (
    <ul
      ref={listRef}
      className="background-monitor__events"
      data-clipped={clipped || undefined}
      aria-label="Latest events"
      onScroll={(event) => {
        const list = event.currentTarget
        setClipped(list.scrollTop > 0)
        onFollowing(
          list.scrollHeight - list.scrollTop - list.clientHeight <=
            FOLLOW_SLACK_PX,
        )
      }}
    >
      {events.map((event) => (
        <MonitorEventRow key={event.seq} event={event} />
      ))}
    </ul>
  )
}
