import {
  ArrowDown,
  ArrowDownToLine,
  Check,
  CircleAlert,
  CircleStop,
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
import { Dialog, DialogContent, DialogTitle } from '@/components/shadcn/dialog'
import { AnsiText } from '@/components/ui/AnsiText'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { EmptyState } from '@/components/ui/EmptyState'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { SearchField } from '@/components/ui/SearchField'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { copyTextToClipboard } from '@/lib/clipboard'
import { errText } from '@/lib/errors'
import { cn } from '@/lib/utils'
import { DrawnCheck } from '../ChatGlyphs'
import {
  type BackgroundItem,
  collapseCarriageReturns,
  formatEventTime,
  isLive,
  itemName,
  itemSource,
  itemStatus,
  itemTone,
  type MonitorEvent,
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

// viewport: phone chrome — its foot is two buttons across a phone's sheet; see
// viewport-breakpoint-conformance.test.ts.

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
            data-background-sheet=""
            heading={<span className="line-clamp-2 break-words">{title}</span>}
            closeLabel="Close"
          >
            <ViewBody {...props} item={shown} phone />
          </BottomSheetContent>
        ) : null}
      </BottomSheet>
    )
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      {shown ? (
        <DialogContent
          className="flex h-[min(40rem,calc(100dvh-2rem))] w-[min(46rem,calc(100vw-2rem))] max-w-none flex-col overflow-hidden [--dialog-max-width:none]"
          data-background-view={shown.id}
        >
          <div className="-m-4 flex min-h-0 flex-1 flex-col">
            <div className="shrink-0 px-5 pt-5 pr-14 pb-1.5">
              <DialogTitle>
                <span className="block truncate" title={title ?? undefined}>
                  {title}
                </span>
              </DialogTitle>
            </div>
            <ViewBody {...props} item={shown} phone={false} />
          </div>
        </DialogContent>
      ) : null}
    </Dialog>
  )
}

/** How it stands: its mark and its state in words, then the facts. */
function StatusLine({ item, now }: { item: BackgroundItem; now: number }) {
  const { state, facts } = itemStatus(item, now)
  const wrong = itemTone(item) === 'alert'
  const Mark = isLive(item)
    ? LoaderCircle
    : wrong
      ? CircleAlert
      : item.state === 'stopped'
        ? CircleStop
        : Check
  return (
    <p className="background-view__status" data-background-status="">
      <Mark
        aria-hidden
        className={cn(
          'size-4 shrink-0',
          isLive(item) && 'animate-spin motion-reduce:animate-none',
          wrong && 'text-alert',
        )}
      />
      {/* A nonzero exit or lost reads red (W2-P22). */}
      <span
        className={cn('font-medium', wrong ? 'text-alert' : 'text-ink')}
        role="status"
      >
        {state}
      </span>
      <span className="min-w-0 truncate">{facts}</span>
    </p>
  )
}

