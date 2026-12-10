import { ArrowDown, Copy, ListEnd, Square } from 'lucide-react'
import {
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { AnsiText } from '@/components/ui/AnsiText'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { EmptyState } from '@/components/ui/EmptyState'
import { JumpPill } from '@/components/ui/JumpPill'
import { SearchField } from '@/components/ui/SearchField'
import { TerminalCommandLine } from '@/components/ui/TerminalCommandLine'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { copyTextToClipboard } from '@/lib/clipboard'
import { errText } from '@/lib/errors'
import { BackgroundStatusDot } from './BackgroundStatusDot'
import {
  type BackgroundItem,
  formatClock,
  formatEventTime,
  isLive,
  itemName,
  itemOutcome,
  itemSource,
  itemTitle,
  type MonitorEvent,
  monitorOutcome,
  type ShellRead,
} from './background-items'
import { MonitorEventRow } from './MonitorCard'
import './background.css'

/** A shell's output kept in the view; older bytes are dropped (and said so). */
const KEEP_OUTPUT_CHARS = 512 * 1024
/** Within this many pixels of the end, the pane follows new output. */
const FOLLOW_SLACK_PX = 12

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`
}

/** The line under the title: "shell 1 · Running · 4:12", "monitor 1 · Ended · 34 events · 12 min". */
export function itemStatusLine(item: BackgroundItem, now: number): string {
  const clock = formatClock(now - item.startedAtMs)
  if (item.state === 'stopping')
    return `${itemName(item)} · Stopping… · ${clock}`
  if (item.state === 'running') {
    return item.kind === 'monitor'
      ? `${itemName(item)} · live · ${plural(item.eventCount ?? 0, 'event')} · ${clock}`
      : `${itemName(item)} · Running · ${clock}`
  }
  const outcome =
    item.kind === 'monitor' ? monitorOutcome(item) : itemOutcome(item)
  return `${itemName(item)} · ${outcome}`
}

export interface BackgroundItemViewProps {
  /** The item open, or null: the view is closed. */
  item: BackgroundItem | null
  now: number
  events: readonly MonitorEvent[]
  stopError?: string
  onStop: (id: string) => void
  onClose: () => void
  /** Lands on the call that started it; absent when the transcript can't. */
  onShowInTranscript?: (toolCallId: string) => void
  readShell: (id: string, after?: number) => Promise<ShellRead>
}

/**
 * One background item, opened from the tray, its chip or its card: a
 * shell's live output in the exec card's terminal look (§3.3), or a
 * monitor's whole feed with a filter (§4.2). It follows the end, and offers
 * Copy, Show in transcript and Stop. A dialog on a desktop, a bottom sheet
 * on a phone.
 */
export function BackgroundItemView(props: BackgroundItemViewProps) {
  const phone = useMediaQuery(MOBILE_LAYOUT_QUERY)
  const { item, onClose } = props
  const open = item !== null
  // The last item shown stays drawn while the dialog animates out.
  const shownRef = useRef<BackgroundItem | null>(null)
  if (item) shownRef.current = item
  const shown = item ?? shownRef.current
  const onOpenChange = (next: boolean) => {
    if (!next) onClose()
  }

  if (phone) {
    return (
      <BottomSheet open={open} onOpenChange={onOpenChange}>
        {shown ? (
          <BottomSheetContent
            heading={itemTitle(shown)}
            description={<StatusLine item={shown} now={props.now} />}
            closeLabel="Close"
          >
            <div className="flex min-h-0 flex-1 flex-col gap-3 px-4 pb-4">
              <ViewBody {...props} item={shown} />
            </div>
          </BottomSheetContent>
        ) : null}
      </BottomSheet>
    )
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      {shown ? (
        <DialogContent
          className="flex h-[min(40rem,calc(100dvh-2rem))] w-[min(46rem,calc(100vw-2rem))] max-w-none flex-col [--dialog-max-width:none]"
          data-background-view={shown.id}
        >
          <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
            <div className="flex min-w-0 flex-col gap-1 pr-8">
              <DialogTitle>
                <span className="block truncate">{itemTitle(shown)}</span>
              </DialogTitle>
              <DialogDescription render={<div />}>
                <StatusLine item={shown} now={props.now} />
              </DialogDescription>
            </div>
            <ViewBody {...props} item={shown} />
          </div>
        </DialogContent>
      ) : null}
    </Dialog>
  )
}

function StatusLine({ item, now }: { item: BackgroundItem; now: number }) {
  return (
    <span
      className="flex min-w-0 items-center gap-2 text-xs text-ink-faint tabular-nums"
      data-background-status=""
    >
      <BackgroundStatusDot item={item} />
      <span className="truncate">{itemStatusLine(item, now)}</span>
    </span>
  )
}

function ViewBody({
  item,
  events,
  stopError,
  onStop,
  onClose,
  onShowInTranscript,
  readShell,
}: BackgroundItemViewProps & { item: BackgroundItem }) {
  const source = itemSource(item)
  const live = isLive(item)
  const stop = live ? (
    item.state === 'stopping' ? (
      <span className="text-xs text-ink-faint" data-background-stopping="">
        Stopping…
      </span>
    ) : (
      <Button
        variant="secondary"
        size="sm"
        data-background-action="stop"
        onClick={() => onStop(item.id)}
      >
        <Square
          aria-hidden="true"
          data-icon="inline-start"
          className="fill-current"
        />
        Stop
      </Button>
    )
  ) : null
  const showInTranscript = onShowInTranscript
    ? () => {
        onShowInTranscript(item.toolCallId)
        onClose()
      }
    : undefined
  return (
    <>
      <div className="flex min-w-0 items-center gap-2">
        {source ? (
          <TerminalCommandLine
            className="min-w-0 flex-1"
            command={source}
            copy
          />
        ) : (
          <span className="flex-1" />
        )}
        {stop}
      </div>
      {stopError ? (
        <p role="alert" className="text-xs text-alert">
          Couldn't stop it: {stopError}
        </p>
      ) : null}
      {item.kind === 'shell' ? (
        <ShellOutput
          key={item.id}
          item={item}
          readShell={readShell}
          onShowInTranscript={showInTranscript}
        />
      ) : (
        <MonitorFeed
          key={item.id}
          events={events}
          onShowInTranscript={showInTranscript}
        />
      )}
    </>
  )
}

/* ── following the end ───────────────────────────────────────────────── */

/** A pane that sticks to its end while the reader is there. */
function useFollow(dependency: unknown) {
  const ref = useRef<HTMLElement | null>(null)
  const [following, setFollowing] = useState(true)
  // biome-ignore lint/correctness/useExhaustiveDependencies: `dependency` is what grew; the pane follows it to its end.
  useLayoutEffect(() => {
    const pane = ref.current
    if (pane && following) pane.scrollTop = pane.scrollHeight
  }, [following, dependency])
  const onScroll = useCallback((event: React.UIEvent<HTMLElement>) => {
    const pane = event.currentTarget
    setFollowing(
      pane.scrollHeight - pane.scrollTop - pane.clientHeight <= FOLLOW_SLACK_PX,
    )
  }, [])
  return { ref, following, setFollowing, onScroll }
}

function ViewFooter({
  following,
  onFollow,
  copyText,
  onShowInTranscript,
}: {
  following: boolean
  onFollow: () => void
  copyText: string
  onShowInTranscript?: () => void
}) {
  const [copied, setCopied] = useState<'idle' | 'copied' | 'failed'>('idle')
  useEffect(() => {
    if (copied === 'idle') return
    const timer = window.setTimeout(() => setCopied('idle'), 1500)
    return () => window.clearTimeout(timer)
  }, [copied])
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1">
      {following ? (
        <span
          className="flex h-7 items-center gap-1.5 px-2 text-xs text-ink"
          data-background-following=""
        >
          <ListEnd aria-hidden="true" className="size-4 text-ink-faint" />
          Following
        </span>
      ) : (
        <Button
          variant="ghost"
          size="sm"
          data-background-action="follow"
          onClick={onFollow}
        >
          <ArrowDown aria-hidden="true" data-icon="inline-start" />
          Follow
        </Button>
      )}
      <Button
        variant="ghost"
        size="sm"
        data-background-action="copy"
        disabled={copyText.length === 0}
        onClick={() =>
          void copyTextToClipboard(copyText).then((ok) =>
            setCopied(ok ? 'copied' : 'failed'),
          )
        }
      >
        <Copy aria-hidden="true" data-icon="inline-start" />
        {copied === 'copied'
          ? 'Copied'
          : copied === 'failed'
            ? "Couldn't copy"
            : 'Copy'}
      </Button>
      {onShowInTranscript ? (
        <Button
          variant="ghost"
          size="sm"
          data-background-action="show-in-transcript"
          onClick={onShowInTranscript}
        >
          Show in transcript
        </Button>
      ) : null}
    </div>
  )
}

/* ── a shell ─────────────────────────────────────────────────────────── */

interface ShellOutputState {
  text: string
  next: number
  /** Bytes before the first one shown are no longer served or kept. */
  truncated: boolean
  loaded: boolean
  error: string | null
}

/**
 * A shell's output, live: its last 64 KiB at first, then every byte from
 * `next` as the item's `bytes` grows (each `output` notice carries it).
 */
export function useShellOutput(
  item: BackgroundItem,
  readShell: BackgroundItemViewProps['readShell'],
): ShellOutputState {
  const [state, setState] = useState<ShellOutputState>({
    text: '',
    next: 0,
    truncated: false,
    loaded: false,
    error: null,
  })
  const id = item.id
  const busyRef = useRef(false)
  const nextRef = useRef(0)
  const bytesRef = useRef(item.bytes)
  bytesRef.current = item.bytes
  const readRef = useRef(readShell)
  readRef.current = readShell
  const mountedRef = useRef(true)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
    }
  }, [])

  useEffect(() => {
    busyRef.current = true
    readRef
      .current(id)
      .then((answer) => {
        if (!mountedRef.current) return
        nextRef.current = answer.next
        setState({
          text: answer.text,
          next: answer.next,
          truncated: answer.truncated,
          loaded: true,
          error: null,
        })
      })
      .catch((err) => {
        if (mountedRef.current)
          setState((prev) => ({ ...prev, loaded: true, error: errText(err) }))
      })
      .finally(() => {
        busyRef.current = false
      })
  }, [id])

  // Read on while there is more than this view holds; a burst that grows
  // while a read is out is read in the same loop.
  const pump = useCallback(async (): Promise<void> => {
    if (busyRef.current) return
    busyRef.current = true
    let stalled = false
    try {
      for (let i = 0; i < 16 && bytesRef.current > nextRef.current; i++) {
        const answer = await readRef.current(id, nextRef.current)
        if (!mountedRef.current) return
        if (answer.next <= nextRef.current) {
          stalled = true
          break
        }
        nextRef.current = answer.next
        setState((prev) => {
          const joined = prev.text + answer.text
          const cut = joined.length > KEEP_OUTPUT_CHARS
          return {
            ...prev,
            text: cut
              ? joined.slice(joined.length - KEEP_OUTPUT_CHARS)
              : joined,
            next: answer.next,
            truncated: prev.truncated || cut || answer.truncated,
          }
        })
      }
    } catch {
      // The next notice tries again.
      stalled = true
    } finally {
      busyRef.current = false
    }
    // Bytes that came while the last read was out, after its check.
    if (!stalled && mountedRef.current && bytesRef.current > nextRef.current)
      await pump()
  }, [id])

  const bytes = item.bytes
  useEffect(() => {
    if (!state.loaded || state.error) return
    if (bytes > state.next) void pump()
  }, [bytes, state.loaded, state.error, state.next, pump])

  return state
}

function ShellOutput({
  item,
  readShell,
  onShowInTranscript,
}: {
  item: BackgroundItem
  readShell: BackgroundItemViewProps['readShell']
  onShowInTranscript?: () => void
}) {
  const output = useShellOutput(item, readShell)
  const { ref, following, setFollowing, onScroll } = useFollow(output.text)
  let body: ReactNode
  if (output.error) {
    body = (
      <EmptyState
        compact
        title="Couldn't read its output"
        description={
          item.state === 'lost'
            ? `Its output is gone: the worker restarted, or the agent's files were removed. (${output.error})`
            : output.error
        }
      />
    )
  } else if (output.loaded && output.text.length === 0) {
    body = (
      <EmptyState
        compact
        title="No output yet"
        description={
          isLive(item)
            ? 'It has printed nothing so far.'
            : 'The command printed nothing.'
        }
      />
    )
  } else {
    body = (
      <pre
        ref={(node) => {
          ref.current = node
        }}
        className="background-terminal m-0 min-h-0 flex-1 overflow-auto px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words text-ink"
        data-background-output={item.id}
        role="log"
        aria-label={`Output of ${itemName(item)}`}
        aria-busy={!output.loaded}
        onScroll={onScroll}
      >
        {output.truncated ? (
          <span className="block text-ink-faint">
            Earlier output is no longer kept.
          </span>
        ) : null}
        <code>
          <AnsiText text={output.text} />
        </code>
      </pre>
    )
  }
  return (
    <>
      {body}
      <ViewFooter
        following={following && !output.error}
        onFollow={() => setFollowing(true)}
        copyText={output.text}
        onShowInTranscript={onShowInTranscript}
      />
    </>
  )
}

