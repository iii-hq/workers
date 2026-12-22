/**
 * The traces page's one "is this still moving" mark: a quiet pill with a
 * small dot. Live is the warn amber — the page's "still running" hue,
 * shared with the pending bars' sweep and the timeline's now-line — with
 * a soft expanding ring (`live-dot`); at rest the dot is the muted ink
 * and the ring is gone. The same pill heads the Activity strip, the trace
 * card, and a paused feed, so the state reads the same everywhere.
 *
 * Inside a `LiveFeedProvider` the pill is the page's live-updates CONTROL
 * instead of a label: it says what the feed is really doing (Live, Paused,
 * or Offline while the browser has no network or the engine connection
 * dropped) and clicking it pauses or
 * resumes. "Live" used to be a plain label that stayed "Live" offline and
 * offered no way to stop the page moving under the reader.
 */

import type { LucideIcon } from '@iii-workers/icons'
import { Pause } from '@iii-workers/icons'
import { createContext, useContext, useSyncExternalStore } from 'react'
import { cn } from '../ui/utils'

/** What the page's live feed is doing. */
export type LiveFeedState = 'live' | 'paused' | 'offline'

export interface LiveFeedControl {
  state: LiveFeedState
  /** Pause a live feed, resume a paused one. */
  onToggle: () => void
}

/**
 * The page's feed control, for the badge that heads the Activity strip.
 * The strip renders its own badge; the page wraps the strip in this
 * provider so that badge becomes the control without the strip having to
 * thread a pause handler through. Badges outside the provider (the trace
 * card's Running/Complete) stay plain labels.
 */
const LiveFeedContext = createContext<LiveFeedControl | null>(null)
export const LiveFeedProvider = LiveFeedContext.Provider

function subscribeOnline(onChange: () => void): () => void {
  window.addEventListener('online', onChange)
  window.addEventListener('offline', onChange)
  return () => {
    window.removeEventListener('online', onChange)
    window.removeEventListener('offline', onChange)
  }
}

/** `navigator.onLine`, live. True during SSR and where it is unknown. */
export function useBrowserOnline(): boolean {
  return useSyncExternalStore(
    subscribeOnline,
    () => navigator.onLine,
    () => true,
  )
}

/** The feed's state from what the page knows. Exported for tests. */
export function liveFeedState(
  isPaused: boolean,
  online: boolean,
): LiveFeedState {
  // Offline wins: a paused feed that also lost the network would resume
  // into nothing, and the user should know why nothing moves.
  if (!online) return 'offline'
  return isPaused ? 'paused' : 'live'
}

interface LiveBadgeProps {
  /** Something is still running: amber dot, ring, the `live` label. */
  live: boolean
  /** What to say while live (default "Live"). */
  liveLabel?: string
  /** What to say at rest (default "Complete"). */
  restLabel?: string
  /** A glyph in place of the dot at rest (the paused strip's pause mark). */
  restIcon?: LucideIcon
  /** `warn` tints the rest state amber (paused), the default is neutral. */
  restTone?: 'neutral' | 'warn'
  className?: string
}

const PILL =
  'inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full border px-2 text-xs font-medium whitespace-nowrap'
const LIVE_TONE = 'border-warn/25 bg-warn-muted text-warn-strong'
const REST_TONE = 'border-border bg-muted/60 text-muted-foreground'

function LiveDot() {
  return (
    <span
      aria-hidden
      className="size-1.5 rounded-full bg-warn live-dot [--live-dot-color:var(--color-warn)]"
    />
  )
}

function RestDot() {
  return (
    <span
      aria-hidden
      className="size-1.5 rounded-full bg-muted-foreground/60"
    />
  )
}

export function LiveBadge(props: LiveBadgeProps) {
  const feed = useContext(LiveFeedContext)
  if (feed) return <LiveFeedButton feed={feed} className={props.className} />
  return <LiveLabel {...props} />
}

function LiveLabel({
  live,
  liveLabel = 'Live',
  restLabel = 'Complete',
  restIcon: RestIcon,
  restTone = 'neutral',
  className,
}: LiveBadgeProps) {
  return (
    <span
      role="status"
      className={cn(
        PILL,
        live || restTone === 'warn' ? LIVE_TONE : REST_TONE,
        className,
      )}
    >
      {live ? (
        <LiveDot />
      ) : RestIcon ? (
        <RestIcon aria-hidden className="size-4" />
      ) : (
        <RestDot />
      )}
      {live ? liveLabel : restLabel}
    </span>
  )
}

const FEED_COPY: Record<LiveFeedState, { label: string; title: string }> = {
  live: {
    label: 'Live',
    title: 'Live: new traces stream in. Click to pause.',
  },
  paused: {
    label: 'Paused',
    title: 'Paused: the page stopped updating. Click to resume.',
  },
  offline: {
    label: 'Offline',
    title:
      'Offline: the connection to the engine dropped. The page catches up when it reconnects.',
  },
}

function LiveFeedButton({
  feed,
  className,
}: {
  feed: LiveFeedControl
  className?: string
}) {
  const copy = FEED_COPY[feed.state]
  // Offline still toggles the pause underneath, so a feed paused before the
  // network dropped can be resumed for when it returns.
  const paused = feed.state === 'paused'
  return (
    <button
      type="button"
      onClick={feed.onToggle}
      // A toggle keeps one name and says its state with `aria-pressed`; a
      // name that flipped to "Resume" as well read as "Resume live updates,
      // pressed", two answers to one question.
      aria-label="Pause live updates"
      aria-pressed={paused}
      title={copy.title}
      data-live-feed={feed.state}
      className={cn(
        PILL,
        'cursor-pointer transition-colors duration-[var(--motion-duration-fast)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
        feed.state === 'offline'
          ? cn(REST_TONE, 'hover:text-foreground')
          : cn(LIVE_TONE, 'hover:border-warn/50'),
        className,
      )}
    >
      {feed.state === 'live' ? (
        <LiveDot />
      ) : feed.state === 'paused' ? (
        <Pause aria-hidden className="size-4" />
      ) : (
        <RestDot />
      )}
      <span aria-live="polite">{copy.label}</span>
    </button>
  )
}