function ViewBody({
  item,
  now,
  epoch = 0,
  events,
  stopError,
  onStop,
  onClose,
  onShowInTranscript,
  readShell,
  phone,
}: BackgroundItemViewProps & { item: BackgroundItem; phone: boolean }) {
  const source = itemSource(item)
  const live = isLive(item)
  const stopping = item.state === 'stopping'
  const size = phone ? 'touch' : 'default'
  // One button in both states, so focus stays on it while it stops.
  const stop = live ? (
    <Button
      variant="secondary"
      size={size}
      className="max-sm:flex-1"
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
  const foot =
    showInTranscript || stop || stopError ? (
      <div className="background-view__foot">
        {stopError ? (
          <p role="alert" className="w-full text-body text-alert">
            Couldn't stop it: {stopError}
          </p>
        ) : null}
        {finding === 'missing' ? (
          <p
            role="status"
            className="w-full text-body text-ink-faint"
            data-background-call-missing=""
          >
            Its call isn't in this conversation's transcript.
          </p>
        ) : null}
        {finding === 'failed' ? (
          <p
            role="status"
            className="w-full text-body text-ink-faint"
            data-background-call-failed=""
          >
            The earlier messages didn't load, so its call wasn't found.
          </p>
        ) : null}
        {showInTranscript ? (
          <Button
            variant="secondary"
            size={size}
            className="max-sm:flex-[1.7]"
            data-background-action="show-in-transcript"
            aria-disabled={finding === 'finding' || undefined}
            aria-busy={finding === 'finding' || undefined}
            onClick={finding === 'finding' ? undefined : showInTranscript}
          >
            {finding === 'finding'
              ? 'Finding its call'
              : finding === 'failed'
                ? 'Try again'
                : 'Show in transcript'}
          </Button>
        ) : null}
        {stop}
      </div>
    ) : null
  return (
    <>
      <StatusLine item={item} now={now} />
      {source ? <CommandBox command={source} phone={phone} /> : null}
      {item.kind === 'shell' ? (
        <ShellOutput
          key={item.id}
          item={item}
          epoch={epoch}
          readShell={readShell}
          foot={foot}
        />
      ) : (
        <MonitorFeed key={item.id} events={events} foot={foot} />
      )}
    </>
  )
}

/** The command, whole, and its copy. */
function CommandBox({ command, phone }: { command: string; phone: boolean }) {
  const [copied, copy] = useCopied()
  return (
    <div className="background-view__command">
      <code>
        <span aria-hidden className="text-ink-faint select-none">
          ${' '}
        </span>
        {command}
      </code>
      <IconButton
        label={
          copied === 'copied'
            ? 'Copied'
            : copied === 'failed'
              ? "Couldn't copy"
              : 'Copy the command'
        }
        size={phone ? 'touch' : 'lg'}
        onClick={() => copy(command)}
      >
        {copied === 'copied' ? (
          <DrawnCheck className="size-4 text-ok" />
        ) : (
          <Copy aria-hidden className="size-4" />
        )}
      </IconButton>
    </div>
  )
}

/** Copies, and how it went, for a moment. */
function useCopied(): ['idle' | 'copied' | 'failed', (text: string) => void] {
  const [copied, setCopied] = useState<'idle' | 'copied' | 'failed'>('idle')
  useEffect(() => {
    if (copied === 'idle') return
    const timer = window.setTimeout(() => setCopied('idle'), 1500)
    return () => window.clearTimeout(timer)
  }, [copied])
  return [
    copied,
    (text) =>
      void copyTextToClipboard(text).then((ok) =>
        setCopied(ok ? 'copied' : 'failed'),
      ),
  ]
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

/** Over the end of the output: copy it, and stay at its end. */
function FloatingControls({
  following,
  onFollow,
  fresh = 0,
  copyText,
}: {
  following: boolean
  onFollow: () => void
  /** What came in while the reader was away from the end. */
  fresh?: number
  copyText: (() => string) | null
}) {
  const [copied, copy] = useCopied()
  return (
    <div className="background-view__float">
      {copyText ? (
        <span className="background-view__pill">
          <IconButton
            label={
              copied === 'copied'
                ? 'Copied'
                : copied === 'failed'
                  ? "Couldn't copy"
                  : 'Copy'
            }
            data-background-action="copy"
            onClick={() => copy(copyText())}
          >
            {copied === 'copied' ? (
              <DrawnCheck className="size-4 text-ok" />
            ) : (
              <Copy aria-hidden className="size-4" />
            )}
          </IconButton>
        </span>
      ) : null}
      {following ? (
        <span
          className="background-view__pill px-4"
          data-background-following=""
        >
          <ArrowDownToLine aria-hidden="true" className="size-4" />
          Following
        </span>
      ) : (
        <Pressable
          className="background-view__pill px-4"
          data-background-action="follow"
          onClick={onFollow}
        >
          <ArrowDown aria-hidden="true" className="size-4" />
          {fresh > 0 ? `${fresh} new` : 'Follow'}
        </Pressable>
      )}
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
  foot,
}: {
  item: BackgroundItem
  epoch: number
  readShell: BackgroundItemViewProps['readShell']
  /** The ruled foot: to its call, and its stop. */
  foot: ReactNode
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
        className="background-terminal m-0 whitespace-pre-wrap break-words"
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
      <div className="background-view__pane">
        {body}
        {text && !output.error ? (
          <FloatingControls
            following={following}
            onFollow={() => setFollowing(true)}
            copyText={() => text}
          />
        ) : null}
      </div>
      {foot}
    </>
  )
}

/* ── a monitor ───────────────────────────────────────────────────────── */

function MonitorFeed({
  events,
  foot,
}: {
  events: readonly MonitorEvent[]
  foot: ReactNode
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
      <div className="shrink-0 px-5 pb-3 max-sm:px-4">
        <SearchField
          value={query}
          onChange={setQuery}
          placeholder="Filter events"
          aria-label="Filter events"
        />
      </div>
      <div className="background-view__pane">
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
          <>
            <ul
              ref={(node) => {
                ref.current = node
              }}
              className="background-terminal"
              data-background-feed=""
              aria-label="Events"
              onScroll={onScroll}
            >
              {shown.map((event) => (
                <MonitorEventRow key={event.seq} event={event} whole />
              ))}
            </ul>
            <FloatingControls
              following={following}
              onFollow={() => setFollowing(true)}
              fresh={fresh}
              copyText={() =>
                shown
                  .map(
                    (event) => `${formatEventTime(event.atMs)} ${event.line}`,
                  )
                  .join('\n')
              }
            />
          </>
        )}
      </div>
      {foot}
    </>
  )
}