/* ── a monitor ───────────────────────────────────────────────────────── */

function MonitorFeed({
  events,
  onShowInTranscript,
}: {
  events: readonly MonitorEvent[]
  onShowInTranscript?: () => void
}) {
  const [query, setQuery] = useState('')
  const needle = query.trim().toLowerCase()
  const shown = needle
    ? events.filter((event) => event.line.toLowerCase().includes(needle))
    : events
  const lastSeq = shown.at(-1)?.seq ?? 0
  const { ref, following, setFollowing, onScroll } = useFollow(lastSeq)
  const [seenSeq, setSeenSeq] = useState(lastSeq)
  useEffect(() => {
    if (following) setSeenSeq(lastSeq)
  }, [following, lastSeq])
  const fresh = following
    ? 0
    : shown.filter((event) => event.seq > seenSeq).length
  return (
    <>
      <SearchField
        value={query}
        onChange={setQuery}
        placeholder="Filter events"
        aria-label="Filter events"
      />
      <div className="relative flex min-h-0 flex-1 flex-col">
        {shown.length === 0 ? (
          <EmptyState
            compact
            title={needle ? 'No matching events' : 'No events yet'}
            description={
              needle
                ? 'No event line has these words.'
                : 'Each line the command prints is an event.'
            }
          />
        ) : (
          <ul
            ref={(node) => {
              ref.current = node
            }}
            className="background-terminal min-h-0 flex-1 overflow-auto px-3 py-2 text-ink"
            data-background-feed=""
            aria-label="Events"
            onScroll={onScroll}
          >
            {shown.map((event) => (
              <MonitorEventRow key={event.seq} event={event} />
            ))}
          </ul>
        )}
        {fresh > 0 ? (
          <JumpPill
            className="absolute bottom-2 left-1/2 -translate-x-1/2"
            icon={<ArrowDown aria-hidden="true" className="size-4" />}
            onClick={() => setFollowing(true)}
          >
            {fresh} new · jump to latest
          </JumpPill>
        ) : null}
      </div>
      <ViewFooter
        following={following}
        onFollow={() => setFollowing(true)}
        copyText={shown
          .map((event) => `${formatEventTime(event.atMs)} ${event.line}`)
          .join('\n')}
        onShowInTranscript={onShowInTranscript}
      />
    </>
  )
}
