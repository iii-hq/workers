/**
 * The page-level live layer: what is running RIGHT NOW, visible without
 * selecting anything.
 *
 * `useLiveActivity` folds the live span feed (engine `trace` ticks, then a
 * bounded `engine::traces::spans` re-read; see `./span-feed`) into two
 * things a page can render from directly: a rolling feed of the most
 * recent calls (the now-strip) and a per-function "last call" map (row pulses and the live
 * meta line). One subscription per page, shared by every row.
 *
 * The strip is the page's one bold element. Everything it shows is a real
 * execution the engine just recorded — during a harness turn it reads as
 * the agent thinking out loud.
 */

import type { Host } from '@iii-dev/console-ui'
import { useCallback, useEffect, useRef, useState } from 'react'
import { agoLabel, formatDuration } from './ActivityFeed'
import { type SpanEvent, useSpanFeed } from './engine'

// Long enough that a filter on the overview has something to find, short
// enough that a busy bus does not cost a re-render per span kept forever.
const FEED_LENGTH = 60
const PULSE_MS = 1400

export interface LiveActivity {
  /** Newest first, capped at FEED_LENGTH. */
  feed: readonly SpanEvent[]
  /** Latest call per function id. */
  lastCall: ReadonlyMap<string, SpanEvent>
  /** Function ids whose pulse animation is currently running. */
  pulsing: ReadonlySet<string>
}

export function useLiveActivity(host: Host): LiveActivity {
  const [feed, setFeed] = useState<readonly SpanEvent[]>([])
  const [lastCall, setLastCall] = useState<ReadonlyMap<string, SpanEvent>>(new Map())
  const [pulsing, setPulsing] = useState<ReadonlySet<string>>(new Set())
  const timers = useRef<Map<string, number>>(new Map())

  useSpanFeed(
    host,
    useCallback((spans: SpanEvent[]) => {
      const newest = [...spans].sort((a, b) => b.atMs - a.atMs)
      setFeed((prev) => {
        // A span can arrive twice: in-flight (no end yet) and completed.
        // Same identity, so the completed version replaces the running one
        // instead of stacking next to it.
        const merged = new Map<string, SpanEvent>()
        for (const span of [...newest, ...prev]) {
          const key = `${span.functionId}@${span.atMs}`
          const held = merged.get(key)
          if (!held || (held.durationMs === 0 && span.durationMs > 0)) {
            merged.set(key, span)
          }
        }
        return [...merged.values()].sort((a, b) => b.atMs - a.atMs).slice(0, FEED_LENGTH)
      })
      setLastCall((prev) => {
        const next = new Map(prev)
        for (const span of spans) {
          const held = next.get(span.functionId)
          if (!held || span.atMs >= held.atMs) next.set(span.functionId, span)
        }
        return next
      })
      setPulsing((prev) => {
        const next = new Set(prev)
        for (const span of spans) next.add(span.functionId)
        return next
      })
      for (const span of spans) {
        const existing = timers.current.get(span.functionId)
        if (existing !== undefined) window.clearTimeout(existing)
        timers.current.set(
          span.functionId,
          window.setTimeout(() => {
            timers.current.delete(span.functionId)
            setPulsing((prev) => {
              const next = new Set(prev)
              next.delete(span.functionId)
              return next
            })
          }, PULSE_MS),
        )
      }
    }, []),
  )

  useEffect(
    () => () => {
      for (const timer of timers.current.values()) window.clearTimeout(timer)
      timers.current.clear()
      // The page may come back with its state: nothing else would end these.
      setPulsing(new Set())
    },
    [],
  )

  return { feed, lastCall, pulsing }
}

/** The quiet live meta a row shows once its function has been seen running. */
export function LastCallMeta({ span }: { span: SpanEvent | undefined }) {
  if (!span) return null
  return (
    <span
      className="console-catalog-lastcall"
      data-ok={span.ok}
      title={`Last call ${span.durationMs > 0 ? formatDuration(span.durationMs) : 'running'}`}
    >
      {span.ok ? '' : 'Failed · '}
      {agoLabel(span.atMs, Date.now())}
    </span>
  )
}
