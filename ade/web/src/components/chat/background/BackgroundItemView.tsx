import {
  ArrowDown,
  ArrowDownToLine,
  Copy,
  LoaderCircle,
  Square,
} from '@iii-workers/icons'
import {
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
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
  collapseCarriageReturns,
  formatClock,
  formatEventTime,
  isLive,
  itemName,
  itemOutcome,
  itemSource,
  itemTone,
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
/** A failed read tries again after 1 s, 2 s, 4 s… up to this. */
const RETRY_MAX_MS = 30_000
/** An ended shell's output is tried this many times (it may be gone). */
const ENDED_READ_TRIES = 4

/**
 * Lands on the call that started an item: `shown` (the transcript scrolled
 * to it, loading older pages if it had to), `opened` (a sub-agent's call:
 * its transcript opened), `missing` (not found: the view stays open and says
 * so), `failed` (an older page did not load: the view says so, and the
 * button tries again).
 */
export type ShowInTranscript = (
  item: BackgroundItem,
) => Promise<'shown' | 'opened' | 'missing' | 'failed'>

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`
}

/** The line under the title: "shell 1 · Running · 4:12", "monitor 1 · Ended · 34 events · 12 min". */
export function itemStatusLine(item: BackgroundItem, now: number): string {
  const clock = formatClock(now - item.startedAtMs)
  if (item.state === 'stopping')
    return `${itemName(item)} · Stopping · ${clock}`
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
  /** Counts reconnects: an open shell reads on from its `next`. */
  epoch?: number
  events: readonly MonitorEvent[]
  stopError?: string
  onStop: (id: string) => void
  onClose: () => void
  /** Lands on the call that started it; absent when the transcript can't. */
  onShowInTranscript?: ShowInTranscript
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
  // Whole, unlike a row's title: a person opened it.
  const title =
    shown && (shown.description ?? itemSource(shown) ?? itemName(shown))
  const onOpenChange = (next: boolean) => {
    if (!next) onClose()
  }

  if (phone) {
    return (
      <BottomSheet open={open} onOpenChange={onOpenChange}>
        {shown ? (
          <BottomSheetContent
            heading={title}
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
                <span className="block truncate">{title}</span>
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
      {/* A nonzero exit or lost reads red, words and dot (W2-P22). */}
      <span
        className={
          itemTone(item) === 'alert' ? 'truncate text-alert' : 'truncate'
        }
      >
        {itemStatusLine(item, now)}
      </span>
    </span>
  )
}

function ViewBody({
  item,
  epoch = 0,
  events,
  stopError,
  onStop,
  onClose,
  onShowInTranscript,
  readShell,
}: BackgroundItemViewProps & { item: BackgroundItem }) {
  const source = itemSource(item)
  const live = isLive(item)
  const stopping = item.state === 'stopping'
  // One button in both states, so focus stays on it while it stops.
  const stop = live ? (
    <Button
      variant="secondary"
      size="sm"
      data-background-action="stop"
      data-background-stopping={stopping ? '' : undefined}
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
  ) : null
  const [finding, setFinding] = useState<FindState>('idle')
  const mountedRef = useRef(true)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      // Nobody waits for the answer any more: it can be asked again.
      setFinding((now) => (now === 'finding' ? 'idle' : now))
    }
  }, [])
  const showInTranscript = onShowInTranscript
    ? () => {
        if (finding === 'finding') return
        setFinding('finding')
        onShowInTranscript(item).then(
          (result) => {
            if (!mountedRef.current) return
            if (result === 'missing' || result === 'failed') {
              setFinding(result)
              return
            }
            setFinding('idle')
            onClose()
          },
          () => {
            if (mountedRef.current) setFinding('missing')
          },
        )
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
          epoch={epoch}
          readShell={readShell}
          onShowInTranscript={showInTranscript}
          finding={finding}
        />
      ) : (
        <MonitorFeed
          key={item.id}
          events={events}
          onShowInTranscript={showInTranscript}
          finding={finding}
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

type FindState = 'idle' | 'finding' | 'missing' | 'failed'

function ViewFooter({
  following,
  onFollow,
  copyText,
  onShowInTranscript,
  finding = 'idle',
}: {
  following: boolean
  onFollow: () => void
  copyText: (() => string) | null
  onShowInTranscript?: () => void
  finding?: FindState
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
          <ArrowDownToLine
            aria-hidden="true"
            className="size-4 text-ink-faint"
          />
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
        disabled={!copyText}
        onClick={() => {
          if (copyText)
            void copyTextToClipboard(copyText()).then((ok) =>
              setCopied(ok ? 'copied' : 'failed'),
            )
        }}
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
          aria-disabled={finding === 'finding' || undefined}
          aria-busy={finding === 'finding' || undefined}
          onClick={finding === 'finding' ? undefined : onShowInTranscript}
        >
          {finding === 'finding'
            ? 'Finding its call'
            : finding === 'failed'
              ? 'Try again'
              : 'Show in transcript'}
        </Button>
      ) : null}
      {finding === 'missing' ? (
        <p
          role="status"
          className="text-xs text-ink-faint"
          data-background-call-missing=""
        >
          Its call isn't in this conversation's transcript.
        </p>
      ) : null}
      {finding === 'failed' ? (
        <p
          role="status"
          className="text-xs text-ink-faint"
          data-background-call-failed=""
        >
          The earlier messages didn't load, so its call wasn't found.
        </p>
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
 * `next` as the item's `bytes` grows (each `output` notice carries it). It
 * reads again when the item's state changes (its tail may come with the
 * `exited` notice at the same `bytes`) and after a reconnect (`epoch`), and
 * a read that fails tries again with backoff (an ended shell a few times).
 */
export function useShellOutput(
  item: BackgroundItem,
  readShell: BackgroundItemViewProps['readShell'],
  epoch = 0,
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
  const againRef = useRef(false)
  const loadedRef = useRef(false)
  const nextRef = useRef(0)
  const failuresRef = useRef(0)
  const retryRef = useRef<number | null>(null)
  const bytesRef = useRef(item.bytes)
  bytesRef.current = item.bytes
  // The output generation the item is at, and the one the text shown is
  // from: a read of another generation is dropped.
  const gen = item.outputGen ?? 0
  const shownGenRef = useRef(gen)
  const liveRef = useRef(isLive(item))
  liveRef.current = isLive(item)
  const readRef = useRef(readShell)
  readRef.current = readShell
  const mountedRef = useRef(true)
  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      if (retryRef.current !== null) window.clearTimeout(retryRef.current)
      retryRef.current = null
    }
  }, [])

  const pump = useCallback(async (): Promise<void> => {
    if (busyRef.current) {
      againRef.current = true
      return
    }
    busyRef.current = true
    againRef.current = false
    const current = (answer: ShellRead, asked: number) =>
      shownGenRef.current === asked &&
      (answer.outputGen === undefined || answer.outputGen === asked)
    try {
      if (!loadedRef.current) {
        const asked = shownGenRef.current
        const answer = await readRef.current(id)
        if (!mountedRef.current) return
        if (!current(answer, asked)) {
          againRef.current = shownGenRef.current !== asked
          return
        }
        loadedRef.current = true
        nextRef.current = answer.next
        setState({
          text: answer.text,
          next: answer.next,
          truncated: answer.truncated,
          loaded: true,
          error: null,
        })
      }
      // Read on while there is more than this view holds.
      for (let i = 0; i < 16 && bytesRef.current > nextRef.current; i++) {
        const asked = shownGenRef.current
        const answer = await readRef.current(id, nextRef.current)
        if (!mountedRef.current) return
        if (!current(answer, asked)) {
          againRef.current = shownGenRef.current !== asked
          break
        }
        if (answer.next <= nextRef.current) break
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
      failuresRef.current = 0
    } catch (err) {
      if (!mountedRef.current) return
      failuresRef.current += 1
      // The first read says why it failed; a later one keeps what is shown.
      if (!loadedRef.current) {
        const error = errText(err)
        setState((prev) => ({ ...prev, loaded: true, error }))
      }
      if (liveRef.current || failuresRef.current < ENDED_READ_TRIES) {
        const delay = Math.min(
          RETRY_MAX_MS,
          1000 * 2 ** (failuresRef.current - 1),
        )
        if (retryRef.current !== null) window.clearTimeout(retryRef.current)
        retryRef.current = window.setTimeout(() => {
          retryRef.current = null
          void pump()
        }, delay)
      }
      return
    } finally {
      busyRef.current = false
    }
    // Something changed while the read was out: once more.
    if (againRef.current && mountedRef.current) void pump()
  }, [id])

  // The output started over (the wire's `output_gen`): what is shown is
  // gone; read the new output from its start.
  useEffect(() => {
    if (gen === shownGenRef.current) return
    shownGenRef.current = gen
    loadedRef.current = true
    nextRef.current = 0
    failuresRef.current = 0
    setState({ text: '', next: 0, truncated: false, loaded: true, error: null })
    void pump()
  }, [gen, pump])

  const bytes = item.bytes
  const itemState = item.state
  // biome-ignore lint/correctness/useExhaustiveDependencies: `bytes`, the state and `epoch` are when to read again; `pump` reads them through refs.
  useEffect(() => {
    void pump()
  }, [pump, bytes, itemState, epoch])

  return state
}

function ShellOutput({
  item,
  epoch,
  readShell,
  onShowInTranscript,
  finding,
}: {
  item: BackgroundItem
  epoch: number
  readShell: BackgroundItemViewProps['readShell']
  onShowInTranscript?: () => void
  finding: FindState
}) {
  const output = useShellOutput(item, readShell, epoch)
  // What a terminal shows: a progress bar's `\r` frames collapse to the
  // last (the ANSI colours stay, as in the exec card).
  const text = useMemo(
    () => collapseCarriageReturns(output.text),
    [output.text],
  )
  const { ref, following, setFollowing, onScroll } = useFollow(text)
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
  } else if (output.loaded && text.length === 0) {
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
          <AnsiText text={text} />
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
        copyText={text ? () => text : null}
        onShowInTranscript={onShowInTranscript}
        finding={finding}
      />
    </>
  )
}

/* ── a monitor ───────────────────────────────────────────────────────── */

function MonitorFeed({
  events,
  onShowInTranscript,
  finding,
}: {
  events: readonly MonitorEvent[]
  onShowInTranscript?: () => void
  finding: FindState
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
        copyText={
          shown.length
            ? () =>
                shown
                  .map(
                    (event) => `${formatEventTime(event.atMs)} ${event.line}`,
                  )
                  .join('\n')
            : null
        }
        onShowInTranscript={onShowInTranscript}
        finding={finding}
      />
    </>
  )
}
